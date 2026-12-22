package app.ohang.ui.screens

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.ohang.R
import app.ohang.data.db.Playlist
import app.ohang.data.db.Track
import app.ohang.data.youtube.RemotePlaylistContent
import app.ohang.data.youtube.userMessage
import app.ohang.ui.components.AppIcon
import app.ohang.ui.components.Loading
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.Placeholder
import app.ohang.ui.components.PlayButtons
import app.ohang.ui.components.TrackRow
import app.ohang.ui.components.tracksCount
import java.io.IOException
import kotlinx.coroutines.launch

/** Плейлист из библиотеки. */
@Composable
fun PlaylistScreen(id: String, onBack: () -> Unit) {
    val graph = LocalGraph.current
    val playlist by graph.dao.playlistFlow(id).collectAsStateWithLifecycle(null)
    val tracks by graph.dao.playlistTracks(id).collectAsStateWithLifecycle(null)
    PlaylistContent(playlist?.title.orEmpty(), tracks, onBack, playlist) {
        playlist?.takeIf { it.isLocal }?.let { local ->
            IconButton(onClick = { graph.scope.launch { graph.library.deleteLocalPlaylist(local) }; onBack() }) {
                AppIcon(R.drawable.ic_delete, "Удалить плейлист")
            }
        }
    }
}

/** Чужой плейлист из поиска: можно слушать, скачать или сохранить себе. */
@Composable
fun RemotePlaylistScreen(id: String, onBack: () -> Unit) {
    val graph = LocalGraph.current
    var content by remember(id) { mutableStateOf<RemotePlaylistContent?>(null) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var attempt by remember(id) { mutableIntStateOf(0) }
    LaunchedEffect(id, attempt) {
        if (content != null) return@LaunchedEffect
        error = null
        try {
            content = graph.youtube.playlist(id)
        } catch (e: IOException) {
            error = e.userMessage()
        }
    }
    val failure = error
    if (failure != null) {
        Column {
            Header("", onBack)
            Placeholder(R.drawable.ic_error, failure, action = "Повторить", onAction = { attempt++ })
        }
        return
    }
    PlaylistContent(content?.title.orEmpty(), content?.tracks, onBack, null) {
        content?.let { loaded ->
            IconButton(onClick = {
                graph.scope.launch {
                    graph.library.createPlaylist(loaded.title, loaded.tracks)
                    graph.showMessage("«${loaded.title}» теперь в вашей библиотеке")
                }
            }) { AppIcon(R.drawable.ic_playlist_add, "Сохранить в библиотеку") }
        }
    }
}

@Composable
private fun PlaylistContent(
    title: String,
    tracks: List<Track>?,
    onBack: () -> Unit,
    playlist: Playlist?,
    actions: @Composable () -> Unit,
) {
    val graph = LocalGraph.current
    Column {
        Header(title, onBack, actions)
        if (tracks == null) return Loading()
        if (tracks.isEmpty()) return Placeholder(R.drawable.ic_queue, "В плейлисте пока пусто")
        LazyColumn {
            item {
                Text(
                    tracksCount(tracks.size), Modifier.padding(horizontal = 16.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                PlayButtons(tracks, onDownloadAll = { graph.scope.launch { graph.download(tracks) } })
            }
            itemsIndexed(tracks, key = { _, it -> it.id }) { index, track ->
                TrackRow(track, { graph.player.play(tracks, index) }, Modifier.animateItem(), playlist)
            }
        }
    }
}

@Composable
fun Header(title: String, onBack: () -> Unit, actions: @Composable () -> Unit = {}) = Row(
    Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 4.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    IconButton(onClick = onBack) { AppIcon(R.drawable.ic_back, "Назад") }
    Text(
        title, Modifier.weight(1f).padding(horizontal = 8.dp),
        maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleLarge,
    )
    actions()
}
