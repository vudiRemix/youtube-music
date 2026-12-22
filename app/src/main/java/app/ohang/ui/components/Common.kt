package app.ohang.ui.components

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.ohang.Graph
import app.ohang.R
import app.ohang.data.db.Download
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.Playlist
import app.ohang.data.db.Track
import coil3.compose.AsyncImage

val LocalGraph = staticCompositionLocalOf<Graph> { error("Graph не задан") }

/** Пометки, которые нужны любой строке трека на любом экране. */
data class TrackMarks(
    val liked: Set<String> = emptySet(),
    val downloads: Map<String, Download> = emptyMap(),
    val playingId: String? = null,
)

val LocalTrackMarks = compositionLocalOf { TrackMarks() }

/** Открывает меню трека; второй аргумент: плейлист, из которого трек можно убрать. */
val LocalOpenMenu = staticCompositionLocalOf<(Track, Playlist?) -> Unit> { { _, _ -> } }

@Composable
fun AppIcon(@DrawableRes id: Int, description: String?, modifier: Modifier = Modifier, tint: Color = MaterialTheme.colorScheme.onSurface) =
    Icon(painterResource(id), description, modifier, tint)

@Composable
fun Artwork(url: String?, modifier: Modifier = Modifier, fallbackUrl: String? = null, corner: Dp = 10.dp) {
    var failed by remember(url) { mutableStateOf(false) }
    Box(
        modifier.clip(RoundedCornerShape(corner)).background(MaterialTheme.colorScheme.surfaceVariant),
        contentAlignment = Alignment.Center,
    ) {
        AppIcon(R.drawable.ic_note, null, Modifier.fillMaxSize(0.4f), MaterialTheme.colorScheme.outline)
        // У части видео нет обложки высокого разрешения: тогда берём обычную.
        val model = if (failed) fallbackUrl else url
        if (model != null) {
            AsyncImage(model, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, onError = { failed = true })
        }
    }
}

@Composable
fun TrackRow(track: Track, onClick: () -> Unit, modifier: Modifier = Modifier, playlist: Playlist? = null) {
    val marks = LocalTrackMarks.current
    val openMenu = LocalOpenMenu.current
    val playing = marks.playingId == track.id
    Row(
        modifier
            .fillMaxWidth()
            .combinedClickable(onLongClick = { openMenu(track, playlist) }, onClick = onClick)
            .padding(start = 16.dp, top = 6.dp, bottom = 6.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Artwork(track.thumb, Modifier.size(52.dp))
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Text(
                track.title,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyLarge,
                color = if (playing) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
            )
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                DownloadMark(marks.downloads[track.id])
                if (track.id in marks.liked) {
                    AppIcon(R.drawable.ic_heart, "Нравится", Modifier.size(14.dp), MaterialTheme.colorScheme.primary)
                }
                Text(
                    listOf(track.artist, formatTime(track.durationSec)).filter { it.isNotEmpty() }.joinToString(" • "),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        IconButton(onClick = { openMenu(track, playlist) }) {
            AppIcon(R.drawable.ic_more, "Действия с треком", tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun DownloadMark(download: Download?) {
    val size = Modifier.size(14.dp)
    when (download?.status) {
        null -> Unit
        DownloadStatus.DONE -> AppIcon(R.drawable.ic_download_done, "Скачано", size, MaterialTheme.colorScheme.secondary)
        DownloadStatus.FAILED -> AppIcon(R.drawable.ic_error, "Ошибка скачивания", size, MaterialTheme.colorScheme.error)
        DownloadStatus.QUEUED -> AppIcon(R.drawable.ic_download, "В очереди на скачивание", size, MaterialTheme.colorScheme.outline)
        DownloadStatus.RUNNING -> CircularProgressIndicator(
            progress = { download.progress }, modifier = size, strokeWidth = 2.dp, color = MaterialTheme.colorScheme.secondary,
        )
    }
}

@Composable
fun SectionTitle(text: String, modifier: Modifier = Modifier) = Text(
    text,
    modifier.padding(start = 16.dp, end = 16.dp, top = 24.dp, bottom = 10.dp),
    style = MaterialTheme.typography.titleLarge,
)

@Composable
fun Loading(modifier: Modifier = Modifier) =
    Box(modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }

/** Пустой экран или ошибка: что случилось и что с этим сделать. */
@Composable
fun Placeholder(
    @DrawableRes icon: Int,
    text: String,
    modifier: Modifier = Modifier,
    action: String? = null,
    onAction: () -> Unit = {},
) = Column(
    modifier.fillMaxWidth().padding(PaddingValues(horizontal = 40.dp, vertical = 48.dp)),
    horizontalAlignment = Alignment.CenterHorizontally,
    verticalArrangement = Arrangement.spacedBy(16.dp),
) {
    AppIcon(icon, null, Modifier.size(44.dp), MaterialTheme.colorScheme.outline)
    Text(text, textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    if (action != null) Button(onClick = onAction) { Text(action) }
}

@Composable
fun PlayButtons(tracks: List<Track>, onDownloadAll: () -> Unit, modifier: Modifier = Modifier) {
    val player = LocalGraph.current.player
    val marks = LocalTrackMarks.current
    val allSaved = tracks.isNotEmpty() && tracks.all { marks.downloads[it.id]?.status == DownloadStatus.DONE }
    Row(modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Button(onClick = { player.play(tracks) }, enabled = tracks.isNotEmpty()) {
            AppIcon(R.drawable.ic_play, null, Modifier.size(20.dp), MaterialTheme.colorScheme.onPrimary)
            Spacer(Modifier.width(6.dp))
            Text("Слушать")
        }
        Spacer(Modifier.width(4.dp))
        IconButton(onClick = { player.play(tracks, shuffle = true) }, enabled = tracks.isNotEmpty()) {
            AppIcon(R.drawable.ic_shuffle, "Вперемешку")
        }
        IconButton(onClick = onDownloadAll, enabled = tracks.isNotEmpty() && !allSaved) {
            if (allSaved) AppIcon(R.drawable.ic_download_done, "Всё скачано", tint = MaterialTheme.colorScheme.secondary)
            else AppIcon(R.drawable.ic_download, "Скачать все")
        }
    }
}

fun formatTime(seconds: Long): String = when {
    seconds <= 0 -> ""
    seconds < 3600 -> "%d:%02d".format(seconds / 60, seconds % 60)
    else -> "%d:%02d:%02d".format(seconds / 3600, seconds / 60 % 60, seconds % 60)
}

fun tracksCount(n: Int): String {
    val word = when {
        n % 100 in 11..14 -> "треков"
        n % 10 == 1 -> "трек"
        n % 10 in 2..4 -> "трека"
        else -> "треков"
    }
    return "$n $word"
}
