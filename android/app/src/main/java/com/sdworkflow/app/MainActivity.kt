package com.sdworkflow.app

import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.window.BackEvent
import android.window.OnBackAnimationCallback
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import computer.iroh.IrohAndroid
import dev.rune.RuneView
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * v2 手机端：先连接电脑，再用共享的 Rune 原生界面打开 SDWorkflow。
 *
 * 连接顺序：
 *   1. 公网 P2P（iroh 直连打洞，打不通自动走自建 relay）；
 *   2. 公网中转（https://<link>.<你的公网域名>/，nginx + frp）；
 *   3. 局域网地址（手填）。
 *
 * 配对码只用来两件事：向协调服务换 ticket（`/sdw-coord/lookup`）和向电脑兑换
 * 设备 token（`POST /api/v1/devices/pair`）。配对成功后 token 存本地，之后没有码
 * 也能直接 P2P。界面层直接复用桌面端同一份 Rune 控件代码。
 */
class MainActivity : ComponentActivity() {
    private val prefsName = "sdw"
    private val keyServer = "server"
    private val keyToken = "token"
    private val keyTicket = "ticket"
    private val keyPublicUrl = "public_url"
    private val keySavedRune = "rune_saved_state"
    private val keyNotificationPrompted = "notification_prompted"
    private val nativeLibrary = "sdw_android"

    // 真机验收脚本（scripts/android/acceptance.sh）用 logcat 等这些标记：
    //   connect <url> / p2p_ready <url> / p2p_failed <reason> / ui_ready text=<n>
    private val tag = "SDWorkflow"
    private val mainHandler = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private lateinit var setupPanel: View
    private lateinit var runePanel: FrameLayout
    private lateinit var urlInput: EditText
    private lateinit var codeInput: EditText
    private lateinit var status: TextView
    private lateinit var progress: ProgressBar
    private var runeView: RuneView? = null
    private var p2p: P2pTunnel.Session? = null
    private var activityStarted = false
    private var activityResumed = false
    private var backCallback: Any? = null
    private var backGestureInterceptEnabled = false
    private var pendingNotificationIntent: Intent? = null
    private var pendingNotificationRecreated = false
    private var suppressTaskWatchOnPause = false
    private val pairScanner: ActivityResultLauncher<ScanOptions> =
        registerForActivityResult(ScanContract()) { result ->
            suppressTaskWatchOnPause = false
            val contents = result.contents
            if (contents.isNullOrBlank()) {
                showSetup("已取消扫码")
            } else {
                handlePairingQr(contents)
            }
        }
    private val notificationPermissionLauncher: ActivityResultLauncher<String> =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            suppressTaskWatchOnPause = false
            Log.i(tag, "notification_permission granted=$granted")
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        IrohAndroid.installAndroidContext(applicationContext)
        configureSetupWindow()
        setContentView(R.layout.activity_main)
        pendingNotificationIntent = intent?.let { Intent(it) }
        pendingNotificationRecreated = savedInstanceState != null
        Log.i(tag, "onCreate server_url=${intent?.getStringExtra("server_url")}")

        setupPanel = findViewById(R.id.setup_panel)
        runePanel = findViewById(R.id.rune_panel)
        urlInput = findViewById(R.id.server_url)
        codeInput = findViewById(R.id.pair_code)
        status = findViewById(R.id.setup_status)
        progress = findViewById(R.id.progress)
        RuneView.stageSavedState(savedInstanceState?.getByteArray(keySavedRune))

        findViewById<Button>(R.id.connect_btn).setOnClickListener {
            connect(urlInput.text.toString(), codeInput.text.toString())
        }
        findViewById<Button>(R.id.pair_scan_btn).setOnClickListener {
            launchPairScanner()
        }
        findViewById<Button>(R.id.clear_btn).setOnClickListener {
            destroyRuneView()
            getSharedPreferences(prefsName, MODE_PRIVATE).edit()
                .remove(keyServer)
                .remove(keyToken)
                .remove(keyTicket)
                .remove(keyPublicUrl)
                .apply()
            deleteRuntimeConfig()
            p2p?.close()
            p2p = null
            urlInput.setText("")
            codeInput.setText("")
            urlInput.requestFocus()
            showSetup("已清除保存的地址和设备 token")
        }

