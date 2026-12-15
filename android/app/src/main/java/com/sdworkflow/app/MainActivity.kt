package com.sdworkflow.app

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
import android.webkit.CookieManager
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.EditText
import android.widget.ProgressBar
import android.widget.TextView
import computer.iroh.IrohAndroid
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * v2 手机端：连接电脑并打开 SDWorkflow 界面。
 *
 * 连接顺序（和电脑端一致）：
 *   1. 公网 P2P（iroh 直连打洞，打不通自动走自建 relay）；
 *   2. 公网中转（https://<link>.<你的公网域名>/，nginx + frp）；
 *   3. 局域网地址（手填）。
 *
 * 配对码只用来两件事：向协调服务换 ticket（`/sdw-coord/lookup`）和
 * 向电脑兑换设备 token（`POST /api/v1/devices/pair`）。配对成功后 token 存
 * 本地，之后没有码也能直接 P2P。
 */
class MainActivity : Activity() {
    private val prefsName = "sdw"
    private val keyServer = "server"
    private val keyToken = "token"
    private val keyTicket = "ticket"
    private val keyPublicUrl = "public_url"
    private val keyCoord = "coord_url"

    // 真机验收脚本（scripts/android/acceptance.sh）用 logcat 等这些标记：
    //   connect <url> / p2p_ready <url> / p2p_failed <reason> / page_loaded <url>
    //   page_error <desc> / ui_ready text=<n>
    private val tag = "SDWorkflow"
    private val mainHandler = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private lateinit var setupPanel: View
    private lateinit var webPanel: View
    private lateinit var urlInput: EditText
    private lateinit var codeInput: EditText
    private lateinit var status: TextView
    private lateinit var connLabel: TextView
    private lateinit var progress: ProgressBar
    private lateinit var webView: WebView
    private var p2p: P2pTunnel.Session? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        IrohAndroid.installAndroidContext(applicationContext)
        setContentView(R.layout.activity_main)
        Log.i(tag, "onCreate server_url=${intent?.getStringExtra("server_url")}")

        setupPanel = findViewById(R.id.setup_panel)
        webPanel = findViewById(R.id.web_panel)
        urlInput = findViewById(R.id.server_url)
        codeInput = findViewById(R.id.pair_code)
        status = findViewById(R.id.setup_status)
        connLabel = findViewById(R.id.conn_label)
        progress = findViewById(R.id.progress)
        webView = findViewById(R.id.webview)

        configureWebView()

        findViewById<Button>(R.id.connect_btn).setOnClickListener {
            connect(urlInput.text.toString(), codeInput.text.toString())
        }
        findViewById<Button>(R.id.clear_btn).setOnClickListener {
            getSharedPreferences(prefsName, MODE_PRIVATE).edit()
                .remove(keyServer)
                .remove(keyToken)
                .remove(keyTicket)
                .remove(keyPublicUrl)
                .apply()
            p2p?.close()
            p2p = null
            urlInput.setText("")
            codeInput.setText("")
            urlInput.requestFocus()
            showSetup("已清除保存的地址和设备 token")
        }
        findViewById<Button>(R.id.settings_btn).setOnClickListener {
            showSetup(null)
        }

        val saved = getSharedPreferences(prefsName, MODE_PRIVATE).getString(keyServer, null)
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
            else -> showSetup(null)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        Log.i(tag, "onNewIntent server_url=${intent.getStringExtra("server_url")}")
        val fromIntent = intent.getStringExtra("server_url")
        if (!fromIntent.isNullOrBlank()) {
            urlInput.setText(fromIntent)
            connect(fromIntent, intent.getStringExtra("pair_code").orEmpty())
        }
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureWebView() {
        webView.settings.javaScriptEnabled = true
        webView.settings.domStorageEnabled = true
        webView.settings.allowFileAccess = false
        webView.settings.allowContentAccess = false
        webView.settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        webView.settings.builtInZoomControls = false
        webView.webViewClient = object : WebViewClient() {
            override fun onPageFinished(view: WebView, url: String) {
                progress.visibility = View.GONE
                Log.i(tag, "page_loaded $url")
                probeUi(view, 0)
            }

            override fun onReceivedError(
                view: WebView,
                request: WebResourceRequest,
                error: WebResourceError,
            ) {
                if (request.isForMainFrame) {
                    progress.visibility = View.GONE
                    Log.i(tag, "page_error ${error.description} ${request.url}")
                    showSetup("连接失败：${error.description}")
                }
            }
        }
        webView.webChromeClient = object : WebChromeClient() {
            override fun onProgressChanged(view: WebView, newProgress: Int) {
                progress.progress = newProgress
                progress.visibility = if (newProgress in 1..99) View.VISIBLE else View.GONE
            }
        }
    }

