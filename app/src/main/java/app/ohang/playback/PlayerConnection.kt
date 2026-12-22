package app.ohang.playback

import android.content.ComponentName
import android.content.Context
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import app.ohang.data.db.Track
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.guava.await
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

data class PlayerState(
    val current: Track? = null,
    val queue: List<Track> = emptyList(),
    val index: Int = 0,
    val playing: Boolean = false,
    val loading: Boolean = false,
    val shuffle: Boolean = false,
    val repeat: Int = Player.REPEAT_MODE_OFF,
    val hasNext: Boolean = false,
)

/** Пульт от [PlaybackService] для экранов приложения. */
class PlayerConnection(private val context: Context, private val scope: CoroutineScope) {
    private val mutex = Mutex()
    private var controller: MediaController? = null
    private var sleepJob: Job? = null

    private val _state = MutableStateFlow(PlayerState())
    val state: StateFlow<PlayerState> = _state

    /** Когда сработает таймер сна (мс), 0 если выключен. */
    private val _sleepAt = MutableStateFlow(0L)
    val sleepAt: StateFlow<Long> = _sleepAt

    val positionMs: Long get() = controller?.currentPosition ?: 0

    /** Точная длина звука; null, пока трек не загрузился. */
    val durationMs: Long? get() = controller?.duration?.takeIf { it != C.TIME_UNSET && it > 0 }

    fun connect() = command { }

    fun play(tracks: List<Track>, index: Int = 0, shuffle: Boolean = false) = command {
        if (tracks.isEmpty()) return@command
        it.shuffleModeEnabled = shuffle
        val start = if (shuffle) tracks.indices.random() else index
        it.setMediaItems(tracks.map(Track::toMediaItem), start, 0)
        it.prepare()
        it.play()
    }

    fun playNext(track: Track) = command {
        if (it.mediaItemCount == 0) return@command play(listOf(track))
        it.addMediaItem(it.currentMediaItemIndex + 1, track.toMediaItem())
    }

    fun enqueue(tracks: List<Track>) = command {
        if (it.mediaItemCount == 0) return@command play(tracks)
        it.addMediaItems(tracks.map(Track::toMediaItem))
    }

    fun toggle() = command {
        if (it.isPlaying || (it.playWhenReady && it.playbackState == Player.STATE_BUFFERING)) return@command it.pause()
        if (it.playbackState == Player.STATE_IDLE) it.prepare()
        if (it.playbackState == Player.STATE_ENDED) it.seekToDefaultPosition(0)
        it.play()
    }

    fun next() = command { it.seekToNextMediaItem(); it.resume() }

    fun previous() = command { it.seekToPrevious(); it.resume() }

    fun jumpTo(index: Int) = command { it.seekToDefaultPosition(index); it.resume(); it.play() }

    fun remove(index: Int) = command { it.removeMediaItem(index) }

    fun seekTo(ms: Long) = command { it.seekTo(ms) }

    fun toggleShuffle() = command { it.shuffleModeEnabled = !it.shuffleModeEnabled }

    fun cycleRepeat() = command {
        it.repeatMode = when (it.repeatMode) {
            Player.REPEAT_MODE_OFF -> Player.REPEAT_MODE_ALL
            Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ONE
            else -> Player.REPEAT_MODE_OFF
        }
    }

    /** 0 выключает таймер. */
    fun sleepAfter(minutes: Int) {
        sleepJob?.cancel()
        _sleepAt.value = 0
        if (minutes == 0) return
        val at = System.currentTimeMillis() + minutes * 60_000L
        _sleepAt.value = at
        sleepJob = scope.launch(Dispatchers.Main) {
            delay(at - System.currentTimeMillis())
            controller?.pause()
            _sleepAt.value = 0
        }
    }

    // После ошибки плеер останавливается: без prepare() переключение трека ничего не запустит.
    private fun Player.resume() {
        if (playbackState == Player.STATE_IDLE) prepare()
    }

    private fun command(block: (MediaController) -> Unit) {
        scope.launch(Dispatchers.Main) { block(connected()) }
    }

    private suspend fun connected(): MediaController = mutex.withLock {
        controller?.takeIf { it.isConnected } ?: run {
            val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
            MediaController.Builder(context, token).buildAsync().await().also {
                controller = it
                it.addListener(StateListener(it))
                publish(it, queueChanged = true)
            }
        }
    }

    private inner class StateListener(private val source: MediaController) : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) =
            publish(source, events.containsAny(Player.EVENT_TIMELINE_CHANGED, Player.EVENT_MEDIA_METADATA_CHANGED))
    }

    private fun publish(player: MediaController, queueChanged: Boolean) {
        val queue = if (queueChanged) List(player.mediaItemCount) { player.getMediaItemAt(it).toTrack() } else _state.value.queue
        _state.value = PlayerState(
            current = player.currentMediaItem?.toTrack(),
            queue = queue,
            index = player.currentMediaItemIndex,
            playing = player.playWhenReady && player.playbackState != Player.STATE_IDLE && player.playbackState != Player.STATE_ENDED,
            loading = player.playbackState == Player.STATE_BUFFERING,
            shuffle = player.shuffleModeEnabled,
            repeat = player.repeatMode,
            hasNext = player.hasNextMediaItem(),
        )
    }
}
