package app.ohang.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp
import app.ohang.R
import app.ohang.data.Mood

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
    background = Color(0xFF0C0A08),
    onBackground = Color(0xFFEDE3D8),
    surface = Color(0xFF0C0A08),
    onSurface = Color(0xFFEDE3D8),
    surfaceVariant = Color(0xFF241F19),
    onSurfaceVariant = Color(0xFFB9AC9B),
    surfaceContainerLowest = Color(0xFF080705),
    surfaceContainerLow = Color(0xFF14110D),
    surfaceContainer = Color(0xFF1A1611),
    surfaceContainerHigh = Color(0xFF241F19),
    surfaceContainerHighest = Color(0xFF302A22),
    outline = Color(0xFF8A7E6F),
    outlineVariant = Color(0xFF3D372E),
    error = Color(0xFFFFB4A8),
    onError = Color(0xFF690100),
)

/** Только для заголовков. Шрифт выбран в том числе за таджикские буквы: в большинстве нет «ҳ». */
private val display = FontFamily(Font(R.font.geologica_bold, FontWeight.Bold))

private fun heading(size: Int, line: Int) =
    TextStyle(fontFamily = display, fontWeight = FontWeight.Bold, fontSize = size.sp, lineHeight = line.sp, letterSpacing = (-0.2).sp)

private val typography = Typography(
    displaySmall = heading(34, 40),
    headlineMedium = heading(28, 34),
    headlineSmall = heading(22, 28),
    titleLarge = heading(20, 26),
)

/** Как выглядит настроение: цвет карточки и характер волны на ней (сколько гребней и какой высоты). */
data class MoodLook(val accent: Color, val waves: Float, val height: Float)

fun Mood?.look(): MoodLook = when (this) {
    null -> MoodLook(Color(0xFFFFB951), waves = 2.2f, height = 0.55f)
    Mood.CALM -> MoodLook(Color(0xFF8FC7E8), waves = 1.1f, height = 0.35f)
    Mood.ENERGY -> MoodLook(Color(0xFFC9DC62), waves = 4.5f, height = 0.85f)
    Mood.SAD -> MoodLook(Color(0xFFAFACEB), waves = 0.8f, height = 0.6f)
    Mood.PARTY -> MoodLook(Color(0xFFF08FC0), waves = 6f, height = 1f)
    Mood.ROMANCE -> MoodLook(Color(0xFFFF9A8B), waves = 1.6f, height = 0.75f)
    Mood.FOCUS -> MoodLook(Color(0xFF6FD6C0), waves = 3f, height = 0.15f)
}

@Composable
fun OhangTheme(content: @Composable () -> Unit) = MaterialTheme(colorScheme = colors, typography = typography) {
    // Surface задаёт цвет текста по умолчанию. Без него текст вне Scaffold (плеер) был бы чёрным на чёрном.
    Surface(color = colors.background, content = content)
}
