package app.ohang

import android.graphics.Bitmap
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.CompositionLocalProvider
import androidx.test.core.app.ApplicationProvider
import app.ohang.data.db.Download
import app.ohang.data.db.DownloadStatus
import app.ohang.data.db.Playlist
import app.ohang.data.db.Track
import app.ohang.playback.PlayerState
import app.ohang.ui.Root
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.LocalTrackMarks
import app.ohang.ui.components.TrackMarks
import app.ohang.ui.screens.MiniPlayer
import app.ohang.ui.screens.PlayerScreen
import app.ohang.ui.screens.Queue
import app.ohang.ui.theme.OhangTheme
import java.io.File
import java.nio.IntBuffer
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Экраны с наполненной библиотекой в пропорциях S21 Ultra. Каждый класс идёт в своей JVM (forkEvery):
 * Compose и Robolectric держат общее состояние, и второй тест в том же процессе не дожидается данных.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "ru-w412dp-h915dp-xhdpi")
abstract class ScreenTest {
    /** Именно v2: старое правило отдаёт данные экрану из фоновых потоков, и списки меняются посреди измерения. */
    @get:Rule val compose = createComposeRule()
    protected val graph get() = ApplicationProvider.getApplicationContext<App>().graph

    protected val tracks = listOf(
        Track("aAkMkVFwAoo", "All I Want for Christmas Is You", "Mariah Carey", 241),
        Track("xvT1jH8B9AM", "KALYANI (with Shreya Ghoshal)", "ARJN, KDS, FIFTY4, RONN", 213),
        Track("Ddm7VUgw5Vw", "Dilruba Dilnasheen", "Rito Riba", 178),
        Track("dQw4w9WgXcQ", "Never Gonna Give You Up", "Rick Astley", 213),
    )

    /** Нативный рендер заводит свои JNI-ссылки при первом вызове; из нескольких потоков сразу он при этом падает. */
    @Before
    fun warmUpNativeGraphics() {
        if (System.getProperty("screenshot").isNullOrEmpty()) return
        Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888).copyPixelsToBuffer(IntBuffer.allocate(1))
    }

    @Before
    fun fill() = runBlocking {
        val dao = graph.dao
        dao.upsertTracks(tracks)
        tracks.forEachIndexed { i, t -> repeat(2) { dao.markPlayed(t.id, 1000L - i) } }
        dao.setLiked(tracks[0], true, 2)
        dao.setLiked(tracks[2], true, 1)
        dao.replacePlaylist(Playlist("PL1", "В дорогу", tracks[1].thumb), tracks)
        dao.replacePlaylist(Playlist("local:1", "Тренировка", tracks[3].thumb), tracks.take(2))
        dao.upsertDownloads(
            listOf(
                Download(tracks[0].id, DownloadStatus.DONE, "x.m4a", 100, 100, createdAt = 3),
                Download(tracks[1].id, DownloadStatus.RUNNING, null, 60, 100, createdAt = 2),
                Download(tracks[3].id, DownloadStatus.FAILED, error = "Трек недоступен на YouTube", createdAt = 1),
            ),
        )
    }

    /** Снимок [name] при `-Pscreenshot=name,name2`. По одному на класс: на втором нативный рендер Robolectric падает. */
    protected fun shot(name: String, window: Int = 0) {
        if (name !in System.getProperty("screenshot").orEmpty().split(",")) return
        // Обложки грузятся из сети в своих потоках.
        repeat(20) { Thread.sleep(150); compose.waitForIdle() }
        val image = compose.onAllNodes(isRoot())[window].captureToImage().asAndroidBitmap()
        val dir = File(System.getProperty("screenshotDir")!!).apply { mkdirs() }
        File(dir, "$name.png").outputStream().use { image.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    protected companion object {
        /** С запасом: первый экран на холодной JVM рисуется долго. */
        const val TIMEOUT = 30_000L
    }
}

class HomeScreensTest : ScreenTest() {
    @Test
    fun `shows home and a playlist`() {
        compose.setContent { OhangTheme { Root(graph) } }
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("Чаще всего слушаете").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Войти в аккаунт Google").assertIsDisplayed()
        shot("home")
        compose.onNodeWithText("Библиотека").performClick()
        compose.onNodeWithText("Плейлисты").performClick()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("4 трека").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("В дорогу").performClick()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("Rick Astley • 3:33").fetchSemanticsNodes().isNotEmpty() }
        shot("playlist")
    }
}

