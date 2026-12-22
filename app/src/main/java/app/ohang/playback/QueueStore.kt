package app.ohang.playback

import android.content.Context
import android.util.AtomicFile
import androidx.media3.common.MediaItem
import app.ohang.data.db.Track
import java.io.File
import java.io.IOException
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json

/** Очередь на диске: после перезапуска музыка продолжается с того же места. */
class QueueStore(context: Context) {
    private val file = AtomicFile(File(context.filesDir, "queue.json"))
    private val json = Json { ignoreUnknownKeys = true }

    @Serializable
    private data class Item(val id: String, val title: String, val artist: String, val duration: Long, val thumb: String?, val similar: Boolean = false)

    @Serializable
    private data class Saved(val items: List<Item>, val index: Int, val positionMs: Long)

    data class Snapshot(val tracks: List<Track>, val index: Int, val positionMs: Long, val similarIds: Set<String> = emptySet()) {
        fun mediaItems(): List<MediaItem> = tracks.map { it.toMediaItem(similar = it.id in similarIds) }
    }

    fun load(): Snapshot? = try {
        val saved = json.decodeFromString<Saved>(file.readFully().decodeToString())
        saved.takeIf { it.items.isNotEmpty() }?.let {
            Snapshot(
                tracks = it.items.map { i -> Track(i.id, i.title, i.artist, i.duration, i.thumb) },
                index = it.index.coerceIn(it.items.indices),
                positionMs = it.positionMs,
                similarIds = it.items.filter(Item::similar).map(Item::id).toSet(),
            )
        }
    } catch (_: IOException) {
        null
    } catch (_: SerializationException) {
        null
    }

    fun save(snapshot: Snapshot) {
        val items = snapshot.tracks.map { Item(it.id, it.title, it.artist, it.durationSec, it.thumbUrl, it.id in snapshot.similarIds) }
        val out = file.startWrite()
        try {
            out.write(json.encodeToString(Saved(items, snapshot.index, snapshot.positionMs)).encodeToByteArray())
            file.finishWrite(out)
        } catch (_: IOException) {
            file.failWrite(out)
        }
    }
}
