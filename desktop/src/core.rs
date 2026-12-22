//! Управление: одно место, где меняются очередь, библиотека и звук.
//! Интерфейс присылает [`Msg`] и получает [`Update`], долгая работа идёт в отдельных потоках.

use crate::account::{Account, Cookies};
use crate::audio::{Audio, Event};
use crate::error::{Error, Result};
use crate::jam::{self, MOODS};
use crate::login;
use crate::media::TrackFile;
use crate::model::{Collection, Track, tracks_count};
use crate::queue::{Queue, Repeat};
use crate::store::{Library, file_name};
use crate::sync::{self, Access};
use crate::youtube::{Filter, Link, Page, Source, YouTube, parse_link};
use crate::ytdlp::YtDlp;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

const RADIO_SIZE: usize = 25;
/// Столько нужно слушать, чтобы трек попал в историю.
const HISTORY_AFTER: f64 = 15.0;
const MAX_FAILURES: u32 = 4;
/// Вместе не больше 400 МБ, так написано в настройках.
const CACHE_LIMIT: u64 = 350 << 20;
const COVERS_LIMIT: u64 = 50 << 20;
/// Правки, сделанные подряд, уходят на YouTube вместе.
const PUSH_AFTER: Duration = Duration::from_secs(5);
const SYNC_EVERY: Duration = Duration::from_secs(3600);
/// Синхронизировались совсем недавно: при запуске повторять незачем.
const SYNC_FRESH: Duration = Duration::from_secs(600);
/// Не получилось: нет сети или YouTube занят.
const SYNC_RETRY: Duration = Duration::from_secs(300);

/// Список, открытый на экране.
#[derive(Clone, Debug, PartialEq)]
pub enum Shelf {
    Liked,
    Downloads,
    Recent,
    Playlist(u64),
    Remote(Collection),
}

#[cfg_attr(not(windows), allow(dead_code))] // Часть команд присылают только медиаклавиши Windows.
pub enum Msg {
    Play(Vec<Track>, usize),
    PlayNext(Track),
    Enqueue(Track),
    Jump(usize),
    Remove(usize),
    Toggle,
    SetPlaying(bool),
    Next,
    Previous,
    Seek(f64),
    SeekBy(f64),
    Volume(f32),
    Shuffle,
    Repeat,
    Similar,
    Radio(Track),
    Jam(Option<usize>),
    Like(Track),
    Search(String, Filter),
    SearchMore,
    Open(Shelf),
    Close,
    CreatePlaylist(String, Vec<Track>),
    AddToPlaylist(u64, Vec<Track>),
    DeletePlaylist(u64),
    /// Убрать из открытого списка.
    RemoveFrom(Shelf, Track),
    Download(Vec<Track>),
    InstallTool,
    ClearCache,
    OpenFolder,
    SignIn,
    SignOut,
    Sync,
    /// Действие над библиотекой от синхронизации. Номер входа: после выхода старые просьбы не выполняем.
    Library(u64, Box<dyn FnOnce(&mut Library) + Send>),
    Quit(Sender<()>),
    Done(Done),
}

