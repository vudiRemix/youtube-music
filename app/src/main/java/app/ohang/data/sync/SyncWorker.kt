package app.ohang.data.sync

import android.content.Context
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import app.ohang.data.account.SignedOutException
import app.ohang.graph
import java.io.IOException
import java.util.concurrent.TimeUnit

class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result = try {
        val sync = applicationContext.graph.sync
        if (inputData.getBoolean(PUSH_ONLY, false)) sync.pushOnly() else sync.run()
        Result.success()
    } catch (_: SignedOutException) {
        Result.failure()
    } catch (_: IOException) {
        if (runAttemptCount < 4) Result.retry() else Result.failure()
    }

    companion object {
        private const val FULL = "sync-now"
        private const val PUSH = "sync-push"
        private const val PERIODIC = "sync-periodic"
        private const val PUSH_ONLY = "push-only"
        private val online = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build()

        /** Полная синхронизация, как только есть сеть. */
        fun request(context: Context) {
            val work = OneTimeWorkRequestBuilder<SyncWorker>()
                .setConstraints(online)
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(FULL, ExistingWorkPolicy.REPLACE, work)
        }

        /** Отправить правки. Сделанные подряд за несколько секунд уходят одним запуском. */
        fun requestPush(context: Context) {
            val work = OneTimeWorkRequestBuilder<SyncWorker>()
                .setInputData(workDataOf(PUSH_ONLY to true))
                .setConstraints(online)
                .setInitialDelay(5, TimeUnit.SECONDS)
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            // APPEND, а не REPLACE: прерванная на полпути отправка создала бы плейлист дважды.
            WorkManager.getInstance(context).enqueueUniqueWork(PUSH, ExistingWorkPolicy.APPEND_OR_REPLACE, work)
        }

        fun schedule(context: Context) {
            val work = PeriodicWorkRequestBuilder<SyncWorker>(6, TimeUnit.HOURS)
                .setConstraints(online)
                .setInitialDelay(6, TimeUnit.HOURS)
                .build()
            WorkManager.getInstance(context)
                .enqueueUniquePeriodicWork(PERIODIC, ExistingPeriodicWorkPolicy.KEEP, work)
        }

        fun cancel(context: Context) {
            listOf(FULL, PUSH, PERIODIC).forEach { WorkManager.getInstance(context).cancelUniqueWork(it) }
        }
    }
}
