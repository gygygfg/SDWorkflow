package com.sdworkflow.app

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.widget.Toast
import java.io.File
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicReference

/**
 * 把 Rune 客户端已下载并校验的 APK 交给 Android 系统安装器。
 *
 * 使用 PackageInstaller Session 直接安装，避免 OEM 把隐式 ACTION_VIEW 路由到没有安装权限的
 * 文件管理器/应用商店，也避免 FileProvider 授权丢失。Android 8+ 的「安装未知应用」是特殊
 * 应用权限：未授权时先打开本应用的授权页并记住待安装 APK，用户返回后自动继续安装。
 */
internal object UpdateInstaller {
    private const val TAG = "SDWorkflow"
    private const val RESULT_ACTION = "com.sdworkflow.app.UPDATE_INSTALL_RESULT"
    private val pendingPath = AtomicReference<String?>(null)

    fun install(activity: Activity, path: String): String? {
        val file = File(path)
        if (!file.isFile || file.length() <= 0L) {
            return "下载的移动端安装包不存在或为空"
        }
        val updatesDir = File(activity.cacheDir, "updates").canonicalFile
        val target = file.canonicalFile
        if (target.parentFile != updatesDir) {
            return "拒绝安装缓存目录之外的 APK"
        }
        Log.i(
            TAG,
            "update_install request path=${target.absolutePath} " +
                "can_request=${canRequestPackageInstalls(activity)}",
        )
        if (!canRequestPackageInstalls(activity)) {
            pendingPath.set(target.absolutePath)
            val error = openUnknownSourcesSettings(activity)
            if (error != null) {
                pendingPath.set(null)
                Log.i(TAG, "update_install permission_page_error $error")
                return error
            }
            showToast(
                activity,
                "请在系统设置中允许 SDWorkflow 安装未知应用，返回后会自动继续安装",
            )
            Log.i(TAG, "update_install permission_page_opened")
            return null
        }
        return commitSession(activity, target)
    }

    /** 用户从「安装未知应用」授权页返回时调用，已授权则自动继续安装。 */
    fun resumePending(activity: Activity) {
        val path = pendingPath.get() ?: return
        if (!canRequestPackageInstalls(activity)) return
        if (!pendingPath.compareAndSet(path, null)) return
        if (activity.isFinishing || activity.isDestroyed) return
        val work = Runnable {
            val error = install(activity, path)
            if (error != null) {
                Log.i(TAG, "update_install resume_failed $error")
                showToast(activity, "继续安装失败：$error")
            }
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            Thread(work, "sdw-update-install").start()
        } else {
            work.run()
        }
    }

    private fun canRequestPackageInstalls(activity: Activity): Boolean =
        activity.packageManager.canRequestPackageInstalls()

    private fun openUnknownSourcesSettings(activity: Activity): String? {
        val packageUri = Uri.parse("package:${activity.packageName}")
        val primary = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, packageUri)
        val primaryError = launchOnMain(activity, primary)
        if (primaryError == null) return null
        Log.i(TAG, "update_install permission_page_failed $primaryError")
        val fallback = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri)
        val fallbackError = launchOnMain(activity, fallback)
        Log.i(TAG, "update_install permission_page_fallback ${fallbackError ?: "ok"}")
        return fallbackError
    }

    private fun commitSession(activity: Activity, target: File): String? {
        var session: PackageInstaller.Session? = null
        return try {
            val installer = activity.packageManager.packageInstaller
            val length = target.length()
            val params = PackageInstaller.SessionParams(
                PackageInstaller.SessionParams.MODE_FULL_INSTALL,
            ).apply {
                setSize(length)
            }
            val sessionId = installer.createSession(params)
            session = installer.openSession(sessionId)
            val opened = session
            opened.openWrite("base.apk", 0L, length).use { output ->
                target.inputStream().use { input -> input.copyTo(output) }
                opened.fsync(output)
            }
            val resultIntent = Intent(RESULT_ACTION).setClass(
                activity,
                UpdateInstallReceiver::class.java,
            )
            val flags = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE
            } else {
                PendingIntent.FLAG_UPDATE_CURRENT
            }
            val pending = PendingIntent.getBroadcast(
                activity,
                sessionId,
                resultIntent,
                flags,
            )
            opened.commit(pending.intentSender)
            opened.close()
            session = null
            Log.i(TAG, "update_install session_committed id=$sessionId bytes=$length")
            null
        } catch (error: Exception) {
            runCatching { session?.abandon() }
            Log.i(TAG, "update_install commit_failed ${error.message}")
            "启动系统安装器失败：${error.message ?: error.javaClass.simpleName}"
        }
    }

    private fun showToast(activity: Activity, message: String) {
        Handler(Looper.getMainLooper()).post {
            if (!activity.isFinishing && !activity.isDestroyed) {
                Toast.makeText(activity.applicationContext, message, Toast.LENGTH_LONG).show()
            }
        }
    }

    private fun launchOnMain(activity: Activity, intent: Intent): String? {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            return launch(activity, intent)
        }
        if (activity.isFinishing || activity.isDestroyed) {
            return "应用界面已关闭，无法打开系统安装器"
        }
        val result = CompletableFuture<String?>()
        val posted = Handler(Looper.getMainLooper()).post {
            result.complete(launch(activity, intent))
        }
        if (!posted) {
            return "无法切换到 Android 主线程"
        }
        return try {
            result.get(10, TimeUnit.SECONDS)
        } catch (_: TimeoutException) {
            "打开系统安装器超时"
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            "打开系统安装器被中断"
        } catch (error: ExecutionException) {
            "打开系统安装器失败：${error.cause?.message ?: error.javaClass.simpleName}"
        }
    }

    private fun launch(activity: Activity, intent: Intent): String? {
        if (activity.isFinishing || activity.isDestroyed) {
            return "应用界面已关闭，无法打开系统安装器"
        }
        return try {
            activity.startActivity(intent)
            Log.i(TAG, "update_install activity_started action=${intent.action}")
            null
        } catch (error: Exception) {
            Log.i(TAG, "update_install activity_start_failed action=${intent.action} error=${error.message}")
            "打开系统安装器失败：${error.message ?: error.javaClass.simpleName}"
        }
    }
}

/** 接收 PackageInstaller Session 结果；需要用户确认时拉起系统确认界面。 */
class UpdateInstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(
            PackageInstaller.EXTRA_STATUS,
            PackageInstaller.STATUS_FAILURE,
        )
        val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE).orEmpty()
        Log.i("SDWorkflow", "update_install result status=$status message=$message")
        when (status) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val confirm = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
                } else {
                    @Suppress("DEPRECATION")
                    intent.getParcelableExtra(Intent.EXTRA_INTENT) as? Intent
                }
                if (confirm == null) {
                    Toast.makeText(
                        context.applicationContext,
                        "系统安装器没有返回确认界面",
                        Toast.LENGTH_LONG,
                    ).show()
                    return
                }
                confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                try {
                    context.startActivity(confirm)
                } catch (error: Exception) {
                    Log.i("SDWorkflow", "update_install confirm_failed ${error.message}")
                    Toast.makeText(
                        context.applicationContext,
                        "无法打开系统安装确认：${error.message ?: error.javaClass.simpleName}",
                        Toast.LENGTH_LONG,
                    ).show()
                }
            }
            PackageInstaller.STATUS_SUCCESS -> Unit
            else -> {
                Toast.makeText(
                    context.applicationContext,
                    if (message.isBlank()) "安装失败（$status）" else "安装失败：$message",
                    Toast.LENGTH_LONG,
                ).show()
            }
        }
    }
}