/// Ответы рабочих потоков.
pub enum Done {
    Audio(Event),
    Similar { seed: String, insert: bool, result: Result<Vec<Track>> },
    Radio(Track, Result<Vec<Track>>),
    Jam(u64, Result<Vec<Track>>),
    Search(u64, Result<Page>),
    SearchMore(u64, Result<Page>),
    LinkTrack(u64, Result<Track>),
    Remote(u64, Collection, Result<(String, Vec<Track>)>),
    Download(Track, Result<String>),
    Tool(Result<()>, Option<String>),
    ToolVersion(Option<String>),
    SignedIn(Result<(Account, String)>),
    Synced(u64, bool, Result<()>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Saved {
    #[default]
    No,
    Waiting,
    Yes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub track: Track,
    pub liked: bool,
    pub saved: Saved,
    pub current: bool,
    pub similar: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerView {
    pub track: Option<Track>,
    pub playing: bool,
    pub loading: bool,
    pub liked: bool,
    pub shuffled: bool,
    pub repeat: Repeat,
    pub similar: bool,
    pub similar_loading: bool,
    pub volume: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShelfView {
    pub shelf: Shelf,
    pub title: String,
    pub subtitle: String,
    pub rows: Vec<Row>,
    pub loading: bool,
    /// Плейлист есть только здесь, его можно удалить.
    pub own: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchView {
    pub rows: Vec<Row>,
    pub collections: Vec<Collection>,
    pub loading: bool,
    pub note: String,
    pub more: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeView {
    pub top: Vec<Track>,
    pub recent: Vec<Row>,
    /// Есть из чего собирать джем по вкусу.
    pub taste: bool,
    pub jam_loading: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolView {
    pub installed: bool,
    pub busy: bool,
    pub version: String,
    pub cache: String,
    pub downloads: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccountView {
    /// Пусто: входа нет.
    pub name: String,
    /// Открыто окно входа.
    pub signing_in: bool,
    pub syncing: bool,
    pub note: String,
    /// Нужно войти заново.
    pub expired: bool,
}

/// Плейлист слева. `shared`: он есть и на YouTube.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistView {
    pub id: u64,
    pub title: String,
    pub count: String,
    pub shared: bool,
}

pub enum Update {
    Player(PlayerView),
    Progress { position: f64, duration: f64 },
    Queue(Vec<Row>, usize),
    Home(HomeView),
    Playlists(Vec<PlaylistView>),
    Shelf(Option<ShelfView>),
    Search(SearchView),
    Tool(ToolView),
    Account(AccountView),
    /// Для звука не хватает yt-dlp: спросить, установить ли.
    AskTool,
    Message(String),
}

#[derive(Clone)]
pub struct Paths {
    root: PathBuf,
}

impl Paths {
    /// Обычно это папка программы в профиле. Переменная `OHANG_DIR` позволяет держать всё в своём месте.
    pub fn new() -> Self {
        let root = std::env::var_os("OHANG_DIR").map(PathBuf::from).or_else(|| Some(dirs::data_local_dir()?.join("Ohang")));
        Self { root: root.unwrap_or_else(|| "Ohang".into()) }
    }
    fn library(&self) -> PathBuf {
        self.root.join("library.json")
    }
    fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn covers(&self) -> PathBuf {
        self.root.join("covers")
    }
    /// Файл, который держит открытым запущенная программа.
    pub fn lock(&self) -> Option<std::fs::File> {
        std::fs::create_dir_all(&self.root).ok()?;
        std::fs::File::create(self.root.join("lock")).ok()
    }
    /// Зашифрованные данные входа.
    fn account(&self) -> PathBuf {
        self.root.join("account")
    }
    fn tools(&self) -> PathBuf {
        self.root.join("bin")
    }
}

pub struct Core {
    paths: Paths,
    inbox: Receiver<Msg>,
    sender: Sender<Msg>,
    update: Box<dyn Fn(Update) + Send>,
    http: ureq::Agent,
    youtube: Arc<YouTube>,
    tool: Arc<YtDlp>,
    audio: Audio,
    library: Library,

    /// Файлы, которые нужны сейчас: текущий трек, следующий и то, что сохраняется.
    files: HashMap<String, Arc<TrackFile>>,
    file_number: u64,
    generation: u64,
    /// Трек отдан проигрывателю. После запуска программы ещё нет: он ждёт первого нажатия.
    loaded: bool,
    playing: bool,
    loading: bool,
    counted: bool,
    failures: u32,
    similar_loading: bool,
    /// Для этого трека похожие уже искали. Не нашлись или нет сети: сами второй раз не просим.
    similar_asked: Option<String>,
    /// Очередь кончилась, ждём похожие, чтобы продолжить.
    waiting_similar: bool,

    jam: u64,
    jam_loading: bool,
    search: u64,
    page: Page,
    search_view: SearchView,
    open: Option<Shelf>,
    remote: u64,
    remote_tracks: Vec<Track>,
    remote_loading: bool,

    downloads: VecDeque<Track>,
    downloading: Option<Track>,
    tool_busy: bool,
    /// Установку попросил человек: ему нужен ответ, получилось ли.
    tool_asked: bool,
    /// Трек ждёт, пока установится yt-dlp.
    waiting_tool: bool,
    tool_version: Option<String>,
    dirty: Option<Instant>,

    account: Option<Arc<Account>>,
    /// Меняется при каждом входе и выходе.
    sign_in: u64,
    signing_in: bool,
    syncing: bool,
    sync_error: Option<Error>,
    sync_at: Option<Instant>,
    push_at: Option<Instant>,
    account_shown: Instant,
}

/// Синхронизация работает в своём потоке, а библиотеку меняет поток управления.
struct Remote {
    core: Sender<Msg>,
    sign_in: u64,
}

impl Access for Remote {
    fn with<R: Send + 'static>(&self, action: impl FnOnce(&mut Library) -> R + Send + 'static) -> Result<R> {
        let (tx, answer) = channel();
        let action = move |library: &mut Library| {
            let _ = tx.send(action(library));
        };
        let _ = self.core.send(Msg::Library(self.sign_in, Box::new(action)));
        answer.recv().map_err(|_| Error::Cancelled) // Просьбу выбросили: вышли из аккаунта или закрыли программу.
    }
}

pub fn start(paths: Paths, update: impl Fn(Update) + Send + 'static) -> Sender<Msg> {
    let (sender, inbox) = channel();
    let tx = sender.clone();
    std::thread::Builder::new().name("управление".into()).spawn(move || Core::new(paths, inbox, tx, Box::new(update)).run()).expect("поток запускается");
    sender
}

impl Core {
    fn new(paths: Paths, inbox: Receiver<Msg>, sender: Sender<Msg>, update: Box<dyn Fn(Update) + Send>) -> Self {
        for dir in [paths.cache(), paths.covers()] {
            let _ = std::fs::create_dir_all(dir);
        }
        // Недокачанное с прошлого раза.
        for file in files_in(&paths.cache()).into_iter().filter(|(p, ..)| p.extension().is_some_and(|e| e == "part")) {
            let _ = std::fs::remove_file(file.0);
        }
        login::clean(&paths.root);
        let library = Library::load(&paths.library());
        let http = crate::youtube::http();
        let account = library.account.as_ref().and_then(|_| Cookies::load(&paths.account())).map(|c| Arc::new(Account::new(http.clone(), c)));
        if library.account.is_none() {
            let _ = std::fs::remove_file(paths.account());
        }
        let push_at = (account.is_some() && !library.edits.is_empty()).then(Instant::now); // Не успели уйти в прошлый раз.
        let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH + Duration::from_secs(library.synced_at)).unwrap_or_default();
        let tx = sender.clone();
        let audio = Audio::new(library.settings.volume, move |e| {
            let _ = tx.send(Msg::Done(Done::Audio(e)));
        });
        Self {
            youtube: Arc::new(YouTube::new(http.clone())),
            tool: Arc::new(YtDlp::new(paths.tools())),
            paths, inbox, sender, update, http, audio, library,
            files: HashMap::new(), file_number: 0, generation: 0, loaded: false, playing: false, loading: false, counted: false, failures: 0,
            similar_loading: false, similar_asked: None, waiting_similar: false, jam: 0, jam_loading: false, search: 0, page: Page::default(), search_view: SearchView::default(),
            open: None, remote: 0, remote_tracks: vec![], remote_loading: false, downloads: VecDeque::new(), downloading: None,
            tool_busy: false, tool_asked: false, waiting_tool: false, tool_version: None, dirty: None,
            sign_in: 0, signing_in: false, syncing: false, sync_error: None, push_at, account_shown: Instant::now(),
            sync_at: account.as_ref().map(|_| Instant::now() + if since > SYNC_FRESH { Duration::ZERO } else { SYNC_EVERY - since }),
            account,
        }
    }

    fn run(mut self) {
        self.show_all();
        let tool = self.tool.clone();
        if tool.installed() {
            if tool.is_stale() { self.install_tool() } else { self.work(move || Done::ToolVersion(tool.version())) }
        }
        loop {
            let wait = if self.playing { Duration::from_millis(250) } else { Duration::from_secs(1) };
            match self.inbox.recv_timeout(wait) {
                Ok(Msg::Quit(reply)) => {
                    self.library.position = self.position();
                    self.save();
                    let _ = reply.send(());
                    return;
                }
                Ok(msg) => self.handle(msg),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.tick();
        }
    }

    fn work(&self, job: impl FnOnce() -> Done + Send + 'static) {
        let tx = self.sender.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Done(job()));
        });
    }

    fn message(&self, text: impl ToString) {
        (self.update)(Update::Message(text.to_string()));
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Play(tracks, index) if !tracks.is_empty() => {
                self.library.queue.play(tracks, index);
                self.failures = 0;
                self.play_current(0.0);
            }
            Msg::Play(..) => {}
            Msg::PlayNext(track) => {
                self.message(format!("Следующим сыграет «{}»", track.title));
                self.library.queue.play_next(track);
                self.queue_changed();
            }
            Msg::Enqueue(track) => {
                self.message(format!("«{}» в очереди", track.title));
                self.library.queue.enqueue(vec![track]);
                self.queue_changed();
            }
            Msg::Jump(index) if index < self.library.queue.items.len() => self.jump(index),
            Msg::Jump(_) => {}
            Msg::Remove(index) => {
                self.library.queue.remove(index);
                self.queue_changed();
            }
            Msg::Toggle => self.set_playing(!self.playing),
            Msg::SetPlaying(playing) => self.set_playing(playing),
            Msg::Next => match self.library.queue.skip() {
                Some(index) => self.jump(index),
                None if self.library.settings.autoplay => self.wait_similar(),
                None => {}
            },
            Msg::Previous => match self.library.queue.back() {
                Some(index) if self.position() < 4.0 => self.jump(index),
                _ => self.play_current(0.0),
            },
            Msg::Seek(to) => {
                let end = self.library.queue.current().map_or(0.0, |t| t.seconds as f64 - 1.0);
                let to = to.clamp(0.0, end.max(0.0));
                if self.loaded { self.play_from(to, self.playing) } else { self.library.position = to }
                self.show_progress();
            }
            Msg::SeekBy(by) => self.handle(Msg::Seek(self.position() + by)),
            Msg::Volume(volume) => {
                self.library.settings.volume = volume;
                self.audio.set_volume(volume);
                self.changed();
                self.show_player();
            }
            Msg::Shuffle => {
                self.library.queue.toggle_shuffle();
                self.queue_changed();
            }
            Msg::Repeat => {
                self.library.queue.cycle_repeat();
                self.queue_changed();
            }
            Msg::Similar => self.toggle_similar(),
            Msg::Radio(track) => {
                self.message(format!("Ищу похожее на «{}»", track.title));
                let youtube = self.youtube.clone();
                self.work(move || {
                    let result = youtube.radio(&track.id);
                    Done::Radio(track, result)
                });
            }
            Msg::Jam(mood) => {
                self.jam += 1;
                self.jam_loading = true;
                let (youtube, taste, number) = (self.youtube.clone(), self.library.taste(), self.jam);
                self.work(move || Done::Jam(number, jam::build(&*youtube, taste, mood.map(|i| &MOODS[i]), fastrand::u64(..))));
                self.show_home();
            }
            Msg::Like(track) => {
                self.library.toggle_like(&track);
                self.library_edited();
            }
            Msg::Search(query, filter) => self.start_search(query.trim().to_owned(), filter),
            Msg::SearchMore => {
                if self.search_view.loading || self.page.next.is_none() {
                    return;
                }
                self.search_view.loading = true;
                let (youtube, page, number) = (self.youtube.clone(), self.page.clone(), self.search);
                self.work(move || Done::SearchMore(number, youtube.more(&page)));
                self.show_search();
            }
            Msg::Open(shelf) => self.open(shelf),
            Msg::Close => {
                self.open = None;
                self.remote += 1;
                self.show_shelf();
            }
            Msg::CreatePlaylist(title, tracks) => {
                if !title.trim().is_empty() {
                    self.library.create_playlist(&title, &tracks);
                    self.message(format!("Плейлист «{}» создан", title.trim()));
                    self.library_edited();
                }
            }
            Msg::AddToPlaylist(id, tracks) => {
                let added = self.library.add_to_playlist(id, &tracks);
                self.message(if added > 0 { format!("Добавлено: {}", tracks_count(added)) } else { "Уже есть в плейлисте".into() });
                self.library_edited();
            }
            Msg::DeletePlaylist(id) => {
                self.library.delete_playlist(id);
                self.library_changed();
            }
            Msg::RemoveFrom(shelf, track) => self.remove_from(shelf, &track),
            Msg::Download(tracks) => {
                if !self.tool.installed() {
                    return (self.update)(Update::AskTool);
                }
                for track in tracks {
                    if self.saved(&track.id) == Saved::No {
                        self.downloads.push_back(track);
                    }
                }
                self.download_next();
                self.library_changed();
            }
            Msg::InstallTool => {
                self.tool_asked = true;
                self.install_tool();
            }
            Msg::ClearCache => {
                for (path, ..) in files_in(&self.paths.cache()).into_iter().filter(|f| !self.in_use(&f.0)) {
                    let _ = std::fs::remove_file(path);
                }
                for (path, ..) in files_in(&self.paths.covers()) {
                    let _ = std::fs::remove_file(path);
                }
                self.show_tool();
            }
            Msg::OpenFolder => {
                let dir = self.downloads_dir();
                let program = if cfg!(windows) { "explorer" } else { "xdg-open" };
                let opened = std::fs::create_dir_all(&dir).and_then(|_| std::process::Command::new(program).arg(&dir).spawn());
                if let Err(e) = opened {
                    self.message(format!("Папка не открылась: {e}"));
                }
            }
            Msg::SignIn => {
                if !std::mem::replace(&mut self.signing_in, true) {
                    let (root, http, path) = (self.paths.root.clone(), self.http.clone(), self.paths.account());
                    self.work(move || Done::SignedIn(sign_in(&root, http, &path)));
                    self.show_account();
                }
            }
            Msg::SignOut => {
                match &self.account {
                    Some(account) => account.forget(),
                    None => drop(std::fs::remove_file(self.paths.account())),
                }
                self.library.forget_account();
                self.connect(None);
            }
            Msg::Sync => self.sync(true),
            Msg::Library(number, action) => {
                if number == self.sign_in {
                    action(&mut self.library);
                    self.changed();
                }
            }
            Msg::Done(done) => self.done(done),
            Msg::Quit(_) => unreachable!("обработано в run"),
        }
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Audio(Event::Started(generation)) if generation == self.generation => {
                self.loading = false;
                self.failures = 0;
                self.show_player();
                self.prepare_next();
            }
            Done::Audio(Event::Ended(generation)) if generation == self.generation => match self.library.queue.following() {
                Some(index) => self.jump(index),
                None if self.library.settings.autoplay => self.wait_similar(),
                None => self.finish(),
            },
            Done::Audio(Event::Failed(generation, error)) if generation == self.generation => self.failed(error),
            Done::Audio(_) => {}
            Done::Similar { seed, insert, result } => self.similar(seed, insert, result),
            Done::Radio(track, Ok(similar)) => {
                if similar.is_empty() {
                    self.message("Похожей музыки не нашлось");
                }
                self.library.queue.play(vec![track], 0);
                self.library.queue.append_similar(similar, RADIO_SIZE);
                self.play_current(0.0);
            }
            Done::Jam(number, result) if number == self.jam => {
                self.jam_loading = false;
                match result {
                    Ok(tracks) => {
                        self.library.queue.play(tracks, 0);
                        self.failures = 0;
                        self.play_current(0.0);
                    }
                    Err(e) => self.message(e),
                }
                self.show_home();
            }
            Done::Search(number, result) if number == self.search => {
                self.search_view.loading = false;
                match result {
                    Ok(page) => {
                        self.search_view.note = match (&page, page.fell_back) {
                            (p, _) if p.tracks.is_empty() && p.collections.is_empty() => "Ничего не нашлось".into(),
                            (_, true) => "Поиск по песням сейчас недоступен, показаны видео с музыкой".into(),
                            _ => String::new(),
                        };
                        self.page = page;
                    }
                    Err(e) => self.search_view.note = e.to_string(),
                }
                self.show_search();
            }
            Done::SearchMore(number, result) if number == self.search => {
                self.search_view.loading = false;
                match result {
                    Ok(next) => {
                        self.page.next = next.next;
                        let known: Vec<String> = self.page.tracks.iter().map(|t| t.id.clone()).collect();
                        self.page.tracks.extend(next.tracks.into_iter().filter(|t| !known.contains(&t.id)));
                        self.page.collections.extend(next.collections);
                    }
                    Err(e) => self.message(e),
                }
                self.show_search();
            }
            Done::LinkTrack(number, result) if number == self.search => {
                self.done(Done::Search(number, result.map(|track| Page { tracks: vec![track], ..Default::default() })));
            }
            Done::Remote(number, collection, result) if number == self.remote => {
                self.remote_loading = false;
                match result {
                    Ok((title, tracks)) => {
                        self.open = Some(Shelf::Remote(Collection { title, ..collection }));
                        self.remote_tracks = tracks;
                    }
                    Err(e) => {
                        self.open = None;
                        self.message(e);
                    }
                }
                self.show_shelf();
            }
            Done::Download(track, result) => {
                self.downloading = None;
                match result {
                    Ok(name) => self.library.add_download(&track, name),
                    Err(Error::Cancelled) => {}
                    Err(e) => {
                        self.message(format!("{}: {e}", track.title));
                        // Остальные по той же причине тоже не скачаются.
                        if !matches!(e, Error::Unavailable(_)) {
                            self.downloads.clear();
                        }
                    }
                }
                self.download_next();
                self.library_changed();
            }
            Done::Tool(result, version) => {
                self.tool_busy = false;
                self.tool_version = version;
                if let Err(e) = result {
                    // Обновить старый можно и в другой раз, он пока на месте.
                    if !self.tool.installed() || self.tool_asked {
                        self.message(format!("yt-dlp не установился. {e}"));
                    }
                }
                if self.waiting_tool {
                    if self.tool.installed() {
                        self.play_from(self.library.position, true);
                    } else {
                        (self.waiting_tool, self.loading) = (false, false);
                        self.show_player();
                    }
                }
                self.show_tool();
            }
            Done::ToolVersion(version) => {
                self.tool_version = version;
                self.show_tool();
            }
            Done::SignedIn(result) => {
                self.signing_in = false;
                match result {
                    Ok((account, name)) => {
                        self.message(format!("Вход выполнен: {name}. Загружаю лайки и плейлисты"));
                        self.library.account = Some(name);
                        self.connect(Some(account));
                    }
                    Err(Error::Cancelled) => self.show_account(),
                    Err(e) => {
                        self.sync_error = Some(e);
                        self.show_account();
                    }
                }
            }
            Done::Synced(number, full, result) if number == self.sign_in => {
                self.syncing = false;
                self.push_at = (result.is_ok() && !self.library.edits.is_empty()).then(|| Instant::now() + PUSH_AFTER);
                match &result {
                    Ok(()) if full => {
                        self.library.synced_at = now();
                        self.sync_at = Some(Instant::now() + SYNC_EVERY);
                    }
                    Ok(()) => {}
                    Err(Error::SignedOut) => (self.account, self.sync_at) = (None, None),
                    Err(_) => self.sync_at = Some(Instant::now() + SYNC_RETRY),
                }
                self.sync_error = result.err();
                self.library_changed();
                self.show_account();
            }
            Done::Synced(..) => {}
            Done::Radio(_, Err(e)) => self.message(e),
            Done::Jam(..) | Done::Search(..) | Done::SearchMore(..) | Done::LinkTrack(..) | Done::Remote(..) => {} // Уже попросили другое.
        }
    }

    // --- Воспроизведение ---

    fn jump(&mut self, index: usize) {
        self.library.queue.index = index;
        self.play_current(0.0);
    }

    fn play_current(&mut self, start: f64) {
        self.counted = false;
        self.play_from(start, true);
        self.queue_changed();
    }

    fn play_from(&mut self, start: f64, playing: bool) {
        (self.waiting_similar, self.waiting_tool) = (false, false);
        let Some(track) = self.library.queue.current().cloned() else { return };
        self.library.position = start;
        if !self.tool.installed() && !self.has_file(&track) {
            // Запоминаем желание: после установки трек заиграет сам.
            self.audio.stop();
            (self.playing, self.loading, self.loaded, self.waiting_tool) = (false, self.tool_busy, false, true);
            self.show_player();
            self.show_progress();
            if !self.tool_busy {
                (self.update)(Update::AskTool);
            }
            return;
        }
        let file = self.file(&track);
        self.loaded = true;
        self.loading = !file.is_done();
        self.playing = playing;
        self.audio.set_playing(playing);
        self.generation = self.audio.load(file, start);
        self.drop_unneeded_files();
        self.show_player();
        self.show_progress();
    }

    fn set_playing(&mut self, playing: bool) {
        if self.library.queue.current().is_none() || playing == self.playing {
            return;
        }
        if playing && !self.loaded {
            return self.play_from(self.library.position, true);
        }
        if !playing {
            self.waiting_similar = false;
        }
        self.playing = playing;
        self.audio.set_playing(playing);
        self.library.position = self.position();
        self.changed();
        self.show_player();
    }

    /// Очередь доиграла: возвращаемся к началу последнего трека и ждём.
    fn finish(&mut self) {
        self.audio.stop();
        (self.playing, self.loading, self.loaded, self.waiting_similar) = (false, false, false, false);
        self.library.position = 0.0;
        self.show_player();
        self.show_progress();
    }

    fn failed(&mut self, error: Error) {
        if let Some(track) = self.library.queue.current() {
            self.files.remove(&track.id);
            if error != Error::NoTool {
                self.message(format!("{}: {error}", track.title));
            }
        }
        // Недоступный трек пропускаем. Без сети или при блокировке пропуск не поможет: ждём человека.
        self.failures += 1;
        match self.library.queue.following() {
            Some(index) if matches!(error, Error::Unavailable(_)) && index != self.library.queue.index && self.failures < MAX_FAILURES && self.playing => self.jump(index),
            _ => {
                let position = self.position();
                self.finish();
                self.library.position = position;
                if error == Error::NoTool {
                    (self.update)(Update::AskTool);
                }
            }
        }
    }

    fn position(&self) -> f64 {
        if self.loaded { self.audio.position() } else { self.library.position }
    }

    /// Следующий трек готовим заранее, а если его нет, ищем похожие: пауз между треками быть не должно.
    fn prepare_next(&mut self) {
        match self.library.queue.following() {
            Some(index) if index != self.library.queue.index => {
                let track = self.library.queue.items[index].track.clone();
                if self.tool.installed() || self.has_file(&track) {
                    self.file(&track);
                }
            }
            None if self.library.settings.autoplay && !self.similar_loading && self.similar_asked.as_ref() != self.library.queue.current().map(|t| &t.id) => {
                self.find_similar(false);
            }
            _ => {}
        }
        self.drop_unneeded_files();
    }

    fn cached(&self, id: &str) -> PathBuf {
        self.paths.cache().join(format!("{id}.m4a"))
    }

    fn downloads_dir(&self) -> PathBuf {
        let music = || dirs::audio_dir().unwrap_or_else(|| self.paths.root.clone()).join("Ohang");
        self.library.settings.downloads.clone().unwrap_or_else(music)
    }

    fn saved_path(&self, id: &str) -> Option<PathBuf> {
        self.library.downloaded(id).map(|name| self.downloads_dir().join(name)).filter(|p| p.is_file())
    }

    fn has_file(&self, track: &Track) -> bool {
        self.saved_path(&track.id).is_some() || self.cached(&track.id).is_file()
    }

    fn file(&mut self, track: &Track) -> Arc<TrackFile> {
        if let Some(file) = self.files.get(&track.id).filter(|f| f.error().is_none() && !f.is_cancelled()) {
            return file.clone();
        }
        let cached = self.cached(&track.id);
        let local = self.saved_path(&track.id).or_else(|| cached.is_file().then(|| cached.clone()));
        let file = match local.and_then(|path| TrackFile::complete(path).ok()) {
            Some(file) => Arc::new(file),
            None => {
                let file = Arc::new(TrackFile::default());
                self.file_number += 1;
                let part = self.paths.cache().join(format!("{}.{}.part", track.id, self.file_number));
                let (job, tool, http, id) = (file.clone(), self.tool.clone(), self.http.clone(), track.id.clone());
                std::thread::spawn(move || fetch(&job, &tool, &http, &id, &part, &cached));
                file
            }
        };
        self.files.insert(track.id.clone(), file.clone());
        file
    }

    fn drop_unneeded_files(&mut self) {
        let queue = &self.library.queue;
        let needed = [queue.current(), queue.following().and_then(|i| queue.items.get(i)).map(|i| &i.track), self.downloading.as_ref()];
        self.files.retain(|id, file| {
            let keep = needed.iter().flatten().any(|t| t.id == *id);
            if !keep {
                file.cancel();
            }
            keep
        });
    }

    fn in_use(&self, path: &Path) -> bool {
        path.file_name().and_then(|n| n.to_str()).is_some_and(|name| self.files.keys().any(|id| name.starts_with(&format!("{id}."))))
    }

    // --- Похожие ---

    fn toggle_similar(&mut self) {
        let on = !self.library.settings.autoplay;
        self.library.settings.autoplay = on;
        if on && self.library.queue.current().is_some() {
            self.find_similar(true);
        } else if !on {
            self.library.queue.drop_similar();
            self.similar_loading = false;
        }
        self.queue_changed();
        self.show_player();
    }

    fn find_similar(&mut self, insert: bool) {
        let Some(seed) = self.library.queue.current().map(|t| t.id.clone()) else { return };
        self.similar_loading = true;
        self.similar_asked = Some(seed.clone());
        let youtube = self.youtube.clone();
        self.work(move || {
            let result = youtube.radio(&seed);
            Done::Similar { seed, insert, result }
        });
    }

    fn wait_similar(&mut self) {
        if !self.similar_loading {
            self.find_similar(false);
        }
        self.waiting_similar = true;
        self.loading = true;
        self.show_player();
    }

    fn similar(&mut self, seed: String, insert: bool, result: Result<Vec<Track>>) {
        // Пока ждали ответ, трек могли сменить, а режим выключить.
        let actual = self.library.queue.current().is_some_and(|t| t.id == seed) && self.library.settings.autoplay;
        self.similar_loading = false;
        let mut added = 0;
        match result {
            Ok(tracks) if actual => {
                let queue = &mut self.library.queue;
                added = if insert { queue.insert_similar(tracks, RADIO_SIZE) } else { queue.append_similar(tracks, RADIO_SIZE) };
                if added == 0 && (insert || self.waiting_similar) {
                    self.message("Похожей музыки не нашлось");
                }
            }
            Err(e) if actual && (insert || self.waiting_similar) => self.message(e),
            _ => {}
        }
        if self.waiting_similar {
            match self.library.queue.skip() {
                Some(index) if added > 0 => return self.jump(index),
                _ => self.finish(),
            }
        }
        self.queue_changed();
        self.show_player();
    }

    // --- Поиск и списки ---

    fn start_search(&mut self, query: String, filter: Filter) {
        self.search += 1;
        self.page = Page::default();
        self.search_view = SearchView::default();
        let (youtube, number) = (self.youtube.clone(), self.search);
        match parse_link(&query) {
            _ if query.is_empty() => {}
            Some(Link::Playlist(id)) => self.open(Shelf::Remote(Collection { id, title: "Плейлист по ссылке".into(), count: -1, ..Default::default() })),
            Some(Link::Track(id)) => {
                self.search_view.loading = true;
                self.work(move || Done::LinkTrack(number, youtube.track(&id)));
            }
            None => {
                self.search_view.loading = true;
                self.work(move || Done::Search(number, youtube.search(&query, filter)));
            }
        }
        self.show_search();
    }

    fn open(&mut self, shelf: Shelf) {
        self.remote += 1;
        self.remote_loading = false;
        if let Shelf::Remote(collection) = &shelf {
            self.remote_tracks.clear();
            self.remote_loading = true;
            let (youtube, number, collection) = (self.youtube.clone(), self.remote, collection.clone());
            self.work(move || {
                let result = youtube.playlist(&collection.id, 1000);
                Done::Remote(number, collection, result)
            });
        }
        self.open = Some(shelf);
        self.show_shelf();
    }

    fn remove_from(&mut self, shelf: Shelf, track: &Track) {
        match shelf {
            Shelf::Liked if self.library.is_liked(&track.id) => {
                self.library.toggle_like(track);
            }
            Shelf::Liked => return,
            Shelf::Recent => self.library.history.retain(|id| *id != track.id),
            Shelf::Playlist(id) => self.library.remove_from_playlist(id, &track.id),
            Shelf::Downloads => {
                if let Some(path) = self.saved_path(&track.id) {
                    let current = self.library.queue.current().is_some_and(|t| t.id == track.id) && self.loaded;
                    if current {
                        return self.message("Этот трек сейчас играет. Удалите его, когда он закончится");
                    }
                    if let Err(e) = std::fs::remove_file(path) {
                        return self.message(format!("Файл не удалился: {e}"));
                    }
                }
                self.files.remove(&track.id);
                self.library.downloads.retain(|d| d.0 != track.id);
            }
            Shelf::Remote(_) => return,
        }
        self.library_edited();
    }

    // --- Аккаунт ---

    /// Новый вход или выход: всё, что начато от имени прежнего, больше не считается.
    fn connect(&mut self, account: Option<Account>) {
        self.sign_in += 1;
        self.account = account.map(Arc::new);
        (self.syncing, self.sync_error, self.sync_at, self.push_at) = (false, None, None, None);
        self.library_changed();
        self.save();
        self.sync(true);
        self.show_account();
    }

    fn sync(&mut self, full: bool) {
        let Some(account) = self.account.clone().filter(|_| !self.syncing) else { return };
        self.syncing = true;
        (self.sync_at, self.push_at) = (self.sync_at.filter(|_| !full), None);
        let (remote, number) = (Remote { core: self.sender.clone(), sign_in: self.sign_in }, self.sign_in);
        self.work(move || Done::Synced(number, full, sync::run(&account, &remote, full)));
        self.show_account();
    }

    /// Правка, которую нужно отправить на YouTube.
    fn library_edited(&mut self) {
        if self.account.is_some() && !self.library.edits.is_empty() {
            self.push_at.get_or_insert_with(|| Instant::now() + PUSH_AFTER);
        }
        self.library_changed();
    }

    // --- Скачивание ---

    fn saved(&self, id: &str) -> Saved {
        if self.downloading.iter().chain(&self.downloads).any(|t| t.id == id) {
            Saved::Waiting
        } else if self.library.downloaded(id).is_some() {
            Saved::Yes
        } else {
            Saved::No
        }
    }

    fn download_next(&mut self) {
        if self.downloading.is_some() {
            return;
        }
        let Some(track) = self.downloads.pop_front() else { return };
        self.downloading = Some(track.clone());
        let file = self.file(&track);
        let dir = self.downloads_dir();
        self.work(move || {
            let save = || -> Result<String> {
                let name = file_name(&track);
                let source = file.wait_done()?;
                std::fs::create_dir_all(&dir)?;
                let part = dir.join(format!("{}.part", track.id));
                std::fs::copy(source, &part)?;
                std::fs::rename(part, dir.join(&name))?;
                Ok(name)
            };
            let result = save();
            Done::Download(track, result)
        });
    }

    fn install_tool(&mut self) {
        if self.tool_busy {
            return;
        }
        self.tool_busy = true;
        if self.waiting_tool {
            self.loading = true;
            self.show_player();
        }
        let (tool, http) = (self.tool.clone(), self.http.clone());
        self.work(move || {
            let result = tool.install(&http);
            let version = tool.version();
            Done::Tool(result, version)
        });
        self.show_tool();
    }

    // --- Показ ---

    fn tick(&mut self) {
        if self.playing {
            self.show_progress();
            if !self.counted && !self.loading && self.audio.position() >= HISTORY_AFTER {
                self.counted = true;
                if let Some(track) = self.library.queue.current().cloned() {
                    self.library.played(&track);
                    self.library_changed();
                }
            }
        }
        let due = |at: Option<Instant>| at.is_some_and(|at| at <= Instant::now());
        if !self.syncing && (due(self.sync_at) || due(self.push_at)) {
            self.sync(due(self.sync_at));
        }
        if self.library.account.is_some() && self.account_shown.elapsed() > Duration::from_secs(60) {
            self.show_account(); // «5 мин назад» само не обновится.
        }
        if self.dirty.is_some_and(|since| since.elapsed() > Duration::from_secs(3)) {
            self.library.position = self.position();
            self.save();
            self.trim(&self.paths.cache(), CACHE_LIMIT);
            self.trim(&self.paths.covers(), COVERS_LIMIT);
        }
    }

    fn save(&mut self) {
        self.dirty = None;
        if let Err(e) = self.library.save(&self.paths.library()) {
            self.message(format!("Библиотека не сохранилась. {e}"));
        }
    }

    fn changed(&mut self) {
        self.dirty.get_or_insert_with(Instant::now);
    }

    /// Стираем лишнее, начиная со старых файлов.
    fn trim(&self, dir: &Path, limit: u64) {
        let mut files = files_in(dir);
        files.sort_by_key(|f| f.2);
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        for (path, size, _) in files {
            if total <= limit {
                break;
            }
            if !self.in_use(&path) && std::fs::remove_file(path).is_ok() {
                total -= size;
            }
        }
    }

    fn row(&self, track: Track) -> Row {
        let current = self.library.queue.current().is_some_and(|t| t.id == track.id);
        Row { liked: self.library.is_liked(&track.id), saved: self.saved(&track.id), current, similar: false, track }
    }

    fn rows(&self, tracks: Vec<Track>) -> Vec<Row> {
        tracks.into_iter().map(|t| self.row(t)).collect()
    }

    fn show_all(&mut self) {
        self.show_player();
        self.show_progress();
        self.show_queue();
        self.show_home();
        self.show_playlists();
        self.show_tool();
        self.show_account();
    }

    /// Сменился текущий трек или порядок: отметка «играет» есть в каждом списке.
    fn queue_changed(&mut self) {
        self.changed();
        self.show_player();
        self.show_queue();
        self.show_home();
        self.show_shelf();
        if !self.page.tracks.is_empty() {
            self.show_search();
        }
        if self.loaded && !self.loading {
            self.prepare_next();
        }
    }

    fn library_changed(&mut self) {
        self.changed();
        self.show_player();
        self.show_queue();
        self.show_home();
        self.show_playlists();
        self.show_shelf();
        if !self.page.tracks.is_empty() {
            self.show_search();
        }
    }

    fn show_player(&self) {
        let queue: &Queue = &self.library.queue;
        (self.update)(Update::Player(PlayerView {
            track: queue.current().cloned(),
            playing: self.playing,
            loading: self.loading,
            liked: queue.current().is_some_and(|t| self.library.is_liked(&t.id)),
            shuffled: queue.shuffled,
            repeat: queue.repeat,
            similar: self.library.settings.autoplay,
            similar_loading: self.similar_loading,
            volume: self.library.settings.volume,
        }));
    }

    fn show_progress(&self) {
        let duration = self.library.queue.current().map_or(0.0, |t| t.seconds as f64);
        (self.update)(Update::Progress { position: self.position().min(duration), duration });
    }

    fn show_queue(&self) {
        let queue = &self.library.queue;
        let rows = queue.items.iter().enumerate().map(|(i, item)| Row { current: i == queue.index, similar: item.similar, ..self.row(item.track.clone()) });
        (self.update)(Update::Queue(rows.collect(), queue.index));
    }

    fn show_home(&self) {
        let recent = self.library.list(&self.library.history[..self.library.history.len().min(12)]);
        (self.update)(Update::Home(HomeView {
            top: self.library.top(10),
            recent: self.rows(recent),
            taste: !self.library.liked.is_empty() || !self.library.history.is_empty(),
            jam_loading: self.jam_loading,
        }));
    }

    fn show_playlists(&self) {
        let list = self.library.playlists.iter().map(|p| PlaylistView { id: p.id, title: p.title.clone(), count: p.tracks.len().to_string(), shared: p.remote.is_some() });
        (self.update)(Update::Playlists(list.collect()));
    }

    fn show_shelf(&self) {
        let view = self.open.clone().and_then(|shelf| {
            let (title, tracks) = match &shelf {
                Shelf::Liked => ("Понравившиеся".into(), self.library.list(&self.library.liked)),
                Shelf::Downloads => ("Скачанное".into(), self.library.downloads.iter().filter_map(|d| self.library.tracks.get(&d.0)).cloned().collect()),
                Shelf::Recent => ("Недавнее".into(), self.library.list(&self.library.history)),
                Shelf::Playlist(id) => {
                    let playlist = self.library.playlists.iter().find(|p| p.id == *id)?;
                    (playlist.title.clone(), self.library.list(&playlist.tracks))
                }
                Shelf::Remote(collection) => (collection.title.clone(), self.remote_tracks.clone()),
            };
            let minutes = tracks.iter().map(|t| t.seconds as usize).sum::<usize>() / 60;
            let length = if minutes >= 60 { format!("{} ч {} мин", minutes / 60, minutes % 60) } else { format!("{minutes} мин") };
            let subtitle = match (&shelf, tracks.len()) {
                (_, 0) => String::new(),
                (Shelf::Downloads, count) => format!("{} · {}", tracks_count(count), self.downloads_dir().display()),
                (_, count) => format!("{} · {length}", tracks_count(count)),
            };
            let own = matches!(&shelf, Shelf::Playlist(id) if self.library.playlists.iter().any(|p| p.id == *id && p.remote.is_none()));
            Some(ShelfView { own, title, subtitle, rows: self.rows(tracks), loading: self.remote_loading, shelf })
        });
        (self.update)(Update::Shelf(view));
    }

    fn show_search(&self) {
        let view = SearchView {
            rows: self.rows(self.page.tracks.clone()),
            collections: self.page.collections.clone(),
            more: self.page.next.is_some(),
            ..self.search_view.clone()
        };
        (self.update)(Update::Search(view));
    }

    fn show_account(&mut self) {
        self.account_shown = Instant::now();
        let name = self.library.account.clone().unwrap_or_default();
        let expired = !name.is_empty() && self.account.is_none();
        let note = match &self.sync_error {
            _ if self.syncing => "Синхронизация…".into(),
            Some(e) => e.to_string(),
            None if name.is_empty() => String::new(),
            None if expired => Error::SignedOut.to_string(),
            None if self.library.synced_at == 0 => "Ещё не синхронизировано".into(),
            None => format!("Синхронизировано {}", ago(now().saturating_sub(self.library.synced_at))),
        };
        (self.update)(Update::Account(AccountView { name, signing_in: self.signing_in, syncing: self.syncing, note, expired }));
    }

    fn show_tool(&self) {
        let cache: u64 = [self.paths.cache(), self.paths.covers()].iter().flat_map(|d| files_in(d)).map(|f| f.1).sum();
        (self.update)(Update::Tool(ToolView {
            installed: self.tool.installed(),
            busy: self.tool_busy,
            version: self.tool_version.clone().unwrap_or_default(),
            cache: format!("{} МБ", cache.div_ceil(1 << 20)),
            downloads: self.downloads_dir().display().to_string(),
        }));
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "только что".into(),
        60..3600 => format!("{} мин назад", seconds / 60),
        3600..86400 => format!("{} ч назад", seconds / 3600),
        _ => format!("{} дн. назад", seconds / 86400),
    }
}

/// Ждёт, пока человек войдёт, и проверяет, что вход настоящий.
fn sign_in(root: &Path, http: ureq::Agent, path: &Path) -> Result<(Account, String)> {
    let mut cookies = Cookies::parse(&login::ask(root)?);
    cookies.save_to(path)?;
    let account = Account::new(http, cookies);
    match account.name() {
        Ok(name) => Ok((account, name)),
        // Имя нужно только для показа. Если дело в сети, синхронизация скажет об этом и повторит.
        Err(e) if e != Error::SignedOut => Ok((account, "Аккаунт YouTube".into())),
        Err(e) => {
            let _ = std::fs::remove_file(path);
            Err(e)
        }
    }
}

/// Ссылка бывает уже недействительной к моменту загрузки, тогда один раз просим новую.
fn fetch(file: &TrackFile, tool: &YtDlp, http: &ureq::Agent, id: &str, part: &Path, target: &Path) {
    let attempt = || {
        let stream = tool.resolve(id, || file.is_cancelled())?;
        let headers: Vec<_> = stream.http_headers.into_iter().collect();
        file.download(http, &stream.url, &headers, part, target)
    };
    let result = match attempt() {
        Err(Error::Unavailable(_)) if part.exists() => attempt(),
        result => result,
    };
    if let Err(error) = result {
        let _ = std::fs::remove_file(part);
        file.fail(error);
    }
}

fn files_in(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|e| e.metadata().ok().filter(|m| m.is_file()).map(|m| (e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)))).collect()
}

