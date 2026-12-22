package app.ohang.data

import app.ohang.data.db.LibraryDao
import app.ohang.data.db.Track
import app.ohang.data.youtube.MixSource
import app.ohang.data.youtube.UserFacingException
import java.io.IOException
import kotlin.random.Random
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.first

/**
 * Настроение для джема. [ru] и [en] дописываются к имени исполнителя при поиске подборок,
 * [general] ищет подборки без исполнителя.
 */
enum class Mood(val label: String, val hint: String, val ru: String, val en: String, val general: List<String>) {
    CALM("Спокойное", "Выдохнуть и никуда не спешить", "спокойные", "chill", listOf("chill songs", "спокойные песни")),
    ENERGY("Бодрое", "Проснуться, побегать, разогнаться", "бодрые", "workout", listOf("workout songs", "бодрые песни")),
    SAD("Грустное", "Когда хочется погрустить", "грустные", "sad", listOf("sad songs", "грустные песни")),
    PARTY("Тусовка", "Погромче и для компании", "танцевальные", "party", listOf("party songs", "песни для вечеринки")),
    ROMANCE("Романтика", "Про любовь", "о любви", "love songs", listOf("love songs", "песни о любви")),
    FOCUS("Фокус", "Без слов, чтобы не отвлекало", "", "", listOf("focus music instrumental", "lofi study beats", "ambient study music")),
}

class EmptyJamException : UserFacingException("Не получилось собрать джем. Попробуйте ещё раз")

/**
 * «Мой джем»: микс из того, что человек уже слушает и лайкает, и похожего на это.
 * Собирается в телефоне из лайков и истории, поэтому работает и без входа в аккаунт.
 */
class JamBuilder(
    private val dao: LibraryDao,
    private val source: MixSource,
    private val random: Random = Random.Default,
) {
    suspend fun build(mood: Mood?): List<Track> = coroutineScope {
        val liked = dao.likedTracks().first()
        val top = dao.topTracks(30).first()
        val recent = dao.recentTracks(30).first()
        val known = (liked + top + recent).distinctBy { it.id }

        val parts: List<Deferred<Result<List<Track>>>> = when {
            mood == null && known.isEmpty() -> POPULAR.map { async { attempt { collection(it, choices = 4) } } }
            mood == null -> {
                val seeds = (liked.shuffled(random).take(2) + top.shuffled(random).take(1) + recent.shuffled(random).take(1) + known.shuffled(random))
                    .distinctBy { it.id }.take(PARTS)
                seeds.map { seed -> async { attempt { listOf(seed) + source.radio(seed.id).filterNot { NOT_A_SONG.containsMatchIn(it.title) } } } }
            }
            else -> {
                // Кого слушают чаще, тот чаще и попадёт в выборку: повторы убираем после перемешивания.
                val artists = if (mood.ru.isEmpty()) emptyList() else {
                    (liked + top + recent).map { primaryArtist(it.artist) }.filter { it.isNotEmpty() }.shuffled(random).distinct().take(PARTS - 1)
                }
                val general = mood.general.shuffled(random).take((PARTS - artists.size).coerceAtMost(mood.general.size))
                artists.map { async { attempt { collection("$it ${if (it.hasCyrillic()) mood.ru else mood.en}", choices = 3, artist = it) } } } +
                    general.map { async { attempt { collection(it, choices = 5) } } }
            }
        }
        val results = parts.awaitAll()
        val found = results.mapNotNull { it.getOrNull() }.filter { it.isNotEmpty() }
        if (found.isEmpty()) throw results.firstNotNullOfOrNull { it.exceptionOrNull() } ?: EmptyJamException()
        // Без настроения подмешиваем знакомое, чтобы джем не состоял из одних новинок.
        mix(if (mood == null) found + listOf(known.shuffled(random).take(8)) else found)
    }

    /**
     * Одна из первых [choices] подборок по запросу, в случайном порядке: два джема подряд не должны совпадать.
     * Подборки из часовых миксов почти целиком отсеиваются, тогда пробуем следующую.
     */
    private suspend fun collection(query: String, choices: Int, artist: String? = null): List<Track> {
        val suitable = source.playlists(query).filter { it.count < 0 || it.count in 8..500 } // Меньше нуля: YouTube не сказал, сколько треков.
        val aboutArtist = suitable.filter { artist != null && it.title.contains(artist, ignoreCase = true) }
        val candidates = aboutArtist.ifEmpty { suitable }.take(choices).shuffled(random)
        var best = emptyList<Track>()
        for (playlist in candidates.take(MAX_TRIES)) {
            val tracks = source.playlistTracks(playlist.id).filter { it.durationSec in 60..600 && !NOT_A_SONG.containsMatchIn(it.title) }
            if (tracks.size > best.size) best = tracks
            if (best.size >= ENOUGH) break
        }
        return best.shuffled(random).take(20)
    }

    /**
     * По очереди из каждой части, без повторов и не больше [PER_ARTIST] треков одного исполнителя.
     * Если с этим ограничением джем выходит короче [MIN_SIZE], добираем отложенными.
     */
    private fun mix(parts: List<List<Track>>): List<Track> {
        val ids = HashSet<String>()
        val byArtist = HashMap<String, Int>()
        val mixed = ArrayList<Track>()
        val spare = ArrayList<Track>()
        for (i in 0 until parts.maxOf { it.size }) for (part in parts) {
            val track = part.getOrNull(i) ?: continue
            val artist = primaryArtist(track.artist).lowercase()
            val count = byArtist[artist] ?: 0
            if (!ids.add(track.id)) continue
            if (artist.isNotEmpty() && count >= PER_ARTIST) {
                spare += track
                continue
            }
            byArtist[artist] = count + 1
            mixed += track
        }
        return (mixed + spare.take((MIN_SIZE - mixed.size).coerceAtLeast(0))).take(SIZE)
    }

    private suspend fun attempt(block: suspend () -> List<Track>): Result<List<Track>> =
        try { Result.success(block()) } catch (e: IOException) { Result.failure(e) }

    companion object {
        const val PARTS = 4
        const val SIZE = 40
        const val PER_ARTIST = 4
        const val MIN_SIZE = 25
        private const val ENOUGH = 10
        private const val MAX_TRIES = 3
        private val POPULAR = listOf("top hits this week", "популярные песни сейчас")
        /** Что люди кладут в подборки вместе с песнями: караоке, мэшапы, съёмки из зала, шутки. */
        private val NOT_A_SONG = Regex(
            "karaoke|караоке|interview|интервью|mashup|мэшап|reaction|реакция|prank|пранк|tutorial|slowed|sped up|nightcore|8d audio|" +
                "trailer|трейлер|full album|\\bbut (it'?s|you'?re|make it)\\b|\\(live|\\[live|\\blive (at|in|from|on|version|performance)\\b|\\blive$|\\btour\\b",
            RegexOption.IGNORE_CASE,
        )
        private val SEPARATORS = Regex(",| & | x | feat\\.? | ft\\.? ", RegexOption.IGNORE_CASE)

        /** «ARJN, KDS, FIFTY4» → «ARJN»: по полному списку имён подборок не найти. */
        fun primaryArtist(artist: String): String = artist.split(SEPARATORS).first().trim()

        private fun String.hasCyrillic() = any { it in 'Ѐ'..'ӿ' }
    }
}
