//! Файл трека, который можно слушать, пока он ещё качается.

use crate::error::{Error, Result};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Большие куски YouTube отдаёт медленно, поэтому просим по частям, как это делает сам сайт.
const CHUNK: u64 = 2 << 20;

#[derive(Default)]
struct Progress {
    path: Option<PathBuf>,
    ready: u64,
    total: Option<u64>,
    done: bool,
    error: Option<Error>,
}

/// Один трек: сначала ждёт ссылку, потом наполняется. Читать можно с любого места, чтение подождёт данных.
#[derive(Default)]
pub struct TrackFile {
    progress: Mutex<Progress>,
    changed: Condvar,
    cancelled: AtomicBool,
}

impl TrackFile {
    pub fn complete(path: PathBuf) -> Result<Self> {
        let size = path.metadata()?.len();
        let progress = Progress { path: Some(path), ready: size, total: Some(size), done: true, error: None };
        Ok(Self { progress: Mutex::new(progress), ..Default::default() })
    }

    fn update(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut self.progress.lock().unwrap());
        self.changed.notify_all();
    }

    pub fn fail(&self, error: Error) {
        self.update(|p| p.error = Some(error));
    }

    pub fn error(&self) -> Option<Error> {
        self.progress.lock().unwrap().error.clone()
    }

    pub fn is_done(&self) -> bool {
        self.progress.lock().unwrap().done
    }

    /// Больше не нужен: загрузка прекратится, ждущие чтения вернутся с ошибкой.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.changed.notify_all();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// Ждёт, пока файл не будет готов целиком.
    pub fn wait_done(&self) -> Result<PathBuf> {
        let mut p = self.progress.lock().unwrap();
        loop {
            if let Some(e) = &p.error {
                return Err(e.clone());
            }
            if self.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if p.done {
                return p.path.clone().ok_or(Error::Cancelled);
            }
            p = self.changed.wait_timeout(p, Duration::from_millis(200)).unwrap().0;
        }
    }

    /// Качает `url` в `part`, по окончании переименовывает в `target`.
    pub fn download(&self, http: &ureq::Agent, url: &str, headers: &[(String, String)], part: &Path, target: &Path) -> Result<()> {
        let mut file = File::create(part)?;
        self.update(|p| p.path = Some(part.to_owned()));
        let mut position = 0u64;
        let mut buffer = vec![0u8; 64 << 10];
        let mut failures = 0;
        loop {
            match self.chunk(http, url, headers, &mut file, position, &mut buffer) {
                Ok((next, total)) => {
                    failures = if next > position { 0 } else { failures + 1 };
                    position = next;
                    if total.is_some_and(|t| position >= t) {
                        break;
                    }
                }
                Err(Error::Network(_)) if failures < 4 => {
                    failures += 1;
                    position = self.progress.lock().unwrap().ready;
                    std::thread::sleep(Duration::from_millis(400 << failures));
                }
                Err(e) => return Err(e),
            }
            if failures > 4 {
                return Err(Error::Network("загрузка не движется".into()));
            }
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(part, target)?;
        self.update(|p| {
            p.path = Some(target.to_owned());
            p.done = true;
        });
        Ok(())
    }

    fn chunk(&self, http: &ureq::Agent, url: &str, headers: &[(String, String)], file: &mut File, from: u64, buffer: &mut [u8]) -> Result<(u64, Option<u64>)> {
        let mut request = http.get(url).header("Range", format!("bytes={from}-{}", from + CHUNK - 1));
        for (name, value) in headers.iter().filter(|(name, _)| !name.eq_ignore_ascii_case("accept-encoding")) {
            request = request.header(name, value);
        }
        let response = request.header("Accept-Encoding", "identity").call().map_err(|e| match e {
            // Ссылка устарела или привязана к другому адресу. Повтор не поможет, нужна новая.
            ureq::Error::StatusCode(403 | 404 | 410) => Error::Unavailable("YouTube закрыл ссылку на трек. Включите его ещё раз".into()),
            e => e.into(),
        })?;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let partial = response.status() == 206;
        let total = if partial {
            header("content-range").and_then(|r| r.rsplit_once('/')?.1.parse().ok())
        } else {
            header("content-length").and_then(|l| l.parse().ok())
        };
        // Сервер без поддержки частей отдаёт файл с начала.
        let mut position = if partial { from } else { 0 };
        file.seek(SeekFrom::Start(position))?;
        if total.is_some() {
            self.update(|p| p.total = total);
        }
        let mut body = response.into_body().into_reader();
        loop {
            if self.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let n = body.read(buffer).map_err(|e| Error::Network(e.to_string()))?;
            if n == 0 {
                break;
            }
            file.write_all(&buffer[..n])?;
            position += n as u64;
            self.update(|p| p.ready = p.ready.max(position));
        }
        // Длину не сообщили, а ответ кончился: значит, это весь файл.
        Ok((position, if partial { total } else { Some(position) }))
    }
}

