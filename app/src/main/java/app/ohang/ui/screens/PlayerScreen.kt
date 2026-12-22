package app.ohang.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.media3.common.Player
import app.ohang.R
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.Track
import app.ohang.playback.PlayerConnection
import app.ohang.playback.PlayerState
import app.ohang.ui.components.AppIcon
import app.ohang.ui.components.Artwork
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.LocalOpenMenu
import app.ohang.ui.components.LocalTrackMarks
import app.ohang.ui.components.formatTime
import app.ohang.ui.components.rememberCoverColor
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** До загрузки показываем длину из поиска, потом точную. */
private fun PlayerConnection.lengthOf(track: Track): Long = (durationMs ?: (track.durationSec * 1000)).coerceAtLeast(1)

/** Позиция обновляется, только пока экран виден: в фоне тратить заряд незачем. */
@Composable
private fun rememberPosition(player: PlayerConnection, state: PlayerState): Long {
    var position by remember { mutableLongStateOf(player.positionMs) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(state.current?.id, state.playing, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                position = player.positionMs
                delay(500)
            }
        }
    }
    return position
}

@Composable
fun MiniPlayer(state: PlayerState, onOpen: () -> Unit) {
    val player = LocalGraph.current.player
    val track = state.current ?: return
    val position = rememberPosition(player, state)
    val scheme = MaterialTheme.colorScheme
    val backdrop = rememberCoverColor(track.thumb, scheme.surfaceContainerHigh, scheme.onSurfaceVariant)
    Column(
        Modifier
            .padding(horizontal = 8.dp, vertical = 6.dp)
            .clip(RoundedCornerShape(18.dp))
            .background(backdrop)
            .clickable(onClickLabel = "Открыть плеер", onClick = onOpen),
    ) {
        Row(Modifier.padding(start = 8.dp, top = 8.dp, bottom = 8.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Artwork(track.thumb, Modifier.size(44.dp))
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                Text(track.title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
                Text(
                    track.artist, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            IconButton(onClick = player::toggle) {
                AppIcon(if (state.playing) R.drawable.ic_pause else R.drawable.ic_play, if (state.playing) "Пауза" else "Играть")
            }
            IconButton(onClick = player::next, enabled = state.hasNext) { AppIcon(R.drawable.ic_next, "Следующий трек") }
        }
        LinearProgressIndicator(
            progress = { (position.toFloat() / player.lengthOf(track)).coerceIn(0f, 1f) },
            modifier = Modifier.fillMaxWidth().height(2.dp),
            trackColor = scheme.onSurface.copy(alpha = 0.12f),
            drawStopIndicator = {},
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PlayerScreen(state: PlayerState, onClose: () -> Unit) {
    val graph = LocalGraph.current
    val player = graph.player
    val marks = LocalTrackMarks.current
    val openMenu = LocalOpenMenu.current
    val track = state.current ?: return
    var showQueue by remember { mutableStateOf(false) }
    val accent = MaterialTheme.colorScheme
    val mix by graph.mixes.state.collectAsStateWithLifecycle()
    val backdrop = rememberCoverColor(track.thumb, accent.secondaryContainer, accent.onSurfaceVariant)

    Column(
        Modifier
            .fillMaxSize()
            .background(Brush.verticalGradient(listOf(backdrop, accent.background)))
            // Касания не проваливаются на экран под плеером.
            .pointerInput(Unit) {
                var dragged = 0f
                detectVerticalDragGestures(
                    onDragStart = { dragged = 0f },
                    onDragEnd = { if (dragged > 200f) onClose() },
                ) { change, amount -> change.consume(); dragged += amount }
            }
            .systemBarsPadding()
            .padding(horizontal = 24.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            IconButton(onClick = onClose) { AppIcon(R.drawable.ic_expand_more, "Свернуть плеер") }
            SleepTimerButton(player)
            IconButton(onClick = { openMenu(track, null) }) { AppIcon(R.drawable.ic_more, "Действия с треком") }
        }
        Box(Modifier.weight(1f).fillMaxWidth().padding(vertical = 12.dp), contentAlignment = Alignment.Center) {
            Artwork(track.artwork, Modifier.aspectRatio(1f), fallbackUrl = track.thumb, corner = 24.dp)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(
                    track.title, maxLines = 2, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.headlineSmall,
                )
                Text(track.artist, maxLines = 1, overflow = TextOverflow.Ellipsis, color = accent.onSurfaceVariant)
            }
            val liked = track.id in marks.liked
            IconButton(onClick = { graph.scope.launch { graph.library.setLiked(track, !liked) } }) {
                AppIcon(
                    if (liked) R.drawable.ic_heart else R.drawable.ic_heart_outline,
                    if (liked) "Убрать из понравившихся" else "Нравится",
                    tint = if (liked) accent.primary else accent.onSurface,
                )
            }
        }
        SeekBar(player, state, track)
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            IconButton(onClick = player::toggleShuffle) {
                AppIcon(R.drawable.ic_shuffle, "Вперемешку", tint = if (state.shuffle) accent.primary else accent.onSurfaceVariant)
            }
            IconButton(onClick = player::previous, Modifier.size(56.dp)) {
                AppIcon(R.drawable.ic_previous, "Предыдущий трек", Modifier.size(36.dp))
            }
            FilledIconButton(onClick = player::toggle, Modifier.size(72.dp)) {
                if (state.loading && state.playing) {
                    CircularProgressIndicator(Modifier.size(30.dp), color = accent.onPrimary, strokeWidth = 3.dp)
                } else {
                    AppIcon(
                        if (state.playing) R.drawable.ic_pause else R.drawable.ic_play,
                        if (state.playing) "Пауза" else "Играть", Modifier.size(38.dp), accent.onPrimary,
                    )
                }
            }
            IconButton(onClick = player::next, Modifier.size(56.dp), enabled = state.hasNext) {
                AppIcon(R.drawable.ic_next, "Следующий трек", Modifier.size(36.dp))
            }
            IconButton(onClick = player::cycleRepeat) {
                AppIcon(
                    if (state.repeat == Player.REPEAT_MODE_ONE) R.drawable.ic_repeat_one else R.drawable.ic_repeat,
                    when (state.repeat) {
                        Player.REPEAT_MODE_ONE -> "Повтор трека"
                        Player.REPEAT_MODE_ALL -> "Повтор очереди"
                        else -> "Повтор выключен"
                    },
                    tint = if (state.repeat == Player.REPEAT_MODE_OFF) accent.onSurfaceVariant else accent.primary,
                )
            }
        }
        Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            val saved = marks.downloads[track.id]?.status
            IconButton(
                onClick = { graph.scope.launch { graph.download(listOf(track)) } },
                enabled = saved == null || saved == DownloadStatus.FAILED,
            ) {
                when (saved) {
                    DownloadStatus.DONE -> AppIcon(R.drawable.ic_download_done, "Скачано", tint = accent.secondary)
                    DownloadStatus.QUEUED, DownloadStatus.RUNNING -> CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
                    else -> AppIcon(R.drawable.ic_download, "Скачать")
                }
            }
            SimilarChip(on = state.similarAhead, loading = mix.similarLoading, onChange = graph.mixes::setSimilar)
            IconButton(onClick = { showQueue = true }) { AppIcon(R.drawable.ic_queue, "Очередь") }
        }
    }
    if (showQueue) ModalBottomSheet(onDismissRequest = { showQueue = false }) { Queue(state) }
}

/** Режим похожих. Горит, когда похожие треки уже стоят впереди в очереди. */
@Composable
private fun SimilarChip(on: Boolean, loading: Boolean, onChange: (Boolean) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    FilterChip(
        selected = on,
        onClick = { onChange(!on) },
        enabled = !loading,
        label = { Text(if (loading) "Ищу похожие…" else "Похожие треки") },
        leadingIcon = {
            if (loading) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
            else AppIcon(R.drawable.ic_radio, null, Modifier.size(18.dp), if (on) scheme.onPrimary else scheme.onSurface)
        },
        modifier = Modifier.height(40.dp),
        shape = RoundedCornerShape(50),
        colors = FilterChipDefaults.filterChipColors(
            labelColor = scheme.onSurface, selectedContainerColor = scheme.primary, selectedLabelColor = scheme.onPrimary,
        ),
    )
}

@Composable
private fun SeekBar(player: PlayerConnection, state: PlayerState, track: Track) {
    val position = rememberPosition(player, state)
    val duration = player.lengthOf(track)
    var dragging by remember { mutableStateOf(false) }
    var dragValue by remember { mutableFloatStateOf(0f) }
    val shown = if (dragging) dragValue else (position.toFloat() / duration).coerceIn(0f, 1f)
    Column {
        Slider(
            value = shown,
            onValueChange = { dragging = true; dragValue = it },
            onValueChangeFinished = { player.seekTo((dragValue * duration).toLong()); dragging = false },
        )
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            val style = MaterialTheme.typography.bodySmall
            val color = MaterialTheme.colorScheme.onSurfaceVariant
            Text(formatTime((shown * duration / 1000).toLong()).ifEmpty { "0:00" }, style = style, color = color)
            Text(formatTime(duration / 1000), style = style, color = color)
        }
    }
}

@Composable
private fun SleepTimerButton(player: PlayerConnection) {
    val sleepAt by player.sleepAt.collectAsStateWithLifecycle()
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.clickable(onClickLabel = "Таймер сна") { open = true }.padding(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val active = sleepAt > 0
            val tint = if (active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant
            AppIcon(R.drawable.ic_timer, null, Modifier.size(20.dp), tint)
            Spacer(Modifier.size(6.dp))
            val left = ((sleepAt - System.currentTimeMillis()) / 60_000 + 1).coerceAtLeast(1)
            Text(if (active) "Стоп через $left мин" else "Таймер сна", color = tint, style = MaterialTheme.typography.labelLarge)
        }
        DropdownMenu(open, { open = false }) {
            listOf(15, 30, 45, 60, 90).forEach { minutes ->
                DropdownMenuItem({ Text("$minutes минут") }, { player.sleepAfter(minutes); open = false })
            }
            if (sleepAt > 0) DropdownMenuItem({ Text("Выключить таймер") }, { player.sleepAfter(0); open = false })
        }
    }
}

@Composable
internal fun Queue(state: PlayerState) {
    val player = LocalGraph.current.player
    val list = rememberLazyListState(initialFirstVisibleItemIndex = state.index)
    Text("Очередь", Modifier.padding(start = 20.dp, bottom = 8.dp), style = MaterialTheme.typography.titleLarge)
    LazyColumn(state = list) {
        itemsIndexed(state.queue) { index, track ->
            val current = index == state.index
            val similar = track.id in state.similarIds
            // Граница между своей очередью и тем, что добавил режим похожих.
            if (index > state.index && similar != (state.queue[index - 1].id in state.similarIds)) {
                Text(
                    if (similar) "Похожие треки" else "Дальше по очереди",
                    Modifier.padding(start = 20.dp, top = 16.dp, bottom = 6.dp),
                    style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Row(
                Modifier.fillMaxWidth().clickable { player.jumpTo(index) }.padding(start = 20.dp, end = 8.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Artwork(track.thumb, Modifier.size(44.dp))
                Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                    Text(
                        track.title, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        color = if (current) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        track.artist, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (!current) {
                    IconButton(onClick = { player.remove(index) }) {
                        AppIcon(R.drawable.ic_close, "Убрать из очереди", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
        }
    }
}
