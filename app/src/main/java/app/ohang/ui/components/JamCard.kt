package app.ohang.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import app.ohang.R
import app.ohang.data.Mood
import app.ohang.playback.MixState
import app.ohang.ui.theme.look
import kotlin.math.PI
import kotlin.math.sin

/** «Мой джем»: одна большая кнопка и выбор настроения. Цвет и волна на карточке меняются вместе с ним. */
@Composable
fun JamCard(state: MixState, hasTaste: Boolean, onMood: (Mood?) -> Unit, onStart: () -> Unit, modifier: Modifier = Modifier) {
    val look = state.mood.look()
    val accent by animateColorAsState(look.accent, tween(450), label = "accent")
    val waves by animateFloatAsState(look.waves, tween(600), label = "waves")
    val height by animateFloatAsState(look.height, tween(600), label = "height")
    val scheme = MaterialTheme.colorScheme

    Column(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(28.dp))
            .background(Brush.verticalGradient(listOf(accent.copy(alpha = 0.30f).compositeOver(scheme.background), scheme.surfaceContainer)))
            .padding(top = 20.dp, bottom = 12.dp),
    ) {
        Text("Мой джем", Modifier.padding(horizontal = 20.dp), style = MaterialTheme.typography.displaySmall)
        Text(
            when {
                state.mood != null -> state.mood.hint
                hasTaste -> "Ваше любимое и похожее на него"
                else -> "Пока по популярному. Послушайте или отметьте что-нибудь, и джем подстроится"
            },
            Modifier.padding(start = 20.dp, end = 20.dp, top = 4.dp),
            color = scheme.onSurface.copy(alpha = 0.85f),
        )
        Row(
            Modifier.fillMaxWidth().height(96.dp).drawBehind { waves(accent, waves, height) }.padding(horizontal = 20.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Button(
                onClick = onStart,
                enabled = !state.jamLoading,
                modifier = Modifier.heightIn(min = 52.dp),
                colors = ButtonDefaults.buttonColors(
                    containerColor = accent, contentColor = scheme.background,
                    disabledContainerColor = accent, disabledContentColor = scheme.background,
                ),
            ) {
                if (state.jamLoading) CircularProgressIndicator(Modifier.size(20.dp), color = scheme.background, strokeWidth = 2.5.dp)
                else AppIcon(R.drawable.ic_play, null, Modifier.size(22.dp), scheme.background)
                Spacer(Modifier.width(8.dp))
                Text(if (state.jamLoading) "Собираю…" else "Включить", style = MaterialTheme.typography.titleMedium)
            }
        }
        FlowRow(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Mood.entries.forEach { mood ->
                val selected = state.mood == mood
                FilterChip(
                    selected = selected,
                    // Повторное нажатие снимает настроение: снова джем по вкусу.
                    onClick = { onMood(if (selected) null else mood) },
                    label = { Text(mood.label, maxLines = 1) },
                    shape = RoundedCornerShape(50),
                    colors = FilterChipDefaults.filterChipColors(
                        labelColor = scheme.onSurface,
                        selectedContainerColor = accent, selectedLabelColor = scheme.background,
                    ),
                    border = FilterChipDefaults.filterChipBorder(true, selected, borderColor = scheme.outline, selectedBorderColor = Color.Transparent),
                )
            }
        }
    }
}

/** Три волны справа от кнопки. К левому краю затухают, чтобы не спорить с ней. */
private fun DrawScope.waves(color: Color, count: Float, height: Float) {
    val from = size.width * 0.36f
    val width = size.width - from
    repeat(3) { line ->
        val amplitude = size.height * 0.42f * height * (1f - line * 0.28f)
        val path = Path()
        var x = 0f
        while (x <= width) {
            val t = x / width
            val y = size.height / 2 + amplitude * t * sin(t * count * 2 * PI + line * 0.7).toFloat()
            if (x == 0f) path.moveTo(from, y) else path.lineTo(from + x, y)
            x += 3f
        }
        drawPath(
            path,
            Brush.horizontalGradient(listOf(color.copy(alpha = 0f), color.copy(alpha = 0.75f - line * 0.22f)), startX = from, endX = size.width),
            style = Stroke(width = (3 - line * 0.6f).dp.toPx(), cap = StrokeCap.Round),
        )
    }
}
