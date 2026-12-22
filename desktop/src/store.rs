//! Библиотека и настройки: один файл JSON в папке программы.

use crate::error::Result;
use crate::jam::Taste;
use crate::model::Track;
use crate::queue::Queue;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const HISTORY: usize = 300;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: u64,
    pub title: String,
    pub tracks: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub volume: f32,
    /// Когда очередь кончается, продолжать похожими.
    pub autoplay: bool,
    pub downloads: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { volume: 0.8, autoplay: true, downloads: None }
    }
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub tracks: HashMap<String, Track>,
    /// Новые в начале.
    pub liked: Vec<String>,
    pub playlists: Vec<Playlist>,
    /// Новые в начале, без повторов.
    pub history: Vec<String>,
    pub plays: HashMap<String, u32>,
    /// Трек и имя файла в папке загрузок.
    pub downloads: Vec<(String, String)>,
    pub settings: Settings,
    pub queue: Queue,
    pub position: f64,
}

impl Library {
    /// Испорченный файл не удаляем, а откладываем рядом: вдруг из него ещё что-то можно достать.
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else { return Self::default() };
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            let _ = std::fs::rename(path, path.with_extension("broken.json"));
            Self::default()
        })
    }

    /// Через временный файл: при внезапном выключении останется либо старая библиотека, либо новая.
    pub fn save(&mut self, path: &Path) -> Result<()> {
        self.forget_unused();
        let part = path.with_extension("part");
        std::fs::write(&part, serde_json::to_vec(self).expect("библиотека всегда сериализуется"))?;
        std::fs::rename(part, path)?;
        Ok(())
    }

    fn forget_unused(&mut self) {
        let used: HashSet<&String> =
            self.liked.iter().chain(&self.history).chain(self.playlists.iter().flat_map(|p| &p.tracks)).chain(self.downloads.iter().map(|d| &d.0)).collect();
        self.tracks.retain(|id, _| used.contains(id));
        self.plays.retain(|id, _| used.contains(id));
    }

    pub fn list(&self, ids: &[String]) -> Vec<Track> {
        ids.iter().filter_map(|id| self.tracks.get(id)).cloned().collect()
    }

    fn remember(&mut self, track: &Track) {
        self.tracks.insert(track.id.clone(), track.clone());
    }

    pub fn is_liked(&self, id: &str) -> bool {
        self.liked.iter().any(|l| l == id)
    }

    /// Возвращает, нравится ли трек теперь.
    pub fn toggle_like(&mut self, track: &Track) -> bool {
        if self.is_liked(&track.id) {
            self.liked.retain(|l| *l != track.id);
            return false;
        }
        self.remember(track);
        self.liked.insert(0, track.id.clone());
        true
    }

    pub fn played(&mut self, track: &Track) {
        self.remember(track);
        self.history.retain(|h| *h != track.id);
        self.history.insert(0, track.id.clone());
        self.history.truncate(HISTORY);
        *self.plays.entry(track.id.clone()).or_default() += 1;
    }

    pub fn top(&self, count: usize) -> Vec<Track> {
        let mut top: Vec<_> = self.history.iter().map(|id| (self.plays.get(id).copied().unwrap_or(0), id)).collect();
        top.sort_by_key(|(plays, _)| std::cmp::Reverse(*plays)); // При равенстве остаётся порядок истории.
        top.into_iter().filter_map(|(_, id)| self.tracks.get(id)).take(count).cloned().collect()
    }

    pub fn taste(&self) -> Taste {
        Taste { liked: self.list(&self.liked), top: self.top(30), recent: self.list(&self.history[..self.history.len().min(30)]) }
    }

    pub fn create_playlist(&mut self, title: &str, tracks: &[Track]) -> u64 {
        let id = self.playlists.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        self.playlists.insert(0, Playlist { id, title: title.trim().to_owned(), tracks: vec![] });
        self.add_to_playlist(id, tracks);
        id
    }

    /// Возвращает, сколько добавилось: повторы пропускаем.
    pub fn add_to_playlist(&mut self, id: u64, tracks: &[Track]) -> usize {
        tracks.iter().for_each(|t| self.remember(t));
        let Some(playlist) = self.playlists.iter_mut().find(|p| p.id == id) else { return 0 };
        let before = playlist.tracks.len();
        for track in tracks {
            if !playlist.tracks.contains(&track.id) {
                playlist.tracks.push(track.id.clone());
            }
        }
        playlist.tracks.len() - before
    }

    pub fn downloaded(&self, id: &str) -> Option<&str> {
        self.downloads.iter().find(|d| d.0 == id).map(|d| d.1.as_str())
    }

    pub fn add_download(&mut self, track: &Track, file: String) {
        self.remember(track);
        self.downloads.retain(|d| d.0 != track.id);
        self.downloads.insert(0, (track.id.clone(), file));
    }
}

/// Имя, которое примет Windows: без запрещённых знаков, не слишком длинное.
pub fn file_name(track: &Track) -> String {
    let name = if track.artist.is_empty() { track.title.clone() } else { format!("{} - {}", track.artist, track.title) };
    let clean: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let short: String = clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
    format!("{} [{}].m4a", short.trim_end_matches(['.', ' ']), track.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track { id: id.into(), title: format!("Песня {id}"), artist: "Автор".into(), seconds: 100, thumb: None }
    }

    #[test]
    fn survives_a_restart_and_a_broken_file() {
        let dir = crate::media::tests::dir("store");
        let path = dir.join("library.json");
        let mut library = Library::load(&path);
        assert!(library.toggle_like(&track("a")));
        library.played(&track("b"));
        library.played(&track("c"));
        library.played(&track("b"));
        library.create_playlist(" В дорогу ", &[track("d"), track("d")]);
        library.add_download(&track("e"), "e.m4a".into());
        library.queue.play(vec![track("z")], 0);
        library.tracks.insert("x".into(), track("x"));
        library.save(&path).unwrap();
        let loaded = Library::load(&path);
        assert_eq!(loaded, library);
        assert!(!loaded.tracks.contains_key("x"), "ненужное не копится");
        assert_eq!(loaded.history, ["b", "c"]);
        assert_eq!(loaded.top(1)[0].id, "b");
        assert_eq!((loaded.playlists[0].title.as_str(), loaded.playlists[0].tracks.len()), ("В дорогу", 1));

        std::fs::write(&path, "{\"liked\": [").unwrap();
        assert_eq!(Library::load(&path), Library::default());
        assert!(dir.join("library.broken.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_names_fit_windows() {
        let t = Track { id: "id-1".into(), title: "Что? Где/Когда: \"Да\"...".into(), artist: "AC\\DC".into(), ..Default::default() };
        assert_eq!(file_name(&t), "AC DC - Что Где Когда Да [id-1].m4a");
        assert!(file_name(&Track { title: "я".repeat(500), id: "x".into(), ..Default::default() }).chars().count() < 140);
    }
}
