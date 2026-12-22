package app.ohang.data.settings

import android.content.Context
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import app.ohang.data.account.Account
import app.ohang.data.youtube.AudioQuality
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn

private val Context.store by preferencesDataStore("settings")

data class Settings(
    val quality: AudioQuality = AudioQuality.HIGH,
    val wifiOnlyDownloads: Boolean = false,
    /** Когда очередь кончается, добавлять похожие треки. */
    val autoplay: Boolean = true,
    val account: Account? = null,
    val lastSyncAt: Long = 0,
    val syncError: String? = null,
)

class SettingsStore(private val context: Context, scope: CoroutineScope) {
    val state: StateFlow<Settings> = context.store.data
        .map(::read)
        .stateIn(scope, SharingStarted.Eagerly, Settings())

    /** Настройки с диска, а не значения по умолчанию, которые [state] показывает в первый миг. */
    suspend fun loaded(): Settings = context.store.data.map(::read).first()

    suspend fun setQuality(value: AudioQuality) = put(QUALITY, value.name)
    suspend fun setWifiOnly(value: Boolean) = put(WIFI_ONLY, value)
    suspend fun setAutoplay(value: Boolean) = put(AUTOPLAY, value)

    suspend fun setAccount(account: Account?) {
        context.store.edit { prefs ->
            if (account == null) {
                listOf(ACCOUNT_NAME, ACCOUNT_PHOTO, SYNC_ERROR, LAST_SYNC).forEach { prefs.remove(it) }
            } else {
                prefs[ACCOUNT_NAME] = account.name
                account.photoUrl?.let { prefs[ACCOUNT_PHOTO] = it }
            }
        }
    }

    suspend fun setSyncResult(at: Long, error: String?) {
        context.store.edit { prefs ->
            if (error == null) {
                prefs[LAST_SYNC] = at
                prefs.remove(SYNC_ERROR)
            } else {
                prefs[SYNC_ERROR] = error
            }
        }
    }

    private suspend fun <T : Any> put(key: Preferences.Key<T>, value: T) {
        context.store.edit { it[key] = value }
    }

    private fun read(prefs: Preferences) = Settings(
        quality = AudioQuality.entries.firstOrNull { it.name == prefs[QUALITY] } ?: AudioQuality.HIGH,
        wifiOnlyDownloads = prefs[WIFI_ONLY] ?: false,
        autoplay = prefs[AUTOPLAY] ?: true,
        account = prefs[ACCOUNT_NAME]?.let { Account(it, prefs[ACCOUNT_PHOTO]) },
        lastSyncAt = prefs[LAST_SYNC] ?: 0,
        syncError = prefs[SYNC_ERROR],
    )

    private companion object {
        val QUALITY = stringPreferencesKey("quality")
        val WIFI_ONLY = booleanPreferencesKey("wifi_only")
        val AUTOPLAY = booleanPreferencesKey("autoplay")
        val ACCOUNT_NAME = stringPreferencesKey("account_name")
        val ACCOUNT_PHOTO = stringPreferencesKey("account_photo")
        val LAST_SYNC = longPreferencesKey("last_sync")
        val SYNC_ERROR = stringPreferencesKey("sync_error")
    }
}
