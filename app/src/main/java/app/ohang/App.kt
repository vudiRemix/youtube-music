package app.ohang

import android.app.Application
import android.content.Context
import app.ohang.data.sync.SyncWorker
import kotlinx.coroutines.launch

class App : Application() {
    val graph by lazy { Graph(this) }

    override fun onCreate() {
        super.onCreate()
        graph.scope.launch { if (graph.settings.loaded().account != null) SyncWorker.schedule(this@App) }
    }
}

val Context.graph: Graph get() = (applicationContext as App).graph
