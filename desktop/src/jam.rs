//! «Мой джем»: микс из того, что человек уже слушает и лайкает, и похожего на это.

use crate::error::{Error, Result};
use crate::model::{Track, primary_artist};
use crate::music::not_a_song;
use crate::youtube::Source;
use fastrand::Rng;
use std::collections::{HashMap, HashSet};

pub struct Mood {
    pub label: &'static str,
    pub hint: &'static str,
    /// Дописываются к имени исполнителя при поиске подборок.
    ru: &'static str,
    en: &'static str,
    /// Подборки без исполнителя.
    general: &'static [&'static str],
}

pub const MOODS: [Mood; 6] = [
    Mood { label: "Спокойное", hint: "Выдохнуть и никуда не спешить", ru: "спокойные", en: "chill", general: &["chill songs", "спокойные песни"] },
    Mood { label: "Бодрое", hint: "Проснуться, побегать, разогнаться", ru: "бодрые", en: "workout", general: &["workout songs", "бодрые песни"] },
    Mood { label: "Грустное", hint: "Когда хочется погрустить", ru: "грустные", en: "sad", general: &["sad songs", "грустные песни"] },
    Mood { label: "Тусовка", hint: "Погромче и для компании", ru: "танцевальные", en: "party", general: &["party songs", "песни для вечеринки"] },
    Mood { label: "Романтика", hint: "Про любовь", ru: "о любви", en: "love songs", general: &["love songs", "песни о любви"] },
    Mood { label: "Фокус", hint: "Без слов, чтобы не отвлекало", ru: "", en: "", general: &["focus music instrumental", "lofi study beats", "ambient study music"] },
];

const POPULAR: [&str; 2] = ["top hits this week", "популярные песни сейчас"];
const PARTS: usize = 4;
pub const SIZE: usize = 40;
pub const PER_ARTIST: usize = 4;
pub const MIN_SIZE: usize = 25;
const ENOUGH: usize = 10;
const MAX_TRIES: usize = 3;
const LIKED: usize = 60;

/// Что человек слушает: от этого джем отталкивается.
#[derive(Default)]
pub struct Taste {
    pub liked: Vec<Track>,
    pub top: Vec<Track>,
    pub recent: Vec<Track>,
}

enum Part {
    Radio(Track),
    Collection { query: String, choices: usize, artist: Option<String> },
}

pub fn build(source: &impl Source, taste: Taste, mood: Option<&Mood>, seed: u64) -> Result<Vec<Track>> {
    let mut rng = Rng::with_seed(seed);
    let mut liked = taste.liked;
    rng.shuffle(&mut liked);
    liked.truncate(LIKED);

    // В истории бывают и обычные видео: похожее на них в джеме не нужно.
    let known = source.only_music(unique([&liked[..], &taste.top, &taste.recent].concat()), usize::MAX);
    let music: HashSet<&str> = known.iter().map(|t| t.id.as_str()).collect();
    let only = |list: &[Track]| -> Vec<Track> { list.iter().filter(|t| music.contains(t.id.as_str())).cloned().collect() };
    let (liked, mut top, mut recent) = (only(&liked), only(&taste.top), only(&taste.recent));

    let parts: Vec<Part> = match mood {
        None if known.is_empty() => POPULAR.iter().map(|q| Part::Collection { query: q.to_string(), choices: 4, artist: None }).collect(),
        None => {
            rng.shuffle(&mut top);
            rng.shuffle(&mut recent);
            let mut rest = known.clone();
            rng.shuffle(&mut rest);
            let seeds: Vec<Track> = liked.iter().take(2).chain(top.iter().take(1)).chain(recent.iter().take(1)).chain(&rest).cloned().collect();
            unique(seeds).into_iter().take(PARTS).map(Part::Radio).collect()
        }
        Some(mood) => {
            // Кого слушают чаще, тот чаще и попадёт в выборку: повторы убираем после перемешивания.
            let mut names: Vec<String> = liked.iter().chain(&top).chain(&recent).map(|t| primary_artist(&t.artist).to_owned()).filter(|n| !n.is_empty()).collect();
            rng.shuffle(&mut names);
            let mut seen = HashSet::new();
            names.retain(|n| seen.insert(n.clone()));
            names.truncate(if mood.ru.is_empty() { 0 } else { PARTS - 1 });
            let mut general = mood.general.to_vec();
            rng.shuffle(&mut general);
            general.truncate(PARTS - names.len());
            let own = names.into_iter().map(|name| {
                let word = if name.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)) { mood.ru } else { mood.en };
                Part::Collection { query: format!("{name} {word}"), choices: 3, artist: Some(name) }
            });
            own.chain(general.into_iter().map(|q| Part::Collection { query: q.to_owned(), choices: 5, artist: None })).collect()
        }
    };

    let results: Vec<Result<Vec<Track>>> = std::thread::scope(|scope| {
        let jobs: Vec<_> = parts.into_iter().map(|part| (part, rng.fork())).map(|(part, rng)| scope.spawn(move || fetch(source, part, rng))).collect();
        jobs.into_iter().map(|job| job.join().unwrap_or_else(|_| Err(Error::Broken("джем".into())))).collect()
    });
    let mut error = None;
    let mut found = vec![];
    for result in results {
        match result {
            Ok(tracks) if !tracks.is_empty() => found.push(tracks),
            Ok(_) => {}
            Err(e) => error = error.or(Some(e)),
        }
    }
    if found.is_empty() {
        return Err(error.unwrap_or(Error::Unavailable("Не получилось собрать джем. Попробуйте ещё раз".into())));
    }
    // Без настроения подмешиваем знакомое, чтобы джем не состоял из одних новинок.
    if mood.is_none() {
        let mut familiar = known.clone();
        rng.shuffle(&mut familiar);
        familiar.truncate(8);
        found.push(familiar);
    }
    Ok(mix(found))
}

