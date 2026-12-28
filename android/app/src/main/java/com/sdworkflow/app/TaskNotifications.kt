package com.sdworkflow.app

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.os.Build
import android.provider.Settings

/**
 * 连接 sdw_android 的 Android 通知桥：初始化 rune-notify 的 Context/Activity、转发通知点击
 * Intent，以及通知后台服务开关 Rust 任务轮询线程。
 */
internal object TaskNotifications {
    private const val CHANNEL_DEFAULT = "rune.notifications.default"
    private const val CHANNEL_SILENT = "rune.notifications.silent"
    private const val CHANNEL_URGENT = "rune.notifications.urgent"
    private const val CHANNEL_URGENT_SILENT = "rune.notifications.urgent.silent"

    init {
        System.loadLibrary("sdw_android")
    }

    external fun nativeInit(activity: MainActivity, iconRes: Int)

    external fun nativeSetAppDirs(filesDir: String, cacheDir: String)

    external fun nativeHandleIntent(
        activity: MainActivity,
        intent: Intent,
        recreated: Boolean,
    ): Boolean

    external fun nativeSetBackgroundWatch(enabled: Boolean)

    /**
     * rune-notify 注册通道时默认用英文名称；这里用相同 channel id 覆盖名称和说明，
     * Android 会原地更新已有通道而不保留英文孤儿通道。必须在 nativeInit/register 之后调用。
     */
    fun ensureChineseChannels(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val soundAttributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_NOTIFICATION)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        fun register(
            id: String,
            name: String,
            description: String,
            importance: Int,
            sound: Boolean,
            vibrate: Boolean,
        ) {
            val channel = NotificationChannel(id, name, importance).apply {
                this.description = description
                if (sound) {
                    setSound(Settings.System.DEFAULT_NOTIFICATION_URI, soundAttributes)
                } else {
                    setSound(null, null)
                }
                enableVibration(vibrate)
                setShowBadge(true)
            }
            manager.createNotificationChannel(channel)
        }
        register(
            CHANNEL_DEFAULT,
            "任务通知",
            "任务创建、完成、失败与自动检查提醒",
            NotificationManager.IMPORTANCE_DEFAULT,
            true,
            true,
        )
        register(
            CHANNEL_SILENT,
            "任务通知（静默）",
            "不响铃的任务进度与状态提醒",
            NotificationManager.IMPORTANCE_LOW,
            false,
            false,
        )
        register(
            CHANNEL_URGENT,
            "紧急任务通知",
            "需要立即关注的时间敏感任务提醒",
            NotificationManager.IMPORTANCE_HIGH,
            true,
            true,
        )
        register(
            CHANNEL_URGENT_SILENT,
            "紧急任务通知（静默）",
            "不响铃的时间敏感任务提醒",
            NotificationManager.IMPORTANCE_HIGH,
            false,
            false,
        )
    }
}
