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
    /// Адрес на YouTube. Нет: плейлист пока только здесь.
    #[serde(default)]
    pub remote: Option<String>,
}

/// Правка, о которой YouTube ещё не знает. Плейлисты названы здешними номерами.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Edit {
    Like(String),
    Unlike(String),
    Create(u64),
    Add(u64, String),
    Remove(u64, String),
}

impl Edit {
    fn playlist(&self) -> Option<u64> {
        match self {
            Edit::Create(id) | Edit::Add(id, _) | Edit::Remove(id, _) => Some(*id),
            Edit::Like(_) | Edit::Unlike(_) => None,
        }
    }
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
    /// Копятся и без входа: уйдут, когда он появится.
    pub edits: Vec<Edit>,
    /// Имя вошедшего.
    pub account: Option<String>,
    /// Время последней синхронизации, секунды с 1970 года.
    pub synced_at: u64,
}

impl Library {
    /// Испорченный файл не удаляем, а откладываем рядом: вдруг из него ещё что-то можно достать.
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else { return Self::default() };
        let parse = || {
            let json: serde_json::Value = serde_json::from_slice(&bytes)?;
            let before_accounts = json.get("edits").is_none();
            let mut library: Self = serde_json::from_value(json)?;
            if before_accounts {
                // Версия 1.0.0 правок не записывала. Без этого первая синхронизация стёрла бы её лайки.
                library.edits = library.liked.iter().rev().cloned().map(Edit::Like).chain(library.playlists.iter().rev().map(|p| Edit::Create(p.id))).collect();
            }
            Ok::<_, serde_json::Error>(library)
        };
        parse().unwrap_or_else(|_| {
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
        // Важно только последнее состояние: лайк и снятие подряд не гоняем по сети дважды.
        self.edits.retain(|e| !matches!(e, Edit::Like(id) | Edit::Unlike(id) if *id == track.id));
        if self.is_liked(&track.id) {
            self.liked.retain(|l| *l != track.id);
            self.edits.push(Edit::Unlike(track.id.clone()));
            return false;
        }
        self.remember(track);
        self.liked.insert(0, track.id.clone());
        self.edits.push(Edit::Like(track.id.clone()));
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

    fn new_playlist(&mut self, title: &str, remote: Option<String>) -> &mut Playlist {
        let id = self.playlists.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        self.playlists.insert(0, Playlist { id, title: title.trim().to_owned(), tracks: vec![], remote });
        &mut self.playlists[0]
    }

    pub fn create_playlist(&mut self, title: &str, tracks: &[Track]) -> u64 {
        let id = self.new_playlist(title, None).id;
        self.add_to_playlist(id, tracks);
        self.edits.push(Edit::Create(id)); // Уедет сразу с тем составом, который будет на тот момент.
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
        if playlist.remote.is_some() {
            self.edits.extend(playlist.tracks[before..].iter().map(|t| Edit::Add(id, t.clone())));
        }
        playlist.tracks.len() - before
    }

    pub fn remove_from_playlist(&mut self, id: u64, track: &str) {
        let Some(playlist) = self.playlists.iter_mut().find(|p| p.id == id) else { return };
        playlist.tracks.retain(|t| t != track);
        if playlist.remote.is_some() {
            self.edits.push(Edit::Remove(id, track.to_owned()));
        }
    }

    /// Только здешний: плейлист аккаунта вернулся бы при следующей синхронизации.
    pub fn delete_playlist(&mut self, id: u64) {
        self.playlists.retain(|p| p.id != id || p.remote.is_some());
        let left = &self.playlists;
        self.edits.retain(|e| e.playlist().is_none_or(|id| left.iter().any(|p| p.id == id)));
    }

    // --- Синхронизация ---

    /// Правка дошла до YouTube или больше не имеет смысла.
    pub fn sent(&mut self, edit: &Edit) {
        if let Some(at) = self.edits.iter().position(|e| e == edit) {
            self.edits.remove(at);
        }
    }

    /// Плейлист появился на YouTube, пока пустой: теперь туда поедут треки.
    pub fn created(&mut self, id: u64, remote: String) {
        let Some(playlist) = self.playlists.iter_mut().find(|p| p.id == id) else { return };
        playlist.remote = Some(remote);
        self.edits.extend(playlist.tracks.iter().map(|t| Edit::Add(id, t.clone())));
    }

    /// Приводит лайки к виду на YouTube. `own` знает о своих правках: должен ли этот трек нравиться.
    pub fn replace_likes(&mut self, remote: &[Track], own: impl Fn(&str) -> Option<bool>) {
        remote.iter().for_each(|t| self.remember(t));
        let before = std::mem::take(&mut self.liked);
        self.liked = remote.iter().map(|t| &t.id).filter(|id| own(id) != Some(false)).cloned().collect();
        // Своё, чего на YouTube не видно, остаётся после того же соседа, что и раньше.
        for (i, id) in before.iter().enumerate() {
            if own(id) == Some(true) && !self.is_liked(id) {
                let after = i.checked_sub(1).and_then(|p| self.liked.iter().position(|l| *l == before[p]));
                self.liked.insert(after.map_or(0, |at| at + 1), id.clone());
            }
        }
    }

    fn has_edits(&self, playlist: u64) -> bool {
        self.edits.iter().any(|e| e.playlist() == Some(playlist))
    }

    pub fn replace_playlist(&mut self, remote: &str, title: &str, tracks: &[Track]) {
        let known = self.playlists.iter().position(|p| p.remote.as_deref() == Some(remote));
        if let Some(playlist) = known.map(|i| &self.playlists[i]) {
            // Пустой ответ неотличим от сбоя, а неотправленные правки важнее.
            if self.has_edits(playlist.id) || tracks.is_empty() && !playlist.tracks.is_empty() {
                return;
            }
        }
        tracks.iter().for_each(|t| self.remember(t));
        let playlist = match known {
            Some(i) => &mut self.playlists[i],
            None => self.new_playlist(title, Some(remote.to_owned())),
        };
        playlist.title = title.to_owned();
        playlist.tracks = tracks.iter().map(|t| t.id.clone()).collect();
    }

    /// Убирает плейлисты, которых на YouTube больше нет, остальные ставит в том же порядке. `fresh` он может ещё не показывать.
    pub fn keep_playlists(&mut self, order: &[String], fresh: &HashSet<String>) {
        let mut playlists = std::mem::take(&mut self.playlists);
        let place = |p: &Playlist| p.remote.as_ref().and_then(|r| order.iter().position(|o| o == r));
        playlists.retain(|p| p.remote.as_ref().is_none_or(|r| fresh.contains(r)) || place(p).is_some() || self.has_edits(p.id));
        playlists.sort_by_key(place); // Без места на YouTube: в начале.
        self.playlists = playlists;
    }

    /// Выход: лайки и скачанное остаются, плейлисты аккаунта уходят.
    pub fn forget_account(&mut self) {
        (self.account, self.synced_at) = (None, 0);
        for playlist in &mut self.playlists {
            if playlist.remote.is_some() {
                self.edits.retain(|e| e.playlist() != Some(playlist.id));
            }
        }
        self.playlists.retain(|p| p.remote.is_none());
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

        assert_eq!(loaded.edits, [Edit::Like("a".into()), Edit::Create(1)]);

        // Библиотека версии 1.0.0: правок в ней нет, лайки должны уехать в аккаунт, старые первыми.
        std::fs::write(&path, r#"{"liked": ["b", "a"], "playlists": [{"id": 3, "title": "Т", "tracks": []}]}"#).unwrap();
        assert_eq!(Library::load(&path).edits, [Edit::Like("a".into()), Edit::Like("b".into()), Edit::Create(3)]);

        std::fs::write(&path, "{\"liked\": [").unwrap();
        assert_eq!(Library::load(&path), Library::default());
        assert!(dir.join("library.broken.json").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn signing_out_keeps_what_was_made_here() {
        let mut library = Library { account: Some("Имя".into()), ..Default::default() };
        library.toggle_like(&track("a"));
        library.replace_playlist("PL1", "С YouTube", &[track("b")]);
        library.add_to_playlist(1, &[track("c")]);
        let own = library.create_playlist("Свой", &[track("d")]);
        library.delete_playlist(1);
        assert_eq!(library.playlists.len(), 2, "плейлист аккаунта отсюда не удалить");
        library.forget_account();
        assert_eq!(library.playlists.iter().map(|p| p.id).collect::<Vec<_>>(), [own]);
        assert_eq!(library.edits, [Edit::Like("a".into()), Edit::Create(own)]);
        library.delete_playlist(own);
        assert_eq!((library.playlists.len(), library.edits.len(), library.liked.len()), (0, 1, 1));
    }

    #[test]
    fn file_names_fit_windows() {
        let t = Track { id: "id-1".into(), title: "Что? Где/Когда: \"Да\"...".into(), artist: "AC\\DC".into(), ..Default::default() };
        assert_eq!(file_name(&t), "AC DC - Что Где Когда Да [id-1].m4a");
        assert!(file_name(&Track { title: "я".repeat(500), id: "x".into(), ..Default::default() }).chars().count() < 140);
    }
}
