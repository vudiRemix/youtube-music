//! Отличает музыку от обычных видео: в миксах и подборках YouTube они лежат вперемешку.
//! Тип ролика знает YouTube Music, а если он не ответил, остаются признаки в названии.

use crate::model::Track;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Music,
    Upload,
    Podcast,
}

/// Столько официальных записей хватает, чтобы не добирать чужими загрузками.
pub const ENOUGH: usize = 10;

#[derive(Default)]
pub struct Kinds {
    kinds: HashMap<String, Kind>,
    artists: HashSet<String>,
}

impl Kinds {
    pub fn set(&mut self, id: &str, kind: Kind) {
        self.kinds.insert(id.to_owned(), kind);
    }

    pub fn unknown(&self, tracks: &[Track]) -> Vec<String> {
        let mut seen = HashSet::new();
        tracks.iter().filter(|t| !self.kinds.contains_key(&t.id) && seen.insert(&t.id)).map(|t| t.id.clone()).collect()
    }

    /// Только музыка, в исходном порядке. Официальные записи проходят всегда, ролики обычных пользователей
    /// («Кино - Перемен» с фанатского канала) только если похожи на песню, а официальных меньше `enough`.
    /// `answered`: YouTube Music ответил, и тип роликов известен.
    pub fn only(&mut self, tracks: Vec<Track>, enough: usize, answered: bool) -> Vec<Track> {
        let is_music = |kinds: &HashMap<String, Kind>, t: &Track| kinds.get(&t.id) == Some(&Kind::Music);
        for t in tracks.iter().filter(|t| is_music(&self.kinds, t)) {
            self.artists.insert(normalize(&t.artist));
        }
        let official = tracks.iter().filter(|t| is_music(&self.kinds, t)).count();
        tracks
            .into_iter()
            .filter(|t| match self.kinds.get(&t.id) {
                Some(Kind::Music) => true,
                Some(Kind::Podcast) => false,
                _ => official < enough && self.looks_like_song(t, !answered),
            })
            .collect()
    }

    /// `any_artist`: исполнителя проверить не по чему, верим названию вида «Исполнитель - Песня».
    fn looks_like_song(&self, track: &Track, any_artist: bool) -> bool {
        let title = track.title.to_lowercase();
        if !(60..=600).contains(&track.seconds) || not_a_song(&title) || contains_any(&title, NOT_MUSIC) {
            return false;
        }
        if contains_any(&title, SONG_WORDS) {
            return true;
        }
        let Some((left, right)) = [" - ", " – ", " — ", " ― ", " | "].iter().filter_map(|d| title.split_once(d)).min_by_key(|(l, _)| l.len()) else {
            return false;
        };
        if [left, right].iter().any(|side| side.split_whitespace().count() > 5 || side.contains(['?', '!', ':'])) {
            return false;
        }
        let name = normalize(left);
        let same = |artist: &str| {
            let (a, n) = (format!(" {artist} "), format!(" {name} "));
            artist.chars().count() >= 3 && (a.contains(&n) || n.contains(&a))
        };
        any_artist || name.chars().count() >= 3 && (same(&normalize(&track.artist)) || self.artists.iter().any(|a| same(a)))
    }
}

const SONG_WORDS: &[&str] = &[
    "official video", "official audio", "official music", "official lyric", "official hd", "music video", "lyric", "премьера клипа",
    "премьера песни", "премьера трека", "ремикс", "remix", "кавер", "prod.", "текст песни",
];

/// Что люди кладут в подборки вместе с песнями: караоке, мэшапы, съёмки из зала, шутки.
const NOT_SONG: &[&str] = &[
    "karaoke", "караоке", "interview", "интервью", "mashup", "мэшап", "reaction", "реакция", "prank", "пранк", "tutorial", "slowed", "sped up",
    "nightcore", "8d audio", "trailer", "трейлер", "full album", "(live", "[live",
];
const NOT_SONG_WORDS: &[&str] = &[
    " but it s ", " but its ", " but you re ", " but youre ", " but make it ", " live at ", " live in ", " live from ", " live on ", " live version ",
    " live performance ", " tour ",
];

/// Для чужих загрузок строже: сборники, обзоры, игры и разговоры.
const NOT_MUSIC: &[&str] = &[
    "podcast", "подкаст", "gameplay", "геймплей", "let's play", "lets play", "летсплей", "minecraft", "майнкрафт", "обзор", "review", "vlog", "влог",
    "выпуск", "серия", "episode", "эпизод", "стрим", "moments", "моменты", "how to", "unboxing", "распаковка", "новости", "funny", "смешн", "сборник",
    "лучшие песни", "хиты", "greatest hits", "playlist", "плейлист", " hour",
];

fn contains_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

pub fn not_a_song(title: &str) -> bool {
    let title = title.to_lowercase();
    let words = format!(" {} ", normalize(&title));
    contains_any(&title, NOT_SONG) || contains_any(&words, NOT_SONG_WORDS) || words.ends_with(" live ")
}

fn normalize(name: &str) -> String {
    name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, title: &str, artist: &str) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(), seconds: 200, thumb: None }
    }
    fn ids(tracks: Vec<Track>) -> Vec<String> {
        tracks.into_iter().map(|t| t.id).collect()
    }

    #[test]
    fn fan_uploads_fill_a_short_list_and_talk_does_not() {
        let mut kinds = Kinds::default();
        let list = vec![
            track("talk", "Ironmouse Acting SUS to Connor", "VCubed"),
            track("laptop", "Ноутбук с ВОДЯНКОЙ — гениально или бред", "Не шарю!"),
            track("fan", "Кино - Перемен", "Hardigun"),
            track("off", "Группа крови", "Группа КИНО"),
            track("pod", "Лофи (official audio)", "Подкаст"),
        ];
        assert_eq!(kinds.unknown(&list).len(), 5);
        kinds.set("off", Kind::Music);
        kinds.set("pod", Kind::Podcast);
        kinds.set("talk", Kind::Upload);
        assert_eq!(ids(kinds.only(list.clone(), ENOUGH, true)), ["fan", "off"]);
        assert_eq!(ids(kinds.only(list, 1, true)), ["off"]);
    }

    #[test]
    fn without_an_answer_titles_decide() {
        let list = vec![track("talk", "Ironmouse Acting SUS to Connor", "VCubed"), track("fan", "Кино - Перемен", "Hardigun"), track("mix", "1 HOUR MIX - Phonk", "NTL")];
        assert_eq!(ids(Kinds::default().only(list, ENOUGH, false)), ["fan"]);
    }

    #[test]
    fn jokes_and_concert_footage() {
        for junk in ["Treat You Better (Karaoke Version)", "the hills but you're in the bathroom", "Never Gonna Give You Up (Live at Rock Gala)", "Never Gonna Give You Up Miami live", "Wicked Games - After Hours Til Dawn Tour"] {
            assert!(not_a_song(junk), "{junk}");
        }
        for song in ["Live Forever", "Tourniquet", "Nothing But Thieves", "Группа крови"] {
            assert!(!not_a_song(song), "{song}");
        }
    }
}
