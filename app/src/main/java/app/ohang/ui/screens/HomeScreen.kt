package app.ohang.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.ohang.R
import app.ohang.ui.components.AppIcon
import app.ohang.ui.components.Artwork
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.Placeholder
import app.ohang.ui.components.SectionTitle
import app.ohang.ui.components.TrackRow
import app.ohang.ui.components.tracksCount

@Composable
fun HomeScreen(onSearch: () -> Unit, onLogin: () -> Unit, onPlaylist: (String) -> Unit) {
    val graph = LocalGraph.current
    val recent by graph.dao.recentTracks(30).collectAsStateWithLifecycle(null)
    val top by graph.dao.topTracks(12).collectAsStateWithLifecycle(emptyList())
    val playlists by graph.dao.playlists().collectAsStateWithLifecycle(emptyList())
    val settings by graph.settings.state.collectAsStateWithLifecycle()

    LazyColumn(contentPadding = PaddingValues(bottom = 16.dp)) {
        item { SectionTitle("Оҳанг") }
        if (settings.account == null) item { SignInCard(onLogin) }
        if (playlists.isNotEmpty()) {
            item { SectionTitle("Ваши плейлисты") }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    items(playlists, key = { it.id }) { playlist ->
                        Column(Modifier.width(132.dp).clickable { onPlaylist(playlist.id) }) {
                            Artwork(playlist.thumbUrl, Modifier.size(132.dp), corner = 10.dp)
                            Text(playlist.title, Modifier.padding(top = 8.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                tracksCount(playlist.trackCount),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
        if (top.isNotEmpty()) {
            item { SectionTitle("Чаще всего слушаете") }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    itemsIndexed(top, key = { _, it -> it.id }) { index, track ->
                        Column(Modifier.width(112.dp).clickable { graph.player.play(top, index) }) {
                            Artwork(track.thumb, Modifier.size(112.dp), corner = 10.dp)
                            Text(track.title, Modifier.padding(top = 8.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                track.artist, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
        val history = recent ?: return@LazyColumn
        if (history.isEmpty()) {
            item { Placeholder(R.drawable.ic_note, "Здесь появится то, что вы слушали", action = "Найти музыку", onAction = onSearch) }
        } else {
            item { SectionTitle("Недавнее") }
            itemsIndexed(history, key = { _, it -> it.id }) { index, track ->
                TrackRow(track, { graph.player.play(history, index) }, Modifier.animateItem())
            }
        }
    }
}

@Composable
private fun SignInCard(onLogin: () -> Unit) = Row(
    Modifier.fillMaxWidth().clickable(onClick = onLogin).padding(horizontal = 16.dp, vertical = 12.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    AppIcon(R.drawable.ic_person, null, Modifier.size(28.dp), MaterialTheme.colorScheme.primary)
    Column(Modifier.padding(start = 16.dp)) {
        Text("Войти в аккаунт Google", color = MaterialTheme.colorScheme.primary)
        Text(
            "Подтянутся ваши лайки и плейлисты с YouTube",
            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
