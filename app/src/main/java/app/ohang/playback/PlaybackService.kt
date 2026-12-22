package app.ohang.playback

import android.app.PendingIntent
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import app.ohang.Graph
import app.ohang.MainActivity
import app.ohang.data.youtube.TrackUnavailableException
import app.ohang.data.youtube.userMessage
import app.ohang.graph
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Держит музыку в фоне и при выключенном экране. Уведомление, экран блокировки, кнопки гарнитуры
 * и панель управления звуком Samsung работают через [MediaSession].
 */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var graph: Graph
    private lateinit var player: ExoPlayer
    private var session: MediaSession? = null

    override fun onCreate() {
        super.onCreate()
        graph = applicationContext.graph
        player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(
                DefaultMediaSourceFactory(graph.trackSources.factory()).setLoadErrorHandlingPolicy(TrackErrorPolicy),
            )
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(C.USAGE_MEDIA)
                    .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                    .build(),
                true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        graph.queueStore.load()?.let { saved ->
            player.setMediaItems(saved.mediaItems(), saved.index, saved.positionMs)
        }
        val events = PlayerEvents()
        player.addListener(events)
        scope.launch {
            // Режим похожих включили на последнем треке: подхватываем сразу, а не на следующем.
            graph.settings.state.map { it.autoplay }.distinctUntilChanged().drop(1).collect { if (it) events.extendQueue() }
        }
        session = MediaSession.Builder(this, player)
            .setCallback(SessionCallback())
            .setSessionActivity(
                PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE),
            )
            .build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        // Приложение смахнули: если музыка играет, она продолжает играть.
        if (!player.playWhenReady || player.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        saveQueue()
        scope.cancel()
        session?.release()
        session = null
        player.release()
        super.onDestroy()
    }

    private fun saveQueue() {
        snapshot()?.let(graph.queueStore::save)
    }

    private fun snapshot(): QueueStore.Snapshot? {
        val items = List(player.mediaItemCount) { player.getMediaItemAt(it) }
        if (items.isEmpty()) return null
        return QueueStore.Snapshot(
            items.map { it.toTrack() }, player.currentMediaItemIndex, player.currentPosition,
            items.filter { it.isSimilar }.map { it.mediaId }.toSet(),
        )
    }

    private inner class SessionCallback : MediaSession.Callback {
        // Контроллер передаёт треки без ссылок, восстанавливаем их по id.
        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: List<MediaItem>,
        ): ListenableFuture<List<MediaItem>> = Futures.immediateFuture(
            mediaItems.map { it.buildUpon().setUri(TrackUri.of(it.mediaId)).build() },
        )

        // Кнопка на наушниках, когда приложение выгружено из памяти.
        override fun onPlaybackResumption(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            isForPlayback: Boolean,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
            val saved = graph.queueStore.load()
                ?: return Futures.immediateFailedFuture(UnsupportedOperationException("Очередь пуста"))
            return Futures.immediateFuture(
                MediaSession.MediaItemsWithStartPosition(saved.mediaItems(), saved.index, saved.positionMs),
            )
        }
    }

    private inner class PlayerEvents : Player.Listener {
        private var historyJob: Job? = null
        private var radioJob: Job? = null
        private var saveJob: Job? = null
        private var refreshedLinkFor: String? = null
        private var failuresInRow = 0

        override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
            val track = mediaItem?.toTrack() ?: return
            historyJob?.cancel()
            historyJob = scope.launch {
                delay(HISTORY_AFTER_MS)
                if (!player.isPlaying) return@launch
                graph.dao.upsertTracks(listOf(track))
                graph.dao.markPlayed(track.id, System.currentTimeMillis())
            }
            extendQueue()
            scheduleSave()
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) {
            if (reason == Player.TIMELINE_CHANGE_REASON_PLAYLIST_CHANGED) scheduleSave()
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            if (isPlaying) {
                failuresInRow = 0
                extendQueue()
            } else {
                scheduleSave()
            }
        }

        override fun onPlayerError(error: PlaybackException) {
            val id = player.currentMediaItem?.mediaId ?: return
            val causes = generateSequence<Throwable>(error) { it.cause }.toList()
            val status = causes.filterIsInstance<HttpDataSource.InvalidResponseCodeException>().firstOrNull()?.responseCode
            if ((status == 403 || status == 410) && refreshedLinkFor != id) {
                // Ссылка протухла: берём новую и продолжаем с того же места.
                refreshedLinkFor = id
                graph.youtube.invalidate(id)
                player.prepare()
                return
            }
            val title = player.currentMediaItem?.mediaMetadata?.title
            val reason = causes.firstOrNull { it is IOException } ?: error
            graph.showMessage("$title: ${reason.userMessage()}")
            // Недоступный трек пропускаем. Без сети или при блокировке пропуск не поможет: ждём пользователя.
            val skippable = causes.any { it is TrackUnavailableException }
            if (skippable && player.hasNextMediaItem() && ++failuresInRow < MAX_FAILURES) {
                player.seekToNextMediaItem()
                player.prepare()
            }
        }

        /** Очередь кончается: добавляем похожие треки, как радио. */
        fun extendQueue() {
            if (radioJob?.isActive == true || !player.playWhenReady || player.hasNextMediaItem()) return
            if (!graph.settings.state.value.autoplay || player.repeatMode != Player.REPEAT_MODE_OFF) return
            val seed = player.currentMediaItem?.mediaId ?: return
            radioJob = scope.launch {
                val similar = try {
                    graph.youtube.radio(seed)
                } catch (_: IOException) {
                    return@launch
                }
                val queued = List(player.mediaItemCount) { player.getMediaItemAt(it).mediaId }.toSet()
                // Пока ждали ответ, очередь могли сменить, а режим выключить.
                if (seed !in queued || !graph.settings.state.value.autoplay) return@launch
                player.addMediaItems(similar.filter { it.id !in queued }.take(RADIO_SIZE).map { it.toMediaItem(similar = true) })
            }
        }

        private fun scheduleSave() {
            saveJob?.cancel()
            saveJob = scope.launch {
                delay(1000)
                val snapshot = snapshot() ?: return@launch
                withContext(Dispatchers.IO) { graph.queueStore.save(snapshot) }
            }
        }
    }

    private companion object {
        const val HISTORY_AFTER_MS = 15_000L
        const val MAX_FAILURES = 4
    }
}
