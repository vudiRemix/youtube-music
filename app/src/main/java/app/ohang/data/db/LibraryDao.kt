package app.ohang.data.db

import androidx.room.Dao
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.Query
import androidx.room.Transaction
import androidx.room.Upsert
import kotlinx.coroutines.flow.Flow

@Dao
interface LibraryDao {
    // Треки
    @Upsert
    suspend fun upsertTracks(tracks: List<Track>)

    @Query("SELECT * FROM tracks WHERE id = :id")
    suspend fun track(id: String): Track?

    // Лайки
    @Query("SELECT t.* FROM tracks t JOIN likes l ON l.trackId = t.id ORDER BY l.likedAt DESC")
    fun likedTracks(): Flow<List<Track>>

    @Query("SELECT trackId FROM likes")
    fun likedIds(): Flow<List<String>>

    @Query("SELECT trackId FROM likes")
    suspend fun likedIdsNow(): List<String>

    @Query("SELECT EXISTS(SELECT 1 FROM likes WHERE trackId = :id)")
    suspend fun isLiked(id: String): Boolean

    @Upsert
    suspend fun upsertLikes(likes: List<Like>)

    @Query("DELETE FROM likes WHERE trackId = :id")
    suspend fun deleteLike(id: String)

    // История
    @Query("SELECT t.* FROM tracks t JOIN history h ON h.trackId = t.id ORDER BY h.lastPlayedAt DESC LIMIT :limit")
    fun recentTracks(limit: Int): Flow<List<Track>>

    @Query("SELECT t.* FROM tracks t JOIN history h ON h.trackId = t.id WHERE h.playCount > 1 ORDER BY h.playCount DESC, h.lastPlayedAt DESC LIMIT :limit")
    fun topTracks(limit: Int): Flow<List<Track>>

    @Query(
        "INSERT INTO history(trackId, lastPlayedAt, playCount) VALUES(:id, :now, 1) " +
            "ON CONFLICT(trackId) DO UPDATE SET lastPlayedAt = :now, playCount = playCount + 1",
    )
    suspend fun markPlayed(id: String, now: Long)

    @Query("DELETE FROM history")
    suspend fun clearHistory()

    // Загрузки
    @Query("SELECT * FROM downloads")
    fun downloads(): Flow<List<Download>>

    @Query("SELECT t.* FROM tracks t JOIN downloads d ON d.trackId = t.id ORDER BY d.createdAt DESC")
    fun downloadTracks(): Flow<List<Track>>

    @Query("SELECT * FROM downloads WHERE trackId = :id")
    suspend fun download(id: String): Download?

    /** Для потока загрузчика ExoPlayer: он сам фоновый и не умеет suspend. */
    @Query("SELECT fileName FROM downloads WHERE trackId = :id AND status = 'DONE'")
    fun downloadedFileBlocking(id: String): String?

    @Query("SELECT * FROM downloads WHERE status = 'QUEUED' ORDER BY createdAt LIMIT 1")
    suspend fun nextQueued(): Download?

    @Query("SELECT COUNT(*) FROM downloads WHERE status IN ('QUEUED', 'RUNNING')")
    suspend fun activeDownloads(): Int

    @Upsert
    suspend fun upsertDownloads(downloads: List<Download>)

    @Query("UPDATE downloads SET status = 'QUEUED' WHERE status = 'RUNNING'")
    suspend fun requeueInterrupted()

    /** Возвращает 0, если загрузку за это время удалили: сигнал остановиться. */
    @Query("UPDATE downloads SET bytes = :bytes, total = :total WHERE trackId = :id")
    suspend fun setProgress(id: String, bytes: Long, total: Long): Int

    @Query("UPDATE downloads SET status = :status, fileName = :fileName, error = :error WHERE trackId = :id")
    suspend fun setStatus(id: String, status: DownloadStatus, fileName: String? = null, error: String? = null): Int

    @Query("DELETE FROM downloads WHERE trackId = :id")
    suspend fun deleteDownload(id: String)

    // Плейлисты
    @Query("SELECT * FROM playlists ORDER BY sortIndex, title")
    fun playlists(): Flow<List<Playlist>>

    @Query("SELECT * FROM playlists WHERE id = :id")
    fun playlistFlow(id: String): Flow<Playlist?>

    @Query("SELECT * FROM playlists WHERE id = :id")
    suspend fun playlist(id: String): Playlist?

    @Query("SELECT id FROM playlists")
    suspend fun playlistIds(): List<String>

    @Query("SELECT t.* FROM tracks t JOIN playlist_tracks p ON p.trackId = t.id WHERE p.playlistId = :id ORDER BY p.position")
    fun playlistTracks(id: String): Flow<List<Track>>

