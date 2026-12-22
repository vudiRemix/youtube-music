package app.ohang.playback

import app.ohang.data.JamBuilder
import app.ohang.data.Mood
import app.ohang.data.settings.SettingsStore
import app.ohang.data.youtube.MixSource
import app.ohang.data.youtube.userMessage
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class MixState(
    /** null: джем по вкусу, без настроения. */
    val mood: Mood? = null,
    val jamLoading: Boolean = false,
    val similarLoading: Boolean = false,
)

/** «Мой джем» и режим похожих. Живут дольше экрана: сборка не должна обрываться, если уйти на другую вкладку. */
class Mixes(
    private val jam: JamBuilder,
    private val source: MixSource,
    private val player: PlayerConnection,
    private val settings: SettingsStore,
    private val scope: CoroutineScope,
    private val showMessage: (String) -> Unit,
) {
    private val _state = MutableStateFlow(MixState())
    val state: StateFlow<MixState> = _state

    private var jamJob: Job? = null
    private var similarJob: Job? = null

    /** Другое настроение, пока собирается прошлое, означает, что прошлое уже не нужно. */
    fun choose(mood: Mood?) {
        jamJob?.cancel()
        _state.update { it.copy(mood = mood, jamLoading = false) }
    }

    fun startJam() {
        val mood = _state.value.mood
        jamJob?.cancel()
        _state.update { it.copy(jamLoading = true) }
        jamJob = scope.launch {
            try {
                player.play(jam.build(mood))
            } catch (e: IOException) {
                showMessage(e.userMessage())
            }
            _state.update { it.copy(jamLoading = false) }
        }
    }

    /**
     * Включает режим: похожие встают сразу после текущего трека, своя очередь идёт за ними.
     * Выключает: похожие впереди убираются, своя очередь остаётся.
     */
    fun setSimilar(on: Boolean) {
        similarJob?.cancel()
        _state.update { it.copy(similarLoading = on) }
        similarJob = scope.launch {
            if (!on) {
                settings.setAutoplay(false)
                player.dropSimilar()
                return@launch
            }
            val seed = player.state.value.current
            try {
                if (seed != null) {
                    val added = player.insertSimilar(source.radio(seed.id))
                    showMessage(if (added > 0) "Дальше похожие на «${seed.title}»" else "Похожих треков не нашлось")
                }
                // Только теперь: иначе сервис на последнем треке добавил бы похожие ещё раз.
                settings.setAutoplay(true)
            } catch (e: IOException) {
                showMessage(e.userMessage())
            }
            _state.update { it.copy(similarLoading = false) }
        }
    }
}
