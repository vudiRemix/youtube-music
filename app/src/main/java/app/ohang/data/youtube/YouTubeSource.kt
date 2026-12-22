package app.ohang.data.youtube

import app.ohang.data.db.Track
import java.util.concurrent.ConcurrentHashMap
import kotlin.time.Duration.Companion.hours
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import org.schabi.newpipe.extractor.InfoItem
import org.schabi.newpipe.extractor.ListExtractor
import org.schabi.newpipe.extractor.NewPipe
import org.schabi.newpipe.extractor.Page
import org.schabi.newpipe.extractor.ServiceList
import org.schabi.newpipe.extractor.downloader.Downloader
import org.schabi.newpipe.extractor.linkhandler.SearchQueryHandler
import org.schabi.newpipe.extractor.localization.ContentCountry
import org.schabi.newpipe.extractor.localization.Localization
import org.schabi.newpipe.extractor.playlist.PlaylistInfo
import org.schabi.newpipe.extractor.playlist.PlaylistInfoItem
import org.schabi.newpipe.extractor.search.SearchInfo
import org.schabi.newpipe.extractor.stream.AudioStream
import org.schabi.newpipe.extractor.stream.StreamInfo
import org.schabi.newpipe.extractor.stream.StreamInfoItem
import org.schabi.newpipe.extractor.stream.StreamType

enum class SearchFilter(val label: String, val key: String) {
    SONGS("Песни", "music_songs"),
    VIDEOS("Видео", "videos"),
    PLAYLISTS("Плейлисты", "playlists"),
}

data class RemotePlaylist(val id: String, val title: String, val author: String, val thumbUrl: String?, val count: Long)

data class SearchPage(
    val tracks: List<Track>,
    val playlists: List<RemotePlaylist>,
    /** Поиск по песням не сработал, показаны обычные видео. */
    val fellBackToVideos: Boolean = false,
    internal val handler: SearchQueryHandler,
    internal val next: Page?,
) {
    val hasMore: Boolean get() = Page.isValid(next)
}

data class RemotePlaylistContent(val title: String, val tracks: List<Track>)

/** Из чего собираются миксы. Отдельно от [YouTubeSource], чтобы проверять сборку без сети. */
interface MixSource {
    /** Похожие на трек, без него самого. */
    suspend fun radio(trackId: String): List<Track>
    suspend fun playlists(query: String): List<RemotePlaylist>
    suspend fun playlistTracks(id: String): List<Track>
    /** Без обычных видео; [enough]: сколько официальных записей хватит, чтобы не добирать чужими загрузками. */
    suspend fun onlyMusic(tracks: List<Track>, enough: Int): List<Track>
}

/** Всё, что не требует аккаунта: поиск, потоки, публичные плейлисты, радио. */
class YouTubeSource(downloader: Downloader, private val music: MusicCheck) : MixSource {
    private val yt = ServiceList.YouTube
    private val streams = ConcurrentHashMap<String, List<AudioStream>>()
    private val expiry = ConcurrentHashMap<String, Long>()

    init {
        // Регион задан явно: на TJ (регион телефона) YouTube отвечает ошибкой 400.
        NewPipe.init(downloader, Localization("ru", "RU"), ContentCountry(REGION))
    }

    suspend fun search(query: String, filter: SearchFilter): SearchPage {
        if (filter != SearchFilter.SONGS) return searchOnce(query, filter.key)
        // Поиск песен идёт через YouTube Music, который открыт не во всех странах.
        val songs = runCatching { searchOnce(query, filter.key) }
        songs.getOrNull()?.takeIf { it.tracks.isNotEmpty() }?.let { return it }
        return songsOnly(searchOnce(query, SearchFilter.VIDEOS.key).copy(fellBackToVideos = true))
    }

    private suspend fun searchOnce(query: String, filterKey: String): SearchPage = io {
        val handler = yt.searchQHFactory.fromQuery(query, listOf(filterKey), "")
        val info = SearchInfo.getInfo(yt, handler)
        page(info.relatedItems, handler, info.nextPage)
    }

    /** Искали песни, а нашлись видео: обычные ролики убираем. Если ничего не останется, лучше показать всё. */
    private suspend fun songsOnly(page: SearchPage): SearchPage {
        val songs = music.only(page.tracks, enough = Int.MAX_VALUE)
        return if (songs.isEmpty()) page else page.copy(tracks = songs)
    }

    suspend fun more(page: SearchPage): SearchPage {
        val next = io {
            val items: ListExtractor.InfoItemsPage<InfoItem> = SearchInfo.getMoreItems(yt, page.handler, page.next)
            page(items.items, page.handler, items.nextPage)
        }
        return if (page.fellBackToVideos) next.copy(tracks = music.only(next.tracks, enough = Int.MAX_VALUE), fellBackToVideos = true) else next
    }

    override suspend fun onlyMusic(tracks: List<Track>, enough: Int): List<Track> = music.only(tracks, enough)

    suspend fun suggestions(query: String): List<String> = io { yt.suggestionExtractor.suggestionList(query) }

