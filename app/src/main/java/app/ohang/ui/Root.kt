package app.ohang.ui

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavGraph.Companion.findStartDestination
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import app.ohang.Graph
import app.ohang.R
import app.ohang.data.db.Playlist
import app.ohang.data.db.Track
import app.ohang.ui.components.AppIcon
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.LocalOpenMenu
import app.ohang.ui.components.LocalTrackMarks
import app.ohang.ui.components.TrackMarks
import app.ohang.ui.components.TrackMenu
import app.ohang.ui.screens.HomeScreen
import app.ohang.ui.screens.LibraryScreen
import app.ohang.ui.screens.LoginScreen
import app.ohang.ui.screens.MiniPlayer
import app.ohang.ui.screens.PlayerScreen
import app.ohang.ui.screens.PlaylistScreen
import app.ohang.ui.screens.RemotePlaylistScreen
import app.ohang.ui.screens.SearchScreen
import app.ohang.ui.screens.SettingsScreen

private enum class TabItem(val route: String, val label: String, @DrawableRes val icon: Int) {
    HOME("home", "Главная", R.drawable.ic_home),
    SEARCH("search", "Поиск", R.drawable.ic_search),
    LIBRARY("library", "Библиотека", R.drawable.ic_library),
    SETTINGS("settings", "Настройки", R.drawable.ic_settings),
}

@Composable
fun Root(graph: Graph) {
    val nav = rememberNavController()
    val player by graph.player.state.collectAsStateWithLifecycle()
    val liked by graph.dao.likedIds().collectAsStateWithLifecycle(emptyList())
    val downloads by graph.dao.downloads().collectAsStateWithLifecycle(emptyList())
    var menuFor by remember { mutableStateOf<Pair<Track, Playlist?>?>(null) }
    var playerOpen by rememberSaveable { mutableStateOf(false) }
    val snackbar = remember { SnackbarHostState() }
    val marks = remember(liked, downloads, player.current?.id) {
        TrackMarks(liked.toSet(), downloads.associateBy { it.trackId }, player.current?.id)
    }
    LaunchedEffect(Unit) { graph.messages.collect { snackbar.showSnackbar(it) } }

    fun openTab(tab: TabItem) = nav.navigate(tab.route) {
        popUpTo(nav.graph.findStartDestination().id) { saveState = true }
        launchSingleTop = true
        restoreState = true
    }

    CompositionLocalProvider(
        LocalGraph provides graph,
        LocalTrackMarks provides marks,
        LocalOpenMenu provides { track, playlist -> menuFor = track to playlist },
    ) {
        val route = nav.currentBackStackEntryAsState().value?.destination?.route
        Box(Modifier.fillMaxSize()) {
            Scaffold(
                bottomBar = {
                    if (route != "login") {
                        Column {
                            MiniPlayer(player, onOpen = { playerOpen = true })
                            NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainer) {
                                TabItem.entries.forEach { tab ->
                                    NavigationBarItem(
                                        selected = route == tab.route,
                                        onClick = { openTab(tab) },
                                        icon = { AppIcon(tab.icon, null) },
                                        label = { Text(tab.label, maxLines = 1) },
                                    )
                                }
                            }
                        }
                    }
                },
            ) { padding ->
                NavHost(nav, TabItem.HOME.route, Modifier.padding(padding)) {
                    composable(TabItem.HOME.route) {
                        HomeScreen({ openTab(TabItem.SEARCH) }, { nav.navigate("login") }, { nav.navigate("playlist/${Uri.encode(it)}") })
                    }
                    composable(TabItem.SEARCH.route) { SearchScreen { nav.navigate("remote/${Uri.encode(it.id)}") } }
                    composable(TabItem.LIBRARY.route) {
                        LibraryScreen({ nav.navigate("playlist/${Uri.encode(it)}") }, { openTab(TabItem.SEARCH) })
                    }
                    composable(TabItem.SETTINGS.route) { SettingsScreen { nav.navigate("login") } }
                    composable("playlist/{id}") { PlaylistScreen(it.arguments?.getString("id").orEmpty()) { nav.popBackStack() } }
                    composable("remote/{id}") { RemotePlaylistScreen(it.arguments?.getString("id").orEmpty()) { nav.popBackStack() } }
                    composable("login") { LoginScreen { nav.popBackStack() } }
                }
            }
            AnimatedVisibility(
                playerOpen && player.current != null,
                enter = slideInVertically { it },
                exit = slideOutVertically { it },
            ) {
                BackHandler { playerOpen = false }
                PlayerScreen(player) { playerOpen = false }
            }
            // Сообщения поверх плеера: ошибка трека должна быть видна и там.
            SnackbarHost(
                snackbar,
                Modifier.align(Alignment.BottomCenter).padding(bottom = 160.dp),
            )
        }
        menuFor?.let { (track, playlist) -> TrackMenu(track, playlist) { menuFor = null } }
    }
}
