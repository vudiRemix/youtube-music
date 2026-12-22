package app.ohang.data.youtube

import java.io.IOException
import org.schabi.newpipe.extractor.exceptions.AgeRestrictedContentException
import org.schabi.newpipe.extractor.exceptions.ContentNotAvailableException
import org.schabi.newpipe.extractor.exceptions.ExtractionException
import org.schabi.newpipe.extractor.exceptions.GeographicRestrictionException
import org.schabi.newpipe.extractor.exceptions.PaidContentException
import org.schabi.newpipe.extractor.exceptions.PrivateContentException
import org.schabi.newpipe.extractor.exceptions.ReCaptchaException
import org.schabi.newpipe.extractor.exceptions.SignInConfirmNotBotException

/** Ошибка с текстом, который можно показать пользователю как есть. */
abstract class UserFacingException(message: String, cause: Throwable? = null) : IOException(message, cause)

/** Отказ YouTube при поиске или воспроизведении. Повторять запрос сразу бессмысленно. */
sealed class YouTubeException(message: String, cause: Throwable?) : UserFacingException(message, cause)

/** Не играет конкретный трек; остальные могут играть. */
class TrackUnavailableException(message: String, cause: Throwable? = null) : YouTubeException(message, cause)

/** YouTube временно не отвечает этому подключению: следующий трек тоже не заиграет. */
class BlockedException(cause: Throwable? = null) :
    YouTubeException("YouTube временно ограничил запросы с этой сети. Подождите или смените сеть", cause)

/** Скорее всего, YouTube поменял сайт и нужно обновить NewPipeExtractor. */
class ExtractorBrokenException(cause: Throwable? = null) :
    YouTubeException("Не удалось разобрать ответ YouTube. Возможно, приложению нужно обновление", cause)

fun Throwable.toYouTubeException(): IOException = when (this) {
    is YouTubeException -> this
    is SignInConfirmNotBotException, is ReCaptchaException -> BlockedException(this)
    is AgeRestrictedContentException -> TrackUnavailableException("Трек с возрастным ограничением", this)
    is GeographicRestrictionException -> TrackUnavailableException("Трек недоступен в вашей стране", this)
    is PrivateContentException -> TrackUnavailableException("Автор закрыл доступ к треку", this)
    is PaidContentException -> TrackUnavailableException("Трек доступен только платно", this)
    is ContentNotAvailableException -> TrackUnavailableException("Трек недоступен на YouTube", this)
    is ExtractionException -> ExtractorBrokenException(this)
    is IOException -> this
    else -> ExtractorBrokenException(this)
}

/** Текст для пользователя. */
fun Throwable.userMessage(): String =
    generateSequence(this) { it.cause }.firstOrNull { it is UserFacingException }?.message
        ?: if (this is IOException) "Нет связи с YouTube. Проверьте интернет" else message ?: "Неизвестная ошибка"