    suspend fun playlist(id: String, maxTracks: Int = 1000): RemotePlaylistContent = io {
        val url = yt.playlistLHFactory.getUrl(id)
        val info = PlaylistInfo.getInfo(yt, url)
        val tracks = info.relatedItems.mapNotNull(::toTrack).toMutableList()
        var next = info.nextPage
        while (Page.isValid(next) && tracks.size < maxTracks) {
            val more = PlaylistInfo.getMoreItems(yt, url, next)
            val fresh = more.items.mapNotNull(::toTrack)
            if (fresh.isEmpty()) break
            tracks += fresh
            next = more.nextPage
        }
        RemotePlaylistContent(info.name, tracks.distinctBy { it.id })
    }

    override suspend fun playlists(query: String): List<RemotePlaylist> = search(query, SearchFilter.PLAYLISTS).playlists

    /** Для микса хватает первой страницы: это до 100 треков одним запросом. */
    override suspend fun playlistTracks(id: String): List<Track> = music.only(playlist(id, maxTracks = 1).tracks)

    /** Бесконечный микс YouTube на основе трека. */
    override suspend fun radio(trackId: String): List<Track> {
        val mix = try {
            io {
                val info = PlaylistInfo.getInfo(yt, "https://www.youtube.com/watch?v=$trackId&list=RD$trackId")
                info.relatedItems.mapNotNull(::toTrack).filter { it.id != trackId && it.durationSec in 30..900 }
            }
        } catch (_: TrackUnavailableException) {
            emptyList() // На обычные видео YouTube миксов не составляет.
        }
        return music.only(mix)
    }

    /** Блокирующий вызов: его дёргает поток загрузки ExoPlayer. */
    fun resolvePlayback(trackId: String, quality: AudioQuality, preferredItag: Int? = null): ResolvedStream =
        resolve(trackId) { list ->
            list.firstOrNull { it.itag == preferredItag } ?: Streams.forPlayback(list, quality)
        }

    suspend fun resolveDownload(trackId: String): ResolvedStream =
        io { resolve(trackId, Streams::forDownload) }

    /** Ссылка перестала работать (HTTP 403): в следующий раз запросим новую. */
    fun invalidate(trackId: String) {
        streams.remove(trackId)
        expiry.remove(trackId)
    }

    private fun resolve(trackId: String, pick: (List<AudioStream>) -> AudioStream?): ResolvedStream {
        val now = System.currentTimeMillis()
        val cached = streams[trackId]?.takeIf { (expiry[trackId] ?: 0) > now }
        val list = cached ?: try {
            StreamInfo.getInfo(yt, "https://www.youtube.com/watch?v=$trackId").audioStreams
        } catch (e: Exception) {
            throw e.toYouTubeException()
        }
        val stream = pick(list) ?: throw TrackUnavailableException("У трека нет звуковой дорожки")
        val url = stream.content.toHttpUrlOrNull() ?: throw ExtractorBrokenException()
        // Ссылки живут около 6 часов; меняем заранее, чтобы не оборваться посреди трека.
        val expires = url.queryParameter("expire")?.toLongOrNull()?.times(1000) ?: (now + 1.hours.inWholeMilliseconds)
        if (cached == null) {
            streams[trackId] = list
            expiry[trackId] = expires - 20.minutes.inWholeMilliseconds
        }
        return ResolvedStream(
            url = stream.content,
            itag = stream.itag,
            extension = stream.format?.suffix ?: "m4a",
            contentLength = url.queryParameter("clen")?.toLongOrNull()
                ?: stream.itagItem?.contentLength?.takeIf { it > 0 }
                ?: -1,
        )
    }

    private fun page(items: List<InfoItem>, handler: SearchQueryHandler, next: Page?) = SearchPage(
        tracks = items.filterIsInstance<StreamInfoItem>().mapNotNull(::toTrack),
        playlists = items.filterIsInstance<PlaylistInfoItem>().map {
            RemotePlaylist(
                id = yt.playlistLHFactory.getId(it.url),
                title = it.name,
                author = it.uploaderName.orEmpty(),
                thumbUrl = it.thumbnails.maxByOrNull { image -> image.width }?.url,
                count = it.streamCount,
            )
        },
        handler = handler,
        next = next,
    )

    private fun toTrack(item: StreamInfoItem): Track? {
        // Трансляции не скачать и не перемотать, в музыкальной библиотеке им не место.
        if (item.streamType == StreamType.LIVE_STREAM || item.streamType == StreamType.AUDIO_LIVE_STREAM) return null
        val id = runCatching { yt.streamLHFactory.getId(item.url) }.getOrNull() ?: return null
        val channel = item.uploaderName.orEmpty()
        if (channel.endsWith(" - Topic") || channel.endsWith("VEVO")) music.markMusic(id)
        return Track(
            id = id,
            title = item.name,
            artist = channel.removeSuffix(" - Topic"),
            durationSec = item.duration.coerceAtLeast(0),
            thumbUrl = item.thumbnails.maxByOrNull { it.width }?.url,
        )
    }

    private suspend fun <T> io(block: () -> T): T = try {
        runInterruptible(Dispatchers.IO) { block() }
    } catch (e: kotlinx.coroutines.CancellationException) {
        throw e
    } catch (e: Exception) {
        throw e.toYouTubeException()
    }

    companion object {
        const val REGION = "US"
    }
}