/// Чтение для проигрывателя. Перестаёт ждать, как только проигрыватель занялся другим.
pub struct Reader {
    file: Arc<TrackFile>,
    handle: Option<File>,
    position: u64,
    current: Arc<AtomicU64>,
    generation: u64,
}

impl Reader {
    pub fn new(file: Arc<TrackFile>, current: Arc<AtomicU64>, generation: u64) -> Self {
        Self { file, handle: None, position: 0, current, generation }
    }

    /// Ждёт условия. Ошибка, если трек не скачался или больше не нужен.
    fn wait<T>(&self, ready: impl Fn(&Progress) -> Option<T>) -> io::Result<T> {
        let mut p = self.file.progress.lock().unwrap();
        loop {
            if self.file.is_cancelled() || self.current.load(Ordering::Relaxed) != self.generation {
                return Err(io::Error::other("остановлено"));
            }
            if let Some(value) = ready(&p) {
                return Ok(value);
            }
            if let Some(e) = &p.error {
                return Err(io::Error::other(e.to_string()));
            }
            p = self.file.changed.wait_timeout(p, Duration::from_millis(50)).unwrap().0;
        }
    }

    pub fn total(&self) -> io::Result<u64> {
        self.wait(|p| p.total.or(p.done.then_some(p.ready)))
    }
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let position = self.position;
        let available = self.wait(|p| (p.ready > position || p.done).then(|| p.ready.saturating_sub(position)))?;
        if self.handle.is_none() {
            let path = self.wait(|p| p.path.clone())?;
            self.handle = Some(File::open(path)?);
        }
        let handle = self.handle.as_mut().unwrap();
        handle.seek(SeekFrom::Start(position))?;
        let limit = buffer.len().min(available as usize);
        let n = handle.read(&mut buffer[..limit])?;
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::Current(n) => self.position as i64 + n,
            SeekFrom::End(n) => self.total()? as i64 + n,
        };
        self.position = u64::try_from(target).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "до начала файла"))?;
        Ok(self.position)
    }
}

impl symphonia::core::io::MediaSource for Reader {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        self.total().ok()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// Маленький сервер с поддержкой Range, как у YouTube. `drop_at`: на каком запросе оборвать связь.
    pub fn serve(data: Vec<u8>, delay: Duration, drop_at: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/track.m4a", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for (i, stream) in listener.incoming().enumerate() {
                let mut stream = stream.unwrap();
                let mut range = None;
                for line in BufReader::new(stream.try_clone().unwrap()).lines().map_while(io::Result::ok).take_while(|l| !l.is_empty()) {
                    if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") {
                        range = r.split_once('-').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                    }
                }
                let (from, to) = range.unwrap();
                let end = data.len().min(to + 1);
                let head = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nConnection: close\r\n\r\n", end - from, end - 1, data.len());
                stream.write_all(head.as_bytes()).unwrap();
                let body = &data[from..end];
                let body = if i == drop_at { &body[..body.len() / 2] } else { body };
                for part in body.chunks(256 << 10) {
                    std::thread::sleep(delay);
                    if stream.write_all(part).is_err() {
                        break;
                    }
                }
            }
        });
        address
    }

    pub fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ohang-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_while_downloading_and_survives_a_break() {
        let data: Vec<u8> = (0..5_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let url = serve(data.clone(), Duration::from_millis(5), 1);
        let dir = dir("break");
        let file = Arc::new(TrackFile::default());
        let current = Arc::new(AtomicU64::new(1));
        let mut reader = Reader::new(file.clone(), current, 1);
        let job = std::thread::spawn({
            let (file, dir) = (file.clone(), dir.clone());
            move || file.download(&ureq::agent(), &url, &[], &dir.join("a.part"), &dir.join("a.m4a"))
        });
        let mut head = vec![0; 1000];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(head, data[..1000]);
        assert_eq!(reader.seek(SeekFrom::End(-1000)).unwrap(), 4_999_000);
        reader.read_exact(&mut head).unwrap();
        assert_eq!(head, data[4_999_000..]);
        job.join().unwrap().unwrap();
        assert_eq!(std::fs::read(file.wait_done().unwrap()).unwrap(), data);
        assert!(!dir.join("a.part").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn waiting_stops_when_the_player_moves_on() {
        let current = Arc::new(AtomicU64::new(1));
        let mut reader = Reader::new(Arc::default(), current.clone(), 1);
        let job = std::thread::spawn(move || reader.read(&mut [0; 10]).is_err());
        current.store(2, Ordering::Relaxed);
        assert!(job.join().unwrap());
        let file = Arc::new(TrackFile::default());
        file.fail(Error::Blocked);
        assert_eq!(file.wait_done(), Err(Error::Blocked));
        assert!(Reader::new(file, current, 2).read(&mut [0; 10]).is_err());
    }
}
