//! Всё, что не требует аккаунта: поиск, подборки, похожие. Звук достаёт `ytdlp`.

use crate::error::{Error, Result};
use crate::model::{Collection, Track, parse_duration};
use crate::music::{Kind, Kinds};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::Duration;

/// Из чего собираются миксы. Отдельно, чтобы проверять сборку без сети.
pub trait Source: Sync {
    /// Похожие на трек, без него самого.
    fn radio(&self, id: &str) -> Result<Vec<Track>>;
    fn collections(&self, query: &str) -> Result<Vec<Collection>>;
    fn collection_tracks(&self, id: &str) -> Result<Vec<Track>>;
    fn only_music(&self, tracks: Vec<Track>, enough: usize) -> Vec<Track>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Filter {
    #[default]
    Songs,
    Videos,
    Playlists,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub tracks: Vec<Track>,
    pub collections: Vec<Collection>,
    /// Поиск по песням недоступен, показаны видео.
    pub fell_back: bool,
    pub filter: Filter,
    pub next: Option<String>,
}

/// Что человек вставил в поиск вместо слов.
#[derive(Debug, PartialEq)]
pub enum Link {
    Track(String),
    Playlist(String),
}

struct Site {
    origin: &'static str,
    client: &'static str,
    version: &'static str,
}

const MAIN: Site = Site { origin: "https://www.youtube.com", client: "WEB", version: "2.20261201.00.00" };
const MUSIC: Site = Site { origin: "https://music.youtube.com", client: "WEB_REMIX", version: "1.20261201.01.00" };
/// Регион задан явно: для части стран YouTube отвечает ошибкой 400.
const REGION: &str = "US";
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";

pub fn http() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .user_agent(AGENT)
        .build()
        .into()
}

pub struct YouTube {
    http: ureq::Agent,
    kinds: Mutex<Kinds>,
}

impl YouTube {
    pub fn new(http: ureq::Agent) -> Self {
        Self { http, kinds: Mutex::default() }
    }

    fn post(&self, site: &Site, endpoint: &str, mut body: Value) -> Result<Value> {
        body["context"] = json!({"client": {"clientName": site.client, "clientVersion": site.version, "hl": "ru", "gl": REGION}});
        let mut response = self
            .http
            .post(format!("{}/youtubei/v1/{endpoint}?prettyPrint=false", site.origin))
            .header("Origin", site.origin)
            .config()
            .timeout_global(Some(Duration::from_secs(40)))
            .build()
            .send_json(&body)?;
        response.body_mut().with_config().limit(30 << 20).read_json().map_err(Error::from)
    }

    pub fn search(&self, query: &str, filter: Filter) -> Result<Page> {
        if filter != Filter::Songs {
            return self.search_main(query, filter);
        }
        // Поиск песен идёт через YouTube Music, который открыт не во всех странах.
        let songs = self.post(&MUSIC, "search", json!({"query": query, "params": "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D"}));
        if let Ok(page) = songs.map(|json| self.page(&json, filter)) {
            if !page.tracks.is_empty() {
                return Ok(page);
            }
        }
        let mut page = self.search_main(query, Filter::Videos)?;
        let songs = self.only_music(page.tracks.clone(), usize::MAX);
        // Если песен не нашлось совсем, лучше показать всё, чем пустой экран.
        if !songs.is_empty() {
            page.tracks = songs;
        }
        page.fell_back = true;
        Ok(page)
    }

    fn search_main(&self, query: &str, filter: Filter) -> Result<Page> {
        let params = if filter == Filter::Playlists { "EgIQAw%3D%3D" } else { "EgIQAQ%3D%3D" };
        Ok(self.page(&self.post(&MAIN, "search", json!({"query": query, "params": params}))?, filter))
    }

    pub fn more(&self, page: &Page) -> Result<Page> {
        let Some(token) = &page.next else { return Ok(Page::default()) };
        let site = if page.filter == Filter::Songs { &MUSIC } else { &MAIN };
        let mut next = self.page(&self.post(site, "search", json!({"continuation": token}))?, page.filter);
        next.fell_back = page.fell_back;
        if page.fell_back {
            next.tracks = self.only_music(next.tracks, usize::MAX);
        }
        Ok(next)
    }

