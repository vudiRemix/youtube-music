package app.ohang.data.download

import android.content.ContentValues
import android.content.Context
import android.provider.MediaStore
import app.ohang.data.db.Download
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.LibraryDao
import app.ohang.data.db.Track
import app.ohang.data.youtube.ResolvedStream
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/** HTTP-ошибка при скачивании файла. 403 значит, что ссылка протухла и нужна новая. */
class HttpStatusException(val code: Int) : IOException("HTTP $code")

/** Файлы загрузок и запись о них в базе. Сама очередь крутится в [DownloadWorker]. */
class Downloads(
    private val context: Context,
    private val dao: LibraryDao,
    private val http: OkHttpClient,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val dir: File by lazy { File(context.filesDir, "music").apply { mkdirs() } }

    fun file(fileName: String): File = File(dir, fileName)

    /** Вызывается из потока загрузки ExoPlayer. */
    fun localFileBlocking(trackId: String): File? =
        dao.downloadedFileBlocking(trackId)?.let(::file)?.takeIf(File::exists)

    suspend fun enqueue(tracks: List<Track>) {
        dao.upsertTracks(tracks)
        val start = now()
        val queued = tracks.distinctBy { it.id }
            .filter { dao.download(it.id)?.status !in listOf(DownloadStatus.DONE, DownloadStatus.RUNNING) }
            .mapIndexed { i, track -> Download(track.id, DownloadStatus.QUEUED, createdAt = start + i) }
        dao.upsertDownloads(queued)
    }

    suspend fun remove(trackId: String) = withContext(Dispatchers.IO) {
        dao.deleteDownload(trackId)
        dir.listFiles { file -> file.nameWithoutExtension == trackId }
            ?.forEach(File::delete)
        Unit
    }

    /**
     * Качает [stream] кусками по [CHUNK] байт с докачкой после обрыва и возвращает имя готового файла.
     * Готовым файл считается только при полном совпадении размера. `null`: загрузку удалили на ходу.
     */
    suspend fun fetch(trackId: String, stream: ResolvedStream): String? = withContext(Dispatchers.IO) {
        val part = File(dir, "$trackId.part")
        // Недокачанный файл другого формата продолжать нельзя: получится мусор.
        val marker = File(dir, "$trackId.itag")
        val signature = "${stream.itag}:${stream.contentLength}"
        if (part.exists() && marker.takeIf(File::exists)?.readText() != signature) part.delete()
        marker.writeText(signature)

        var total = stream.contentLength
        RandomAccessFile(part, "rw").use { out ->
            var position = out.length()
            out.seek(position)
            while (total < 0 || position < total) {
                ensureActive()
                val end = position + CHUNK - 1
                val request = Request.Builder().url(stream.url).header("Range", "bytes=$position-$end").build()
                http.newCall(request).execute().use { response ->
                    if (response.code != 206) throw HttpStatusException(response.code)
                    if (total < 0) {
                        total = response.header("Content-Range")?.substringAfterLast('/')?.toLongOrNull()
                            ?: throw IOException("Сервер не сообщил размер файла")
                    }
                    val bytes = response.body.bytes()
                    if (bytes.isEmpty()) throw IOException("Сервер вернул пустой ответ")
                    out.write(bytes)
                    position += bytes.size
                }
                if (dao.setProgress(trackId, position, total) == 0) {
                    part.delete()
                    marker.delete()
                    return@withContext null
                }
            }
            if (position != total) throw IOException("Размер файла не совпал")
        }
        val name = "$trackId.${stream.extension}"
        if (!part.renameTo(File(dir, name))) throw IOException("Не удалось сохранить файл")
        marker.delete()
        name
    }

    /** Копирует скачанный трек в папку Music, где его видят другие плееры. */
    suspend fun exportToMusic(track: Track): String = withContext(Dispatchers.IO) {
        val source = localFileBlocking(track.id) ?: throw IOException("Сначала скачайте трек")
        val name = "${track.artist} - ${track.title}".replace(Regex("""[\\/:*?"<>|\p{Cntrl}]"""), "_").trim().take(120)
        val values = ContentValues().apply {
            put(MediaStore.Audio.Media.DISPLAY_NAME, "$name.${source.extension}")
            put(MediaStore.Audio.Media.MIME_TYPE, if (source.extension == "m4a") "audio/mp4" else "audio/webm")
            put(MediaStore.Audio.Media.RELATIVE_PATH, "Music/Ohang")
            put(MediaStore.Audio.Media.IS_PENDING, 1)
        }
        val resolver = context.contentResolver
        val uri = resolver.insert(MediaStore.Audio.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), values)
            ?: throw IOException("Нет доступа к папке Music")
        try {
            resolver.openOutputStream(uri)?.use { out -> source.inputStream().use { it.copyTo(out) } }
                ?: throw IOException("Нет доступа к папке Music")
            resolver.update(uri, ContentValues().apply { put(MediaStore.Audio.Media.IS_PENDING, 0) }, null, null)
        } catch (e: Exception) {
            resolver.delete(uri, null, null)
            if (e is CancellationException) throw e
            throw IOException("Не удалось сохранить файл", e)
        }
        "Music/Ohang/$name.${source.extension}"
    }

    private companion object {
        const val CHUNK = 1L shl 20
    }
}
