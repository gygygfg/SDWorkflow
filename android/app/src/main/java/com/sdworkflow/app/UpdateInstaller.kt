package com.sdworkflow.app

import android.app.Activity
import android.content.ClipData
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.core.content.FileProvider
import java.io.File
import java.util.concurrent.CompletableFuture
import java.util.concurrent.ExecutionException
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

/**
 * Launches Android's package installer for an APK that the Rune client already downloaded and
 * verified against the desktop-signed update manifest.
 */
internal object UpdateInstaller {
    private const val APK_MIME = "application/vnd.android.package-archive"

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
        val uri = try {
            FileProvider.getUriForFile(activity, "${activity.packageName}.updates", target)
        } catch (error: Exception) {
            return "生成安装包文件地址失败：${error.message ?: error.javaClass.simpleName}"
        }
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, APK_MIME)
            clipData = ClipData.newRawUri("SDWorkflow APK", uri)
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        return launchOnMain(activity, intent)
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
            null
        } catch (error: Exception) {
            "打开系统安装器失败：${error.message ?: error.javaClass.simpleName}"
        }
    }
}
