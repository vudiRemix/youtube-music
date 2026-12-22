package app.ohang.data.account

import app.ohang.data.db.Track
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

data class PlaylistRef(val id: String, val title: String, val thumbUrl: String?)

data class Account(val name: String, val photoUrl: String?)

/** Данные страницы youtube.com, нужные для запросов от имени пользователя. */
data class Session(
    val signedIn: Boolean,
    val clientVersion: String?,
    val visitorData: String?,
    val sessionIndex: String?,
    /** Канал бренда, если выбран не основной аккаунт. */
    val pageId: String?,
    val userSessionId: String?,
)

/**
 * Разбор ответов внутреннего API YouTube. Ищет знакомые узлы на любой глубине:
 * обёртки вокруг них YouTube меняет часто, сами узлы редко.
 */
object InnerTubeParser {
    private val duration = Regex("""^\d{1,2}(:\d{2}){1,2}$""")

    fun tracks(root: JsonElement): List<Track> {
        val modern = root.findAll("lockupViewModel")
            .filter { it.string("contentType") == "LOCKUP_CONTENT_TYPE_VIDEO" }
            .mapNotNull(::modernTrack)
        val legacy = root.findAll("playlistVideoRenderer").mapNotNull(::legacyTrack)
        return (modern + legacy).toList()
    }

    fun playlists(root: JsonElement): List<PlaylistRef> = root.findAll("lockupViewModel")
        .filter { it.string("contentType") == "LOCKUP_CONTENT_TYPE_PLAYLIST" }
        .mapNotNull { lockup ->
            PlaylistRef(
                id = lockup.string("contentId") ?: return@mapNotNull null,
                title = lockup.lockupTitle() ?: return@mapNotNull null,
                thumbUrl = lockup["contentImage"]?.largestImage(),
            )
        }
        .toList()

    /** Токен следующей страницы списка. Чипы-фильтры тоже содержат токены, их не берём. */
    fun continuation(root: JsonElement): String? =
        (root.findAll("continuationItemRenderer") + root.findAll("continuationItemViewModel"))
            .mapNotNull { it.findAll("continuationCommand").firstOrNull()?.string("token") }
            .firstOrNull()

    /** YouTube сообщает «плейлист не существует» кодом 200, поэтому ошибку ищем в теле. */
    fun error(root: JsonElement): String? = root.findAll("alertRenderer")
        .firstOrNull { it.string("type") == "ERROR" }
        ?.get("text")?.text()

    fun account(root: JsonElement): Account? = root.findAll("activeAccountHeaderRenderer").firstOrNull()?.let {
        Account(
            name = it["accountName"]?.text() ?: return null,
            photoUrl = it["accountPhoto"]?.largestImage(),
        )
    }

    fun session(html: String): Session {
        fun value(key: String) = Regex("\"$key\":\"([^\"]+)\"").find(html)?.groupValues?.get(1)
        return Session(
            signedIn = "\"LOGGED_IN\":true" in html,
            clientVersion = value("INNERTUBE_CLIENT_VERSION"),
            visitorData = value("VISITOR_DATA"),
            sessionIndex = value("SESSION_INDEX")
                ?: Regex("\"SESSION_INDEX\":(\\d+)").find(html)?.groupValues?.get(1),
            pageId = value("DELEGATED_SESSION_ID"),
            userSessionId = value("USER_SESSION_ID"),
        )
    }

    fun parseDuration(text: String): Long = text.split(':').fold(0L) { acc, part -> acc * 60 + part.toLong() }

    private fun modernTrack(lockup: JsonObject): Track? {
        val id = lockup.string("contentId") ?: return null
        val title = lockup.lockupTitle() ?: return null
        val length = lockup["contentImage"]?.findAll("thumbnailBadgeViewModel")
            ?.mapNotNull { it.string("text") }
            ?.firstOrNull(duration::matches)
        // Нет длительности: это трансляция или удалённое видео.
            ?: return null
        val artist = lockup["metadata"]?.findAll("contentMetadataViewModel")?.firstOrNull()
            ?.let { it["metadataRows"] as? JsonArray }
            ?.firstNotNullOfOrNull { row -> row.findAll("text").firstOrNull()?.string("content") }
        return track(id, title, artist, parseDuration(length))
    }

    private fun legacyTrack(video: JsonObject): Track? {
        val id = video.string("videoId") ?: return null
        val seconds = video.string("lengthSeconds")?.toLongOrNull() ?: return null
        return track(id, video["title"]?.text() ?: return null, video["shortBylineText"]?.text(), seconds)
    }

    private fun track(id: String, title: String, artist: String?, seconds: Long) =
        Track(id, title, artist.orEmpty().trim().removeSuffix(" - Topic"), seconds)

    private fun JsonObject.lockupTitle(): String? =
        this["metadata"]?.findAll("lockupMetadataViewModel")?.firstOrNull()
            ?.let { (it["title"] as? JsonObject)?.string("content") }

    private fun JsonElement.largestImage(): String? =
        (findArrays("sources") + findArrays("thumbnails")).flatten()
            .filterIsInstance<JsonObject>()
            .filter { it.string("url") != null }
            .maxByOrNull { it.string("width")?.toIntOrNull() ?: 0 }
            ?.string("url")

    /** `{"simpleText": "…"}` или `{"runs": [{"text": "…"}]}`. */
    private fun JsonElement.text(): String? {
        val node = this as? JsonObject ?: return null
        return node.string("simpleText")
            ?: (node["runs"] as? JsonArray)?.joinToString("") { (it as? JsonObject)?.string("text").orEmpty() }
    }
}

internal fun JsonObject.string(key: String): String? = (this[key] as? JsonPrimitive)?.contentOrNull

internal fun JsonElement.findAll(key: String): Sequence<JsonObject> = find(key).filterIsInstance<JsonObject>()

private fun JsonElement.findArrays(key: String): Sequence<JsonArray> = find(key).filterIsInstance<JsonArray>()

private fun JsonElement.find(key: String): Sequence<JsonElement> = sequence {
    when (val node = this@find) {
        is JsonObject -> for ((name, value) in node) {
            if (name == key) yield(value)
            yieldAll(value.find(key))
        }
        is JsonArray -> for (value in node) yieldAll(value.find(key))
        is JsonPrimitive -> Unit
    }
}