fn fetch(source: &impl Source, part: Part, mut rng: Rng) -> Result<Vec<Track>> {
    match part {
        Part::Radio(seed) => {
            let similar = source.radio(&seed.id)?;
            Ok(std::iter::once(seed).chain(similar.into_iter().filter(|t| !not_a_song(&t.title))).collect())
        }
        // Одна из первых подборок по запросу, в случайном порядке: два джема подряд не должны совпадать.
        Part::Collection { query, choices, artist } => {
            let mut suitable: Vec<_> = source.collections(&query)?.into_iter().filter(|c| c.count < 0 || (8..=500).contains(&c.count)).collect();
            if let Some(name) = artist.map(|a| a.to_lowercase()) {
                let about: Vec<_> = suitable.iter().filter(|c| c.title.to_lowercase().contains(&name)).cloned().collect();
                if !about.is_empty() {
                    suitable = about;
                }
            }
            suitable.truncate(choices);
            rng.shuffle(&mut suitable);
            // Подборки из часовых миксов почти целиком отсеиваются, тогда пробуем следующую.
            let mut best: Vec<Track> = vec![];
            for collection in suitable.iter().take(MAX_TRIES) {
                let tracks: Vec<Track> =
                    source.collection_tracks(&collection.id)?.into_iter().filter(|t| (60..=600).contains(&t.seconds) && !not_a_song(&t.title)).collect();
                if tracks.len() > best.len() {
                    best = tracks;
                }
                if best.len() >= ENOUGH {
                    break;
                }
            }
            rng.shuffle(&mut best);
            best.truncate(20);
            Ok(best)
        }
    }
}

/// По очереди из каждой части, без повторов и не больше [`PER_ARTIST`] треков одного исполнителя.
/// Если с этим ограничением джем выходит короче [`MIN_SIZE`], добираем отложенными.
fn mix(parts: Vec<Vec<Track>>) -> Vec<Track> {
    let mut ids = HashSet::new();
    let mut by_artist: HashMap<String, usize> = HashMap::new();
    let (mut mixed, mut spare) = (vec![], vec![]);
    for i in 0..parts.iter().map(Vec::len).max().unwrap_or(0) {
        for track in parts.iter().filter_map(|p| p.get(i)) {
            if !ids.insert(track.id.as_str()) {
                continue;
            }
            let artist = primary_artist(&track.artist).to_lowercase();
            let count = by_artist.entry(artist.clone()).or_default();
            if !artist.is_empty() && *count >= PER_ARTIST {
                spare.push(track.clone());
                continue;
            }
            *count += 1;
            mixed.push(track.clone());
        }
    }
    let missing = MIN_SIZE.saturating_sub(mixed.len());
    mixed.extend(spare.into_iter().take(missing));
    mixed.truncate(SIZE);
    mixed
}

