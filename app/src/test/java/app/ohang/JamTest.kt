package app.ohang

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.toArgb
import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import app.ohang.data.EmptyJamException
import app.ohang.data.JamBuilder
import app.ohang.data.Mood
import app.ohang.data.db.LibraryDb
import app.ohang.data.db.Track
import app.ohang.data.youtube.MixSource
import app.ohang.data.youtube.RemotePlaylist
import app.ohang.playback.PlayerState
import app.ohang.ui.components.backdrop
import java.io.IOException
import java.util.concurrent.ConcurrentLinkedQueue
import kotlin.random.Random
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class JamTest {
    private val db = Room.inMemoryDatabaseBuilder(ApplicationProvider.getApplicationContext(), LibraryDb::class.java)
        .allowMainThreadQueries().build()
    private val dao = db.library()

    @After fun close() = db.close()

    private class FakeSource : MixSource {
        val queries = ConcurrentLinkedQueue<String>()
        val seeds = ConcurrentLinkedQueue<String>()
        var radio: (String) -> List<Track> = { seed -> List(20) { Track("$seed-r$it", "t", "Новый $seed $it", 200) } }
        var lists: (String) -> List<RemotePlaylist> = { listOf(RemotePlaylist("pl:$it", it, "", null, 50)) }
        var tracks: (String) -> List<Track> = { id -> List(30) { Track("$id-$it", "t", "Автор $id $it", 200) } }
        override suspend fun radio(trackId: String) = radio.invoke(trackId.also(seeds::add))
        override suspend fun playlists(query: String) = lists(query.also(queries::add))
        override suspend fun playlistTracks(id: String) = tracks(id)
        override suspend fun onlyMusic(tracks: List<Track>, enough: Int) = tracks.filter { it.id !in videos }
        var videos = emptySet<String>()
    }

    private val source = FakeSource()
    private fun build(mood: Mood?, seed: Int = 1) = runBlocking { JamBuilder(dao, source, Random(seed)).build(mood) }

    private fun like(vararg tracks: Track) = runBlocking {
        dao.upsertTracks(tracks.toList())
        tracks.forEachIndexed { i, t -> dao.setLiked(t, true, i.toLong()) }
    }

    private val weeknd = Track("w1", "Blinding Lights", "The Weeknd, Ariana Grande", 200)
    private val miyagi = Track("m1", "Колибри", "Мияги & Эндшпиль", 217)

    @Test
    fun `jam without a mood grows from liked tracks`() {
        like(weeknd, miyagi)
        val jam = build(null)
        assertEquals(setOf("w1", "m1"), source.seeds.toSet())
        assertEquals(JamBuilder.SIZE, jam.size)
        assertTrue(jam.any { it.id == "w1" } && jam.any { it.id == "m1" })
        assertEquals(jam.size, jam.distinctBy { it.id }.size)
    }

    @Test
    fun `ordinary videos from the history are not a seed`() {
        like(weeknd, Track("v1", "Ironmouse Acting SUS to Connor", "VCubed", 182))
        source.videos = setOf("v1")
        val jam = build(null)
        assertEquals(setOf("w1"), source.seeds.toSet())
        assertTrue(jam.none { it.id == "v1" })
        build(Mood.SAD)
        assertTrue(source.queries.none { "VCubed" in it })
    }

    @Test
    fun `mood is searched for the user's artists in their language`() {
        like(weeknd, miyagi)
        val jam = build(Mood.SAD)
        assertTrue(source.queries.toString(), "The Weeknd sad" in source.queries && "Мияги грустные" in source.queries)
        // Две подборки по исполнителям и две общие, чтобы было и новое.
        assertEquals(4, source.queries.size)
        assertTrue(jam.isNotEmpty())
    }

    @Test
    fun `focus ignores artists and an empty library gets popular music`() {
        val popular = build(null)
        assertTrue(source.queries.toString(), source.queries.any { "популярные" in it })
        assertTrue(popular.isNotEmpty())
        source.queries.clear()
        like(weeknd)
        build(Mood.FOCUS)
        assertFalse(source.queries.any { "Weeknd" in it })
    }

    @Test
    fun `one artist does not take over the jam`() {
        like(weeknd)
        source.radio = { List(60) { i -> Track("x$i", "t", if (i % 2 == 0) "The Weeknd" else "Другой $i", 200) } }
        val byWeeknd = build(null).count { JamBuilder.primaryArtist(it.artist) == "The Weeknd" }
        assertEquals(JamBuilder.PER_ARTIST, byWeeknd)
    }

    @Test
    fun `a jam of one artist is still long enough`() {
        source.tracks = { id -> List(40) { Track("$id-$it", "t", "relaxdaily", 200) } }
        assertEquals(JamBuilder.MIN_SIZE, build(Mood.FOCUS).size)
    }

    @Test
    fun `a playlist of hour-long mixes is replaced by the next one`() {
        source.lists = { listOf("hours", "songs").map { id -> RemotePlaylist(id, it, "", null, 40) } }
        source.tracks = { id -> List(30) { Track("$id-$it", "t", "Автор $it", if (id == "hours") 3600 else 200) } }
        for (seed in 1..5) assertTrue(build(Mood.FOCUS, seed).size >= JamBuilder.MIN_SIZE)
    }

    @Test
    fun `jokes, karaoke and concert footage stay out`() {
        val junk = listOf(
            "Treat You Better (Karaoke Version)", "the hills but you're in the bathroom of a party", "Never Gonna Give You Up (Live at Rock Gala)",
            "nobody knows (slowed & reverb)", "Wicked Games - After Hours Til Dawn Tour", "Take Me/We Found Love (Mashup)",
            "Rick Astley interview 1989 part 4", "Never Gonna Give You Up Miami live",
        )
        val songs = listOf("Live Forever", "Tourniquet", "Nothing But Thieves", "Группа крови")
        source.tracks = { (junk + songs).mapIndexed { i, title -> Track("t$i", title, "Автор $i", 200) } }
        assertEquals(songs.toSet(), build(Mood.CALM).map { it.title }.toSet())
    }

    @Test
    fun `playlists named after the artist go first`() {
        like(weeknd)
        source.lists = { listOf(RemotePlaylist("other", "Sad mix", "", null, 40), RemotePlaylist("own", "the weeknd sad songs", "", null, 40)) }
        val opened = ConcurrentLinkedQueue<String>()
        val tracks = source.tracks
        source.tracks = { opened += it; tracks(it) }
        source.lists.let { lists -> source.lists = { q -> if ("Weeknd" in q) lists(q) else emptyList() } }
        build(Mood.SAD)
        assertEquals(listOf("own"), opened.toList())
    }

    @Test
    fun `long mixes and tiny playlists are skipped`() {
        source.lists = { listOf(RemotePlaylist("tiny", it, "", null, 2), RemotePlaylist("ok", it, "", null, 40)) }
        source.tracks = { id -> listOf(Track("$id-song", "t", "a", 200), Track("$id-hour", "1 hour mix", "b", 3600)) }
        assertEquals(listOf("ok-song"), build(Mood.CALM).map { it.id })
    }

    @Test
    fun `one failed request does not break the jam, all failed do`() {
        like(weeknd, miyagi)
        source.radio = { if (it == "w1") throw IOException("нет сети") else listOf(Track("ok", "t", "a", 200)) }
        assertTrue(build(null).any { it.id == "ok" })
        source.radio = { throw IOException("нет сети") }
        assertThrows(IOException::class.java) { build(null) }
        source.lists = { emptyList() }
        assertThrows(EmptyJamException::class.java) { build(Mood.PARTY) }
    }

    @Test
    fun `similar mode is on only while similar tracks are ahead`() {
        val state = PlayerState(queue = listOf(weeknd, miyagi), index = 0, similarIds = setOf("m1"))
        assertTrue(state.similarAhead)
        assertFalse(state.copy(index = 1).similarAhead)
        assertFalse(state.copy(similarIds = emptySet()).similarAhead)
    }

    @Test
    fun `text stays readable on any cover color`() {
        val text = Color(0xFFB9AC9B)
        for (hue in 0 until 360 step 10) for (value in listOf(0.3f, 0.7f, 1f)) {
            val cover = IntArray(576) { Color.hsv(hue.toFloat(), 0.9f, value).toArgb() }
            val back = backdrop(cover, text)!!
            val contrast = (text.luminance() + 0.05f) / (back.luminance() + 0.05f)
            assertTrue("оттенок $hue: контраст $contrast", contrast >= 4.5f)
        }
        assertNull(backdrop(IntArray(576) { Color.Gray.toArgb() }, text))
    }
}