    fn page(&self, json: &Value, filter: Filter) -> Page {
        Page {
            tracks: if filter == Filter::Playlists { vec![] } else { self.known(parse_tracks(json)) },
            collections: if filter == Filter::Playlists { parse_collections(json) } else { vec![] },
            fell_back: false,
            filter,
            next: next_token(json),
        }
    }

    /// Каналы вида «Исполнитель - Topic» и VEVO это всегда музыка, про них спрашивать не нужно.
    fn known(&self, tracks: Vec<Track>) -> Vec<Track> {
        let mut kinds = self.kinds.lock().unwrap();
        tracks
            .into_iter()
            .map(|mut t| {
                if t.artist.ends_with(" - Topic") || t.artist.ends_with("VEVO") {
                    kinds.set(&t.id, Kind::Music);
                }
                if let Some(name) = t.artist.strip_suffix(" - Topic") {
                    t.artist = name.to_owned();
                }
                t
            })
            .collect()
    }

    /// Название и треки. Длинные подборки приходят страницами по сто штук.
    pub fn playlist(&self, id: &str, max: usize) -> Result<(String, Vec<Track>)> {
        let mut json = self.post(&MAIN, "browse", json!({"browseId": format!("VL{id}")}))?;
        let title = first(&json, "playlistMetadataRenderer").and_then(|m| m["title"].as_str()).unwrap_or("Плейлист").to_owned();
        let mut tracks: Vec<Track> = vec![];
        loop {
            let before = tracks.len();
            for track in self.known(parse_tracks(&json)) {
                if !tracks.iter().any(|t| t.id == track.id) {
                    tracks.push(track);
                }
            }
            let next = next_token(&json);
            if tracks.len() == before || tracks.len() >= max || next.is_none() {
                break;
            }
            json = self.post(&MAIN, "browse", json!({"continuation": next}))?;
        }
        if tracks.is_empty() {
            return Err(Error::Unavailable("Плейлист пуст или закрыт".into()));
        }
        Ok((title, tracks))
    }

    pub fn track(&self, id: &str) -> Result<Track> {
        // Страница микса начинается с самого трека. Для обычных видео микса нет, тогда ищем по идентификатору.
        let json = self.post(&MAIN, "next", json!({"videoId": id, "playlistId": format!("RD{id}")}))?;
        let found = self.known(parse_tracks(&json)).into_iter().find(|t| t.id == id);
        found
            .or_else(|| self.search_main(&format!("\"{id}\""), Filter::Videos).ok()?.tracks.into_iter().find(|t| t.id == id))
            .ok_or_else(|| Error::Unavailable("Видео по ссылке не нашлось".into()))
    }

    /// Спрашивает у YouTube Music типы роликов. Один запрос на сотню штук.
    fn load_kinds(&self, ids: &[String]) -> Result<()> {
        for batch in ids.chunks(100) {
            let json = self.post(&MUSIC, "music/get_queue", json!({"videoIds": batch}))?;
            let mut kinds = self.kinds.lock().unwrap();
            for (id, kind) in parse_kinds(&json) {
                kinds.set(&id, kind);
            }
        }
        Ok(())
    }
}

impl Source for YouTube {
    /// Бесконечный микс YouTube на основе трека. На обычные видео его не составляют, тогда список пуст.
    fn radio(&self, id: &str) -> Result<Vec<Track>> {
        let json = self.post(&MAIN, "next", json!({"videoId": id, "playlistId": format!("RD{id}")}))?;
        let mix = parse_panel(&json).into_iter().filter(|t| t.id != id && (30..=900).contains(&t.seconds)).collect();
        Ok(self.only_music(self.known(mix), crate::music::ENOUGH))
    }

    fn collections(&self, query: &str) -> Result<Vec<Collection>> {
        Ok(self.search_main(query, Filter::Playlists)?.collections)
    }

