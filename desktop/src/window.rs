//! Окно: переводит состояние программы в то, что рисует Slint, и нажатия в команды.
//! Всё здесь работает в главном потоке.

use crate::core::{Msg, Paths, PlayerView, Row, Saved, Shelf, ShelfView, Update};
use crate::covers::{self, Cover, Pixels, track_url};
use crate::jam::MOODS;
use crate::model::{Collection, Track, format_duration, tracks_count};
use crate::queue::Repeat;
use crate::system::MediaKeys;
use crate::youtube::Filter;
use crate::{Api, App, MenuInfo, MoodItem, PlaylistItem, TileItem, TrackItem};
use slint::{Color, ComponentHandle, Global, Image, Model, ModelRc, SharedString, Timer, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::mpsc::Sender;
use std::time::Duration;

/// Столько обложек держим в памяти. На экран помещается около тридцати.
const COVERS: usize = 160;
const ROW: f32 = 44.0;
const TILE: f32 = 148.0;
const PLAYER: f32 = 56.0;
const COLLECTION: f32 = 56.0;

/// Цвет настроения и характер волны, как в телефоне. Первый набор: джем по вкусу.
const LOOKS: [((u8, u8, u8), f32, f32); 7] = [
    ((0xFF, 0xB9, 0x51), 2.2, 0.55),
    ((0x8F, 0xC7, 0xE8), 1.1, 0.35),
    ((0xC9, 0xDC, 0x62), 4.5, 0.85),
    ((0xAF, 0xAC, 0xEB), 0.8, 0.6),
    ((0xF0, 0x8F, 0xC0), 6.0, 1.0),
    ((0xFF, 0x9A, 0x8B), 1.6, 0.75),
    ((0x6F, 0xD6, 0xC0), 3.0, 0.15),
];

/// Список треков на экране: данные и то, что из них видит Slint.
#[derive(Default)]
struct List {
    rows: Vec<Row>,
    model: Rc<VecModel<TrackItem>>,
    /// Первая видимая строка и сколько их.
    visible: (usize, usize),
}

#[derive(Default)]
struct State {
    recent: List,
    found: List,
    shelf: List,
    queue: List,
    top: Vec<Track>,
    top_model: Rc<VecModel<TileItem>>,
    collections: Vec<Collection>,
    collections_model: Rc<VecModel<TileItem>>,
    collections_visible: (usize, usize),
    playlists: Rc<VecModel<PlaylistItem>>,
    player: PlayerView,
    position: f64,
    open: Option<ShelfView>,
    /// К чему относится открытое меню или новый плейлист.
    chosen: Option<(String, usize, Track)>,
    /// Что положить в новый плейлист.
    keep: Vec<Track>,
    covers: HashMap<Cover, Option<Image>>,
    /// Порядок обращений: старые выкидываем первыми.
    order: Vec<Cover>,
}

pub struct Window {
    app: App,
    core: Sender<Msg>,
    loader: Sender<Cover>,
    state: RefCell<State>,
    keys: RefCell<Option<MediaKeys>>,
    toast: Timer,
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<Window>>> = const { RefCell::new(None) };
}

fn with_window(action: impl FnOnce(&Window) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(window) = WINDOW.with_borrow(|w| w.clone()) {
            action(&window);
        }
    });
}

pub fn run(paths: Paths) -> Result<(), slint::PlatformError> {
    let app = App::new()?;
    let loader = covers::start(crate::youtube::http(), paths.covers(), |cover, pixels| with_window(move |w| w.cover_ready(cover, pixels)));
    let core = crate::core::start(paths, |update| with_window(move |w| w.apply(update)));
    let window = Rc::new(Window { app, core, loader, state: RefCell::default(), keys: RefCell::default(), toast: Timer::default() });
    window.connect();
    WINDOW.set(Some(window.clone()));

    window.app.show()?;
    settle(Rc::downgrade(&window));
    slint::run_event_loop()?;

    let (reply, saved) = std::sync::mpsc::channel();
    let _ = window.core.send(Msg::Quit(reply));
    let _ = saved.recv_timeout(Duration::from_secs(3));
    WINDOW.set(None);
    Ok(())
}

