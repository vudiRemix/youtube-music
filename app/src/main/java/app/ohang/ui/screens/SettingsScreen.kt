package app.ohang.ui.screens

import android.text.format.DateUtils
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.ohang.BuildConfig
import app.ohang.data.sync.SyncWorker
import app.ohang.data.youtube.AudioQuality
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.SectionTitle
import coil3.compose.AsyncImage
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

@Composable
fun SettingsScreen(onLogin: () -> Unit) {
    val graph = LocalGraph.current
    val context = LocalContext.current
    val settings by graph.settings.state.collectAsStateWithLifecycle()
    val syncing by graph.sync.running.collectAsStateWithLifecycle()
    val pending by graph.dao.pendingCount().collectAsStateWithLifecycle(0)
    var confirmSignOut by remember { mutableStateOf(false) }
    fun save(block: suspend () -> Unit) = graph.scope.launch { block() }

    Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
        SectionTitle("Аккаунт")
        val account = settings.account
        if (account == null) {
            ActionRow("Войти в аккаунт Google", "Лайки и плейлисты будут общими с YouTube", onLogin)
        } else {
            Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                AsyncImage(account.photoUrl, null, Modifier.size(44.dp).clip(CircleShape))
                Column(Modifier.padding(start = 14.dp)) {
                    Text(account.name, style = MaterialTheme.typography.titleMedium)
                    val status = when {
                        syncing -> "Синхронизация…"
                        settings.syncError != null -> settings.syncError!!
                        settings.lastSyncAt == 0L -> "Ещё не синхронизировано"
                        else -> "Синхронизировано " + DateUtils.getRelativeTimeSpanString(settings.lastSyncAt)
                    }
                    Text(
                        if (pending > 0 && !syncing) "$status. Ждут отправки: $pending" else status,
                        style = MaterialTheme.typography.bodyMedium,
                        color = if (settings.syncError != null && !syncing) MaterialTheme.colorScheme.error
                        else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { SyncWorker.request(context) }, enabled = !syncing) { Text("Синхронизировать") }
                OutlinedButton(onClick = { confirmSignOut = true }) { Text("Выйти") }
            }
            if (settings.syncError != null) ActionRow("Войти заново", "Если вход истёк", onLogin)
        }

        SectionTitle("Воспроизведение")
        AudioQuality.entries.forEach { quality ->
            val selected = settings.quality == quality
            Row(
                Modifier.fillMaxWidth()
                    .selectable(selected, role = Role.RadioButton) { save { graph.settings.setQuality(quality) } }
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(selected, null)
                Text(quality.label, Modifier.padding(start = 14.dp))
            }
        }
        SwitchRow("Продолжать похожими", "Когда очередь закончится, играть похожие треки", settings.autoplay) {
            save { graph.settings.setAutoplay(it) }
        }

        SectionTitle("Скачивание")
        SwitchRow("Только по Wi-Fi", "Действует на новые загрузки", settings.wifiOnlyDownloads) {
            save { graph.settings.setWifiOnly(it) }
        }

        SectionTitle("Память")
        ActionRow("Очистить кэш прослушанного", "До 1 ГБ. Скачанные треки останутся") {
            graph.scope.launch(Dispatchers.IO) {
                graph.trackSources.clearCache()
                graph.showMessage("Кэш очищен")
            }
        }
        ActionRow("Очистить историю", "Недавнее и частое на главной") { save { graph.dao.clearHistory() } }

        Text(
            "Оҳанг ${BuildConfig.VERSION_NAME}",
            Modifier.padding(16.dp),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.outline,
        )
    }

    if (confirmSignOut) {
        AlertDialog(
            onDismissRequest = { confirmSignOut = false },
            title = { Text("Выйти из аккаунта?") },
            text = { Text("Плейлисты аккаунта пропадут из приложения, но останутся на YouTube. Скачанные треки сохранятся.") },
            confirmButton = { TextButton({ confirmSignOut = false; save { graph.signOut() } }) { Text("Выйти") } },
            dismissButton = { TextButton({ confirmSignOut = false }) { Text("Отмена") } },
        )
    }
}

@Composable
private fun ActionRow(title: String, subtitle: String, onClick: () -> Unit) =
    Column(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 12.dp)) { TitleAndHint(title, subtitle) }

@Composable
private fun SwitchRow(title: String, subtitle: String, checked: Boolean, onChange: (Boolean) -> Unit) = Row(
    Modifier.fillMaxWidth()
        .toggleable(checked, role = Role.Switch, onValueChange = onChange)
        .padding(horizontal = 16.dp, vertical = 12.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Column(Modifier.weight(1f).padding(end = 12.dp)) { TitleAndHint(title, subtitle) }
    Switch(checked, null)
}

@Composable
private fun TitleAndHint(title: String, subtitle: String) {
    Text(title, style = MaterialTheme.typography.bodyLarge)
    Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}
