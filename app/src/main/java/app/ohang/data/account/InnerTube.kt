package app.ohang.data.account

import app.ohang.data.db.Track
import app.ohang.data.youtube.DESKTOP_USER_AGENT
import app.ohang.data.youtube.UserFacingException
import app.ohang.data.youtube.YouTubeSource
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

/** Вход истёк или не выполнен. */
class SignedOutException : UserFacingException("Вход в аккаунт истёк. Войдите снова")

/** YouTube ответил, но не тем, что можно показать как список. */
class AccountApiException(message: String, val code: Int = 200, cause: Throwable? = null) :
    UserFacingException(message, cause)

/** Запросы к youtube.com от имени вошедшего пользователя: библиотека, лайки, плейлисты. */
class InnerTube(
    private val http: OkHttpClient,
    private val cookies: CookieStore,
    private val origin: String = "https://www.youtube.com",
    private val now: () -> Long = System::currentTimeMillis,
) {
    @Volatile private var session: Session? = null

    fun hasCookies(): Boolean = SidAuth.isSignedIn(SidAuth.parseCookies(cookies.read(origin)))

    fun reset() {
        session = null
    }

    fun signOut() {
        cookies.clear()
        reset()
    }

    /** Имя и фото только для показа: если их не удалось прочитать, вход всё равно действителен. */
    suspend fun account(): Account =
        InnerTubeParser.account(post("account/account_menu")) ?: Account("Аккаунт YouTube", null)

    suspend fun playlists(): List<PlaylistRef> =
        pages("FEplaylist_aggregation", InnerTubeParser::playlists).distinctBy { it.id }

    suspend fun playlistTracks(id: String): List<Track> =
        pages("VL$id", InnerTubeParser::tracks).distinctBy { it.id }

    suspend fun setLiked(videoId: String, liked: Boolean) {
        post(if (liked) "like/like" else "like/removelike") {
            putJsonObject("target") { put("videoId", videoId) }
        }
    }

    suspend fun createPlaylist(title: String): String {
        val response = post("playlist/create") {
            put("title", title)
            put("privacyStatus", "PRIVATE")
        }
        return response.string("playlistId") ?: throw AccountApiException("YouTube не создал плейлист")
    }

    suspend fun addToPlaylist(playlistId: String, videoIds: List<String>) = editPlaylist(playlistId, videoIds) {
        put("action", "ACTION_ADD_VIDEO")
        put("addedVideoId", it)
    }

    suspend fun removeFromPlaylist(playlistId: String, videoIds: List<String>) = editPlaylist(playlistId, videoIds) {
        put("action", "ACTION_REMOVE_VIDEO_BY_VIDEO_ID")
        put("removedVideoId", it)
    }

    private suspend fun editPlaylist(playlistId: String, videoIds: List<String>, action: JsonObjectBuilder.(String) -> Unit) {
        post("browse/edit_playlist") {
            put("playlistId", playlistId)
            putJsonArray("actions") { videoIds.forEach { id -> addJsonObject { action(id) } } }
        }
    }

    /**
     * Читает список целиком. Если страница не загрузилась, бросает исключение, а не возвращает
     * часть: по неполному списку синхронизация удалила бы лишнее.
     */
    private suspend fun <T> pages(browseId: String, parse: (JsonObject) -> List<T>): List<T> {
        val result = mutableListOf<T>()
        val seen = mutableSetOf<String>()
        var token: String? = null
        do {
            val current = token
            val page = post("browse") {
                if (current == null) put("browseId", browseId) else put("continuation", current)
            }
            InnerTubeParser.error(page)?.let { throw AccountApiException(it) }
            result += parse(page)
            token = InnerTubeParser.continuation(page)?.takeIf(seen::add)
        } while (token != null && seen.size < MAX_PAGES)
        return result
    }

    private suspend fun post(endpoint: String, body: JsonObjectBuilder.() -> Unit = {}): JsonObject {
        val session = session ?: openSession().also { session = it }
        val payload = buildJsonObject {
            putJsonObject("context") {
                putJsonObject("client") {
                    put("clientName", "WEB")
                    put("clientVersion", session.clientVersion ?: FALLBACK_VERSION)
                    put("hl", "ru")
                    // Не регион телефона: TJ сервер отвергает с ошибкой 400.
                    put("gl", YouTubeSource.REGION)
                    session.visitorData?.let { put("visitorData", it) }
                }
                putJsonObject("user") { put("lockedSafetyMode", false) }
            }
            body()
        }
        val request = signed("$origin/youtubei/v1/$endpoint?prettyPrint=false", session.userSessionId)
            .header("X-Youtube-Client-Name", "1")
            .header("X-Youtube-Client-Version", session.clientVersion ?: FALLBACK_VERSION)
            .header("X-Goog-AuthUser", session.sessionIndex ?: "0")
            .apply {
                session.pageId?.let { header("X-Goog-PageId", it) }
                session.visitorData?.let { header("X-Goog-Visitor-Id", it) }
            }
            .post(payload.toString().toRequestBody(JSON))
            .build()
        val text = execute(request)
        return try {
            Json.parseToJsonElement(text).jsonObject
        } catch (e: IllegalArgumentException) {
            throw AccountApiException("Не удалось разобрать ответ YouTube", cause = e)
        }
    }

    private suspend fun openSession(): Session {
        val html = execute(signed("$origin/", null).build())
        return InnerTubeParser.session(html).also { if (!it.signedIn) throw SignedOutException() }
    }

    private fun signed(url: String, userSessionId: String?): Request.Builder {
        val header = cookies.read(origin)
        val auth = SidAuth.header(SidAuth.parseCookies(header), origin, now() / 1000, userSessionId)
            ?: throw SignedOutException()
        return Request.Builder()
            .url(url)
            .header("User-Agent", DESKTOP_USER_AGENT)
            .header("Accept-Language", "ru")
            .header("Cookie", header.orEmpty())
            .header("Authorization", auth)
            .header("Origin", origin)
            .header("X-Origin", origin)
            .header("Referer", "$origin/")
    }

    private suspend fun execute(request: Request): String = runInterruptible(Dispatchers.IO) {
        http.newCall(request).execute().use { response ->
            // Google время от времени обновляет cookies сессии: без сохранения вход скоро истечёт.
            cookies.write(origin, response.headers("Set-Cookie"))
            when {
                response.isSuccessful -> response.body.string()
                response.code == 401 -> {
                    reset()
                    throw SignedOutException()
                }
                else -> throw AccountApiException("YouTube ответил ошибкой ${response.code}", response.code)
            }
        }
    }

    private companion object {
        const val FALLBACK_VERSION = "2.20261221.00.00"
        const val MAX_PAGES = 100
        val JSON = "application/json".toMediaType()
    }
}
