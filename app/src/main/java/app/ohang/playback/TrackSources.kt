package app.ohang.playback

import android.content.Context
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.ContentMetadataMutations
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.datasource.okhttp.OkHttpDataSource
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import app.ohang.data.download.Downloads
import app.ohang.data.youtube.AudioQuality
import app.ohang.data.youtube.YouTubeException
import app.ohang.data.youtube.YouTubeSource
import java.io.File
import okhttp3.OkHttpClient

/** Откуда играет трек: скачанный файл, затем кэш прослушанного, затем YouTube. */
@OptIn(UnstableApi::class)
class TrackSources(
    private val context: Context,
    private val http: OkHttpClient,
    private val youtube: YouTubeSource,
    private val downloads: Downloads,
    private val quality: () -> AudioQuality,
) {
    private val cache by lazy {
        SimpleCache(
            File(context.cacheDir, "stream"),
            LeastRecentlyUsedCacheEvictor(CACHE_BYTES),
            StandaloneDatabaseProvider(context),
        )
    }

    fun factory(): DataSource.Factory {
        val network = ResolvingDataSource.Factory(
            ChunkedDataSource.Factory(OkHttpDataSource.Factory(http)),
            ::resolveNetwork,
        )
        val cached = CacheDataSource.Factory().setCache(cache).setUpstreamDataSourceFactory(network)
        // DefaultDataSource сам отправит file:// в чтение с диска, а всё остальное в cached.
        return ResolvingDataSource.Factory(DefaultDataSource.Factory(context, cached), ::resolveLocal)
    }

    fun clearCache() {
        cache.keys.toList().forEach(cache::removeResource)
    }

    private fun resolveLocal(spec: DataSpec): DataSpec {
        val id = TrackUri.trackId(spec.uri) ?: return spec
        downloads.localFileBlocking(id)?.let { return spec.withUri(Uri.fromFile(it)) }
        return spec.buildUpon().setKey("$id:${quality().name}").build()
    }

    private fun resolveNetwork(spec: DataSpec): DataSpec {
        val id = TrackUri.trackId(spec.uri) ?: return spec
        val key = checkNotNull(spec.key)
        // Начало трека могло остаться в кэше: докачивать нужно тот же самый поток, а не другой формат.
        val known = cache.getContentMetadata(key).get(ITAG, C.LENGTH_UNSET.toLong()).toInt()
        val stream = youtube.resolvePlayback(id, quality(), preferredItag = known)
        if (stream.itag != known) {
            if (known != C.LENGTH_UNSET) cache.removeResource(key)
            cache.applyContentMetadataMutations(key, ContentMetadataMutations().set(ITAG, stream.itag.toLong()))
        }
        return spec.withUri(Uri.parse(stream.url))
    }

    private companion object {
        const val CACHE_BYTES = 1024L * 1024 * 1024
        const val ITAG = "ohang_itag"
    }
}

/** Отказ YouTube повторять бесполезно, обрыв сети стоит. */
@OptIn(UnstableApi::class)
object TrackErrorPolicy : DefaultLoadErrorHandlingPolicy() {
    override fun getRetryDelayMsFor(info: LoadErrorHandlingPolicy.LoadErrorInfo): Long =
        if (generateSequence<Throwable>(info.exception) { it.cause }.any { it is YouTubeException }) {
            C.TIME_UNSET
        } else {
            super.getRetryDelayMsFor(info)
        }
}