/// Системное окно появляется уже в цикле событий, до этого настраивать нечего.
fn settle(window: Weak<Window>) {
    use slint::winit_030::{WinitWindowAccessor, winit::window::Theme};
    let Some(w) = window.upgrade() else { return };
    if w.app.window().with_winit_window(|w| w.set_theme(Some(Theme::Dark))).is_none() {
        return Timer::single_shot(Duration::from_millis(30), move || settle(window));
    }
    w.draw_waves();
    *w.keys.borrow_mut() = MediaKeys::new(w.app.window(), w.core.clone());
    w.show_keys();
}

impl State {
    fn list(&mut self, name: &str) -> Option<&mut List> {
        Some(match name {
            "recent" => &mut self.recent,
            "found" => &mut self.found,
            "shelf" => &mut self.shelf,
            "queue" => &mut self.queue,
            _ => return None,
        })
    }

    fn track(&mut self, list: &str, index: usize) -> Option<Track> {
        match list {
            "top" => self.top.get(index).cloned(),
            _ => self.list(list)?.rows.get(index).map(|r| r.track.clone()),
        }
    }

    fn tracks(&mut self, list: &str) -> Vec<Track> {
        match list {
            "top" => self.top.clone(),
            _ => self.list(list).map(|l| l.rows.iter().map(|r| r.track.clone()).collect()).unwrap_or_default(),
        }
    }
}

