package app.ohang.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.ohang.R
import app.ohang.data.db.Track
import app.ohang.data.sync.SyncWorker
import app.ohang.ui.components.AppIcon
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.MenuItem
import app.ohang.ui.components.Placeholder
import app.ohang.ui.components.PlayButtons
import app.ohang.ui.components.PlaylistNameDialog
import app.ohang.ui.components.TrackRow
import app.ohang.ui.components.tracksCount
import kotlinx.coroutines.launch

@Composable
fun LibraryScreen(onPlaylist: (String) -> Unit, onSearch: () -> Unit) {
    var tab by rememberSaveable { mutableIntStateOf(0) }
    Column {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            Text("Библиотека", style = MaterialTheme.typography.titleLarge)
            SyncButton()
        }
        PrimaryTabRow(tab) {
            listOf("Понравились", "Плейлисты", "Скачанное").forEachIndexed { index, title ->
                Tab(
                    selected = tab == index,
                    onClick = { tab = index },
                    unselectedContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                    text = { Text(title, maxLines = 1) },
                )
            }
        }
        val dao = LocalGraph.current.dao
        when (tab) {
            0 -> {
                val tracks by dao.likedTracks().collectAsStateWithLifecycle(null)
                TrackList(tracks, R.drawable.ic_heart_outline, "Отмечайте треки сердечком, и они соберутся здесь", onSearch)
            }
            1 -> Playlists(onPlaylist)
            else -> {
                val tracks by dao.downloadTracks().collectAsStateWithLifecycle(null)
                TrackList(tracks, R.drawable.ic_download, "Скачанные треки играют без интернета", onSearch)
            }
        }
    }
}

@Composable
private fun SyncButton() {
    val graph = LocalGraph.current
    val context = LocalContext.current
    val settings by graph.settings.state.collectAsStateWithLifecycle()
    val running by graph.sync.running.collectAsStateWithLifecycle()
    if (settings.account == null) return
    IconButton(onClick = { SyncWorker.request(context) }, enabled = !running) {
        if (running) CircularProgressIndicator(Modifier.padding(12.dp), strokeWidth = 2.dp)
        else AppIcon(R.drawable.ic_sync, "Синхронизировать с YouTube")
    }
}

@Composable
private fun TrackList(tracks: List<Track>?, emptyIcon: Int, emptyText: String, onSearch: () -> Unit) {
    val graph = LocalGraph.current
    if (tracks == null) return
    if (tracks.isEmpty()) return Placeholder(emptyIcon, emptyText, action = "Найти музыку", onAction = onSearch)
    LazyColumn {
        item { PlayButtons(tracks, onDownloadAll = { graph.scope.launch { graph.download(tracks) } }) }
        itemsIndexed(tracks, key = { _, it -> it.id }) { index, track ->
            TrackRow(track, { graph.player.play(tracks, index) }, Modifier.animateItem())
        }
    }
}

@Composable
private fun Playlists(onPlaylist: (String) -> Unit) {
    val graph = LocalGraph.current
    val playlists by graph.dao.playlists().collectAsStateWithLifecycle(emptyList())
    var naming by remember { mutableStateOf(false) }
    LazyColumn {
        item { MenuItem(R.drawable.ic_add, "Новый плейлист") { naming = true } }
        items(playlists, key = { it.id }) { playlist ->
            PlaylistRow(playlist.title, tracksCount(playlist.trackCount), playlist.thumbUrl) { onPlaylist(playlist.id) }
        }
    }
    if (naming) {
        PlaylistNameDialog(
            onConfirm = { title -> graph.scope.launch { graph.library.createPlaylist(title, emptyList()) } },
            onDismiss = { naming = false },
        )
    }
}
