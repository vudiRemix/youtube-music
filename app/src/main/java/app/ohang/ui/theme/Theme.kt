package app.ohang.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/** Шафран и бирюза на тёплом чёрном. Тема всегда тёмная: на OLED чёрный фон почти не тратит заряд. */
private val colors = darkColorScheme(
    primary = Color(0xFFFFB951),
    onPrimary = Color(0xFF452B00),
    primaryContainer = Color(0xFF5E3F05),
    onPrimaryContainer = Color(0xFFFFDDB3),
    secondary = Color(0xFF6FD6C0),
    onSecondary = Color(0xFF00382F),
    secondaryContainer = Color(0xFF3B3222),
    onSecondaryContainer = Color(0xFFF6E1C1),
    background = Color(0xFF14110D),
    onBackground = Color(0xFFEDE3D8),
    surface = Color(0xFF14110D),
    onSurface = Color(0xFFEDE3D8),
    surfaceVariant = Color(0xFF2A251E),
    onSurfaceVariant = Color(0xFFB9AC9B),
    surfaceContainerLowest = Color(0xFF0E0C09),
    surfaceContainerLow = Color(0xFF1A1712),
    surfaceContainer = Color(0xFF201C16),
    surfaceContainerHigh = Color(0xFF29241D),
    surfaceContainerHighest = Color(0xFF343028),
    outline = Color(0xFF8A7E6F),
    outlineVariant = Color(0xFF3D372E),
    error = Color(0xFFFFB4A8),
    onError = Color(0xFF690100),
)

@Composable
fun OhangTheme(content: @Composable () -> Unit) = MaterialTheme(colorScheme = colors) {
    // Surface задаёт цвет текста по умолчанию. Без него текст вне Scaffold (плеер) был бы чёрным на чёрном.
    Surface(color = colors.background, content = content)
}
