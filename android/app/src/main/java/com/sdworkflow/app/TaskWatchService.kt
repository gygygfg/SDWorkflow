package com.sdworkflow.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.content.ContextCompat

/**
 * Android 退到后台时保持任务监听。
 *
 * Rune 界面暂停后会停掉绘制定时器和轮询；这里用前台服务保留进程与常驻低优先级通知，
 * 再通过 [TaskNotifications.nativeSetBackgroundWatch] 让 Rust 线程继续拉取作业状态，
 * 任务完成/失败/自动检查时由 rune-notify 发出系统通知。回到前台后立即停止。
 */
class TaskWatchService : Service() {
    override fun onCreate() {
        super.onCreate()
        runCatching {
            TaskNotifications.nativeSetAppDirs(filesDir.absolutePath, cacheDir.absolutePath)
        }
        TaskNotifications.ensureChineseChannels(this)
        createChannel(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        try {
            TaskNotifications.nativeSetBackgroundWatch(true)
            val notification = buildNotification(this)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
                )
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
            foregroundStarted = true
            Log.i(TAG, "task_watch_foreground")
            if (stopRequested) {
                // 已经在 onResume 里取消了后台监听；这里先完成 startForeground 再立即退出，
                // 避免 stopService 抢在 onStartCommand 之前导致 FGS 超时崩溃。
                stopSelf()
                return START_NOT_STICKY
            }
        } catch (error: Exception) {
            Log.i(TAG, "task_watch_foreground_failed ${error.message}")
            runCatching { TaskNotifications.nativeSetBackgroundWatch(false) }
            foregroundStarted = false
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onDestroy() {
        foregroundStarted = false
        runCatching { TaskNotifications.nativeSetBackgroundWatch(false) }
        stopForeground(STOP_FOREGROUND_REMOVE)
        Log.i(TAG, "task_watch_stop")
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val TAG = "SDWorkflow"
        private const val CHANNEL_ID = "sdworkflow_task_watch"
        private const val NOTIFICATION_ID = 0x5344
        @Volatile
        private var foregroundStarted = false
        @Volatile
        private var stopRequested = false

        fun requestStart(context: Context) {
            stopRequested = false
            ContextCompat.startForegroundService(
                context,
                Intent(context, TaskWatchService::class.java),
            )
        }

        fun requestStop(context: Context) {
            stopRequested = true
            // 服务还没走到 startForeground 时不能抢先 stopService，否则系统会报
            // ForegroundServiceDidNotStartInTimeException；交给 onStartCommand 看到
            // stopRequested 后自己退出。
            if (foregroundStarted) {
                context.stopService(Intent(context, TaskWatchService::class.java))
            }
        }

        fun createChannel(context: Context) {
            val manager = context.getSystemService(NotificationManager::class.java) ?: return
            val channel = NotificationChannel(
                CHANNEL_ID,
                "后台任务提醒",
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = "退到后台时继续监听任务，完成后通知你"
                setShowBadge(false)
            }
            manager.createNotificationChannel(channel)
        }

        fun buildNotification(context: Context): Notification {
            createChannel(context)
            val launch = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val pending = PendingIntent.getActivity(
                context,
                0,
                launch,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            val builder = Notification.Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_notification)
                .setContentTitle("SDWorkflow")
                .setContentText("正在后台监听任务，完成后会通知你")
                .setContentIntent(pending)
                .setOngoing(true)
                .setShowWhen(false)
                .setCategory(Notification.CATEGORY_SERVICE)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                builder.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            }
            return builder.build()
        }
    }
}
