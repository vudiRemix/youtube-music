package app.ohang.ui.components

import androidx.annotation.DrawableRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.ohang.R
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.Playlist
import app.ohang.data.db.Track
import app.ohang.data.youtube.userMessage
import java.io.IOException
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TrackMenu(track: Track, playlist: Playlist?, onClose: () -> Unit) {
    val graph = LocalGraph.current
    val marks = LocalTrackMarks.current
    val liked = track.id in marks.liked
    val download = marks.downloads[track.id]
    var choosingPlaylist by remember { mutableStateOf(false) }

    // Действия переживают закрытие меню, поэтому идут в общем scope, а не в scope экрана.
    fun act(block: suspend () -> Unit) {
        graph.scope.launch {
            try {
                block()
            } catch (e: IOException) {
                graph.showMessage(e.userMessage())
            }
        }
        onClose()
    }

    ModalBottomSheet(onClose, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.verticalScroll(rememberScrollState()).navigationBarsPadding().padding(bottom = 8.dp)) {
            Row(Modifier.padding(start = 20.dp, end = 20.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Artwork(track.thumb, Modifier.size(52.dp))
                Column(Modifier.padding(start = 14.dp)) {
                    Text(track.title, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium)
                    Text(track.artist, maxLines = 1, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            HorizontalDivider()
            if (choosingPlaylist) {
                PlaylistChooser(
                    onPick = { target ->
                        act {
                            val added = graph.library.addToPlaylist(target, track)
                            graph.showMessage(if (added) "Добавлено в «${target.title}»" else "Трек уже есть в «${target.title}»")
                        }
                    },
                    onCreate = { title -> act { graph.library.createPlaylist(title, listOf(track)) } },
                )
                return@Column
            }
            if (liked) MenuItem(R.drawable.ic_heart, "Убрать из понравившихся") { act { graph.library.setLiked(track, false) } }
            else MenuItem(R.drawable.ic_heart_outline, "Нравится") { act { graph.library.setLiked(track, true) } }
            MenuItem(R.drawable.ic_play, "Играть следующим") { graph.player.playNext(track); onClose() }
            MenuItem(R.drawable.ic_queue, "Добавить в очередь") { graph.player.enqueue(listOf(track)); onClose() }
            MenuItem(R.drawable.ic_radio, "Радио по треку") {
                act { graph.player.play(listOf(track) + graph.youtube.radio(track.id)) }
            }
            MenuItem(R.drawable.ic_playlist_add, "Добавить в плейлист") { choosingPlaylist = true }
            if (playlist != null) {
                MenuItem(R.drawable.ic_delete, "Убрать из этого плейлиста") {
                    act { graph.library.removeFromPlaylist(playlist, track) }
                }
            }
            when (download?.status) {
                null -> MenuItem(R.drawable.ic_download, "Скачать") { act { graph.download(listOf(track)) } }
                DownloadStatus.FAILED -> {
                    MenuItem(R.drawable.ic_download, "Скачать ещё раз", download.error) { act { graph.download(listOf(track)) } }
                }
                DownloadStatus.DONE -> {
                    MenuItem(R.drawable.ic_folder, "Сохранить файл в папку Music") {
                        act { graph.showMessage("Сохранено: ${graph.downloads.exportToMusic(track)}") }
                    }
                    MenuItem(R.drawable.ic_delete, "Удалить с телефона") { act { graph.downloads.remove(track.id) } }
                }
                DownloadStatus.QUEUED, DownloadStatus.RUNNING ->
                    MenuItem(R.drawable.ic_close, "Отменить скачивание", download.error) { act { graph.downloads.remove(track.id) } }
            }
        }
    }
}

@Composable
private fun PlaylistChooser(onPick: (Playlist) -> Unit, onCreate: (String) -> Unit) {
    val playlists by LocalGraph.current.dao.playlists().collectAsStateWithLifecycle(emptyList())
    var naming by remember { mutableStateOf(false) }
    MenuItem(R.drawable.ic_add, "Новый плейлист") { naming = true }
    playlists.forEach { MenuItem(R.drawable.ic_queue, it.title, tracksCount(it.trackCount)) { onPick(it) } }
    if (naming) PlaylistNameDialog(onConfirm = onCreate, onDismiss = { naming = false })
}

@Composable
fun PlaylistNameDialog(onConfirm: (String) -> Unit, onDismiss: () -> Unit) {
    var name by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Новый плейлист") },
        text = { OutlinedTextField(name, { name = it }, label = { Text("Название") }, singleLine = true) },
        confirmButton = { TextButton({ onConfirm(name); onDismiss() }, enabled = name.isNotBlank()) { Text("Создать") } },
        dismissButton = { TextButton(onDismiss) { Text("Отмена") } },
    )
}

@Composable
fun MenuItem(@DrawableRes icon: Int, title: String, subtitle: String? = null, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 24.dp, vertical = 14.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    AppIcon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    Column(Modifier.padding(start = 20.dp)) {
        Text(title, style = MaterialTheme.typography.bodyLarge)
        if (subtitle != null) {
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
