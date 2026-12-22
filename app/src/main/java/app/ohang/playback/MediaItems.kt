package app.ohang.playback

import android.net.Uri
import android.os.Bundle
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import app.ohang.data.db.Track

/** В очереди плеера лежит id трека, а настоящая ссылка находится в момент загрузки: ссылки YouTube живут недолго. */
object TrackUri {
    private const val SCHEME = "ohang"

    fun of(trackId: String): Uri = Uri.Builder().scheme(SCHEME).authority("track").appendPath(trackId).build()

    fun trackId(uri: Uri): String? = uri.takeIf { it.scheme == SCHEME }?.lastPathSegment
}

private const val KEY_DURATION = "durationSec"
private const val KEY_THUMB = "thumbUrl"
private const val KEY_SIMILAR = "similar"

/** [similar]: трек добавил режим похожих, а не человек. Такие можно убрать из очереди одним нажатием. */
fun Track.toMediaItem(similar: Boolean = false): MediaItem = MediaItem.Builder()
    .setMediaId(id)
    .setUri(TrackUri.of(id))
    .setMediaMetadata(
        MediaMetadata.Builder()
            .setTitle(title)
            .setArtist(artist)
            .setArtworkUri(Uri.parse(artwork))
            .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
            .setIsPlayable(true)
            .setIsBrowsable(false)
            .setExtras(Bundle().apply {
                putLong(KEY_DURATION, durationSec)
                putString(KEY_THUMB, thumbUrl)
                putBoolean(KEY_SIMILAR, similar)
            })
            .build(),
    )
    .build()

val MediaItem.isSimilar: Boolean get() = mediaMetadata.extras?.getBoolean(KEY_SIMILAR) ?: false

fun MediaItem.toTrack(): Track = Track(
    id = mediaId,
    title = mediaMetadata.title?.toString().orEmpty(),
    artist = mediaMetadata.artist?.toString().orEmpty(),
    durationSec = mediaMetadata.extras?.getLong(KEY_DURATION) ?: 0,
    thumbUrl = mediaMetadata.extras?.getString(KEY_THUMB),
)
