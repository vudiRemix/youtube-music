package app.ohang

import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import app.ohang.data.account.CookieStore
import app.ohang.data.account.InnerTube
import app.ohang.data.account.SignedOutException
import app.ohang.data.db.LibraryDb
import app.ohang.data.db.OpType
import app.ohang.data.db.PendingOp
import app.ohang.data.db.Playlist
import app.ohang.data.db.Track
import app.ohang.data.sync.LibrarySync
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.OkHttpClient
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Поддельный YouTube: отдаёт списки из [lists] и запоминает, что ему прислали. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class LibrarySyncTest {
    private val db = Room.inMemoryDatabaseBuilder(ApplicationProvider.getApplicationContext(), LibraryDb::class.java)
        .allowMainThreadQueries().build()
    private val dao = db.library()
    private val server = MockWebServer()
    private val lists = mutableMapOf<String, MockResponse>()
    private val writes = CopyOnWriteArrayList<String>()
    private var writeCode = 200
    private var rejected: String? = null
    private var signedIn = true
    private var lastError: String? = null

    private val cookies = object : CookieStore {
        val saved = CopyOnWriteArrayList<String>()
        override fun read(url: String) = "SAPISID=x"
        override fun write(url: String, setCookie: List<String>) { saved += setCookie }
        override fun clear() = Unit
    }
    private lateinit var sync: LibrarySync

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.url.encodedPath
                if (path == "/") {
                    return MockResponse.Builder().addHeader("Set-Cookie", "SIDCC=new")
                        .body("""{"LOGGED_IN":$signedIn,"INNERTUBE_CLIENT_VERSION":"2.1"}""").build()
                }
                val body = Json.parseToJsonElement(request.body!!.utf8()).jsonObject
                if (path.endsWith("/browse")) {
                    val key = (body["browseId"] ?: body["continuation"]).toString().trim('"')
                    return lists[key] ?: ok(fixture("no_playlist.json"))
                }
                writes += path.substringAfter("/v1/") + " " + JsonObject(body - "context")
                if (rejected != null && rejected!! in body.toString()) return MockResponse.Builder().code(400).build()
                if (writeCode != 200) return MockResponse.Builder().code(writeCode).build()
                return ok(if (path.endsWith("playlist/create")) """{"playlistId":"PLnew"}""" else "{}")
            }
        }
        // Обычный аккаунт без плейлистов; лайки каждый тест задаёт сам.
        lists["FEplaylist_aggregation"] = page(emptyList())
        server.start()
        val origin = server.url("/").toString().removeSuffix("/")
        val api = InnerTube(OkHttpClient(), cookies, origin)
        sync = LibrarySync(api, dao, now = { 1_000_000 }) { _, error -> lastError = error }
    }

    @After
    fun tearDown() {
        server.close()
        db.close()
    }

    private fun ok(body: String) = MockResponse.Builder().body(body).build()

    private fun video(id: String) = """{"lockupViewModel":{"contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentId":"$id",
        "contentImage":{"thumbnailBadgeViewModel":{"text":"3:00"}},
        "metadata":{"lockupMetadataViewModel":{"title":{"content":"Song $id"}}}}}"""

    private fun playlistCard(id: String) = """{"lockupViewModel":{"contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST","contentId":"$id",
        "metadata":{"lockupMetadataViewModel":{"title":{"content":"List $id"}}}}}"""

    private fun page(items: List<String>, next: String? = null): MockResponse {
        val more = next?.let { """{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"$it"}}}}""" }
        return ok("""{"contents":[${(items + listOfNotNull(more)).joinToString(",")}]}""")
    }

    private fun track(id: String) = Track(id, "Song $id", "", 180)
    private suspend fun liked() = dao.likedTracks().first().map { it.id }

    @Test
    fun `takes likes with all pages in YouTube order`() = runBlocking {
        lists["VLLM"] = page(listOf(video("a"), video("b")), next = "P2")
        lists["P2"] = page(listOf(video("c")))
        sync.run()
        assertEquals(listOf("a", "b", "c"), liked())
        assertNull(lastError)
        assertTrue("обновлённые cookies сохраняются", "SIDCC=new" in cookies.saved)
    }

    @Test
    fun `falls back to liked videos when there is no liked music`() = runBlocking {
        lists["VLLL"] = page(listOf(video("a")))
        sync.run()
        assertEquals(listOf("a"), liked())
    }

    @Test
    fun `sends likes made in the app and keeps them while YouTube lags`() = runBlocking {
        lists["VLLM"] = page(listOf(video("old"), video("dropped")))
        dao.setLiked(track("new"), true, 2_000_000)
        dao.setLiked(track("dropped"), false, 2_000_000)
        sync.run()
        assertEquals(listOf("""like/like {"target":{"videoId":"new"}}""", """like/removelike {"target":{"videoId":"dropped"}}"""), writes)
        assertEquals(listOf("new", "old"), liked())
        assertTrue(dao.pendingOps().isEmpty())
    }

    @Test
    fun `removes a like only when YouTube really has none`() = runBlocking {
        lists["VLLM"] = page(listOf(video("song")))
        lists["VLLL"] = page(listOf(video("song"), video("clip")))
        listOf("song", "clip", "unliked").forEach { dao.setLiked(track(it), true, 1) }
        dao.pendingOps().forEach { dao.deleteOp(it.id) }
        sync.run()
        assertEquals(setOf("song", "clip"), liked().toSet())
    }

    @Test
    fun `never wipes the library on an error or an empty answer`() = runBlocking {
        dao.setLiked(track("a"), true, 1)
        dao.pendingOps().forEach { dao.deleteOp(it.id) }
        dao.replacePlaylist(Playlist("PL1", "Mine"), listOf(track("a")))

        // YouTube на всё отвечает «плейлист не существует».
        lists.clear()
        assertThrows(IOException::class.java) { runBlocking { sync.run() } }
        assertEquals("Плейлист не существует.", lastError)
        // YouTube сменил формат: ответ есть, но ничего знакомого в нём нет.
        listOf("VLLM", "VLLL", "FEplaylist_aggregation", "VLPL1").forEach { lists[it] = ok("""{"contents":[]}""") }
        sync.run()
        // Список плейлистов есть, а содержимое пустое.
        lists["FEplaylist_aggregation"] = page(listOf(playlistCard("PL1")))
        sync.run()

        assertEquals(listOf("a"), liked())
        assertEquals(listOf("a"), dao.playlistTrackIds("PL1"))
    }

    @Test
    fun `does not drop likes when the second page fails`() = runBlocking {
        listOf("a", "z").forEach { dao.setLiked(track(it), true, 1) }
        dao.pendingOps().forEach { dao.deleteOp(it.id) }
        lists["VLLM"] = page(listOf(video("a")), next = "P2")
        lists["VLLL"] = page(listOf(video("a")), next = "P2")
        lists["P2"] = MockResponse.Builder().code(500).build()
        assertThrows(IOException::class.java) { runBlocking { sync.run() } }
        assertEquals(setOf("a", "z"), liked().toSet())
    }

    @Test
    fun `mirrors playlists and forgets deleted ones`() = runBlocking {
        lists["VLLM"] = page(listOf(video("a")))
        lists["FEplaylist_aggregation"] = page(listOf(playlistCard("LL"), playlistCard("PL1")))
        lists["VLPL1"] = page(listOf(video("x"), video("y")))
        dao.replacePlaylist(Playlist("PLgone", "Gone"), listOf(track("x")))
        dao.replacePlaylist(Playlist("local:1", "Draft"), listOf(track("x")))
        sync.run()
        assertEquals(setOf("PL1", "local:1"), dao.playlistIds().toSet())
        assertEquals(listOf("x", "y"), dao.playlistTrackIds("PL1"))
        assertEquals(2, dao.playlist("PL1")!!.trackCount)
    }

    @Test
    fun `creates a local playlist on YouTube exactly once`() = runBlocking {
        lists["VLLM"] = page(listOf(video("a")))
        lists["FEplaylist_aggregation"] = page(listOf(playlistCard("PL1")))
        lists["VLPL1"] = page(listOf(video("x")))
        dao.replacePlaylist(Playlist("local:1", "Road"), listOf(track("x"), track("y")))
        dao.addOp(PendingOp(type = OpType.CREATE, playlistId = "local:1"))
        sync.run()
        sync.run()
        assertEquals(1, writes.count { it.startsWith("playlist/create") })
        // Оба трека одним запросом.
        val actions = listOf("x", "y").joinToString(",") { """{"action":"ACTION_ADD_VIDEO","addedVideoId":"$it"}""" }
        assertEquals(
            listOf("""browse/edit_playlist {"playlistId":"PLnew","actions":[$actions]}"""),
            writes.filter { it.startsWith("browse/edit") },
        )
        assertTrue(dao.pendingOps().isEmpty())
    }

    @Test
    fun `drops an impossible edit but keeps the rest for later on a server error`() = runBlocking {
        lists["VLLM"] = page(listOf(video("a")))
        dao.setLiked(track("deleted"), true, 1)
        writeCode = 404
        runCatching { sync.run() }
        assertTrue(dao.pendingOps().isEmpty())

        dao.setLiked(track("ok"), true, 1)
        writeCode = 503
        assertThrows(IOException::class.java) { runBlocking { sync.run() } }
        assertEquals(1, dao.pendingOps().size)
        assertTrue("ok" in liked())
    }

    @Test
    fun `one deleted video does not block the rest of the batch`() = runBlocking {
        rejected = "gone"
        listOf("x", "gone", "y").forEach { dao.addOp(PendingOp(type = OpType.ADD, trackId = it, playlistId = "PL1")) }
        sync.pushOnly()
        assertEquals(4, writes.size)
        assertTrue(dao.pendingOps().isEmpty())
        assertNull(lastError)
    }

    @Test
    fun `reports an expired session`() = runBlocking {
        signedIn = false
        assertThrows(SignedOutException::class.java) { runBlocking { sync.run() } }
        assertEquals("Вход в аккаунт истёк. Войдите снова", lastError)
    }
}
