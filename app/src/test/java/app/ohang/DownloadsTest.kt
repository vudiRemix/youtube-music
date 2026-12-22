package app.ohang

import androidx.room.Room
import androidx.test.core.app.ApplicationProvider
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.LibraryDb
import app.ohang.data.db.Track
import app.ohang.data.download.Downloads
import app.ohang.data.download.HttpStatusException
import app.ohang.data.youtube.ResolvedStream
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.random.Random
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import okhttp3.OkHttpClient
import okio.Buffer
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class DownloadsTest {
    private val context = ApplicationProvider.getApplicationContext<android.app.Application>()
    private val db = Room.inMemoryDatabaseBuilder(context, LibraryDb::class.java).allowMainThreadQueries().build()
    private val dao = db.library()
    private val downloads = Downloads(context, dao, OkHttpClient())
    private val server = MockWebServer()
    private val content = Random(1).nextBytes(2_500_000)
    private val ranges = CopyOnWriteArrayList<String>()
    private var failFrom = Int.MAX_VALUE
    private var onRequest: () -> Unit = {}
    private val track = Track("id1", "Song", "Artist", 100)

    @Before
    fun setUp() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val range = request.headers["Range"]!!.removePrefix("bytes=")
                ranges += range
                onRequest()
                val (from, to) = range.split('-').map(String::toInt)
                if (from >= failFrom) return MockResponse.Builder().code(403).build()
                val end = minOf(to, content.lastIndex)
                return MockResponse.Builder().code(206)
                    .addHeader("Content-Range", "bytes $from-$end/${content.size}")
                    .body(Buffer().write(content, from, end - from + 1)).build()
            }
        }
        server.start()
        runBlocking { downloads.enqueue(listOf(track)) }
    }

    @After
    fun tearDown() {
        server.close()
        db.close()
        File(context.filesDir, "music").deleteRecursively()
    }

    private fun stream(length: Long = content.size.toLong(), itag: Int = 140) =
        ResolvedStream(server.url("/a").toString(), itag, "m4a", length)

    @Test
    fun `downloads the whole file in pieces`() = runBlocking {
        val name = downloads.fetch("id1", stream())!!
        assertEquals("id1.m4a", name)
        assertArrayEquals(content, downloads.file(name).readBytes())
        assertEquals(3, ranges.size)
        dao.setStatus("id1", DownloadStatus.DONE, name)
        assertEquals(downloads.file(name), downloads.localFileBlocking("id1"))
    }

    @Test
    fun `learns the size from the server when the link does not say`() = runBlocking {
        assertArrayEquals(content, downloads.file(downloads.fetch("id1", stream(length = -1))!!).readBytes())
    }

    @Test
    fun `resumes after a failure instead of starting over`() = runBlocking {
        failFrom = 1 shl 20
        assertEquals(403, assertThrows(HttpStatusException::class.java) { runBlocking { downloads.fetch("id1", stream()) } }.code)
        assertNull("недокачанный файл не выдаётся за готовый", downloads.localFileBlocking("id1"))
        failFrom = Int.MAX_VALUE
        ranges.clear()
        val name = downloads.fetch("id1", stream())!!
        assertEquals("1048576-2097151", ranges.first())
        assertArrayEquals(content, downloads.file(name).readBytes())
    }

    @Test
    fun `starts over when the format changed`() = runBlocking {
        failFrom = 1 shl 20
        runCatching { downloads.fetch("id1", stream()) }
        failFrom = Int.MAX_VALUE
        ranges.clear()
        downloads.fetch("id1", stream(itag = 251))
        assertEquals("0-1048575", ranges.first())
    }

    @Test
    fun `stops and cleans up when removed midway`() = runBlocking {
        onRequest = { if (ranges.size == 2) runBlocking { downloads.remove("id1") } }
        assertNull(downloads.fetch("id1", stream()))
        assertEquals(2, ranges.size)
        assertTrue(File(context.filesDir, "music").listFiles()!!.isEmpty())
    }

    @Test
    fun `does not queue a finished track again`() = runBlocking {
        dao.setStatus("id1", DownloadStatus.DONE, "id1.m4a")
        downloads.enqueue(listOf(track))
        assertEquals(DownloadStatus.DONE, dao.download("id1")!!.status)
        downloads.remove("id1")
        assertNull(dao.download("id1"))
        assertFalse(downloads.file("id1.m4a").exists())
    }
}
