package app.ohang.ui.screens

import android.annotation.SuppressLint
import android.net.Uri
import android.webkit.CookieManager
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import app.ohang.R
import app.ohang.data.youtube.userMessage
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.Placeholder
import java.io.IOException
import kotlinx.coroutines.launch

private const val LOGIN_URL = "https://accounts.google.com/ServiceLogin?service=youtube&hl=ru" +
    "&continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26app%3Ddesktop%26next%3D%252F"

/**
 * Настоящая страница входа Google. Пароль приложение не видит: после входа в хранилище WebView
 * остаются cookies YouTube, с ними и работает синхронизация.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun LoginScreen(onDone: () -> Unit) {
    val graph = LocalGraph.current
    val scope = rememberCoroutineScope()
    var finishing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var web by remember { mutableStateOf<WebView?>(null) }

    fun finish() {
        if (finishing) return
        finishing = true
        error = null
        scope.launch {
            try {
                graph.onSignedIn()
                graph.showMessage("Вход выполнен, загружаю библиотеку")
                onDone()
            } catch (e: IOException) {
                error = e.userMessage()
                finishing = false
            }
        }
    }

    BackHandler { web?.takeIf { it.canGoBack() && error == null }?.goBack() ?: onDone() }
    Column(Modifier.fillMaxSize()) {
        Header("Вход в Google", onDone)
        if (finishing) LinearProgressIndicator(Modifier.fillMaxWidth())
        val failure = error
        if (failure != null) {
            Placeholder(R.drawable.ic_error, failure, action = "Повторить", onAction = ::finish)
            return@Column
        }
        AndroidView(
            modifier = Modifier.weight(1f),
            factory = { context ->
                WebView(context).also { view ->
                    web = view
                    view.settings.javaScriptEnabled = true
                    view.settings.domStorageEnabled = true
                    view.webViewClient = object : WebViewClient() {
                        override fun onPageFinished(view: WebView, url: String) {
                            val onYouTube = Uri.parse(url).host?.endsWith("youtube.com") == true
                            if (onYouTube && graph.api.hasCookies()) finish()
                        }
                    }
                    // Остатки истёкшего входа выглядят как действующий вход: начинаем с чистого листа.
                    CookieManager.getInstance().apply {
                        setAcceptThirdPartyCookies(view, true)
                        removeAllCookies { view.loadUrl(LOGIN_URL) }
                    }
                }
            },
            onRelease = WebView::destroy,
        )
    }
}