/// Вместо yt-dlp здесь скрипт, вместо YouTube свой сервер, звук настоящий.
/// Поэтому нужен звуковой выход: `cargo test -- --ignored core::`.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::media::tests::{dir, serve};
    use std::os::unix::fs::PermissionsExt;

    struct Player {
        core: Sender<Msg>,
        updates: Receiver<Update>,
        view: PlayerView,
        position: f64,
        queue: Vec<Row>,
        messages: Vec<String>,
        asked: bool,
    }

    impl Player {
        fn start(root: &Path) -> Self {
            let (tx, updates) = channel();
            let core = start(Paths { root: root.to_owned() }, move |u| {
                let _ = tx.send(u);
            });
            Self { core, updates, view: PlayerView::default(), position: 0.0, queue: vec![], messages: vec![], asked: false }
        }

        fn send(&self, msg: Msg) {
            self.core.send(msg).unwrap();
        }

        /// Ждёт, пока состояние не станет нужным.
        fn wait(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
            let end = Instant::now() + Duration::from_secs(10);
            while !ready(self) {
                let left = end.checked_duration_since(Instant::now()).unwrap_or_else(|| panic!("не дождались: {what}. {:?} {:?}", self.view, self.messages));
                match self.updates.recv_timeout(left) {
                    Ok(Update::Player(view)) => self.view = view,
                    Ok(Update::Progress { position, .. }) => self.position = position,
                    Ok(Update::Queue(rows, _)) => self.queue = rows,
                    Ok(Update::Message(text)) => self.messages.push(text),
                    Ok(Update::AskTool) => self.asked = true,
                    _ => {}
                }
            }
        }

        fn plays(&mut self, id: &str) {
            self.wait(&format!("играет {id}"), |p| p.view.track.as_ref().is_some_and(|t| t.id == id) && p.view.playing && !p.view.loading);
        }

        fn quit(self) {
            let (tx, saved) = channel();
            self.send(Msg::Quit(tx));
            saved.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    }

    fn track(id: &str) -> Track {
        Track { id: id.into(), title: format!("Песня {id}"), artist: "Автор".into(), seconds: 40, thumb: None }
    }

    fn tool(root: &Path) -> PathBuf {
        let url = serve(include_bytes!("../tests/fragmented.m4a").to_vec(), Duration::ZERO, usize::MAX);
        let path = Paths { root: root.to_owned() }.tools().join("yt-dlp");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let script = format!(
            "#!/bin/sh\nfor last; do :; done\necho \"$last\" >> \"$0.log\"\ncase \"$last\" in\n--version) echo 2026.01.01;;\n*=bad) echo 'ERROR: [youtube] bad: Video unavailable' >&2; exit 1;;\n*=bot) echo 'ERROR: [youtube] bot: Sign in to confirm you’re not a bot.' >&2; exit 1;;\n*) echo '{{\"url\": \"{url}\"}}';;\nesac\n"
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn library(root: &Path, change: impl FnOnce(&mut Library)) {
        let mut library = Library::default();
        library.settings.autoplay = false; // Похожие пришлось бы искать на настоящем YouTube.
        library.settings.volume = 0.1;
        library.settings.downloads = Some(root.join("музыка"));
        change(&mut library);
        library.save(&Paths { root: root.to_owned() }.library()).unwrap();
    }

    #[test]
    #[ignore = "нужен звуковой выход"]
    fn plays_skips_seeks_and_continues_after_a_restart() {
        let root = dir("core-play");
        tool(&root);
        library(&root, |_| {});
        let mut p = Player::start(&root);
        p.send(Msg::Play(vec![track("a"), track("bad"), track("c")], 0));
        p.plays("a");
        p.wait("звук идёт", |p| p.position > 0.7);

        // Конец трека: недоступный пропускаем, следующий играет сам.
        p.send(Msg::Seek(39.0));
        p.plays("c");
        assert_eq!(p.messages, ["Песня bad: Трек недоступен на YouTube"]);

        p.send(Msg::Seek(20.0));
        p.wait("перемотка", |p| p.position > 20.3 && p.position < 22.0);
        p.send(Msg::Toggle);
        p.wait("пауза", |p| !p.view.playing);
        p.send(Msg::Previous);
        p.wait("после 4 секунд «назад» возвращает к началу", |p| p.position < 1.0 && p.view.playing);
        p.send(Msg::Seek(25.0));
        p.wait("перемотка", |p| p.position > 25.3);
        p.send(Msg::Toggle);
        p.wait("пауза", |p| !p.view.playing);
        p.quit();

        let mut p = Player::start(&root);
        p.wait("очередь на месте", |p| p.queue.len() == 3 && p.view.track == Some(track("c")) && p.position > 25.0);
        assert!(!p.view.playing, "сама после запуска музыка не включается");
        p.send(Msg::Toggle);
        p.plays("c");
        p.wait("с того же места", |p| p.position > 25.8 && p.position < 28.0);
        p.send(Msg::Seek(39.0));
        p.wait("очередь кончилась", |p| !p.view.playing && p.position == 0.0);
        p.quit();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "нужен звуковой выход"]
    fn downloads_play_without_the_network() {
        let root = dir("core-save");
        let tool = tool(&root);
        library(&root, |_| {});
        let mut p = Player::start(&root);
        p.send(Msg::Download(vec![track("a"), track("bad"), track("c")]));
        p.send(Msg::Play(vec![track("a"), track("c")], 0));
        p.wait("оба скачались", |p| p.queue.iter().filter(|r| r.saved == Saved::Yes).count() == 2);
        assert!(root.join("музыка/Автор - Песня c [c].m4a").is_file());
        assert_eq!(p.messages, ["Песня bad: Трек недоступен на YouTube"]);
        p.quit();

        std::fs::remove_file(tool).unwrap();
        std::fs::remove_dir_all(root.join("cache")).unwrap();
        let mut p = Player::start(&root);
        p.send(Msg::Play(vec![track("c"), track("z")], 0));
        p.plays("c");
        assert!(!p.asked);
        p.send(Msg::Next);
        p.wait("для нового трека нужен yt-dlp", |p| p.asked && !p.view.playing && !p.view.loading);
        p.quit();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[ignore = "нужен звуковой выход"]
    fn a_bot_check_stops_instead_of_skipping_everything() {
        let root = dir("core-bot");
        let log = tool(&root).with_extension("log");
        library(&root, |_| {});
        let mut p = Player::start(&root);
        p.send(Msg::Play(vec![track("bot"), track("a"), track("c")], 0));
        p.wait("объяснение", |p| p.messages.iter().any(|m| m.contains("не бот")) && !p.view.playing && !p.view.loading);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(std::fs::read_to_string(log).unwrap().lines().filter(|l| l.contains("watch")).count(), 1, "лишние запросы только усугубят");
        assert_eq!(p.view.track, Some(track("bot")));
        p.quit();
        std::fs::remove_dir_all(root).unwrap();
    }
}
