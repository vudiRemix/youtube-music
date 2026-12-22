package app.ohang.data.sync

import app.ohang.data.account.AccountApiException
import app.ohang.data.account.InnerTube
import app.ohang.data.db.LibraryDao
import app.ohang.data.db.OpType
import app.ohang.data.db.PendingOp
import app.ohang.data.db.Playlist
import app.ohang.data.youtube.userMessage
import java.io.IOException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/** Двусторонняя синхронизация: сначала отправляем свои правки, потом забираем состояние с YouTube. */
class LibrarySync(
    private val api: InnerTube,
    private val dao: LibraryDao,
    private val now: () -> Long = System::currentTimeMillis,
    private val onResult: suspend (at: Long, error: String?) -> Unit,
) {
    private val mutex = Mutex()
    private val _running = MutableStateFlow(false)
    val running: StateFlow<Boolean> = _running

    /** Полная синхронизация в обе стороны. Бросает исключение при неудаче; [onResult] к этому моменту уже вызван. */
    suspend fun run() = mutex.withLock {
        _running.value = true
        try {
            val pushed = push()
            pullLikes(pushed)
            pullPlaylists(pushed)
            // Правки, сделанные за время синхронизации.
            push()
            onResult(now(), null)
        } catch (e: IOException) {
            onResult(now(), e.userMessage())
            throw e
        } finally {
            _running.value = false
        }
    }

    /** Только отправить правки: незачем перечитывать всю библиотеку из-за одного лайка. */
    suspend fun pushOnly() = mutex.withLock {
        try {
            push()
        } catch (e: IOException) {
            onResult(now(), e.userMessage())
            throw e
        }
        Unit
    }

    /** Что ушло на YouTube за этот запуск. В списках оно появляется с задержкой, поэтому его бережём. */
    private class Pushed(val ops: MutableList<PendingOp> = mutableListOf(), val playlists: MutableSet<String> = mutableSetOf())

    private suspend fun push(): Pushed {
        val pushed = Pushed()
        while (true) {
            val batch = nextBatch() ?: return pushed
            if (!trySend(batch, pushed) && batch.size > 1) {
                // Одно удалённое видео не должно отменить добавление остальных.
                batch.forEach { trySend(listOf(it), pushed) }
            }
            batch.forEach { dao.deleteOp(it.id) }
            pushed.ops += batch
        }
    }

    /** Идущие подряд добавления в один плейлист уходят одним запросом. */
    private suspend fun nextBatch(): List<PendingOp>? {
        val ops = dao.pendingOps()
        val first = ops.firstOrNull() ?: return null
        if (first.type != OpType.ADD) return listOf(first)
        return ops.takeWhile { it.type == OpType.ADD && it.playlistId == first.playlistId }.take(BATCH)
    }

    /** `false`: YouTube отверг правку (400 или 404), видео или плейлиста больше нет, повтор не поможет. */
    private suspend fun trySend(batch: List<PendingOp>, pushed: Pushed): Boolean = try {
        send(batch, pushed)
        true
    } catch (e: AccountApiException) {
        if (e.code != 400 && e.code != 404) throw e
        false
    }

    private suspend fun send(batch: List<PendingOp>, pushed: Pushed) {
        val op = batch.first()
        when (op.type) {
            OpType.LIKE -> api.setLiked(op.trackId!!, true)
            OpType.UNLIKE -> api.setLiked(op.trackId!!, false)
            OpType.ADD -> {
                api.addToPlaylist(op.playlistId!!, batch.map { it.trackId!! })
                pushed.playlists += op.playlistId
            }
            OpType.REMOVE -> {
                api.removeFromPlaylist(op.playlistId!!, listOf(op.trackId!!))
                pushed.playlists += op.playlistId
            }
            OpType.CREATE -> {
                val local = dao.playlist(op.playlistId!!) ?: return
                val remoteId = api.createPlaylist(local.title)
                // Сразу запоминаем id: если добавление треков сорвётся, второй плейлист не создастся.
                dao.promotePlaylist(local.id, remoteId)
                pushed.playlists += remoteId
                dao.playlistTrackIds(remoteId).forEach {
                    dao.addOp(PendingOp(type = OpType.ADD, trackId = it, playlistId = remoteId))
                }
            }
        }
    }

    private suspend fun pullLikes(pushed: Pushed) {
        // «Понравившаяся музыка» есть не у всех; тогда берём все понравившиеся видео.
        val music = try {
            api.playlistTracks(LIKED_MUSIC)
        } catch (_: AccountApiException) {
            emptyList()
        }
        val remote = music.ifEmpty { api.playlistTracks(LIKED_VIDEOS) }
        // Пустой список неотличим от смены формата на стороне YouTube. Лайки дороже: не трогаем.
        if (remote.isEmpty()) return

        val recent = pushed.ops + dao.pendingOps()
        val keepLiked = recent.trackIds(OpType.LIKE).toMutableSet()
        if (music.isNotEmpty()) {
            // Лайк мог стоять на обычном видео: в «Музыку» оно не попадает, но лайк настоящий.
            val stray = dao.likedIdsNow() - remote.mapTo(HashSet()) { it.id } - keepLiked
            if (stray.isNotEmpty()) keepLiked += api.playlistTracks(LIKED_VIDEOS).map { it.id }.intersect(stray.toSet())
        }
        dao.replaceLikes(remote, keepLiked, recent.trackIds(OpType.UNLIKE), now())
    }

    private suspend fun pullPlaylists(pushed: Pushed) {
        val remote = api.playlists().filter { it.id !in SYSTEM_PLAYLISTS }
        if (remote.isEmpty()) return
        // Только что изменённые плейлисты не затираем: сервер ещё может отдавать старую версию.
        val fresh = pushed.playlists + dao.pendingOps().mapNotNull { it.playlistId }
        remote.forEachIndexed { index, ref ->
            if (ref.id in fresh) return@forEachIndexed
            val tracks = try {
                api.playlistTracks(ref.id)
            } catch (_: AccountApiException) {
                return@forEachIndexed
            }
            if (tracks.isEmpty() && dao.playlistTrackIds(ref.id).isNotEmpty()) return@forEachIndexed
            dao.replacePlaylist(Playlist(ref.id, ref.title, ref.thumbUrl, sortIndex = index), tracks)
        }
        val keep = remote.mapTo(HashSet()) { it.id } + fresh
        dao.playlistIds()
            .filter { !it.startsWith(Playlist.LOCAL_PREFIX) && it !in keep }
            .forEach { dao.deletePlaylist(it) }
    }

    private fun List<PendingOp>.trackIds(type: OpType): Set<String> =
        filter { it.type == type }.mapNotNullTo(HashSet()) { it.trackId }

    private companion object {
        const val LIKED_MUSIC = "LM"
        const val LIKED_VIDEOS = "LL"
        const val BATCH = 50
        val SYSTEM_PLAYLISTS = setOf(LIKED_MUSIC, LIKED_VIDEOS, "WL")
    }
}