    /**
     * 连接：优先 P2P（有配对码就先换 ticket；没有码就用上次存的 ticket），
     * 失败退回公网中转地址，最后退回手填的局域网地址。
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

        scope.launch {
            status.text = ""
            progress.visibility = View.VISIBLE
            // 用户明确填了地址且没给配对码：就按这个地址连（局域网/中转由用户指定），
            // 不去抢 P2P。配对码/无地址时才走「P2P 优先 → 中转兜底」。
            var base: String? = if (pairCode.isEmpty()) typed else null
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
                    p2p?.close()
                    val session = withContext(Dispatchers.IO) {
                        P2pTunnel.connect(this@MainActivity, storedTicket, 12_000)
                    }
                    val port = session.startBridge(scope, 18443) { message ->
                        Log.i(tag, "p2p_bridge_error $message")
                    }
                    session.startHeartbeat(scope)
                    p2p = session
                    base = "http://127.0.0.1:$port"
                    Log.i(tag, "p2p_ready $base")
                } catch (e: Exception) {
                    p2pError = e.message ?: "P2P 连接失败"
                    Log.i(tag, "p2p_failed $p2pError")
                }
            }

            if (base == null) {
                base = publicUrl?.takeIf { it.isNotBlank() } ?: typed
                if (base != null) Log.i(tag, "relay_fallback $base")
            }
            if (base == null) {
                progress.visibility = View.GONE
                Log.i(tag, "connect_error no_target")
                showSetup(
                    if (p2pError.isNotBlank()) "连接失败：$p2pError"
                    else "请填电脑地址，或输入电脑上生成的配对码"
                )
                return@launch
            }
            val target = base.trimEnd('/')

            if (pairCode.isNotEmpty()) {
                val token = prefs.getString(keyToken, null)
                if (token.isNullOrBlank()) {
                    try {
                        val fresh = withContext(Dispatchers.IO) {
                            pairWithCode(target, pairCode)
                        }
                        prefs.edit().putString(keyToken, fresh).apply()
                        Log.i(tag, "pair_ok token_len=${fresh.length}")
                    } catch (e: Exception) {
                        progress.visibility = View.GONE
                        Log.i(tag, "pair_failed ${e.message}")
                        showSetup("配对失败：${e.message}")
                        return@launch
                    }
                }
            }

            prefs.edit().putString(keyServer, target).apply()
            urlInput.setText(target)
            setTokenCookie(target)
            progress.visibility = View.GONE
            connLabel.text = target
            setupPanel.visibility = View.GONE
            webPanel.visibility = View.VISIBLE
            Log.i(tag, "connect $target/ui/")
            webView.loadUrl("$target/ui/")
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

    private fun setTokenCookie(base: String) {
        val token = getSharedPreferences(prefsName, MODE_PRIVATE).getString(keyToken, null)
        if (token.isNullOrBlank()) return
        val cookie = "sdw_token=$token; Path=/"
        CookieManager.getInstance().setCookie(base, cookie)
        CookieManager.getInstance().flush()
    }

    /**
     * onPageFinished 只说明文档加载完，React 可能还没挂载。
     * 轮询几次 #root 是否真的有子节点，验收脚本等 `ui_ready` 才算界面可用。
     */
    private fun probeUi(view: WebView, attempt: Int) {
        if (attempt >= 8 || webPanel.visibility != View.VISIBLE) return
        val script = """
            (function () {
              var root = document.getElementById('root');
              var text = (document.body && document.body.innerText ? document.body.innerText : '').trim();
              var ready = !!(root && root.childElementCount > 0 && text.length > 20);
              return (ready ? 'ui_ready' : 'ui_pending') + ' text=' + text.length + ' ' + document.title + ' ' + location.pathname;
            })()
        """.trimIndent()
        view.evaluateJavascript(script) { result ->
            val text = result?.trim('"')?.replace("\\u0020", " ") ?: ""
            Log.i(tag, "ui_probe $text")
            if (!text.startsWith("ui_ready")) {
                mainHandler.postDelayed({ probeUi(view, attempt + 1) }, 500)
            }
        }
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
        webPanel.visibility = View.GONE
        setupPanel.visibility = View.VISIBLE
        status.text = message.orEmpty()
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onBackPressed() {
        if (webPanel.visibility == View.VISIBLE && webView.canGoBack()) {
            webView.goBack()
        } else {
            super.onBackPressed()
        }
    }

    override fun onDestroy() {
        mainHandler.removeCallbacksAndMessages(null)
        scope.cancel()
        p2p?.close()
        p2p = null
        webView.destroy()
        super.onDestroy()
    }
}