    /// Для микса хватает первой страницы: это до ста треков одним запросом.
    fn collection_tracks(&self, id: &str) -> Result<Vec<Track>> {
        Ok(self.only_music(self.playlist(id, 1)?.1, crate::music::ENOUGH))
    }

    fn only_music(&self, tracks: Vec<Track>, enough: usize) -> Vec<Track> {
        let unknown = self.kinds.lock().unwrap().unknown(&tracks);
        let answered = self.load_kinds(&unknown).is_ok();
        self.kinds.lock().unwrap().only(tracks, enough, answered)
    }
}

pub fn parse_link(text: &str) -> Option<Link> {
    let text = text.trim();
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    let param = |name: &str| {
        let query = path.split_once('?')?.1.split('#').next()?;
        query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('=')).filter(|v| is_id(v)).map(str::to_owned)
    };
    let segment = |prefix: &str| path.strip_prefix(prefix)?.split(['?', '/', '#']).next().filter(|v| is_id(v)).map(str::to_owned);
    match host {
        "youtu.be" => segment("").map(Link::Track),
        "youtube.com" | "music.youtube.com" => match (param("v"), param("list")) {
            (Some(v), Some(list)) if list.starts_with("RD") => Some(Link::Track(v)),
            (_, Some(list)) => Some(Link::Playlist(list)),
            (Some(v), None) => Some(Link::Track(v)),
            _ => segment("shorts/").map(Link::Track),
        },
        _ => None,
    }
}

pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn walk<'a>(value: &'a Value, key: &str, visit: &mut impl FnMut(&'a Value)) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if k == key {
                    visit(v);
                }
                walk(v, key, visit);
            }
        }
        Value::Array(list) => list.iter().for_each(|v| walk(v, key, visit)),
        _ => {}
    }
}

fn all<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut found = vec![];
    walk(value, key, &mut |v| found.push(v));
    found
}

pub fn first<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map.get(key).or_else(|| map.values().find_map(|v| first(v, key))),
        Value::Array(list) => list.iter().find_map(|v| first(v, key)),
        _ => None,
    }
}