        val prefs = getSharedPreferences(prefsName, MODE_PRIVATE)
        val saved = prefs.getString(keyServer, null)
        val savedTicket = prefs.getString(keyTicket, null)
        // 验收/调试时可以显式带地址启动：adb shell am start -e server_url http://10.0.2.2:8801
        val fromIntent = intent?.getStringExtra("server_url")
        val code = intent?.getStringExtra("pair_code").orEmpty()
        when {
            !fromIntent.isNullOrBlank() -> {
                urlInput.setText(fromIntent)
                connect(fromIntent, code)
            }
            !saved.isNullOrBlank() -> {
                urlInput.setText(saved)
                connect(saved, code)
            }
            !savedTicket.isNullOrBlank() || code.isNotBlank() -> connect("", code)
            else -> showSetup(null)
        }
    }

    private fun launchPairScanner() {
        val options = ScanOptions()
            .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            .setPrompt("对准电脑端「配置 -> 手机配对」的二维码")
            .setBeepEnabled(false)
            .setOrientationLocked(false)
            .setBarcodeImageEnabled(false)
        suppressTaskWatchOnPause = true
        runCatching { pairScanner.launch(options) }
            .onFailure {
                suppressTaskWatchOnPause = false
                Log.i(tag, "qr_scan_open_failed ${it.message}")
                showSetup("无法打开扫码：${it.message}")
            }
    }

    private fun handlePairingQr(raw: String) {
        val parsed = PairingQrParser.parse(raw)
        if (parsed == null) {
            Log.i(tag, "qr_scan_invalid")
            showSetup("无法识别二维码，请扫描电脑端「配置 -> 手机配对」生成的配对码")
            return
        }
        codeInput.setText(parsed.code)
        if (parsed.serverUrl != null) urlInput.setText(parsed.serverUrl)
        val directHttp = parsed.serverUrl?.takeIf { it.startsWith("http://", ignoreCase = true) }
        Log.i(
            tag,
            "qr_scan_ok code_len=${parsed.code.length} has_server=${parsed.serverUrl != null}",
        )
        showSetup("已识别配对码，正在连接…")
        connect(directHttp.orEmpty(), parsed.code)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        Log.i(tag, "onNewIntent server_url=${intent.getStringExtra("server_url")}")
        val fromIntent = intent.getStringExtra("server_url")
        if (!fromIntent.isNullOrBlank()) {
            urlInput.setText(fromIntent)
            connect(fromIntent, intent.getStringExtra("pair_code").orEmpty())
        } else {
            if (runeView != null) {
                handleNotificationIntent(intent, false)
            } else {
                pendingNotificationIntent = Intent(intent)
                pendingNotificationRecreated = false
            }
            runeView?.let {
                it.handleViewIntent(intent)
                it.handleShareIntent(intent)
            }
        }
    }

    /**
     * 连接：优先 P2P（有配对码就先换 ticket；无显式地址但存有 ticket 就直接拨号），
     * 失败退回公网中转地址，再退回手填的局域网地址。健康检查失败时自动用设备
     * token 请求新的 P2P ticket，确保移动网络切换后仍能重新打洞。
     */
    private fun connect(raw: String, code: String) {
        val typed = normalize(raw)
        if (raw.trim().isNotEmpty() && typed == null) {
            Log.i(tag, "connect_error invalid_url")
            progress.visibility = View.GONE
            showSetup("地址格式不对，示例：http://192.168.1.10:8801")
            return
        }
        val prefs = getSharedPreferences(prefsName, MODE_PRIVATE)
        var ticket = prefs.getString(keyTicket, null)
        var publicUrl = prefs.getString(keyPublicUrl, null)
        val pairCode = code.trim().replace(" ", "")
        val explicitFallback = typed

        scope.launch {
            destroyRuneView()
            configureSetupWindow()
            setupPanel.visibility = View.VISIBLE
            runePanel.visibility = View.GONE
            setStatus(null)
            progress.visibility = View.VISIBLE
            p2p?.close()
            p2p = null

            // 旧的回环地址是上次 P2P 的临时桥接端口，不能直接当普通地址复用。
            val explicitIsLoopback = typed?.let(::isLoopbackHttpBase) == true
            var base: String? =
                if (pairCode.isEmpty() && !explicitIsLoopback) typed else null
            var p2pError = ""

            if (pairCode.isNotEmpty()) {
                try {
                    val (freshTicket, freshPublic) = withContext(Dispatchers.IO) {
                        P2pTunnel.lookup(this@MainActivity, pairCode)
                    }
                    ticket = freshTicket
                    if (freshPublic.isNotBlank()) publicUrl = freshPublic
                    prefs.edit()
                        .putString(keyTicket, freshTicket)
                        .putString(keyPublicUrl, publicUrl)
                        .apply()
                    Log.i(tag, "coord_lookup ok public_url=$freshPublic")
                } catch (e: Exception) {
                    p2pError = e.message ?: "协调服务不可达"
                    Log.i(tag, "coord_lookup_failed $p2pError")
                }
            }

            val storedTicket = ticket
            if (base == null && !storedTicket.isNullOrBlank()) {
                try {
                    base = openP2pSession(storedTicket)
                    Log.i(tag, "p2p_ready $base")
                } catch (e: Exception) {
                    p2pError = e.message ?: "P2P 连接失败"
                    Log.i(tag, "p2p_failed $p2pError")
                }
            }

            if (base == null) {
                base = publicUrl?.takeIf { it.isNotBlank() } ?: explicitFallback
                if (base != null) Log.i(tag, "relay_fallback $base")
            }
            if (base == null) {
                progress.visibility = View.GONE
                p2p?.close()
                p2p = null
                Log.i(tag, "connect_error no_target")
                showSetup(
                    if (p2pError.isNotBlank()) "连接失败：$p2pError"
                    else "请填电脑地址，或输入电脑上生成的配对码"
                )
                return@launch
            }

            var target = base.trimEnd('/')
            var token = prefs.getString(keyToken, null)
            // 一次性配对码总是兑换新设备 token；旧 token 可能属于被撤销的另一台电脑。
            if (pairCode.isNotEmpty()) {
                try {
                    val fresh = withContext(Dispatchers.IO) {
                        pairWithCode(target, pairCode)
                    }
                    token = fresh
                    prefs.edit().putString(keyToken, fresh).apply()
                    Log.i(tag, "pair_ok token_len=${fresh.length}")
                } catch (e: Exception) {
                    progress.visibility = View.GONE
                    p2p?.close()
                    p2p = null
                    Log.i(tag, "pair_failed ${e.message}")
                    showSetup("配对失败：${e.message}")
                    return@launch
                }
            }

            if (!withContext(Dispatchers.IO) { apiHealthy(target, token) }) {
                setStatus("连接失败，正在自动请求 P2P 打洞…")
                Log.i(tag, "p2p_recovery_start target=$target")
                val recovered = recoverWithP2p(target, token, prefs, explicitFallback, publicUrl)
                if (recovered == null) {
                    progress.visibility = View.GONE
                    p2p?.close()
                    p2p = null
                    Log.i(tag, "p2p_recovery_failed target=$target")
                    showSetup(
                        if (p2pError.isNotBlank()) "连接失败，自动 P2P 打洞也未成功：$p2pError"
                        else "连接失败，自动 P2P 打洞也未成功"
                    )
                    return@launch
                }
                target = recovered
                Log.i(tag, "p2p_recovery_ready $target")
            }

            val restartServer = if (isLoopbackHttpBase(target)) {
                publicUrl?.takeIf { !isLoopbackHttpBase(it) }
                    ?: explicitFallback?.takeIf { !isLoopbackHttpBase(it) }
                    ?: ""
            } else {
                target
            }
            prefs.edit()
                .putString(keyServer, restartServer)
                .putString(keyToken, token)
                .apply()
            writeRuntimeConfig(target, token)
            progress.visibility = View.GONE
            Log.i(tag, "connect $target")
            showRune(target)
        }
    }

    private suspend fun openP2pSession(ticket: String): String {
        p2p?.close()
        p2p = null
        val session = withContext(Dispatchers.IO) {
            P2pTunnel.connect(this@MainActivity, ticket, 12_000)
        }
        val port = try {
            session.startBridge(scope, 18443) { message ->
                Log.i(tag, "p2p_bridge_error $message")
            }
        } catch (error: Exception) {
            session.close()
            throw error
        }
        session.startHeartbeat(scope)
        p2p = session
        return "http://127.0.0.1:$port"
    }

    /** 用已配对 token 向电脑请求 P2P ticket；旧 ticket 先试一次，再强制刷新。 */
    private suspend fun recoverWithP2p(
        failedBase: String,
        token: String?,
        prefs: SharedPreferences,
        explicitFallback: String?,
        publicUrl: String?,
    ): String? {
        val bases = listOfNotNull(
            failedBase.takeIf { isRemoteHttpBase(it) },
            publicUrl?.takeIf { isRemoteHttpBase(it) },
            prefs.getString(keyPublicUrl, null)?.takeIf { isRemoteHttpBase(it) },
            prefs.getString(keyServer, null)?.takeIf { isRemoteHttpBase(it) },
            explicitFallback?.takeIf { isRemoteHttpBase(it) },
        ).map { it.trimEnd('/') }.distinct()
        val storedTicket = prefs.getString(keyTicket, null)?.takeIf { it.isNotBlank() }
        val attempts = if (storedTicket.isNullOrBlank()) listOf(true) else listOf(false, true)

        for (fetchFresh in attempts) {
            try {
                val ticket = if (fetchFresh) {
                    if (token.isNullOrBlank() || bases.isEmpty()) {
                        throw IOException("没有可请求新 P2P ticket 的远程地址或设备 token")
                    }
                    var fetched: String? = null
                    var fetchError: Exception? = null
                    for (base in bases) {
                        try {
                            fetched = withContext(Dispatchers.IO) {
                                fetchP2pInfo(base, token)
                            }
                            break
                        } catch (error: Exception) {
                            fetchError = error
                            Log.i(
                                tag,
                                "p2p_recovery_info_failed base=$base reason=${error.message}",
                            )
                        }
                    }
                    fetched?.also {
                        prefs.edit().putString(keyTicket, it).apply()
                    } ?: throw (fetchError ?: IOException("没有可用的 P2P ticket"))
                } else {
                    storedTicket
                }
                if (ticket.isNullOrBlank()) throw IOException("没有可用的 P2P ticket")
                val local = openP2pSession(ticket)
                if (apiHealthy(local, token)) return local
                p2p?.close()
                p2p = null
                throw IOException("P2P 隧道已建立，但电脑服务仍不可达")
            } catch (error: Exception) {
                p2p?.close()
                p2p = null
                Log.i(
                    tag,
                    "p2p_recovery_ticket_failed fetch=$fetchFresh reason=${error.message}",
                )
            }
        }
        return null
    }

    private fun isRemoteHttpBase(raw: String): Boolean {
        val trimmed = raw.trim()
        if (!trimmed.startsWith("http://") && !trimmed.startsWith("https://")) return false
        val host = runCatching { URL(trimmed).host }.getOrNull()?.lowercase()
        return !host.isNullOrBlank() && host !in LOOPBACK_HOSTS
    }

    private fun isLoopbackHttpBase(raw: String): Boolean {
        val trimmed = raw.trim()
        if (!trimmed.startsWith("http://") && !trimmed.startsWith("https://")) return false
        val host = runCatching { URL(trimmed).host }.getOrNull()?.lowercase()
        return host in LOOPBACK_HOSTS
    }

    private fun apiHealthy(base: String, token: String?): Boolean {
        val url = URL("${base.trimEnd('/')}/api/v1/health")
        val conn = (url.openConnection() as HttpURLConnection).apply {
            connectTimeout = 3500
            readTimeout = 3500
            requestMethod = "GET"
            setRequestProperty("accept", "application/json")
            if (!token.isNullOrBlank()) {
                setRequestProperty("authorization", "Bearer $token")
            }
        }
        return try {
            conn.responseCode in 200..299
        } catch (_: Exception) {
            false
        } finally {
            conn.disconnect()
        }
    }

    /** 从已连接的电脑（局域网或公网中转）取当前 P2P ticket。 */
    private fun fetchP2pInfo(base: String, token: String): String {
        val url = URL("${base.trimEnd('/')}/api/v1/p2p/info")
        val conn = (url.openConnection() as HttpURLConnection).apply {
            connectTimeout = 8000
            readTimeout = 8000
            requestMethod = "GET"
            setRequestProperty("accept", "application/json")
            setRequestProperty("authorization", "Bearer $token")
            setRequestProperty("cookie", "sdw_token=$token")
        }
        try {
            val status = conn.responseCode
            val text = (if (status in 200..299) conn.inputStream else conn.errorStream)
                ?.bufferedReader()?.use { it.readText() } ?: ""
            if (status !in 200..299) {
                throw IOException("获取 P2P ticket 失败：HTTP $status")
            }
            val ticket = JSONObject(text).getJSONObject("data").get("ticket")
            if (ticket == null || ticket == JSONObject.NULL) {
                throw IOException("电脑没有可用的 P2P ticket")
            }
            return ticket.toString()
        } finally {
            conn.disconnect()
        }
    }

    /** 配对码换设备 token（只返回一次）。 */
    private fun pairWithCode(base: String, code: String): String {
        val url = URL("$base/api/v1/devices/pair")
        val body = JSONObject()
            .put("code", code)
            .put("name", Build.MODEL ?: "Android")
            .put("platform", "android")
            .toString()
        val conn = (url.openConnection() as HttpURLConnection).apply {
            connectTimeout = 8000
            readTimeout = 8000
            requestMethod = "POST"
            doOutput = true
            setRequestProperty("content-type", "application/json")
        }
        try {
            conn.outputStream.use { it.write(body.toByteArray()) }
            val status = conn.responseCode
            val text = (if (status in 200..299) conn.inputStream else conn.errorStream)
                ?.bufferedReader()?.use { it.readText() } ?: ""
            if (status !in 200..299) {
                throw IOException("HTTP $status ${text.take(160)}")
            }
            return JSONObject(text).getJSONObject("data").getString("token")
        } finally {
            conn.disconnect()
        }
    }

    private suspend fun writeRuntimeConfig(base: String, token: String?) {
        withContext(Dispatchers.IO) {
            val json = JSONObject().put("api_base", base.trimEnd('/'))
            if (!token.isNullOrBlank()) json.put("token", token)
            val destination = File(filesDir, RUNTIME_CONFIG)
            val temporary = File(filesDir, "$RUNTIME_CONFIG.tmp")
            temporary.writeText(json.toString())
            try {
                Files.move(
                    temporary.toPath(),
                    destination.toPath(),
                    StandardCopyOption.REPLACE_EXISTING,
                    StandardCopyOption.ATOMIC_MOVE,
                )
            } catch (_: Exception) {
                temporary.copyTo(destination, overwrite = true)
                temporary.delete()
            }
        }
    }

    private fun deleteRuntimeConfig() {
        runCatching { File(filesDir, RUNTIME_CONFIG).delete() }
        runCatching { File(filesDir, "$RUNTIME_CONFIG.tmp").delete() }
    }

    private fun showRune(base: String) {
        configureRuneWindow()
        setupPanel.visibility = View.GONE
        runePanel.visibility = View.VISIBLE
        runePanel.removeAllViews()
        val view = try {
            RuneView(this, nativeLibrary)
        } catch (error: Throwable) {
            Log.e(tag, "rune_init_failed ${error.message}", error)
            showSetup("Rune 原生界面启动失败：${error.message}")
            return
        }
        view.autoRegisterMemoryCallbacks = false
        view.installPackageHandler = { path -> UpdateInstaller.install(this, path) }
        view.saveDownloadHandler = { sourcePath, displayName, mimeType ->
            DownloadStore.saveToDownloads(this, sourcePath, displayName, mimeType)
        }
        view.layoutParams = android.view.ViewGroup.LayoutParams(
            android.view.ViewGroup.LayoutParams.MATCH_PARENT,
            android.view.ViewGroup.LayoutParams.MATCH_PARENT,
        )
        runeView = view
        view.onBackGestureInterceptChanged = { enabled ->
            setBackGestureInterceptEnabled(enabled)
        }
        runePanel.addView(view)
        view.requestFocus()
        if (activityStarted) view.onStart()
        if (activityResumed) view.onResume()
        runCatching {
            TaskNotifications.nativeSetAppDirs(filesDir.absolutePath, cacheDir.absolutePath)
            TaskNotifications.nativeInit(this, R.drawable.ic_notification)
            TaskNotifications.ensureChineseChannels(this)
        }.onFailure {
            Log.i(tag, "notification_init_failed ${it.message}")
        }
        pendingNotificationIntent?.let { pending ->
            pendingNotificationIntent = null
            val recreated = pendingNotificationRecreated
            pendingNotificationRecreated = false
            handleNotificationIntent(pending, recreated)
        }
        mainHandler.post { ensureNotificationPermission() }
        Log.i(tag, "rune_ready base=$base")
    }

    private fun handleNotificationIntent(intent: Intent, recreated: Boolean) {
        if (runeView == null) return
        val handled = runCatching {
            TaskNotifications.nativeHandleIntent(this, intent, recreated)
        }.getOrElse {
            Log.i(tag, "notification_intent_error ${it.message}")
            false
        }
        Log.i(tag, "notification_intent handled=$handled recreated=$recreated")
    }

    private fun ensureNotificationPermission() {
        if (Build.VERSION.SDK_INT < 33) return
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) {
            return
        }
        val prefs = getSharedPreferences(prefsName, MODE_PRIVATE)
        if (prefs.getBoolean(keyNotificationPrompted, false)) return
        prefs.edit().putBoolean(keyNotificationPrompted, true).apply()
        suppressTaskWatchOnPause = true
        runCatching {
            notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            Log.i(tag, "notification_permission_request")
        }.onFailure {
            suppressTaskWatchOnPause = false
            Log.i(tag, "notification_permission_request_failed ${it.message}")
        }
    }

    private fun canPostNotifications(): Boolean {
        if (
            Build.VERSION.SDK_INT >= 33 &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
                PackageManager.PERMISSION_GRANTED
        ) {
            return false
        }
        val manager = getSystemService(NotificationManager::class.java) ?: return false
        return manager.areNotificationsEnabled()
    }

    private fun startTaskWatchService() {
        if (runeView == null) return
        if (!canPostNotifications()) {
            Log.i(tag, "task_watch_skip notifications_disabled")
            return
        }
        runCatching {
            TaskWatchService.requestStart(this)
            Log.i(tag, "task_watch_start")
        }.onFailure {
            Log.i(tag, "task_watch_start_failed ${it.message}")
            runCatching { TaskNotifications.nativeSetBackgroundWatch(true) }
        }
    }

    private fun stopTaskWatchService() {
        TaskWatchService.requestStop(this)
        if (runeView != null) {
            runCatching { TaskNotifications.nativeSetBackgroundWatch(false) }
        }
    }

    private fun destroyRuneView() {
        val view = runeView ?: return
        runeView = null
        unregisterBackCallback()
        backGestureInterceptEnabled = false
        view.onBackGestureInterceptChanged = null
        view.installPackageHandler = null
        view.saveDownloadHandler = null
        runePanel.removeView(view)
        view.onDestroy()
    }

    fun setBackGestureInterceptEnabled(enabled: Boolean) {
        if (backGestureInterceptEnabled == enabled) {
            if (enabled && backCallback == null) registerBackCallback()
            return
        }
        backGestureInterceptEnabled = enabled
        if (enabled) registerBackCallback() else unregisterBackCallback()
    }

    private fun registerBackCallback() {
        if (Build.VERSION.SDK_INT < 33 ||
            !backGestureInterceptEnabled ||
            backCallback != null ||
            isDestroyed ||
            runeView == null
        ) {
            return
        }
        val view = runeView ?: return
        val callback: OnBackInvokedCallback = if (Build.VERSION.SDK_INT >= 34) {
            Api34BackCallback.create(view) { onUnhandledBack() }
        } else {
            OnBackInvokedCallback {
                if (!view.handleBack()) onUnhandledBack()
            }
        }
        backCallback = callback
        try {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(
                OnBackInvokedDispatcher.PRIORITY_DEFAULT,
                callback,
            )
        } catch (_: Throwable) {
            backCallback = null
        }
    }

    private fun unregisterBackCallback() {
        if (Build.VERSION.SDK_INT < 33) return
        val callback = backCallback as? OnBackInvokedCallback ?: return
        backCallback = null
        try {
            onBackInvokedDispatcher.unregisterOnBackInvokedCallback(callback)
        } catch (_: Throwable) {
            // Window dispatcher may already be tearing down.
        }
    }

    private fun onUnhandledBack() {
        if (runePanel.visibility == View.VISIBLE) {
            finish()
        } else {
            @Suppress("DEPRECATION")
            super.onBackPressed()
        }
    }

    private fun configureRuneWindow() {
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = (
                View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                )
        }
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
    }

    @Suppress("DEPRECATION")
    private fun configureSetupWindow() {
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(true)
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = 0
        }
        window.statusBarColor = getColor(R.color.bg)
        window.navigationBarColor = getColor(R.color.bg)
    }

    private fun normalize(raw: String): String? {
        var value = raw.trim()
        if (value.isEmpty()) return null
        val schemeIndex = value.indexOf("://")
        if (schemeIndex >= 0) {
            val scheme = value.substring(0, schemeIndex).lowercase()
            if (scheme != "http" && scheme != "https") return null
        } else {
            value = "http://$value"
        }
        val uri = Uri.parse(value)
        val scheme = uri.scheme?.lowercase()
        if (scheme != "http" && scheme != "https") return null
        if (uri.host.isNullOrBlank()) return null
        return value.trimEnd('/')
    }

    private fun showSetup(message: String?) {
        destroyRuneView()
        configureSetupWindow()
        runePanel.visibility = View.GONE
        setupPanel.visibility = View.VISIBLE
        setStatus(message)
    }

    private fun setStatus(message: String?) {
        status.text = message.orEmpty()
        status.visibility = if (message.isNullOrBlank()) View.GONE else View.VISIBLE
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onBackPressed() {
        val view = runeView
        if (view != null && runePanel.visibility == View.VISIBLE && view.handleBack()) {
            return
        }
        super.onBackPressed()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (backGestureInterceptEnabled) registerBackCallback()
    }

    override fun onDetachedFromWindow() {
        unregisterBackCallback()
        super.onDetachedFromWindow()
    }

    override fun onStart() {
        super.onStart()
        activityStarted = true
        runeView?.onStart()
    }

    override fun onResume() {
        super.onResume()
        activityResumed = true
        runeView?.onResume()
        stopTaskWatchService()
        UpdateInstaller.resumePending(this)
    }

    override fun onPause() {
        runeView?.onPause()
        activityResumed = false
        if (!isFinishing && !suppressTaskWatchOnPause) startTaskWatchService()
        super.onPause()
    }

    override fun onStop() {
        runeView?.onStop()
        activityStarted = false
        super.onStop()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        val bytes = runeView?.saveInstanceState() ?: return
        if (bytes.size <= RuneView.MAX_SAVED_STATE_BYTES) {
            outState.putByteArray(keySavedRune, bytes)
        }
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        runeView?.onTrimMemory(level)
    }

    @Suppress("DEPRECATION")
    override fun onLowMemory() {
        super.onLowMemory()
        runeView?.onLowMemory()
    }

    override fun onDestroy() {
        mainHandler.removeCallbacksAndMessages(null)
        stopTaskWatchService()
        scope.cancel()
        p2p?.close()
        p2p = null
        destroyRuneView()
        super.onDestroy()
    }

    companion object {
        private const val RUNTIME_CONFIG = "rune-runtime.json"
        private val LOOPBACK_HOSTS = setOf("127.0.0.1", "localhost", "::1", "[::1]")
    }

    /** Isolated API 34+ helper so older ART never verifies BackEvent classes. */
    private object Api34BackCallback {
        fun create(
            view: RuneView,
            onUnhandled: () -> Unit,
        ): OnBackInvokedCallback = object : OnBackAnimationCallback {
            override fun onBackStarted(backEvent: BackEvent) {
                view.handleBackStarted(backEvent.touchY, backEvent.swipeEdge)
            }

            override fun onBackProgressed(backEvent: BackEvent) {
                view.handleBackProgressed(
                    backEvent.progress,
                    backEvent.touchY,
                    backEvent.swipeEdge,
                )
            }

            override fun onBackCancelled() {
                view.handleBackCancelled()
            }

            override fun onBackInvoked() {
                if (!view.handleBackCommitted()) onUnhandled()
            }
        }
    }
}
