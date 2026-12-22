package app.ohang

import android.net.Uri
import androidx.media3.common.C
import androidx.media3.datasource.ByteArrayDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.test.core.app.ApplicationProvider
import app.ohang.data.db.Track
import app.ohang.data.youtube.BlockedException
import app.ohang.data.youtube.TrackUnavailableException
import app.ohang.data.youtube.toYouTubeException
import app.ohang.data.youtube.userMessage
import app.ohang.playback.ChunkedDataSource
import app.ohang.playback.QueueStore
import app.ohang.playback.TrackUri
import app.ohang.playback.isSimilar
import app.ohang.playback.toMediaItem
import app.ohang.playback.toTrack
import app.ohang.ui.components.formatTime
import app.ohang.ui.components.tracksCount
import java.io.File
import java.io.IOException
import kotlin.random.Random
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.schabi.newpipe.extractor.exceptions.ContentNotAvailableException
import org.schabi.newpipe.extractor.exceptions.SignInConfirmNotBotException

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = android.app.Application::class)
class PlaybackPartsTest {
    private val content = Random(2).nextBytes(10_000)

    private class Recording(private val inner: DataSource, private val opened: MutableList<LongRange>) : DataSource by inner {
        override fun open(dataSpec: DataSpec): Long {
            opened += dataSpec.position until dataSpec.position + dataSpec.length
            return inner.open(dataSpec)
        }
    }

    private fun DataSource.readAll(): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        val buffer = ByteArray(777)
        while (true) {
            val n = read(buffer, 0, buffer.size)
            if (n == C.RESULT_END_OF_INPUT) return out.toByteArray()
            out.write(buffer, 0, n)
        }
    }

    @Test
    fun `reads in chunks without losing bytes`() {
        val opened = mutableListOf<LongRange>()
        val source = ChunkedDataSource(Recording(ByteArrayDataSource(content), opened), 4096)
        val spec = DataSpec.Builder().setUri("https://host/v?clen=${content.size}").setPosition(1000).build()
        assertEquals(9000, source.open(spec))
        assertArrayEquals(content.copyOfRange(1000, content.size), source.readAll())
        source.close()
        assertEquals(listOf(1000L until 5096L, 5096L until 9192L, 9192L until 10000L), opened)
    }

    @Test
    fun `keeps case-sensitive video ids in links`() {
        assertEquals("aB-_9Zz", TrackUri.trackId(TrackUri.of("aB-_9Zz")))
        assertNull(TrackUri.trackId(Uri.parse("file:///x/aB")))
    }

    @Test
    fun `track survives the trip through the player and the disk`() {
        val track = Track("id", "Суруд", "Ҳунарманд", 200, "https://lh3.googleusercontent.com/x=w120-h120-l90-rj")
        assertEquals(track, track.toMediaItem().toTrack())
        assertEquals("https://lh3.googleusercontent.com/x=w720-h720-l90-rj", track.artwork)

        val context = ApplicationProvider.getApplicationContext<android.app.Application>()
        val store = QueueStore(context)
        assertNull(store.load())
        store.save(QueueStore.Snapshot(listOf(track), 0, 5000))
        assertEquals(QueueStore.Snapshot(listOf(track), 0, 5000), store.load())
        val withSimilar = QueueStore.Snapshot(listOf(track, track.copy(id = "похожий")), 0, 5000, setOf("похожий"))
        store.save(withSimilar)
        assertEquals(withSimilar, store.load())
        assertEquals(listOf(false, true), withSimilar.mediaItems().map { it.isSimilar })
        // Очередь, сохранённая версией 1.0.0: пометки о похожих в ней нет.
        File(context.filesDir, "queue.json")
            .writeText("""{"items":[{"id":"id","title":"t","artist":"a","duration":1,"thumb":null}],"index":0,"positionMs":7}""")
        assertEquals(emptySet<String>(), store.load()!!.similarIds)
        File(context.filesDir, "queue.json").writeText("мусор")
        assertNull(store.load())
    }

    @Test
    fun `explains failures in plain words`() {
        assertTrue(SignInConfirmNotBotException("x").toYouTubeException() is BlockedException)
        assertTrue(ContentNotAvailableException("x").toYouTubeException() is TrackUnavailableException)
        assertEquals("Трек недоступен на YouTube", RuntimeException(ContentNotAvailableException("x").toYouTubeException()).userMessage())
        assertEquals("Нет связи с YouTube. Проверьте интернет", IOException("reset").userMessage())
    }

    @Test
    fun `formats time and counts`() {
        assertEquals(listOf("", "0:05", "3:20", "1:01:01"), listOf(0L, 5, 200, 3661).map(::formatTime))
        assertEquals(listOf("1 трек", "3 трека", "5 треков", "11 треков", "21 трек"), listOf(1, 3, 5, 11, 21).map(::tracksCount))
    }
}