fn unique(tracks: Vec<Track>) -> Vec<Track> {
    let mut seen = HashSet::new();
    tracks.into_iter().filter(|t| seen.insert(t.id.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Collection;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        seeds: Mutex<Vec<String>>,
        queries: Mutex<Vec<String>>,
        videos: Vec<String>,
        one_artist: bool,
        offline: bool,
    }

    fn track(id: String, artist: &str, seconds: u32) -> Track {
        Track { id, title: "Песня".into(), artist: artist.into(), seconds, thumb: None }
    }

    impl Source for Fake {
        fn radio(&self, id: &str) -> Result<Vec<Track>> {
            self.seeds.lock().unwrap().push(id.into());
            Ok((0..20).map(|i| track(format!("{id}-r{i}"), &format!("Новый {id} {i}"), 200)).collect())
        }
        fn collections(&self, query: &str) -> Result<Vec<Collection>> {
            if self.offline {
                return Err(Error::Network("нет".into()));
            }
            self.queries.lock().unwrap().push(query.into());
            let list = |id: &str, count| Collection { id: format!("{id}:{query}"), title: query.into(), count, ..Default::default() };
            Ok(vec![list("hours", 40), list("tiny", 3), list("songs", 40)])
        }
        fn collection_tracks(&self, id: &str) -> Result<Vec<Track>> {
            let seconds = if id.starts_with("hours") { 3600 } else { 200 };
            Ok((0..30).map(|i| track(format!("{id}-{i}"), &if self.one_artist { "relaxdaily".into() } else { format!("Автор {id} {i}") }, seconds)).collect())
        }
        fn only_music(&self, tracks: Vec<Track>, _: usize) -> Vec<Track> {
            tracks.into_iter().filter(|t| !self.videos.contains(&t.id)).collect()
        }
    }

    fn taste() -> Taste {
        Taste { liked: vec![track("w1".into(), "The Weeknd, Ariana Grande", 200), track("m1".into(), "Мияги & Эндшпиль", 217), track("v1".into(), "VCubed", 182)], ..Default::default() }
    }

    #[test]
    fn grows_from_liked_music_only() {
        let fake = Fake { videos: vec!["v1".into()], ..Default::default() };
        let jam = build(&fake, taste(), None, 1).unwrap();
        let mut seeds = fake.seeds.into_inner().unwrap();
        seeds.sort();
        assert_eq!(seeds, ["m1", "w1"]);
        assert_eq!(jam.len(), SIZE);
        assert!(jam.iter().any(|t| t.id == "w1") && !jam.iter().any(|t| t.id == "v1"));
    }

    #[test]
    fn mood_speaks_the_language_of_the_artist() {
        let fake = Fake { videos: vec!["v1".into()], ..Default::default() };
        for seed in 0..5 {
            assert!(build(&fake, taste(), Some(&MOODS[2]), seed).unwrap().len() >= MIN_SIZE);
        }
        let queries = fake.queries.into_inner().unwrap();
        assert!(queries.contains(&"The Weeknd sad".into()) && queries.contains(&"Мияги грустные".into()) && queries.contains(&"sad songs".into()), "{queries:?}");
    }

    #[test]
    fn one_artist_is_still_a_jam_and_no_network_is_an_error() {
        let fake = Fake { one_artist: true, ..Default::default() };
        assert_eq!(build(&fake, Taste::default(), Some(&MOODS[5]), 1).unwrap().len(), MIN_SIZE);
        let fake = Fake { offline: true, ..Default::default() };
        assert_eq!(build(&fake, Taste::default(), None, 1), Err(Error::Network("нет".into())));
    }

    #[test]
    #[ignore]
    fn live_jams() {
        let yt = crate::youtube::YouTube::new(crate::youtube::http());
        let liked = || vec![track("4NRXx6U8ABQ".into(), "The Weeknd", 262), track("dQw4w9WgXcQ".into(), "Rick Astley", 213)];
        for mood in std::iter::once(None).chain(MOODS.iter().map(Some)) {
            let jam = build(&yt, Taste { liked: liked(), ..Default::default() }, mood, 7).unwrap();
            println!("LIVE {}: {}; {}", mood.map_or("По вкусу", |m| m.label), jam.len(), jam.iter().take(6).map(|t| format!("{} - {}", t.artist, t.title)).collect::<Vec<_>>().join(", "));
            assert!(jam.len() >= 15);
        }
    }
}