pub fn text(value: &Value) -> String {
    if let Some(s) = value["simpleText"].as_str().or_else(|| value["content"].as_str()) {
        return s.to_owned();
    }
    value["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect()
}

/// Обложка из картинок ролика. С YouTube Music приходят квадратные, у видео их выбирает `covers`.
fn square_thumb(value: &Value) -> Option<String> {
    let url = first(value, "thumbnails")?.as_array()?.last()?["url"].as_str()?;
    url.contains("googleusercontent.com").then(|| url.to_owned())
}

pub fn parse_tracks(json: &Value) -> Vec<Track> {
    let mut tracks: Vec<Track> = vec![];
    tracks.extend(all(json, "musicResponsiveListItemRenderer").into_iter().filter_map(parse_song));
    tracks.extend(all(json, "videoRenderer").into_iter().filter_map(parse_video));
    tracks.extend(all(json, "playlistVideoRenderer").into_iter().filter_map(parse_video));
    tracks.extend(all(json, "lockupViewModel").into_iter().filter_map(parse_lockup_video));
    tracks.extend(parse_panel(json));
    tracks
}

fn parse_panel(json: &Value) -> Vec<Track> {
    all(json, "playlistPanelVideoRenderer").into_iter().filter_map(parse_video).collect()
}

/// Трансляции без длительности отсеиваются: их не перемотать и не скачать.
fn parse_video(v: &Value) -> Option<Track> {
    let owner = ["longBylineText", "shortBylineText", "ownerText"].iter().map(|k| text(&v[*k])).find(|t| !t.is_empty());
    Some(Track {
        id: v["videoId"].as_str().filter(|id| is_id(id))?.to_owned(),
        title: text(&v["title"]),
        artist: owner.unwrap_or_default(),
        seconds: parse_duration(&text(&v["lengthText"]))?,
        thumb: None,
    })
}

fn parse_song(v: &Value) -> Option<Track> {
    let id = v["playlistItemData"]["videoId"].as_str().or_else(|| first(v, "watchEndpoint")?["videoId"].as_str()).filter(|id| is_id(id))?;
    let column = |i: usize| &v["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"];
    // «Исполнители • Альбом • 4:45»
    let details = text(column(1));
    let parts: Vec<&str> = details.split(" • ").collect();
    let seconds = parts.iter().rev().find_map(|p| parse_duration(p))?;
    Some(Track { id: id.to_owned(), title: text(column(0)), artist: parts[0].to_owned(), seconds, thumb: square_thumb(v) })
}

fn parse_lockup_video(v: &Value) -> Option<Track> {
    if v["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO" {
        return None;
    }
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let rows = &meta["metadata"]["contentMetadataViewModel"]["metadataRows"];
    let seconds = all(&v["contentImage"], "thumbnailBadgeViewModel").into_iter().find_map(|b| parse_duration(b["text"].as_str()?))?;
    Some(Track {
        id: v["contentId"].as_str().filter(|id| is_id(id))?.to_owned(),
        title: text(&meta["title"]),
        artist: text(&rows[0]["metadataParts"][0]["text"]),
        seconds,
        thumb: None,
    })
}

pub fn parse_collections(json: &Value) -> Vec<Collection> {
    let lockups = all(json, "lockupViewModel").into_iter().filter(|v| v["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST").filter_map(|v| {
        let meta = &v["metadata"]["lockupMetadataViewModel"];
        let badge = all(&v["contentImage"], "thumbnailBadgeViewModel").into_iter().find_map(|b| number(b["text"].as_str()?));
        Some(Collection {
            id: v["contentId"].as_str().filter(|id| is_id(id))?.to_owned(),
            title: text(&meta["title"]),
            author: text(&meta["metadata"]["contentMetadataViewModel"]["metadataRows"][0]["metadataParts"][0]["text"]),
            thumb: first(&v["contentImage"], "sources").and_then(|s| s.as_array()?.last()?["url"].as_str().map(str::to_owned)),
            count: badge.unwrap_or(-1),
        })
    });
    lockups.collect()
}

fn number(text: &str) -> Option<i64> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn next_token(json: &Value) -> Option<String> {
    let music = first(json, "nextContinuationData").and_then(|c| c["continuation"].as_str());
    music.map(str::to_owned).or_else(|| next_page(json))
}

/// Такие же команды есть у кнопок-фильтров, поэтому берём только из конца списка.
pub fn next_page(json: &Value) -> Option<String> {
    let token = ["continuationItemRenderer", "continuationItemViewModel"].iter().find_map(|k| first(first(json, k)?, "token")?.as_str());
    token.map(str::to_owned)
}

fn parse_kinds(json: &Value) -> Vec<(String, Kind)> {
    let kind = |v: &Value| match first(v, "musicVideoType")?.as_str()? {
        "MUSIC_VIDEO_TYPE_ATV" | "MUSIC_VIDEO_TYPE_OMV" | "MUSIC_VIDEO_TYPE_OFFICIAL_SOURCE_MUSIC" => Some(Kind::Music),
        "MUSIC_VIDEO_TYPE_PODCAST_EPISODE" => Some(Kind::Podcast),
        _ => Some(Kind::Upload),
    };
    all(json, "playlistPanelVideoRenderer").into_iter().filter_map(|v| Some((v["videoId"].as_str()?.to_owned(), kind(v)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links() {
        let track = |id: &str| Some(Link::Track(id.into()));
        let list = |id: &str| Some(Link::Playlist(id.into()));
        assert_eq!(parse_link("https://youtu.be/dQw4w9WgXcQ?si=x"), track("dQw4w9WgXcQ"));
        assert_eq!(parse_link(" https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=5 "), track("dQw4w9WgXcQ"));
        assert_eq!(parse_link("https://music.youtube.com/playlist?list=PLabc-1&si=2"), list("PLabc-1"));
        assert_eq!(parse_link("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1"), list("PL1"));
        assert_eq!(parse_link("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ"), track("dQw4w9WgXcQ"));
        assert_eq!(parse_link("https://www.youtube.com/shorts/abc123?x=1"), track("abc123"));
        assert_eq!(parse_link("https://example.com/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(parse_link("https://youtu.be/--exec=calc"), None);
        assert_eq!(parse_link("the weeknd"), None);
    }

    #[test]
    fn song_row() {
        let json = json!({"musicResponsiveListItemRenderer": {
            "thumbnail": {"thumbnails": [{"url": "https://yt3.googleusercontent.com/a=w60-h60"}, {"url": "https://yt3.googleusercontent.com/a=w120-h120-l90-rj"}]},
            "overlay": {"watchEndpoint": {"videoId": "xtxjm7ciwmc"}},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Группа крови"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Кино"}, {"text": " • "}, {"text": "Группа крови"}, {"text": " • "}, {"text": "4:45"}]}}}]}});
        let expected = Track {
            id: "xtxjm7ciwmc".into(), title: "Группа крови".into(), artist: "Кино".into(), seconds: 285,
            thumb: Some("https://yt3.googleusercontent.com/a=w120-h120-l90-rj".into()),
        };
        assert_eq!(parse_tracks(&json), [expected]);
    }

    #[test]
    fn lockups_are_split_into_videos_and_playlists() {
        let badge = |t: &str| json!({"thumbnailViewModel": {"image": {"sources": [{"url": "https://i.ytimg.com/a.jpg"}]}, "overlays": [{"thumbnailBadgeViewModel": {"text": t}}]}});
        let meta = |title: &str, by: &str| json!({"lockupMetadataViewModel": {"title": {"content": title}, "metadata": {"contentMetadataViewModel": {"metadataRows": [{"metadataParts": [{"text": {"content": by}}]}]}}}});
        let json = json!([
            {"lockupViewModel": {"contentId": "v1", "contentType": "LOCKUP_CONTENT_TYPE_VIDEO", "contentImage": badge("4:05"), "metadata": meta("Another Love", "7clouds")}},
            {"lockupViewModel": {"contentId": "live", "contentType": "LOCKUP_CONTENT_TYPE_VIDEO", "contentImage": badge("В ЭФИРЕ"), "metadata": meta("Радио", "Lofi")}},
            {"lockupViewModel": {"contentId": "PL1", "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentImage": badge("1 133 видео"), "metadata": meta("Sad songs", "AT Charts")}}]);
        let tracks = parse_tracks(&json);
        assert_eq!((tracks.len(), tracks[0].seconds, tracks[0].artist.as_str()), (1, 245, "7clouds"));
        let lists = parse_collections(&json);
        assert_eq!((lists.len(), lists[0].count, lists[0].title.as_str()), (1, 1133, "Sad songs"));
    }

    /// Проверки на настоящем YouTube: `cargo test live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_search_playlist_radio() {
        let yt = YouTube::new(http());
        let songs = yt.search("кино группа крови", Filter::Songs).unwrap();
        println!("LIVE песни {} запасной {} {:?}", songs.tracks.len(), songs.fell_back, songs.tracks[0]);
        assert!(songs.tracks.len() >= 15);
        assert!(!yt.more(&songs).unwrap().tracks.is_empty());
        let videos = yt.search("the weeknd", Filter::Videos).unwrap();
        assert!(videos.tracks.len() >= 10 && !yt.more(&videos).unwrap().tracks.is_empty());
        let lists = yt.search("sad songs", Filter::Playlists).unwrap();
        let big = lists.collections.iter().find(|c| c.count > 120).unwrap();
        let (title, tracks) = yt.playlist(&big.id, 1000).unwrap();
        println!("LIVE плейлист «{title}»: {} из {}", tracks.len(), big.count);
        assert!(tracks.len() > 100);
        let radio = yt.radio("4NRXx6U8ABQ").unwrap();
        println!("LIVE похожие {}: {:?}", radio.len(), radio[0]);
        assert!(radio.len() > 10);
        assert_eq!(yt.radio("ZUjwVwAvA1k").unwrap(), []); // Обычное видео, не музыка.
        assert_eq!(yt.track("xtxjm7ciwmc").unwrap().title, "Группа крови");
    }
}
