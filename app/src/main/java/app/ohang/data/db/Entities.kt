package app.ohang.data.db

import androidx.room.Entity
import androidx.room.Index
import androidx.room.PrimaryKey

/** Только метаданные: лайки, загрузки и история лежат отдельно, чтобы поиск не затирал их при upsert. */
@Entity(tableName = "tracks")
data class Track(
    @PrimaryKey val id: String,
    val title: String,
    val artist: String,
    val durationSec: Long,
    val thumbUrl: String? = null,
) {
    /** Маленькая обложка для списков. */
    val thumb: String get() = sized(226) ?: "https://i.ytimg.com/vi/$id/mqdefault.jpg"

    /** Крупная обложка для плеера и шторки. */
    val artwork: String get() = sized(720) ?: "https://i.ytimg.com/vi/$id/hq720.jpg"

    // Обложки YouTube Music живут на googleusercontent и отдают любой размер по суффиксу после «=».
    private fun sized(px: Int): String? = thumbUrl
        ?.takeIf { "googleusercontent.com" in it }
        ?.let { it.substringBefore('=') + "=w$px-h$px-l90-rj" }
}

@Entity(tableName = "likes")
data class Like(@PrimaryKey val trackId: String, val likedAt: Long)

@Entity(tableName = "history")
data class HistoryEntry(@PrimaryKey val trackId: String, val lastPlayedAt: Long, val playCount: Int)

enum class DownloadStatus { QUEUED, RUNNING, DONE, FAILED }

@Entity(tableName = "downloads")
data class Download(
    @PrimaryKey val trackId: String,
    val status: DownloadStatus,
    val fileName: String? = null,
    val bytes: Long = 0,
    val total: Long = 0,
    val error: String? = null,
    val createdAt: Long,
) {
    val progress: Float get() = if (total > 0) (bytes.toFloat() / total).coerceIn(0f, 1f) else 0f
}

/** [id] вида `local:…`, пока плейлист не создан на YouTube, потом настоящий `PL…`. */
@Entity(tableName = "playlists")
data class Playlist(
    @PrimaryKey val id: String,
    val title: String,
    val thumbUrl: String? = null,
    val trackCount: Int = 0,
    val sortIndex: Int = 0,
) {
    val isLocal: Boolean get() = id.startsWith(LOCAL_PREFIX)

    companion object {
        const val LOCAL_PREFIX = "local:"
    }
}

@Entity(
    tableName = "playlist_tracks",
    primaryKeys = ["playlistId", "trackId"],
    indices = [Index("trackId")],
)
data class PlaylistTrack(val playlistId: String, val trackId: String, val position: Int)

enum class OpType { LIKE, UNLIKE, ADD, REMOVE, CREATE }

/** Правка, сделанная в приложении и ещё не отправленная на YouTube. */
@Entity(tableName = "pending_ops")
data class PendingOp(
    @PrimaryKey(autoGenerate = true) val id: Long = 0,
    val type: OpType,
    val trackId: String? = null,
    val playlistId: String? = null,
)
