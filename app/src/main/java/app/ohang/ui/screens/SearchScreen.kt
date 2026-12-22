package app.ohang.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.FilterChip
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.ohang.R
import app.ohang.data.youtube.RemotePlaylist
import app.ohang.data.youtube.SearchFilter
import app.ohang.data.youtube.SearchPage
import app.ohang.data.youtube.YouTubeSource
import app.ohang.data.youtube.userMessage
import app.ohang.ui.components.AppIcon
import app.ohang.ui.components.Artwork
import app.ohang.ui.components.Loading
import app.ohang.ui.components.LocalGraph
import app.ohang.ui.components.Placeholder
import app.ohang.ui.components.TrackRow
import java.io.IOException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class SearchViewModel(private val youtube: YouTubeSource) : ViewModel() {
    var query by mutableStateOf("")
        private set
    var filter by mutableStateOf(SearchFilter.SONGS)
        private set
    var suggestions by mutableStateOf(emptyList<String>())
        private set
    var result by mutableStateOf<SearchPage?>(null)
        private set
    var loading by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    private var searchJob: Job? = null
    private var suggestJob: Job? = null

    fun type(text: String) {
        query = text
        suggestJob?.cancel()
        if (text.isBlank()) {
            suggestions = emptyList()
            result = null
            error = null
            return
        }
        suggestJob = viewModelScope.launch {
            delay(250)
            // Подсказки необязательны: их сбой не повод показывать ошибку.
            suggestions = try {
                youtube.suggestions(text)
            } catch (_: IOException) {
                emptyList()
            }
        }
    }

    fun choose(value: SearchFilter) {
        filter = value
        if (result != null || error != null) search()
    }

    fun search(text: String = query) {
        query = text
        if (text.isBlank()) return
        suggestJob?.cancel()
        suggestions = emptyList()
        searchJob?.cancel()
        searchJob = viewModelScope.launch {
            loading = true
            error = null
            result = null
            try {
                result = youtube.search(text, filter)
            } catch (e: IOException) {
                error = e.userMessage()
            } finally {
                loading = false
            }
        }
    }

    fun more() {
        val page = result ?: return
        if (loading || !page.hasMore) return
        searchJob = viewModelScope.launch {
            loading = true
            try {
                val next = youtube.more(page)
                result = next.copy(
                    tracks = (page.tracks + next.tracks).distinctBy { it.id },
                    playlists = (page.playlists + next.playlists).distinctBy { it.id },
                    fellBackToVideos = page.fellBackToVideos,
                )
            } catch (_: IOException) {
                // Первая страница уже на экране; повторим, когда пользователь прокрутит ещё раз.
            } finally {
                loading = false
            }
        }
    }
}

@Composable
fun SearchScreen(onPlaylist: (RemotePlaylist) -> Unit) {
    val graph = LocalGraph.current
    val model = viewModel { SearchViewModel(graph.youtube) }
    val focus = LocalFocusManager.current
    fun submit(text: String = model.query) {
        focus.clearFocus()
        model.search(text)
    }

    Column {
        OutlinedTextField(
            value = model.query,
            onValueChange = model::type,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            placeholder = { Text("Песня, исполнитель, плейлист") },
            leadingIcon = { AppIcon(R.drawable.ic_search, null) },
            trailingIcon = {
                if (model.query.isNotEmpty()) {
                    IconButton(onClick = { model.type("") }) { AppIcon(R.drawable.ic_close, "Очистить") }
                }
            },
            singleLine = true,
            shape = MaterialTheme.shapes.extraLarge,
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { submit() }),
        )
        Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SearchFilter.entries.forEach { filter ->
                FilterChip(model.filter == filter, { model.choose(filter) }, { Text(filter.label) })
            }
        }
        val result = model.result
        when {
            model.suggestions.isNotEmpty() -> LazyColumn {
                items(model.suggestions) { text ->
                    Row(
                        Modifier.fillMaxWidth().clickable { submit(text) }.padding(horizontal = 20.dp, vertical = 14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        AppIcon(R.drawable.ic_search, null, Modifier.size(20.dp), MaterialTheme.colorScheme.outline)
                        Text(text, Modifier.padding(start = 16.dp))
                    }
                }
            }
            model.error != null -> Placeholder(R.drawable.ic_error, model.error!!, action = "Повторить", onAction = { submit() })
            result == null -> if (model.loading) Loading() else Placeholder(R.drawable.ic_search, "Найдите музыку на YouTube")
            result.tracks.isEmpty() && result.playlists.isEmpty() -> Placeholder(R.drawable.ic_search, "Ничего не нашлось")
            else -> Results(result, model, onPlaylist)
        }
    }
}

@Composable
private fun Results(result: SearchPage, model: SearchViewModel, onPlaylist: (RemotePlaylist) -> Unit) {
    val player = LocalGraph.current.player
    LazyColumn {
        if (result.fellBackToVideos) {
            item {
                Text(
                    "Поиск по песням сейчас недоступен, показаны видео с музыкой",
                    Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        // Нажатие играет только этот трек: дальше очередь продолжат похожие.
        itemsIndexed(result.tracks, key = { _, it -> it.id }) { _, track -> TrackRow(track, { player.play(listOf(track)) }) }
        items(result.playlists, key = { it.id }) { PlaylistRow(it.title, it.author, it.thumbUrl) { onPlaylist(it) } }
        if (result.hasMore) {
            item(key = "more") {
                LaunchedEffect(result) { model.more() }
                Loading()
            }
        }
    }
}

@Composable
fun PlaylistRow(title: String, subtitle: String, thumbUrl: String?, onClick: () -> Unit) = Row(
    Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Artwork(thumbUrl, Modifier.size(60.dp))
    Column(Modifier.padding(start = 14.dp)) {
        Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
        Text(
            subtitle, maxLines = 1, overflow = TextOverflow.Ellipsis,
            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
