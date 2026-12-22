package app.ohang.ui.components

import android.content.Context
import android.graphics.Bitmap
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalContext
import androidx.core.graphics.scale
import coil3.SingletonImageLoader
import coil3.request.ImageRequest
import coil3.request.allowHardware
import coil3.toBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Фоновый цвет в тон обложке. Пока обложка грузится, держится прошлый, потом плавно меняется. */
@Composable
fun rememberCoverColor(url: String?, neutral: Color, text: Color): Color {
    val context = LocalContext.current
    val color by produceState(neutral, url) { value = url?.let { coverColor(context, it, text) } ?: neutral }
    return animateColorAsState(color, tween(600), label = "cover").value
}

private suspend fun coverColor(context: Context, url: String, text: Color): Color? {
    // Аппаратный bitmap нельзя читать по пикселям.
    val request = ImageRequest.Builder(context).data(url).size(64).allowHardware(false).build()
    val image = SingletonImageLoader.get(context).execute(request).image ?: return null
    return withContext(Dispatchers.Default) {
        val small: Bitmap = image.toBitmap().scale(24, 24)
        val pixels = IntArray(24 * 24)
        small.getPixels(pixels, 0, 24, 0, 0, 24, 24)
        backdrop(pixels, text)
    }
}

/**
 * Самый заметный оттенок картинки, затемнённый так, чтобы [text] на нём читался (контраст не ниже 4,5).
 * null, если картинка почти без цвета.
 */
fun backdrop(pixels: IntArray, text: Color): Color? {
    val weight = FloatArray(HUES)
    val hueSum = FloatArray(HUES)
    val saturationSum = FloatArray(HUES)
    val hsv = FloatArray(3)
    for (pixel in pixels) {
        android.graphics.Color.colorToHSV(pixel, hsv)
        val (hue, saturation, value) = hsv
        // Чёрные поля и серое не считаем: у них нет своего оттенка.
        if (value < 0.15f || saturation < 0.15f) continue
        val bin = (hue / 360f * HUES).toInt().coerceIn(0, HUES - 1)
        val w = saturation * value
        weight[bin] += w
        hueSum[bin] += hue * w
        saturationSum[bin] += saturation * w
    }
    val best = weight.indices.maxBy { weight[it] }
    if (weight[best] < pixels.size * 0.02f) return null
    val hue = hueSum[best] / weight[best]
    val saturation = (saturationSum[best] / weight[best]).coerceAtMost(0.65f)
    var value = 0.42f
    while (value > 0.1f) {
        val color = Color.hsv(hue, saturation, value)
        if ((text.luminance() + 0.05f) / (color.luminance() + 0.05f) >= 4.5f) return color
        value -= 0.02f
    }
    return Color.hsv(hue, saturation, value)
}

private const val HUES = 18
