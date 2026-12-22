package app.ohang

import app.ohang.data.account.InnerTubeParser
import app.ohang.data.account.SidAuth
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

fun fixture(name: String): String =
    checkNotNull(object {}.javaClass.getResource("/$name")) { name }.readText()

/** Файлы *_page.json: настоящие ответы YouTube от 22.12.2026, укороченные и без служебных полей. */
class AccountParsingTest {
    private fun json(name: String): JsonElement = Json.parseToJsonElement(fixture(name))

    @Test
    fun `reads tracks from a real playlist page`() {
        val tracks = InnerTubeParser.tracks(json("playlist_page.json"))
        assertEquals(listOf("Ddm7VUgw5Vw", "xvT1jH8B9AM", "aAkMkVFwAoo"), tracks.map { it.id })
        assertEquals("Mariah Carey - All I Want for Christmas Is You (Make My Wish Come True Edition)", tracks[2].title)
        assertEquals("Mariah Carey", tracks[2].artist)
        assertEquals(178, tracks[0].durationSec)
        assertNull(InnerTubeParser.error(json("playlist_page.json")))
    }

    @Test
    fun `reads playlists and picks the list token, not the filter chip token`() {
        val page = json("playlists_page.json")
        val playlists = InnerTubeParser.playlists(page)
        assertEquals(3, playlists.size)
        assertEquals("PLAXmquqAJW9xX1bsJc4xHqpRsydMpPYYg", playlists[0].id)
        assertTrue(playlists[0].title.startsWith("Tajikistan Songs 2026"))
        assertTrue(playlists[0].thumbUrl!!.startsWith("https://i.ytimg.com/vi/_N9TOc7qJdk/hq720.jpg"))
        assertEquals("NEXT_TOKEN", InnerTubeParser.continuation(page))
        assertTrue("плейлисты не должны попасть в треки", InnerTubeParser.tracks(page).isEmpty())
    }

    @Test
    fun `sees the error hidden in a 200 response`() {
        assertEquals("Плейлист не существует.", InnerTubeParser.error(json("no_playlist.json")))
    }

    @Test
    fun `reads the older playlist format`() {
        val page = Json.parseToJsonElement(
            """{"a":[{"playlistVideoRenderer":{"videoId":"abc","lengthSeconds":"65",
               "title":{"runs":[{"text":"Song"}]},"shortBylineText":{"runs":[{"text":"Artist - Topic"}]}}},
               {"playlistVideoRenderer":{"videoId":"gone","title":{"runs":[{"text":"[Deleted video]"}]}}}]}""",
        )
        val track = InnerTubeParser.tracks(page).single()
        assertEquals("abc" to "Artist", track.id to track.artist)
        assertEquals(65, track.durationSec)
    }

    @Test
    fun `reads the session from the page`() {
        val html = """ytcfg.set({"LOGGED_IN":true,"INNERTUBE_CLIENT_VERSION":"2.1","SESSION_INDEX":"1",
            "DELEGATED_SESSION_ID":"77","USER_SESSION_ID":"88","VISITOR_DATA":"vis"})"""
        val session = InnerTubeParser.session(html)
        assertTrue(session.signedIn)
        assertEquals(listOf("2.1", "1", "77", "88", "vis"), session.run { listOf(clientVersion, sessionIndex, pageId, userSessionId, visitorData) })
        assertFalse(InnerTubeParser.session(html.replace("true", "false")).signedIn)
    }

    @Test
    fun `signs requests like the site does`() {
        // Хэши посчитаны отдельно через hashlib.
        val origin = "https://www.youtube.com"
        val cookies = SidAuth.parseCookies("SAPISID=SID/abc; HSID=1; __Secure-3PAPISID=SID/abc")
        assertEquals(
            "SAPISIDHASH 1700000000_b02b0fc52a71c1f97dd62e45c31bb9d0550916fe " +
                "SAPISID3PHASH 1700000000_b02b0fc52a71c1f97dd62e45c31bb9d0550916fe",
            SidAuth.header(cookies, origin, 1_700_000_000),
        )
        assertTrue(
            SidAuth.header(cookies, origin, 1_700_000_000, "100200300")!!
                .startsWith("SAPISIDHASH 1700000000_037b45de04eaa8fbd666be77a9f02387b620e7c1_u"),
        )
        assertNull(SidAuth.header(SidAuth.parseCookies("HSID=1"), origin, 1))
        assertFalse(SidAuth.isSignedIn(SidAuth.parseCookies(null)))
    }
}
