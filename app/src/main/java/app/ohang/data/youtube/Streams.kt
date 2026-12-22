package app.ohang.data.youtube

import org.schabi.newpipe.extractor.MediaFormat
import org.schabi.newpipe.extractor.stream.AudioStream
import org.schabi.newpipe.extractor.stream.AudioTrackType
import org.schabi.newpipe.extractor.stream.DeliveryMethod

enum class AudioQuality(val label: String) {
    HIGH("Высокое: Opus, до 160 кбит/с"),
    LOW("Экономия трафика: около 50 кбит/с"),
}

data class ResolvedStream(
    val url: String,
    val itag: Int,
    val extension: String,
    val contentLength: Long,
)

object Streams {
    /** Для прослушивания: лучший или самый лёгкий поток любого формата. */
    fun forPlayback(streams: List<AudioStream>, quality: AudioQuality): AudioStream? {
        val usable = usable(streams)
        return when (quality) {
            AudioQuality.HIGH -> usable.maxByOrNull { it.averageBitrate }
            AudioQuality.LOW -> usable.minByOrNull { it.averageBitrate }
        }
    }

    /** Для файлов: AAC в .m4a, его открывает любой плеер. Opus только если AAC нет. */
    fun forDownload(streams: List<AudioStream>): AudioStream? {
        val usable = usable(streams)
        return usable.filter { it.format == MediaFormat.M4A }.maxByOrNull { it.averageBitrate }
            ?: usable.maxByOrNull { it.averageBitrate }
    }

    // Дубляж и озвученные описания отбрасываем: нужен оригинальный звук.
    private fun usable(streams: List<AudioStream>): List<AudioStream> {
        val direct = streams.filter { it.isUrl && it.deliveryMethod == DeliveryMethod.PROGRESSIVE_HTTP }
        return direct
            .filter { it.audioTrackType == null || it.audioTrackType == AudioTrackType.ORIGINAL }
            .ifEmpty { direct }
    }
}