impl Window {
    fn api(&self) -> Api<'_> {
        Api::get(&self.app)
    }

    fn send(&self, msg: Msg) {
        let _ = self.core.send(msg);
    }

    fn connect(self: &Rc<Self>) {
        let api = self.api();
        {
            let state = self.state.borrow();
            api.set_recent(state.recent.model.clone().into());
            api.set_found(state.found.model.clone().into());
            api.set_shelf(state.shelf.model.clone().into());
            api.set_queue(state.queue.model.clone().into());
            api.set_top(state.top_model.clone().into());
            api.set_collections(state.collections_model.clone().into());
            api.set_playlists(state.playlists.clone().into());
        }
        let moods: Vec<MoodItem> = MOODS.iter().zip(&LOOKS[1..]).map(|(m, look)| MoodItem { label: m.label.into(), hint: m.hint.into(), accent: color(look.0) }).collect();
        api.set_moods(ModelRc::new(VecModel::from(moods)));
        api.set_version(env!("CARGO_PKG_VERSION").into());

        // Обработчики живут внутри окна, поэтому держат на него слабую ссылку.
        macro_rules! on {
            ($callback:ident, |$w:ident $(, $arg:ident)*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                api.$callback(move |$($arg),*| {
                    let $w = weak.upgrade().expect("окно ещё живо");
                    $body
                });
            }};
        }
        on!(on_clock, |_w, seconds| format_duration(seconds as u32).into());
        on!(on_play, |w, list, index| w.play(&list, index as usize));
        on!(on_like, |w, list, index| w.with_track(&list, index, Msg::Like));
        on!(on_download, |w, list, index| w.with_track(&list, index, |t| Msg::Download(vec![t])));
        on!(on_visible, |w, list, first, count| w.scrolled(&list, first.max(0) as usize, count.max(0) as usize));
        on!(on_open, |w, key| w.open(&key));
        on!(on_open_collection, |w, index| {
            let collection = w.state.borrow().collections.get(index as usize).cloned();
            if let Some(collection) = collection {
                w.send(Msg::Open(Shelf::Remote(collection)));
            }
        });
        on!(on_shelf_action, |w, name| w.shelf_action(&name));
        on!(on_search, |w, query| {
            let filter = [Filter::Songs, Filter::Videos, Filter::Playlists][w.api().get_filter().clamp(0, 2) as usize];
            w.send(Msg::Search(query.into(), filter));
        });
        on!(on_search_more, |w| w.send(Msg::SearchMore));
        on!(on_seek, |w, to| w.send(Msg::Seek(to as f64)));
        on!(on_set_volume, |w, to| w.send(Msg::Volume(to)));
        on!(on_jam, |w| w.send(Msg::Jam(usize::try_from(w.api().get_mood()).ok())));
        on!(on_pick_mood, |w, index| {
            w.api().set_mood(index);
            w.draw_waves();
        });
        on!(on_control, |w, name| w.control(&name));
        on!(on_menu, |w, list, index| w.menu(&list, index as usize));
        on!(on_menu_action, |w, name| w.menu_action(&name));
        on!(on_menu_playlist, |w, id| {
            if let Some((.., track)) = w.state.borrow().chosen.clone() {
                w.send(Msg::AddToPlaylist(id as u64, vec![track]));
            }
        });
        on!(on_create_playlist, |w, title| {
            let tracks = std::mem::take(&mut w.state.borrow_mut().keep);
            w.send(Msg::CreatePlaylist(title.into(), tracks));
        });
    }

    // --- Нажатия ---

    fn with_track(&self, list: &str, index: i32, msg: impl FnOnce(Track) -> Msg) {
        let track = self.state.borrow_mut().track(list, index as usize);
        if let Some(track) = track {
            self.send(msg(track));
        }
    }

    fn play(&self, list: &str, index: usize) {
        if list == "queue" {
            return self.send(Msg::Jump(index));
        }
        let tracks = self.state.borrow_mut().tracks(list);
        self.send(Msg::Play(tracks, index));
    }

    fn open(&self, key: &str) {
        self.send(match key {
            "" => Msg::Close,
            "liked" => Msg::Open(Shelf::Liked),
            "downloads" => Msg::Open(Shelf::Downloads),
            "recent" => Msg::Open(Shelf::Recent),
            id => match id.parse() {
                Ok(id) => Msg::Open(Shelf::Playlist(id)),
                Err(_) => return,
            },
        });
    }

    fn shelf_action(&self, name: &str) {
        let mut tracks = self.state.borrow_mut().tracks("shelf");
        let open = self.state.borrow().open.as_ref().map(|s| (s.shelf.clone(), s.title.clone()));
        let Some((shelf, title)) = open else { return };
        match name {
            "play" => self.send(Msg::Play(tracks, 0)),
            "shuffle" => {
                fastrand::shuffle(&mut tracks);
                self.send(Msg::Play(tracks, 0));
            }
            "download" => self.send(Msg::Download(tracks)),
            "keep" => self.send(Msg::CreatePlaylist(title, tracks)),
            "delete" => {
                if let Shelf::Playlist(id) = shelf {
                    self.send(Msg::DeletePlaylist(id));
                }
            }
            _ => unreachable!("нет такой кнопки: {name}"),
        }
    }

    fn control(&self, name: &str) {
        self.send(match name {
            "toggle" => Msg::Toggle,
            "next" => Msg::Next,
            "previous" => Msg::Previous,
            "shuffle" => Msg::Shuffle,
            "repeat" => Msg::Repeat,
            "similar" => Msg::Similar,
            "install" => Msg::InstallTool,
            "clear" => Msg::ClearCache,
            "folder" => Msg::OpenFolder,
            "sign-in" => Msg::SignIn,
            "sign-out" => Msg::SignOut,
            "sync" => Msg::Sync,
            "like" => match self.state.borrow().player.track.clone() {
                Some(track) => Msg::Like(track),
                None => return,
            },
            _ => unreachable!("нет такой кнопки: {name}"),
        });
    }

    fn menu(&self, list: &str, index: usize) -> MenuInfo {
        let mut state = self.state.borrow_mut();
        let Some(track) = state.track(list, index) else { return MenuInfo::default() };
        let row = state.list(list).and_then(|l| l.rows.get(index).cloned());
        let remove = match (list, state.open.as_ref().map(|o| &o.shelf)) {
            ("queue", _) if row.as_ref().is_some_and(|r| !r.current) => "Убрать из очереди",
            ("recent", _) | ("shelf", Some(Shelf::Recent)) => "Убрать из недавнего",
            ("shelf", Some(Shelf::Liked)) => "Убрать из понравившихся",
            ("shelf", Some(Shelf::Downloads)) => "Удалить с диска",
            ("shelf", Some(Shelf::Playlist(_))) => "Убрать из плейлиста",
            _ => "",
        };
        state.chosen = Some((list.to_owned(), index, track.clone()));
        state.keep = vec![track.clone()];
        MenuInfo { title: track.title.into(), saved: row.is_some_and(|r| r.saved != Saved::No), remove: remove.into() }
    }

    fn menu_action(&self, name: &str) {
        if name == "none" {
            self.state.borrow_mut().keep.clear();
            return;
        }
        let chosen = self.state.borrow().chosen.clone();
        let Some((list, index, track)) = chosen else { return };
        self.send(match (name, list.as_str()) {
            ("next", _) => Msg::PlayNext(track),
            ("enqueue", _) => Msg::Enqueue(track),
            ("radio", _) => Msg::Radio(track),
            ("download", _) => Msg::Download(vec![track]),
            ("remove", "queue") => Msg::Remove(index),
            ("remove", "recent") => Msg::RemoveFrom(Shelf::Recent, track),
            ("remove", "shelf") => match self.state.borrow().open.as_ref() {
                Some(open) => Msg::RemoveFrom(open.shelf.clone(), track),
                None => return,
            },
            _ => return,
        });
    }

    // --- Показ ---

    fn apply(&self, update: Update) {
        let api = self.api();
        match update {
            Update::Player(view) => {
                let track = view.track.clone().unwrap_or_default();
                api.set_has_track(view.track.is_some());
                api.set_title(track.title.as_str().into());
                api.set_artist(track.artist.as_str().into());
                api.set_playing(view.playing);
                api.set_loading(view.loading && view.track.is_some());
                api.set_liked(view.liked);
                api.set_shuffled(view.shuffled);
                api.set_repeat(match view.repeat {
                    Repeat::Off => 0,
                    Repeat::All => 1,
                    Repeat::One => 2,
                });
                api.set_similar(view.similar);
                api.set_similar_loading(view.similar_loading);
                api.set_volume(view.volume);
                self.state.borrow_mut().player = view;
                self.refresh_player_cover();
                self.show_keys();
            }
            Update::Progress { position, duration } => {
                let jumped = {
                    let mut state = self.state.borrow_mut();
                    let before = std::mem::replace(&mut state.position, position);
                    !(0.0..2.0).contains(&(position - before))
                };
                // Рисуем не чаще раза в секунду: ничего другого на экране не меняется.
                if position as u32 != api.get_position() as u32 || jumped {
                    api.set_position(position as f32);
                }
                api.set_duration(duration as f32);
                if jumped {
                    self.show_keys();
                }
            }
            Update::Queue(rows, index) => {
                api.set_queue_index(index as i32);
                self.fill("queue", rows);
            }
            Update::Home(view) => {
                api.set_taste(view.taste);
                api.set_jam_loading(view.jam_loading);
                self.state.borrow_mut().recent.visible = (0, view.recent.len());
                self.fill("recent", view.recent);
                let changed = self.state.borrow().top != view.top;
                if changed {
                    let tiles = view.top.iter().map(|t| TileItem { title: t.title.as_str().into(), subtitle: t.artist.as_str().into(), cover: self.cover(track_url(t), TILE) });
                    let tiles: Vec<_> = tiles.collect();
                    let mut state = self.state.borrow_mut();
                    state.top_model.set_vec(tiles);
                    state.top = view.top;
                }
            }
            Update::Playlists(list) => {
                let list = list.into_iter().map(|p| PlaylistItem { id: p.id as i32, title: p.title.into(), count: p.count.into(), shared: p.shared });
                self.state.borrow().playlists.set_vec(list.collect::<Vec<_>>());
            }
            Update::Shelf(view) => self.show_shelf(view),
            Update::Search(view) => {
                api.set_searching(view.loading);
                api.set_note(view.note.into());
                api.set_more(view.more);
                self.fill("found", view.rows);
                let changed = self.state.borrow().collections != view.collections;
                if changed {
                    let tiles = view.collections.iter().map(|c| {
                        let count = usize::try_from(c.count).ok().map(tracks_count);
                        let subtitle = [Some(c.author.clone()).filter(|a| !a.is_empty()), count].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                        TileItem { title: c.title.as_str().into(), subtitle: subtitle.into(), cover: Image::default() }
                    });
                    let mut state = self.state.borrow_mut();
                    state.collections_model.set_vec(tiles.collect::<Vec<_>>());
                    state.collections = view.collections;
                    state.collections_visible = (0, 12);
                    drop(state);
                    self.refresh_collections();
                }
            }
            Update::Tool(view) => {
                api.set_tool_installed(view.installed);
                api.set_tool_busy(view.busy);
                api.set_tool_version(view.version.into());
                api.set_cache(view.cache.into());
                api.set_downloads(view.downloads.into());
            }
            Update::Account(view) => {
                api.set_account(view.name.into());
                api.set_account_note(view.note.into());
                api.set_signing_in(view.signing_in);
                api.set_syncing(view.syncing);
                api.set_account_expired(view.expired);
            }
            Update::AskTool => self.app.set_ask_tool(true),
            Update::Message(text) => {
                self.app.set_toast(text.into());
                let app = self.app.as_weak();
                self.toast.start(slint::TimerMode::SingleShot, Duration::from_secs(5), move || {
                    if let Some(app) = app.upgrade() {
                        app.set_toast(SharedString::default());
                    }
                });
            }
        }
    }

    fn show_shelf(&self, view: Option<ShelfView>) {
        let api = self.api();
        let same = self.state.borrow().open.as_ref().map(|s| &s.shelf) == view.as_ref().map(|s| &s.shelf);
        if !same {
            // Другой список: показываем его с начала.
            api.set_shelf_open(false);
            self.state.borrow_mut().shelf.visible = (0, 0);
        }
        let Some(view) = view else {
            api.set_shelf_open(false);
            api.set_shelf_key(SharedString::default());
            self.state.borrow_mut().open = None;
            return self.fill("shelf", vec![]);
        };
        api.set_shelf_title(view.title.as_str().into());
        api.set_shelf_subtitle(view.subtitle.as_str().into());
        api.set_shelf_loading(view.loading);
        api.set_shelf_remote(matches!(view.shelf, Shelf::Remote(_)));
        api.set_shelf_own(view.own);
        api.set_shelf_key(match &view.shelf {
            Shelf::Liked => "liked".into(),
            Shelf::Downloads => "downloads".into(),
            Shelf::Recent => "recent".into(),
            Shelf::Playlist(id) => id.to_string().into(),
            Shelf::Remote(_) => SharedString::default(),
        });
        self.fill("shelf", view.rows.clone());
        self.state.borrow_mut().open = Some(ShelfView { rows: vec![], ..view });
        api.set_shelf_open(true);
    }

    /// Меняем только отличающиеся строки: так список не прыгает и лишнего не перерисовывает.
    fn fill(&self, name: &str, rows: Vec<Row>) {
        let mut state = self.state.borrow_mut();
        let list = state.list(name).expect("список есть");
        if list.rows == rows {
            return;
        }
        let model = list.model.clone();
        for (i, row) in rows.iter().enumerate() {
            match list.rows.get(i) {
                Some(old) if old == row => {}
                Some(old) => {
                    let cover = if old.track.id == row.track.id { model.row_data(i).map(|r| r.cover).unwrap_or_default() } else { Image::default() };
                    model.set_row_data(i, item(row, cover));
                }
                None => model.push(item(row, Image::default())),
            }
        }
        while model.row_count() > rows.len() {
            model.remove(model.row_count() - 1);
        }
        list.rows = rows;
        list.visible.1 = list.visible.1.max(14);
        drop(state);
        self.refresh_list(name);
    }

    fn scrolled(&self, name: &str, first: usize, count: usize) {
        if name == "collections" {
            self.state.borrow_mut().collections_visible = (first, count);
            return self.refresh_collections();
        }
        if let Some(list) = self.state.borrow_mut().list(name) {
            list.visible = (first, count);
        }
        self.refresh_list(name);
    }

    // --- Обложки ---

    /// Готовая обложка или пустая картинка, пока она едет.
    fn cover(&self, url: String, size: f32) -> Image {
        let key = Cover { url, side: (size * self.app.window().scale_factor()).round() as u32 };
        let mut state = self.state.borrow_mut();
        if let Some(known) = state.covers.get(&key) {
            let image = known.clone().unwrap_or_default();
            if let Some(at) = state.order.iter().position(|c| *c == key) {
                state.order.remove(at);
                state.order.push(key);
            }
            return image;
        }
        state.covers.insert(key.clone(), None);
        state.order.push(key.clone());
        if state.order.len() > COVERS {
            let old = state.order.remove(0);
            state.covers.remove(&old);
        }
        let _ = self.loader.send(key);
        Image::default()
    }

    fn cover_ready(&self, cover: Cover, pixels: Option<Pixels>) {
        let Some(pixels) = pixels else { return };
        {
            let mut state = self.state.borrow_mut();
            let Some(slot) = state.covers.get_mut(&cover) else { return };
            *slot = Some(Image::from_rgba8(pixels));
        }
        for name in ["recent", "found", "shelf", "queue"] {
            self.refresh_list(name);
        }
        self.refresh_collections();
        self.refresh_tiles();
        self.refresh_player_cover();
    }

    /// Картинки нужны видимым строкам и нескольким соседним, у остальных их забираем.
    fn refresh_list(&self, name: &str) {
        let (model, urls) = {
            let mut state = self.state.borrow_mut();
            let list = state.list(name).expect("список есть");
            let (first, count) = list.visible;
            let near = first.saturating_sub(4)..first + count + 5;
            let urls: Vec<_> = list.rows.iter().enumerate().map(|(i, r)| near.contains(&i).then(|| track_url(&r.track))).collect();
            (list.model.clone(), urls)
        };
        for (i, url) in urls.into_iter().enumerate() {
            let Some(mut row) = model.row_data(i) else { return };
            let cover = url.map(|u| self.cover(u, ROW)).unwrap_or_default();
            if row.cover != cover {
                row.cover = cover;
                model.set_row_data(i, row);
            }
        }
    }

    fn refresh_collections(&self) {
        let (model, urls) = {
            let state = self.state.borrow();
            let (first, count) = state.collections_visible;
            let near = first.saturating_sub(3)..first + count + 4;
            let urls: Vec<_> = state.collections.iter().enumerate().map(|(i, c)| c.thumb.as_deref().filter(|_| near.contains(&i)).map(covers::bigger)).collect();
            (state.collections_model.clone(), urls)
        };
        self.refresh_tiles_of(&model, urls, COLLECTION);
    }

    fn refresh_tiles(&self) {
        let (model, urls) = {
            let state = self.state.borrow();
            (state.top_model.clone(), state.top.iter().map(|t| Some(track_url(t))).collect())
        };
        self.refresh_tiles_of(&model, urls, TILE);
    }

    fn refresh_tiles_of(&self, model: &VecModel<TileItem>, urls: Vec<Option<String>>, size: f32) {
        for (i, url) in urls.into_iter().enumerate() {
            let Some(mut tile) = model.row_data(i) else { return };
            let cover = url.map(|u| self.cover(u, size)).unwrap_or_default();
            if tile.cover != cover {
                tile.cover = cover;
                model.set_row_data(i, tile);
            }
        }
    }

    fn refresh_player_cover(&self) {
        let url = self.state.borrow().player.track.as_ref().map(track_url);
        self.api().set_cover(url.map(|u| self.cover(u, PLAYER)).unwrap_or_default());
    }

    fn draw_waves(&self) {
        let (rgb, count, height) = LOOKS[(self.api().get_mood() + 1) as usize];
        let scale = self.app.window().scale_factor();
        let size = ((560.0 * scale).round() as u32, (84.0 * scale).round() as u32);
        self.api().set_waves(Image::from_rgba8(covers::waves(rgb, count, height, size)));
    }

    fn show_keys(&self) {
        if let Some(keys) = &mut *self.keys.borrow_mut() {
            let state = self.state.borrow();
            keys.show(&state.player, state.position);
        }
    }
}

fn color((r, g, b): (u8, u8, u8)) -> Color {
    Color::from_rgb_u8(r, g, b)
}

fn item(row: &Row, cover: Image) -> TrackItem {
    let track = &row.track;
    TrackItem {
        title: track.title.as_str().into(),
        artist: track.artist.as_str().into(),
        time: if track.seconds > 0 { format_duration(track.seconds).into() } else { SharedString::default() },
        cover,
        liked: row.liked,
        saved: match row.saved {
            Saved::No => 0,
            Saved::Waiting => 1,
            Saved::Yes => 2,
        },
        current: row.current,
        similar: row.similar,
    }
}
