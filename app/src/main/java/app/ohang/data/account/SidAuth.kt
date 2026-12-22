package app.ohang.data.account

import java.security.MessageDigest

/** Подпись запросов от имени вошедшего пользователя, как её считает сайт youtube.com. */
object SidAuth {
    fun parseCookies(header: String?): Map<String, String> = header.orEmpty()
        .split(';')
        .mapNotNull { part ->
            val name = part.substringBefore('=', "").trim()
            if (name.isEmpty()) null else name to part.substringAfter('=').trim()
        }
        .toMap()

    fun isSignedIn(cookies: Map<String, String>): Boolean = sid(cookies) != null

    /** Заголовок Authorization или null, если пользователь не вошёл. */
    fun header(cookies: Map<String, String>, origin: String, epochSeconds: Long, userSessionId: String? = null): String? {
        val variants = listOf(
            "SAPISIDHASH" to sid(cookies),
            "SAPISID1PHASH" to cookies["__Secure-1PAPISID"],
            "SAPISID3PHASH" to cookies["__Secure-3PAPISID"],
        )
        if (variants.first().second == null) return null
        return variants.mapNotNull { (scheme, sid) ->
            sid?.let { "$scheme ${sign(it, origin, epochSeconds, userSessionId)}" }
        }.joinToString(" ")
    }

    private fun sid(cookies: Map<String, String>) = cookies["SAPISID"] ?: cookies["__Secure-3PAPISID"]

    private fun sign(sid: String, origin: String, epochSeconds: Long, userSessionId: String?): String {
        val payload = listOfNotNull(userSessionId, epochSeconds.toString(), sid, origin).joinToString(" ")
        val hash = MessageDigest.getInstance("SHA-1").digest(payload.toByteArray())
            .joinToString("") { "%02x".format(it) }
        return if (userSessionId == null) "${epochSeconds}_$hash" else "${epochSeconds}_${hash}_u"
    }
}
