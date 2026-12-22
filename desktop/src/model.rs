use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub seconds: u32,
    #[serde(default)]
    pub thumb: Option<String>,
}

/// Подборка на YouTube, `count` меньше нуля: сайт не сказал, сколько в ней треков.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collection {
    pub id: String,
    pub title: String,
    pub author: String,
    pub thumb: Option<String>,
    pub count: i64,
}

/// «ARJN, KDS, FIFTY4» → «ARJN»: по полному списку имён подборок не найти.
pub fn primary_artist(artist: &str) -> &str {
    let lower = artist.to_lowercase();
    // Длина в байтах при смене регистра может измениться, поэтому такие имена не режем.
    if lower.len() != artist.len() {
        return artist.trim();
    }
    let end = [",", " & ", " x ", " feat ", " feat. ", " ft ", " ft. "].iter().filter_map(|s| lower.find(s)).min();
    artist[..end.unwrap_or(artist.len())].trim()
}

/// «4:45» и «1:02:03» в секунды.
pub fn parse_duration(text: &str) -> Option<u32> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0u32, |sum, part| part.parse::<u32>().ok().map(|n| sum * 60 + n))
}

pub fn format_duration(seconds: u32) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// «1 трек», «3 трека», «12 треков».
pub fn tracks_count(n: usize) -> String {
    let word = match (n % 100, n % 10) {
        (11..=14, _) => "треков",
        (_, 1) => "трек",
        (_, 2..=4) => "трека",
        _ => "треков",
    };
    format!("{n} {word}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(parse_duration("4:45"), Some(285));
        assert_eq!(parse_duration("1:02:03"), Some(3723));
        assert_eq!(parse_duration("В эфире"), None);
        assert_eq!(format_duration(285), "4:45");
        assert_eq!(format_duration(3723), "1:02:03");
    }

    #[test]
    fn words_and_names() {
        assert_eq!([1, 3, 11, 12, 21, 25].map(tracks_count), ["1 трек", "3 трека", "11 треков", "12 треков", "21 трек", "25 треков"]);
        assert_eq!(primary_artist("ARJN, KDS, FIFTY4"), "ARJN");
        assert_eq!(primary_artist("Мияги & Эндшпиль"), "Мияги");
        assert_eq!(primary_artist("Kavinsky feat. Lovefoxxx"), "Kavinsky");
    }
}