    @Query("SELECT trackId FROM playlist_tracks WHERE playlistId = :id ORDER BY position")
    suspend fun playlistTrackIds(id: String): List<String>

    @Upsert
    suspend fun upsertPlaylists(playlists: List<Playlist>)

    @Insert(onConflict = OnConflictStrategy.IGNORE)
    suspend fun insertPlaylistTracks(rows: List<PlaylistTrack>)

    @Query("DELETE FROM playlist_tracks WHERE playlistId = :id")
    suspend fun clearPlaylist(id: String)

    @Query("DELETE FROM playlist_tracks WHERE playlistId = :playlistId AND trackId = :trackId")
    suspend fun removeFromPlaylist(playlistId: String, trackId: String)

    @Query("SELECT COALESCE(MAX(position), -1) FROM playlist_tracks WHERE playlistId = :id")
    suspend fun lastPosition(id: String): Int

    @Query("UPDATE playlists SET trackCount = (SELECT COUNT(*) FROM playlist_tracks WHERE playlistId = :id) WHERE id = :id")
    suspend fun refreshCount(id: String)

    @Query("DELETE FROM playlists WHERE id = :id")
    suspend fun deletePlaylistRow(id: String)

    @Query("UPDATE playlists SET id = :newId WHERE id = :oldId")
    suspend fun renamePlaylistRow(oldId: String, newId: String)

    @Query("UPDATE playlist_tracks SET playlistId = :newId WHERE playlistId = :oldId")
    suspend fun renamePlaylistTracks(oldId: String, newId: String)

    @Transaction
    suspend fun deletePlaylist(id: String) {
        clearPlaylist(id)
        deletePlaylistRow(id)
    }

    /** Локальный плейлист получил настоящий id на YouTube. */
    @Transaction
    suspend fun promotePlaylist(localId: String, remoteId: String) {
        renamePlaylistRow(localId, remoteId)
        renamePlaylistTracks(localId, remoteId)
    }

    @Transaction
    suspend fun replacePlaylist(playlist: Playlist, tracks: List<Track>) {
        val unique = tracks.distinctBy { it.id }
        upsertTracks(unique)
        upsertPlaylists(listOf(playlist.copy(trackCount = unique.size)))
        clearPlaylist(playlist.id)
        insertPlaylistTracks(unique.mapIndexed { i, t -> PlaylistTrack(playlist.id, t.id, i) })
    }

    // Очередь правок для YouTube
    @Query("SELECT * FROM pending_ops ORDER BY id")
    suspend fun pendingOps(): List<PendingOp>

    @Query("SELECT COUNT(*) FROM pending_ops")
    fun pendingCount(): Flow<Int>

    @Insert
    suspend fun addOp(op: PendingOp)

    @Query("DELETE FROM pending_ops WHERE id = :id")
    suspend fun deleteOp(id: Long)

    @Query("DELETE FROM pending_ops WHERE trackId = :trackId AND type IN ('LIKE', 'UNLIKE')")
    suspend fun dropLikeOps(trackId: String)

    @Query("DELETE FROM pending_ops WHERE playlistId = :playlistId")
    suspend fun dropPlaylistOps(playlistId: String)

    @Transaction
    suspend fun setLiked(track: Track, liked: Boolean, now: Long) {
        upsertTracks(listOf(track))
        if (liked) upsertLikes(listOf(Like(track.id, now))) else deleteLike(track.id)
        // Важно только последнее состояние: лайк и снятие подряд не гоняем по сети дважды.
        dropLikeOps(track.id)
        addOp(PendingOp(type = if (liked) OpType.LIKE else OpType.UNLIKE, trackId = track.id))
    }

    /**
     * Приводит лайки к виду на YouTube. [keepLiked] и [keepUnliked] это правки, которые ещё не
     * отправлены или отправлены только что: YouTube показывает их в списке с задержкой.
     */
    @Transaction
    suspend fun replaceLikes(tracks: List<Track>, keepLiked: Set<String>, keepUnliked: Set<String>, now: Long) {
        val unique = tracks.distinctBy { it.id }
        val remote = unique.mapTo(HashSet()) { it.id }
        upsertTracks(unique)
        likedIdsNow().filter { it !in remote && it !in keepLiked }.forEach { deleteLike(it) }
        // Время лайка YouTube не сообщает, но отдаёт свежие первыми: сохраняем порядок.
        upsertLikes(unique.mapIndexedNotNull { i, t -> if (t.id in keepUnliked) null else Like(t.id, now - i) })
    }
}
