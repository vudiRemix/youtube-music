package app.ohang

import app.ohang.data.db.Track
import app.ohang.data.youtube.MusicCheck
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class MusicCheckTest {
    private val server = MockWebServer()
    private val check by lazy { MusicCheck(OkHttpClient(), server.url("/").toString().removeSuffix("/")) }

    @Before fun start() = server.start()
    @After fun stop() = server.close()

    private fun answer(vararg types: Pair<String, String>) = server.enqueue(
        MockResponse(
            body = types.joinToString(",", """{"queueDatas":[""", "]}") { (id, type) ->
                """{"content":{"playlistPanelVideoRenderer":{"videoId":"$id","navigationEndpoint":{"watchEndpoint":{"configs":{"musicVideoType":"MUSIC_VIDEO_TYPE_$type"}}}}}}"""
            },
        ),
    )

    private fun track(id: String, title: String, artist: String, sec: Long = 200) = Track(id, title, artist, sec)
    private fun only(tracks: List<Track>, enough: Int = MusicCheck.ENOUGH) = runBlocking { check.only(tracks, enough) }.map { it.id }

    private val talk = track("talk", "Ironmouse Acting SUS to Connor", "VCubed")
    private val laptop = track("laptop", "Ноутбук с ВОДЯНКОЙ — гениально или бред", "Не шарю!")
    private val fan = track("fan", "Кино - Перемен", "Hardigun")
    private val official = track("off", "Группа крови", "Группа КИНО")

    @Test
    fun `fan uploads fill a short list, talk does not`() {
        answer("talk" to "UGC", "laptop" to "UGC", "fan" to "UGC", "off" to "ATV", "pod" to "PODCAST_EPISODE")
        assertEquals(listOf("fan", "off"), only(listOf(talk, laptop, fan, official, track("pod", "Лофи (official audio)", "Подкаст"))))
    }

    @Test
    fun `official recordings are enough on their own`() {
        answer("fan" to "UGC", *Array(12) { "m$it" to "OMV" })
        assertEquals(List(12) { "m$it" }, only(listOf(fan) + List(12) { track("m$it", "t", "Кино") }))
    }

    @Test
    fun `each video is asked about once`() {
        answer("off" to "ATV", "talk" to "UGC")
        repeat(2) { assertEquals(listOf("off"), only(listOf(official, talk))) }
        assertEquals(1, server.requestCount)
    }

    @Test
    fun `without an answer titles decide`() {
        server.enqueue(MockResponse(code = 400))
        assertEquals(listOf("fan"), only(listOf(talk, fan, track("mix", "1 HOUR MIX - Phonk", "NTL Funk"))))
        check.markMusic("off")
        server.enqueue(MockResponse(code = 400))
        assertTrue("off" in only(listOf(official, talk)))
    }
}
