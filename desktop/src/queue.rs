//! Очередь: что играет, что дальше, перемешивание, повтор и похожие треки. Без звука и сети.

use crate::model::Track;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub track: Track,
    /// Добавлен режимом похожих, а не человеком.
    #[serde(default)]
    pub similar: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    pub items: Vec<Item>,
    pub index: usize,
    pub repeat: Repeat,
    pub shuffled: bool,
    /// Порядок до перемешивания, чтобы его можно было вернуть.
    #[serde(default)]
    original: Vec<String>,
}

impl Queue {
    pub fn current(&self) -> Option<&Track> {
        self.items.get(self.index).map(|i| &i.track)
    }

    pub fn play(&mut self, tracks: Vec<Track>, index: usize) {
        self.items = tracks.into_iter().map(|track| Item { track, similar: false }).collect();
        self.index = index.min(self.items.len().saturating_sub(1));
        if self.shuffled {
            self.shuffled = false;
            self.toggle_shuffle();
        }
    }

    /// Что сыграет само после текущего.
    pub fn following(&self) -> Option<usize> {
        match self.repeat {
            _ if self.items.is_empty() => None,
            Repeat::One => Some(self.index),
            _ if self.index + 1 < self.items.len() => Some(self.index + 1),
            Repeat::All => Some(0),
            Repeat::Off => None,
        }
    }

    /// Кнопка «дальше»: повтор одного трека её не держит.
    pub fn skip(&self) -> Option<usize> {
        if self.index + 1 < self.items.len() { Some(self.index + 1) } else { (self.repeat != Repeat::Off && !self.items.is_empty()).then_some(0) }
    }

    pub fn back(&self) -> Option<usize> {
        match self.index.checked_sub(1) {
            None if self.repeat != Repeat::Off => self.items.len().checked_sub(1),
            previous => previous,
        }
    }

    /// Сразу после текущего. Если трек уже ждёт впереди, он переезжает.
    pub fn play_next(&mut self, track: Track) {
        self.drop_ahead(|i| i.track.id == track.id);
        let at = (self.index + 1).min(self.items.len());
        self.items.insert(at, Item { track, similar: false });
    }

    /// В конец своей очереди, но перед похожими: они нужны, когда своё кончилось.
    pub fn enqueue(&mut self, tracks: Vec<Track>) {
        let tail = self.items.iter().rposition(|i| !i.similar).map_or(0, |i| i + 1).max(self.index + 1).min(self.items.len());
        self.items.splice(tail..tail, tracks.into_iter().map(|track| Item { track, similar: false }));
    }

    /// Нельзя убрать то, что играет.
    pub fn remove(&mut self, at: usize) {
        if at == self.index || at >= self.items.len() {
            return;
        }
        self.items.remove(at);
        if at < self.index {
            self.index -= 1;
        }
    }

    /// Похожие встают сразу после текущего, своя очередь остаётся за ними. Возвращает, сколько добавлено.
    pub fn insert_similar(&mut self, tracks: Vec<Track>, limit: usize) -> usize {
        self.drop_similar();
        self.add_similar(tracks, limit, (self.index + 1).min(self.items.len()))
    }

    /// Очередь кончается: похожие в конец, как радио.
    pub fn append_similar(&mut self, tracks: Vec<Track>, limit: usize) -> usize {
        self.add_similar(tracks, limit, self.items.len())
    }

    fn add_similar(&mut self, tracks: Vec<Track>, limit: usize, at: usize) -> usize {
        let mut known: HashSet<String> = self.items.iter().map(|i| i.track.id.clone()).collect();
        let fresh: Vec<Item> = tracks.into_iter().filter(|t| known.insert(t.id.clone())).take(limit).map(|track| Item { track, similar: true }).collect();
        let count = fresh.len();
        self.items.splice(at..at, fresh);
        count
    }

    pub fn drop_similar(&mut self) {
        self.drop_ahead(|i| i.similar);
    }

    fn drop_ahead(&mut self, unwanted: impl Fn(&Item) -> bool) {
        let mut at = 0;
        let index = self.index;
        self.items.retain(|item| {
            at += 1;
            at <= index + 1 || !unwanted(item)
        });
    }

    /// Текущий трек остаётся на месте и продолжает играть, перемешивается остальное.
    pub fn toggle_shuffle(&mut self) {
        let Some(current) = self.items.get(self.index).cloned() else {
            self.shuffled = !self.shuffled;
            return;
        };
        self.shuffled = !self.shuffled;
        if self.shuffled {
            self.original = self.items.iter().map(|i| i.track.id.clone()).collect();
            self.items.remove(self.index);
            fastrand::shuffle(&mut self.items);
            self.items.insert(0, current);
            self.index = 0;
        } else {
            let place = |id: &str| self.original.iter().position(|o| o == id).unwrap_or(usize::MAX);
            self.items.sort_by_key(|i| place(&i.track.id));
            self.index = self.items.iter().position(|i| *i == current).unwrap_or(0);
            self.original.clear();
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks(ids: &str) -> Vec<Track> {
        ids.chars().map(|c| Track { id: c.into(), ..Default::default() }).collect()
    }
    fn ids(q: &Queue) -> String {
        q.items.iter().map(|i| i.track.id.as_str()).collect()
    }
    fn queue(list: &str, index: usize) -> Queue {
        let mut q = Queue::default();
        q.play(tracks(list), index);
        q
    }

    #[test]
    fn similar_go_first_and_leave_without_a_trace() {
        let mut q = queue("abc", 0);
        assert_eq!(q.insert_similar(tracks("xbyz"), 2), 2);
        assert_eq!(ids(&q), "axybc");
        q.index = 1;
        q.enqueue(tracks("d"));
        assert_eq!(ids(&q), "axybcd");
        q.drop_similar();
        assert_eq!((ids(&q).as_str(), q.index), ("axbcd", 1)); // Играющий похожий доигрывает.
        q.index = 4;
        q.append_similar(tracks("pq"), 25);
        q.enqueue(tracks("e"));
        assert_eq!(ids(&q), "axbcdepq");
    }

    #[test]
    fn repeat_and_edges() {
        let mut q = queue("ab", 1);
        assert_eq!((q.following(), q.skip(), q.back()), (None, None, Some(0)));
        q.cycle_repeat();
        assert_eq!((q.following(), q.skip()), (Some(0), Some(0)));
        q.cycle_repeat();
        assert_eq!((q.repeat, q.following(), q.skip()), (Repeat::One, Some(1), Some(0)));
        let empty = Queue::default();
        assert_eq!((empty.following(), empty.skip(), empty.back()), (None, None, None));
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_returns_the_order() {
        let mut q = queue("abcdefgh", 3);
        q.toggle_shuffle();
        assert_eq!((q.current().unwrap().id.as_str(), q.index, q.items.len()), ("d", 0, 8));
        q.toggle_shuffle();
        assert_eq!((ids(&q).as_str(), q.index), ("abcdefgh", 3));
    }

    #[test]
    fn play_next_moves_and_remove_shifts() {
        let mut q = queue("abcd", 1);
        q.play_next(tracks("d").remove(0));
        assert_eq!(ids(&q), "abdc");
        q.remove(0);
        assert_eq!((ids(&q).as_str(), q.index), ("bdc", 0));
        q.remove(0);
        assert_eq!(ids(&q), "bdc");
    }
}
