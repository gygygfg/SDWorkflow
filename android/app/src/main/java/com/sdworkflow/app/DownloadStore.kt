package com.sdworkflow.app

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import java.io.File
import java.io.IOException

/**
 * 把从电脑端服务下载回来的素材/导出文件放进手机可访问的下载目录。
 *
 * Android 10+ 走 MediaStore Downloads（无需存储权限，文件出现在系统「下载」里）；
 * Android 8/9 没有公共目录写权限时退回应用专属下载目录，也不弹权限框。
 */
object DownloadStore {
    private const val SUBDIR = "SDWorkflow"

    fun saveToDownloads(
        context: Context,
        sourcePath: String,
        displayName: String,
        mimeType: String,
    ): String? {
        val source = File(sourcePath)
        if (!source.isFile) return "下载临时文件不存在"
        val name = safeName(displayName)
        val mime = mimeType.ifBlank { "application/octet-stream" }
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                saveWithMediaStore(context, source, name, mime)
            } else {
                saveLegacy(context, source, name)
            }
            null
        } catch (error: Exception) {
            error.message ?: error.javaClass.simpleName
        }
    }

    private fun safeName(raw: String): String {
        val base = raw.substringAfterLast('/').substringAfterLast('\\')
        val cleaned = base.filter { ch ->
            !ch.isISOControl() && ch !in "/\\:*?\"<>|"
        }.trim().trim('.')
        val limited = cleaned.take(120).ifEmpty { "SDWorkflow-export" }
        val dot = limited.lastIndexOf('.')
        if (dot <= 0 && limited.length >= 120) return limited
        return limited
    }

    private fun saveWithMediaStore(
        context: Context,
        source: File,
        displayName: String,
        mimeType: String,
    ) {
        val resolver = context.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, displayName)
            put(MediaStore.MediaColumns.MIME_TYPE, mimeType)
            put(
                MediaStore.MediaColumns.RELATIVE_PATH,
                "${Environment.DIRECTORY_DOWNLOADS}/$SUBDIR",
            )
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val collection: Uri = MediaStore.Downloads.EXTERNAL_CONTENT_URI
        val uri = resolver.insert(collection, values) ?: throw IOException("无法创建手机下载文件")
        try {
            resolver.openOutputStream(uri)?.use { output ->
                source.inputStream().use { input -> input.copyTo(output) }
            } ?: throw IOException("无法写入手机下载文件")
            val done = ContentValues().apply {
                put(MediaStore.MediaColumns.IS_PENDING, 0)
            }
            resolver.update(uri, done, null, null)
        } catch (error: Exception) {
            runCatching { resolver.delete(uri, null, null) }
            throw error
        }
    }

    private fun saveLegacy(context: Context, source: File, displayName: String) {
        @Suppress("DEPRECATION")
        val publicDir = File(
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
            SUBDIR,
        )
        val writablePublic = runCatching {
            publicDir.isDirectory || publicDir.mkdirs()
        }.getOrDefault(false)
        val dir = if (writablePublic) {
            publicDir
        } else {
            val appDir = context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                ?: File(context.filesDir, "Downloads")
            File(appDir, SUBDIR).also {
                if (!it.isDirectory && !it.mkdirs()) throw IOException("无法创建下载目录")
            }
        }
        val target = uniqueTarget(dir, displayName)
        source.inputStream().use { input ->
            target.outputStream().use { output -> input.copyTo(output) }
        }
    }

    private fun uniqueTarget(dir: File, name: String): File {
        var target = File(dir, name)
        if (!target.exists()) return target
        val dot = name.lastIndexOf('.')
        val stem = if (dot > 0) name.substring(0, dot) else name
        val ext = if (dot > 0) name.substring(dot) else ""
        var index = 1
        while (target.exists()) {
            target = File(dir, "$stem ($index)$ext")
            index += 1
        }
        return target
    }
}
