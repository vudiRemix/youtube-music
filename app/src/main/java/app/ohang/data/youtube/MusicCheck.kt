package app.ohang.data.youtube

import app.ohang.data.db.Track
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

/**
 * Отличает музыку от обычных видео. В миксах и подборках YouTube они лежат вперемешку,
 * а YouTube Music помечает тип каждого ролика и отвечает сразу на весь список.
 */
class MusicCheck(
    private val http: OkHttpClient,
    private val origin: String = "https://music.youtube.com",
) {
    private enum class Kind { MUSIC, UPLOAD, PODCAST }

    private val kinds = ConcurrentHashMap<String, Kind>()
    private val artists: MutableSet<String> = ConcurrentHashMap.newKeySet()

    /** Канал сам говорит, что это музыка («Исполнитель - Topic», VEVO). */
    fun markMusic(trackId: String) {
        kinds[trackId] = Kind.MUSIC
    }

    /**
     * Только музыка, в исходном порядке. Официальные записи проходят всегда. Ролики обычных пользователей
     * («Кино - Перемен» с фанатского канала) берём, если они похожи на песню, а официальных меньше [enough].
     */
    suspend fun only(tracks: List<Track>, enough: Int = ENOUGH): List<Track> {
        val answered = try {
            load(tracks.map { it.id }.filterNot(kinds::containsKey).distinct())
            true
        } catch (_: IOException) {
            false // Без ответа остаются признаки в названии: лишнего видео лучше не добавить.
        }
        val music = tracks.filter { kinds[it.id] == Kind.MUSIC }
        music.forEach { artists += normalize(it.artist) }
        if (music.size >= enough) return music
        return tracks.filter {
            when (kinds[it.id]) {
                Kind.MUSIC -> true
                Kind.PODCAST -> false
                else -> looksLikeSong(it, anyArtist = !answered)
            }
        }
    }

    private suspend fun load(ids: List<String>) {
        for (batch in ids.chunked(BATCH)) {
            val body = buildJsonObject {
                putJsonObject("context") {
                    putJsonObject("client") {
                        put("clientName", "WEB_REMIX")
                        put("clientVersion", CLIENT_VERSION)
                        put("hl", "ru")
                        put("gl", YouTubeSource.REGION)
                    }
                }
                putJsonArray("videoIds") { batch.forEach { add(it) } }
            }
            val request = Request.Builder().url("$origin/youtubei/v1/music/get_queue?prettyPrint=false")
                .header("User-Agent", DESKTOP_USER_AGENT).header("Origin", origin)
                .post(body.toString().toRequestBody("application/json".toMediaType())).build()
            runInterruptible(Dispatchers.IO) {
                http.newCall(request).execute().use { response ->
                    if (!response.isSuccessful) throw IOException("HTTP ${response.code}")
                    val json = try {
                        Json.parseToJsonElement(response.body.string())
                    } catch (e: IllegalArgumentException) {
                        throw IOException(e)
                    }
                    collect(json, null)
                }
            }
        }
    }

    private fun collect(element: JsonElement, videoId: String?) {
        when (element) {
            is JsonArray -> element.forEach { collect(it, videoId) }
            is JsonObject -> {
                val id = element["playlistPanelVideoRenderer"]?.let { ((it as? JsonObject)?.get("videoId") as? JsonPrimitive)?.contentOrNull } ?: videoId
                val type = (element["musicVideoType"] as? JsonPrimitive)?.contentOrNull
                if (type != null && id != null) kinds[id] = when (type) {
                    "MUSIC_VIDEO_TYPE_ATV", "MUSIC_VIDEO_TYPE_OMV", "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC" -> Kind.MUSIC
                    "MUSIC_VIDEO_TYPE_PODCAST_EPISODE" -> Kind.PODCAST
                    else -> Kind.UPLOAD
                }
                element.values.forEach { collect(it, id) }
            }
            else -> Unit
        }
    }

    /** [anyArtist]: проверить исполнителя не по чему, верим названию вида «Исполнитель - Песня». */
    private fun looksLikeSong(track: Track, anyArtist: Boolean): Boolean {
        if (track.durationSec !in 60..600 || NOT_MUSIC.containsMatchIn(track.title)) return false
        if (SONG_WORDS.containsMatchIn(track.title)) return true
        val (left, right) = DASH.find(track.title)?.destructured ?: return false
        if (listOf(left, right).any { it.trim().split(' ').size > 5 || it.any { c -> c in "?!:" } }) return false
        val name = normalize(left)
        return anyArtist || name.length >= 3 && (artists + normalize(track.artist)).any { it.length >= 3 && (" $it " in " $name " || " $name " in " $it ") }
    }

    companion object {
        const val ENOUGH = 10
        private const val BATCH = 100
        private const val CLIENT_VERSION = "1.20261201.01.00"

        private val DASH = Regex("^(.+?) [-–—―|] (.+)$")
        private val SONG_WORDS = Regex(
            "official (music |lyrics? |hd )?(video|audio)|music video|lyrics?\\b|\\bm/?v\\b|премьера (клипа|песни|трека)|\\bремикс|\\bremix\\b|\\bкавер|\\bcover\\b|\\bprod\\.|текст песни",
            RegexOption.IGNORE_CASE,
        )
        /** Что люди кладут в подборки вместе с песнями: караоке, мэшапы, съёмки из зала, шутки. */
        val NOT_A_SONG = Regex(
            "karaoke|караоке|interview|интервью|mashup|мэшап|reaction|реакция|prank|пранк|tutorial|slowed|sped up|nightcore|8d audio|" +
                "trailer|трейлер|full album|\\bbut (it'?s|you'?re|make it)\\b|\\(live|\\[live|\\blive (at|in|from|on|version|performance)\\b|\\blive$|\\btour\\b",
            RegexOption.IGNORE_CASE,
        )
        /** Для чужих загрузок строже: сборники, обзоры, игры и разговоры. */
        private val NOT_MUSIC = Regex(
            NOT_A_SONG.pattern + "|podcast|подкаст|gameplay|геймплей|let'?s play|летсплей|minecraft|майнкрафт|обзор|\\breview|\\bvlog|влог|" +
                "\\bвыпуск|\\bсерия|\\bepisode|эпизод|\\bстрим|\\bmoments?\\b|моменты|how to|unboxing|распаковка|новости|\\bfunny|смешн|" +
                "сборник|лучшие песни|хиты|greatest hits|playlist|плейлист|\\bhours?\\b",
            RegexOption.IGNORE_CASE,
        )

        private fun normalize(name: String) = name.lowercase().map { if (it.isLetterOrDigit()) it else ' ' }.joinToString("").split(' ').filter { it.isNotEmpty() }.joinToString(" ")
    }
}
