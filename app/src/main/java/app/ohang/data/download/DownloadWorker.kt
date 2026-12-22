package app.ohang.data.download

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import androidx.core.app.NotificationCompat
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.ForegroundInfo
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import app.ohang.MainActivity
import app.ohang.R
import app.ohang.data.db.Download
import app.ohang.data.db.DownloadStatus
import app.ohang.data.youtube.BlockedException
import app.ohang.data.youtube.YouTubeException
import app.ohang.data.youtube.userMessage
import app.ohang.graph
import java.io.IOException
import java.util.concurrent.TimeUnit

/** Качает очередь по одному треку. Прерванную систему продолжит с того же места. */
class DownloadWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    private val graph = context.graph
    private val dao = graph.dao

    override suspend fun doWork(): Result {
        dao.requeueInterrupted()
        while (true) {
            val next = dao.nextQueued() ?: return Result.success()
            val track = dao.track(next.trackId)
            showProgress(track?.title.orEmpty())
            try {
                dao.setStatus(next.trackId, DownloadStatus.RUNNING)
                val fileName = download(next)
                if (fileName != null) dao.setStatus(next.trackId, DownloadStatus.DONE, fileName)
            } catch (e: BlockedException) {
                // Остальная очередь упадёт так же: ждём и пробуем позже.
                return postpone(next, e)
            } catch (e: YouTubeException) {
                dao.setStatus(next.trackId, DownloadStatus.FAILED, error = e.userMessage())
            } catch (e: IOException) {
                return postpone(next, e)
            }
        }
    }

    private suspend fun postpone(item: Download, error: IOException): Result {
        if (runAttemptCount < MAX_ATTEMPTS) {
            dao.setStatus(item.trackId, DownloadStatus.QUEUED, error = error.userMessage())
            return Result.retry()
        }
        dao.setStatus(item.trackId, DownloadStatus.FAILED, error = error.userMessage())
        // Этот трек сдался, у остальных в очереди счётчик попыток начинается заново.
        start(applicationContext, graph.settings.loaded().wifiOnlyDownloads)
        return Result.success()
    }

    private suspend fun download(item: Download): String? = try {
        graph.downloads.fetch(item.trackId, graph.youtube.resolveDownload(item.trackId))
    } catch (e: HttpStatusException) {
        if (e.code != 403 && e.code != 410) throw e
        graph.youtube.invalidate(item.trackId)
        graph.downloads.fetch(item.trackId, graph.youtube.resolveDownload(item.trackId))
    }

    private suspend fun showProgress(title: String) {
        val left = dao.activeDownloads()
        try {
            setForeground(foregroundInfo(notification(title, left)))
        } catch (_: IllegalStateException) {
            // Android 12+ не всегда разрешает foreground из фона. Без уведомления работа продолжается.
        }
    }

    override suspend fun getForegroundInfo(): ForegroundInfo = foregroundInfo(notification("", 0))

    private fun foregroundInfo(notification: Notification) =
        ForegroundInfo(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)

    private fun notification(title: String, left: Int): Notification {
        applicationContext.getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Загрузки", NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            applicationContext, 0, Intent(applicationContext, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(applicationContext, CHANNEL)
            .setSmallIcon(R.drawable.ic_download)
            .setContentTitle(if (left > 1) "Скачивание, осталось: $left" else "Скачивание")
            .setContentText(title)
            .setContentIntent(open)
            .setProgress(0, 0, true)
            .setOngoing(true)
            .build()
    }

    companion object {
        private const val CHANNEL = "downloads"
        private const val NOTIFICATION_ID = 2
        private const val MAX_ATTEMPTS = 4

        fun start(context: Context, wifiOnly: Boolean) {
            val network = if (wifiOnly) NetworkType.UNMETERED else NetworkType.CONNECTED
            val work = OneTimeWorkRequestBuilder<DownloadWorker>()
                .setConstraints(Constraints.Builder().setRequiredNetworkType(network).build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 20, TimeUnit.SECONDS)
                .build()
            // APPEND: трек, добавленный в момент завершения текущей работы, не потеряется.
            WorkManager.getInstance(context)
                .enqueueUniqueWork("downloads", ExistingWorkPolicy.APPEND_OR_REPLACE, work)
        }
    }
}
