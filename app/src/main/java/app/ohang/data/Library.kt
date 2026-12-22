package app.ohang.data

import android.content.Context
import app.ohang.data.db.LibraryDao
import app.ohang.data.db.OpType
import app.ohang.data.db.PendingOp
import app.ohang.data.db.Playlist
import app.ohang.data.db.PlaylistTrack
import app.ohang.data.db.Track
import app.ohang.data.sync.SyncWorker
import java.util.UUID

/** Правки библиотеки. Видны сразу, на YouTube уходят при следующей синхронизации, в том числе после офлайна. */
class Library(private val context: Context, private val dao: LibraryDao, private val signedIn: () -> Boolean) {
    suspend fun setLiked(track: Track, liked: Boolean) {
        dao.setLiked(track, liked, System.currentTimeMillis())
        requestSync()
    }

    suspend fun createPlaylist(title: String, tracks: List<Track>) {
        val id = Playlist.LOCAL_PREFIX + UUID.randomUUID()
        dao.replacePlaylist(Playlist(id, title.trim(), tracks.firstOrNull()?.thumb), tracks)
        dao.addOp(PendingOp(type = OpType.CREATE, playlistId = id))
        requestSync()
    }

    /** Возвращает false, если трек там уже есть. */
    suspend fun addToPlaylist(playlist: Playlist, track: Track): Boolean {
        if (track.id in dao.playlistTrackIds(playlist.id)) return false
        dao.upsertTracks(listOf(track))
        dao.insertPlaylistTracks(listOf(PlaylistTrack(playlist.id, track.id, dao.lastPosition(playlist.id) + 1)))
        dao.refreshCount(playlist.id)
        push(playlist, track, OpType.ADD)
        return true
    }

    suspend fun removeFromPlaylist(playlist: Playlist, track: Track) {
        dao.removeFromPlaylist(playlist.id, track.id)
        dao.refreshCount(playlist.id)
        push(playlist, track, OpType.REMOVE)
    }

    suspend fun deleteLocalPlaylist(playlist: Playlist) {
        require(playlist.isLocal)
        dao.dropPlaylistOps(playlist.id)
        dao.deletePlaylist(playlist.id)
    }

    private suspend fun push(playlist: Playlist, track: Track, type: OpType) {
        // Локальный плейлист при создании на YouTube уедет сразу с текущим составом.
        if (playlist.isLocal) return
        dao.addOp(PendingOp(type = type, trackId = track.id, playlistId = playlist.id))
        requestSync()
    }

    private fun requestSync() {
        if (signedIn()) SyncWorker.requestPush(context)
    }
}
