package app.ohang

import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import app.ohang.data.JamBuilder
import app.ohang.data.Mood
import app.ohang.data.db.LibraryDb
import app.ohang.data.db.Track
import app.ohang.data.download.Downloads
import app.ohang.data.youtube.AudioQuality
import app.ohang.data.youtube.MusicCheck
import app.ohang.data.youtube.NewPipeDownloader
import app.ohang.data.youtube.SearchFilter
import app.ohang.data.youtube.YouTubeSource
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Проверка на настоящем YouTube: `./gradlew testDebugUnitTest -Plive --tests '*LiveYouTubeTest'`. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class LiveYouTubeTest {
    private val context = ApplicationProvider.getApplicationContext<android.app.Application>()
    private val http = OkHttpClient()
    private val youtube by lazy { YouTubeSource(NewPipeDownloader(http), MusicCheck(http)) }

    @Before
    fun onlyOnDemand() = assumeTrue(System.getProperty("live") == "true")

    @Test
    fun `finds songs, playlists and suggestions`() = runBlocking {
        val songs = youtube.search("Shohruh Jamshed", SearchFilter.SONGS)
        println("LIVE песни: ${songs.tracks.size}, запасной поиск: ${songs.fellBackToVideos}, пример: ${songs.tracks.first()}")
        assertTrue(songs.tracks.all { it.title.isNotEmpty() && it.durationSec > 0 })
        val more = youtube.more(songs)
        assertTrue(more.tracks.isNotEmpty())
        assertTrue(youtube.suggestions("таджик").isNotEmpty())

        val lists = youtube.search("tajik music", SearchFilter.PLAYLISTS)
        val content = youtube.playlist(lists.playlists.first().id)
        println("LIVE плейлист «${content.title}»: ${content.tracks.size}")
        assertTrue(content.tracks.size > 5)
    }

    @Test
    fun `builds a radio`() = runBlocking {
        val radio = youtube.radio("dQw4w9WgXcQ")
        println("LIVE радио: ${radio.size}, пример: ${radio.firstOrNull()}")
        assertTrue(radio.size > 5)
    }

    /** Ролики взяты из поиска по «ironmouse», «minecraft», «кино цой» и «the weeknd». */
    @Test
    fun `tells music from ordinary videos`() = runBlocking {
        val talk = listOf(
            Track("ZUjwVwAvA1k", "Ironmouse Acting SUS to Connor", "VCubed", 182), Track("w9dnLbVUKFE", "Ноутбук с ВОДЯНКОЙ — гениально или маркетинговый бред", "Не шарю!", 500),
            Track("vbxa9nJEpDY", "Our Adventure Begins. | Let's Play Minecraft E1", "Beanin", 550), Track("3I8j5wY_Lzg", "Ставка на любовь", "ВСЕ РЕАЛИТИ", 400),
        )
        val songs = listOf(
            Track("4NRXx6U8ABQ", "The Weeknd - Blinding Lights (Official Video)", "The Weeknd", 262), Track("xtxjm7ciwmc", "Группа крови", "Группа КИНО", 285),
            Track("z5y8Clp_TdE", "KALYANI (with Shreya Ghoshal)", "Universal Music India", 200), Track("tY0F02Ekw2s", "MONA — Воин и дракон (Official Music Video)", "RAAVA MUSIC", 220),
        )
        assertEquals(songs, MusicCheck(http).only((talk + songs)))
        assertEquals(emptyList<Track>(), youtube.radio("ZUjwVwAvA1k"))
    }

    @Test
    fun `builds jams for a taste and a mood`() = runBlocking {
        val db = Room.inMemoryDatabaseBuilder(context, LibraryDb::class.java).allowMainThreadQueries().build()
        val dao = db.library()
        val tracks = listOf(Track("4NRXx6U8ABQ", "Blinding Lights", "The Weeknd", 262), Track("dQw4w9WgXcQ", "Never Gonna Give You Up", "Rick Astley", 213))
        dao.upsertTracks(tracks)
        tracks.forEachIndexed { i, t -> dao.setLiked(t, true, i.toLong()) }
        for (mood in listOf(null) + Mood.entries) {
            val jam = JamBuilder(dao, youtube).build(mood)
            println("LIVE джем ${mood?.label ?: "по вкусу"}: ${jam.size}; " + jam.take(8).joinToString { "${it.artist} - ${it.title}" })
            assertTrue("$mood: ${jam.size}", jam.size >= 15)
        }
        db.close()
    }

    @Test
    fun `resolves and downloads a track`() = runBlocking {
        val id = "dQw4w9WgXcQ"
        val opus = youtube.resolvePlayback(id, AudioQuality.HIGH)
        val aac = youtube.resolveDownload(id)
        println("LIVE поток: itag ${opus.itag}, файл: itag ${aac.itag} .${aac.extension} ${aac.contentLength} байт")
        assertEquals("m4a", aac.extension)

        val db = Room.inMemoryDatabaseBuilder(context, LibraryDb::class.java).allowMainThreadQueries().build()
        val downloads = Downloads(context, db.library(), http)
        downloads.enqueue(listOf(app.ohang.data.db.Track(id, "t", "a", 213)))
        val file = downloads.file(downloads.fetch(id, aac)!!)
        assertEquals(aac.contentLength, file.length())
        // Файл MP4 начинается с блока ftyp.
        assertEquals("ftyp", file.inputStream().use { it.readNBytes(8) }.decodeToString(4, 8))
        db.close()
    }
}
