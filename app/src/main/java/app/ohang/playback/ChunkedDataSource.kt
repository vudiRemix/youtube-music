package app.ohang.playback

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.TransferListener
import java.io.EOFException

/**
 * Читает файл запросами по [chunkSize] байт. Один запрос на весь файл YouTube отдаёт
 * со скоростью воспроизведения, и перемотка вперёд ждала бы буфер.
 */
@OptIn(UnstableApi::class)
class ChunkedDataSource(private val upstream: DataSource, private val chunkSize: Long) : DataSource {
    private var spec: DataSpec? = null
    private var position = 0L
    private var remaining = 0L
    private var chunkRemaining = 0L
    private var chunked = false

    override fun addTransferListener(listener: TransferListener) = upstream.addTransferListener(listener)

    override fun open(dataSpec: DataSpec): Long {
        spec = dataSpec
        position = dataSpec.position
        val size = dataSpec.uri.getQueryParameter("clen")?.toLongOrNull()
        remaining = when {
            dataSpec.length != C.LENGTH_UNSET.toLong() -> dataSpec.length
            size != null && size > position -> size - position
            else -> C.LENGTH_UNSET.toLong()
        }
        chunked = remaining != C.LENGTH_UNSET.toLong()
        if (!chunked) return upstream.open(dataSpec)
        openChunk()
        return remaining
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (!chunked) return upstream.read(buffer, offset, length)
        if (length == 0) return 0
        if (remaining == 0L) return C.RESULT_END_OF_INPUT
        if (chunkRemaining == 0L) {
            upstream.close()
            openChunk()
        }
        val read = upstream.read(buffer, offset, minOf(length.toLong(), chunkRemaining).toInt())
        if (read == C.RESULT_END_OF_INPUT) throw EOFException("Поток оборвался на $position")
        position += read
        remaining -= read
        chunkRemaining -= read
        return read
    }

    private fun openChunk() {
        chunkRemaining = minOf(chunkSize, remaining)
        upstream.open(checkNotNull(spec).buildUpon().setPosition(position).setLength(chunkRemaining).build())
    }

    override fun getUri(): Uri? = upstream.uri

    override fun getResponseHeaders(): Map<String, List<String>> = upstream.responseHeaders

    override fun close() {
        spec = null
        upstream.close()
    }

    class Factory(
        private val upstream: DataSource.Factory,
        private val chunkSize: Long = 1L shl 20,
    ) : DataSource.Factory {
        override fun createDataSource() = ChunkedDataSource(upstream.createDataSource(), chunkSize)
    }
}
