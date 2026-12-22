package app.ohang

import android.content.Context
import app.ohang.data.JamBuilder
import app.ohang.data.Library
import app.ohang.data.account.InnerTube
import app.ohang.data.account.WebViewCookieStore
import app.ohang.data.db.LibraryDao
import app.ohang.data.db.LibraryDb
import app.ohang.data.db.Track
import app.ohang.data.download.DownloadWorker
import app.ohang.data.download.Downloads
import app.ohang.data.settings.SettingsStore
import app.ohang.data.sync.LibrarySync
import app.ohang.data.sync.SyncWorker
import app.ohang.data.youtube.MusicCheck
import app.ohang.data.youtube.NewPipeDownloader
import app.ohang.data.youtube.YouTubeSource
import app.ohang.playback.Mixes
import app.ohang.playback.PlayerConnection
import app.ohang.playback.QueueStore
import app.ohang.playback.TrackSources
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.first
import okhttp3.OkHttpClient

/** Все долгоживущие объекты приложения. */
class Graph(private val context: Context) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val http = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .build()

    val dao: LibraryDao by lazy { LibraryDb.open(context).library() }
    val settings = SettingsStore(context, scope)
    val youtube by lazy { YouTubeSource(NewPipeDownloader(http), MusicCheck(http)) }
    val api by lazy { InnerTube(http, WebViewCookieStore()) }
    val downloads by lazy { Downloads(context, dao, http) }
    val sync by lazy { LibrarySync(api, dao, onResult = settings::setSyncResult) }
    val library by lazy { Library(context, dao) { settings.state.value.account != null } }
    val trackSources by lazy { TrackSources(context, http, youtube, downloads) { settings.state.value.quality } }
    val queueStore by lazy { QueueStore(context) }
    val player by lazy { PlayerConnection(context, scope) }
    val mixes by lazy { Mixes(JamBuilder(dao, youtube), youtube, player, settings, scope, ::showMessage) }

    private val _messages = MutableSharedFlow<String>(extraBufferCapacity = 8)

    /** Короткие сообщения для пользователя, показываются внизу экрана. */
    val messages: SharedFlow<String> = _messages

    fun showMessage(text: String) {
        _messages.tryEmit(text)
    }

    suspend fun download(tracks: List<Track>) {
        downloads.enqueue(tracks)
        DownloadWorker.start(context, settings.state.value.wifiOnlyDownloads)
    }

    /** Вызывается, когда страница Google вернула нас на YouTube. */
    suspend fun onSignedIn() {
        api.reset()
        settings.setAccount(api.account())
        SyncWorker.schedule(context)
        SyncWorker.request(context)
    }

    /** При открытии приложения подтягиваем свежее, но не чаще раза в час. */
    suspend fun syncIfStale() {
        val settings = settings.loaded()
        val hour = TimeUnit.HOURS.toMillis(1)
        if (settings.account != null && System.currentTimeMillis() - settings.lastSyncAt > hour) SyncWorker.request(context)
    }

    /** Скачанное, лайки и свои плейлисты остаются, плейлисты аккаунта убираем. */
    suspend fun signOut() {
        SyncWorker.cancel(context)
        api.signOut()
        settings.setAccount(null)
        dao.playlists().first().filterNot { it.isLocal }.forEach { dao.deletePlaylist(it.id) }
    }
}
