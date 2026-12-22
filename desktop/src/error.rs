use std::fmt;

/// Ошибки, которые видит человек: текст показывается как есть.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Нет сети или сайт не ответил.
    Network(String),
    /// Этот трек не сыграть, но следующий можно.
    Unavailable(String),
    /// YouTube просит доказать, что мы не бот. Пропуск треков не поможет.
    Blocked,
    /// Не хватает yt-dlp.
    NoTool,
    /// YouTube поменял формат или yt-dlp устарел.
    Broken(String),
    Disk(String),
    /// Вход в аккаунт истёк.
    SignedOut,
    /// Аккаунту отказали: код ответа и причина.
    Refused(u16, String),
    /// Нас попросили остановиться: показывать нечего.
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Network(_) => write!(f, "Нет связи с YouTube. Проверьте интернет"),
            Error::Unavailable(why) => write!(f, "{why}"),
            Error::Blocked => write!(f, "YouTube просит подтвердить, что вы не бот. Обычно это проходит само, попробуйте позже"),
            Error::NoTool => write!(f, "Для звука нужен yt-dlp. Установите его в настройках"),
            Error::Broken(why) => write!(f, "YouTube ответил непонятно. Попробуйте обновить yt-dlp в настройках ({why})"),
            Error::Disk(why) => write!(f, "Не удалось записать файл: {why}"),
            Error::SignedOut => write!(f, "Вход в аккаунт истёк. Войдите снова"),
            Error::Refused(_, why) => write!(f, "{why}"),
            Error::Cancelled => write!(f, "Отменено"),
        }
    }
}

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        Error::Network(e.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Disk(e.to_string())
    }
}
