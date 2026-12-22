package app.ohang.data.account

import android.webkit.CookieManager

interface CookieStore {
    fun read(url: String): String?
    fun write(url: String, setCookie: List<String>)
    fun clear()
}

/**
 * Cookies входа живут там же, куда их положила страница Google: в хранилище WebView внутри
 * песочницы приложения. Своей копии не делаем и никуда, кроме youtube.com, не отправляем.
 */
class WebViewCookieStore : CookieStore {
    private val manager: CookieManager get() = CookieManager.getInstance()

    override fun read(url: String): String? = manager.getCookie(url)

    override fun write(url: String, setCookie: List<String>) {
        setCookie.forEach { manager.setCookie(url, it) }
        if (setCookie.isNotEmpty()) manager.flush()
    }

    override fun clear() {
        manager.removeAllCookies(null)
        manager.flush()
    }
}