class LibraryScreenTest : ScreenTest() {
    @Test
    fun `library shows downloads with their state`() {
        compose.setContent { OhangTheme { Root(graph) } }
        compose.onNodeWithText("Библиотека").performClick()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("Dilruba Dilnasheen").fetchSemanticsNodes().isNotEmpty() }
        shot("liked")
        compose.onNodeWithText("Скачанное").performClick()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("Never Gonna Give You Up").fetchSemanticsNodes().isNotEmpty() }
        shot("downloads")
    }
}

class SettingsScreenTest : ScreenTest() {
    @Test
    fun `settings offer sign-in and playback options`() {
        compose.setContent { OhangTheme { Root(graph) } }
        compose.onNodeWithText("Настройки").performClick()
        compose.onNodeWithText("Войти в аккаунт Google").assertIsDisplayed()
        compose.onNodeWithText("Продолжать похожими").assertIsDisplayed()
        compose.onNodeWithText("Только по Wi-Fi").assertExists()
        shot("settings")
    }
}

class SearchScreenTest : ScreenTest() {
    @Test
    fun `search invites to type a query`() {
        compose.setContent { OhangTheme { Root(graph) } }
        compose.onNodeWithText("Поиск").performClick()
        compose.onNodeWithText("Песня, исполнитель, плейлист").assertExists()
        compose.onNodeWithText("Найдите музыку на YouTube").assertIsDisplayed()
        shot("search")
    }
}

class TrackMenuTest : ScreenTest() {
    @Test
    fun `track menu likes a track`() {
        compose.setContent { OhangTheme { Root(graph) } }
        compose.onNodeWithText("Библиотека").performClick()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithContentDescription("Действия с треком").fetchSemanticsNodes().isNotEmpty() }
        compose.onAllNodesWithContentDescription("Действия с треком").onFirst().performClick()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("Радио по треку").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Удалить с телефона").assertExists()
        shot("menu", window = 0)
        compose.onNodeWithText("Убрать из понравившихся").performClick()
        compose.waitUntil(TIMEOUT) { runBlocking { !graph.dao.isLiked(tracks[0].id) } }
        assertFalse(runBlocking { graph.dao.isLiked(tracks[0].id) })
    }
}

class PlayerScreenTest : ScreenTest() {
    @Test
    fun `player shows the current track`() {
        val state = PlayerState(
            current = tracks[0], queue = tracks, playing = true, hasNext = true, similarIds = setOf(tracks[1].id, tracks[2].id),
        )
        compose.setContent {
            OhangTheme {
                CompositionLocalProvider(LocalGraph provides graph, LocalTrackMarks provides TrackMarks(setOf(tracks[0].id))) {
                    PlayerScreen(state) {}
                }
            }
        }
        shot("player")
        compose.onNodeWithContentDescription("Пауза").assertIsDisplayed()
        compose.onNodeWithText("4:01").assertIsDisplayed()
        compose.onNodeWithText("Похожие треки").assertIsSelected()
    }
}

class QueueScreenTest : ScreenTest() {
    @Test
    fun `queue separates own tracks from similar ones`() {
        val state = PlayerState(
            current = tracks[0], queue = tracks, playing = true, hasNext = true, similarIds = setOf(tracks[1].id, tracks[2].id),
        )
        compose.setContent {
            OhangTheme { CompositionLocalProvider(LocalGraph provides graph) { Column { Queue(state) } } }
        }
        compose.onNodeWithText("Похожие треки").assertIsDisplayed()
        compose.onNodeWithText("Дальше по очереди").assertIsDisplayed()
        shot("queue")
    }
}

class JamScreenTest : ScreenTest() {
    @Test
    fun `mood changes the jam card`() {
        compose.setContent { OhangTheme { Root(graph) } }
        compose.onNodeWithText("Включить").assertIsDisplayed()
        compose.waitUntil(TIMEOUT) { compose.onAllNodesWithText("Ваше любимое и похожее на него").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("Бодрое").performClick()
        compose.onNodeWithText("Бодрое").assertIsSelected()
        compose.onNodeWithText("Проснуться, побегать, разогнаться").assertIsDisplayed()
        shot("jam")
        compose.onNodeWithText("Бодрое").performClick()
        compose.onNodeWithText("Ваше любимое и похожее на него").assertIsDisplayed()
    }
}

class MiniPlayerTest : ScreenTest() {
    @Test
    fun `mini player shows the track and its controls`() {
        val state = PlayerState(current = tracks[1], queue = tracks, index = 1, playing = true, hasNext = true)
        compose.setContent { OhangTheme { CompositionLocalProvider(LocalGraph provides graph) { Column { MiniPlayer(state) {} } } } }
        compose.onNodeWithText("KALYANI (with Shreya Ghoshal)").assertIsDisplayed()
        compose.onNodeWithContentDescription("Следующий трек").assertIsDisplayed()
        shot("mini")
    }
}
