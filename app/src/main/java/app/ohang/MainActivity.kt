package app.ohang

import android.Manifest
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.lifecycleScope
import app.ohang.ui.Root
import app.ohang.ui.theme.OhangTheme
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    // Без разрешения музыка всё равно играет, просто не видно уведомления с кнопками.
    private val askNotifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val bars = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        enableEdgeToEdge(bars, bars)
        if (savedInstanceState == null && Build.VERSION.SDK_INT >= 33) {
            askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        setContent { OhangTheme { Root(graph) } }
    }

    override fun onStart() {
        super.onStart()
        graph.player.connect()
        lifecycleScope.launch { graph.syncIfStale() }
    }
}
