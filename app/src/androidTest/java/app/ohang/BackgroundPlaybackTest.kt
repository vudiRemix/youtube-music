package app.ohang

import android.accessibilityservice.AccessibilityService
import android.app.ActivityManager
import android.content.Intent
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.ohang.data.db.Download
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.Track
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.sin
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** На телефоне или эмуляторе: скачанная музыка играет без сети, в фоне и при выключенном экране. */
@RunWith(AndroidJUnit4::class)
class BackgroundPlaybackTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val graph = context.graph

    private fun tone(file: File, seconds: Int, hz: Double) {
        val rate = 8000
        val data = ByteBuffer.allocate(44 + rate * seconds * 2).order(ByteOrder.LITTLE_ENDIAN)
        data.put("RIFF".toByteArray()).putInt(36 + rate * seconds * 2).put("WAVEfmt ".toByteArray())
            .putInt(16).putShort(1).putShort(1).putInt(rate).putInt(rate * 2).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(rate * seconds * 2)
        val second = ByteBuffer.allocate(rate * 2).order(ByteOrder.LITTLE_ENDIAN)
        repeat(rate) { second.putShort((sin(2 * PI * hz * it / rate) * 8000).toInt().toShort()) }
        repeat(seconds) { data.put(second.array()) }
        file.parentFile!!.mkdirs()
        file.writeBytes(data.array())
    }

    private fun waitFor(what: String, timeoutMs: Long = 180_000, condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        while (SystemClock.elapsedRealtime() < deadline) {
            if (onMain(condition)) return
            Thread.sleep(200)
        }
        throw AssertionError("Не дождались: $what. Состояние: ${graph.player.state.value}")
    }

    /** На эмуляторе без аппаратного ускорения первый кадр рисуется десятки секунд. */
    private fun waitUntilScreenIsDrawn() {
        val deadline = SystemClock.elapsedRealtime() + 180_000
        var quick = 0
        while (quick < 3 && SystemClock.elapsedRealtime() < deadline) {
            Thread.sleep(300)
            val start = SystemClock.elapsedRealtime()
            onMain { }
            quick = if (SystemClock.elapsedRealtime() - start < 2_000) quick + 1 else 0
        }
    }

    private fun <T> onMain(block: () -> T): T {
        var result: T? = null
        instrumentation.runOnMainSync { result = block() }
        @Suppress("UNCHECKED_CAST")
        return result as T
    }

    @Suppress("DEPRECATION")
    private fun serviceInForeground() = context.getSystemService(ActivityManager::class.java)
        .getRunningServices(50).any { it.service.className.endsWith("PlaybackService") && it.foreground }

    @Test
    fun playsDownloadedMusicInBackground() {
        val tracks = listOf(Track("testA", "Тон А", "Тест", 600), Track("testB", "Тон Б", "Тест", 600))
        runBlocking {
            graph.settings.setAutoplay(false)
            graph.dao.upsertTracks(tracks)
            tracks.forEachIndexed { i, track ->
                tone(graph.downloads.file("${track.id}.wav"), 600, 440.0 + 220 * i)
                graph.dao.upsertDownloads(listOf(Download(track.id, DownloadStatus.DONE, "${track.id}.wav", createdAt = i.toLong())))
            }
        }
        context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        waitUntilScreenIsDrawn()
        graph.player.play(tracks)
        waitFor("начало воспроизведения") { graph.player.state.value.playing && graph.player.positionMs > 500 }

        waitUntilScreenIsDrawn()

        // Приложение свёрнуто, экран выключен.
        instrumentation.uiAutomation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_HOME)
        instrumentation.uiAutomation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_LOCK_SCREEN)
        Thread.sleep(3000)
        val before = onMain { graph.player.positionMs }
        Thread.sleep(5000)
        val played = onMain { graph.player.positionMs } - before
        assertTrue("в фоне проиграно $played мс из 5000", played > 2500)
        assertTrue("сервис должен быть foreground", serviceInForeground())

        // Переключение из фона, затем пауза.
        graph.player.next()
        waitFor("второй трек") { graph.player.state.value.current?.id == "testB" && graph.player.positionMs > 200 }
        graph.player.toggle()
        waitFor("пауза") { !graph.player.state.value.playing }
        waitFor("очередь на диске", 60_000) { graph.queueStore.load()?.index == 1 }
        assertEquals(tracks, graph.queueStore.load()!!.tracks)

        // Режим похожих: встают сразу за текущим, по выключению уходят, своя очередь цела.
        graph.player.jumpTo(0)
        waitFor("снова первый трек") { graph.player.state.value.current?.id == "testA" }
        val similar = listOf(Track("simC", "Похожий", "Тест", 60), tracks[1])
        assertEquals("то, что уже в очереди, второй раз не добавляется", 1, runBlocking { graph.player.insertSimilar(similar) })
        waitFor("похожий в очереди") { graph.player.state.value.queue.map { it.id } == listOf("testA", "simC", "testB") }
        assertTrue(onMain { graph.player.state.value.similarAhead })
        waitFor("пометка на диске", 60_000) { graph.queueStore.load()?.similarIds == setOf("simC") }
        graph.player.dropSimilar()
        waitFor("похожие убраны") { graph.player.state.value.queue.map { it.id } == listOf("testA", "testB") }
        assertTrue(onMain { !graph.player.state.value.similarAhead })

        // Нескачанный трек без сети: остановка с возможностью продолжить, а не падение.
        graph.player.play(listOf(Track("dQw4w9WgXcQ", "Нет в телефоне", "Тест", 60), tracks[0]))
        waitFor("остановка на недоступном треке") { !graph.player.state.value.playing }
        assertEquals("dQw4w9WgXcQ", graph.player.state.value.current?.id)
        graph.player.next()
        waitFor("следующий трек после ошибки") { graph.player.state.value.current?.id == "testA" && graph.player.positionMs > 200 }
        graph.player.toggle()
    }
}
