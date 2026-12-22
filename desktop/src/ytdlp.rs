//! Ссылку на звук достаёт yt-dlp: его обновляют вслед за каждым изменением YouTube.
//! Программа вызывает его на пару секунд за трек, в памяти он не живёт.

use crate::error::{Error, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

const RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const TOOL: &str = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
/// Без исполнителя JavaScript yt-dlp видит не все форматы. QuickJS самый маленький из тех, что он умеет.
const JS: &str = if cfg!(windows) { "qjs.exe" } else { "qjs" };
const JS_URL: &str = "https://github.com/quickjs-ng/quickjs/releases/download/v0.18.0/qjs-windows-x86_64.exe";
const JS_SHA256: &str = "ff03398d74ea6e6bd3a8e58058f7003225abcac229d7d57775b7aaae812a49c7";
/// Сначала чистый звук AAC, иначе видео с такой же дорожкой.
const FORMAT: &str = "ba[ext=m4a][protocol^=http]/b[ext=mp4][acodec^=mp4a][protocol^=http]";
const TIMEOUT: Duration = Duration::from_secs(90);
const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Deserialize)]
pub struct Stream {
    pub url: String,
    #[serde(default)]
    pub http_headers: BTreeMap<String, String>,
}

pub struct YtDlp {
    dir: PathBuf,
}

impl YtDlp {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Свой, рядом с программой или установленный в систему.
    fn find(&self, name: &str) -> Option<PathBuf> {
        let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join(name)));
        let path = std::env::var_os("PATH").unwrap_or_default();
        [Some(self.dir.join(name)), beside].into_iter().flatten().chain(std::env::split_paths(&path).map(|dir| dir.join(name))).find(|p| p.is_file())
    }

    pub fn installed(&self) -> bool {
        self.find(TOOL).is_some()
    }

    pub fn version(&self) -> Option<String> {
        let out = command(&self.find(TOOL)?).arg("--version").output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|v| !v.is_empty())
    }

    /// Скачивает yt-dlp и QuickJS с их страниц на GitHub и сверяет контрольные суммы.
    pub fn install(&self, http: &ureq::Agent) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let sums = String::from_utf8_lossy(&fetch(http, &format!("{RELEASE}/SHA2-256SUMS"))?).into_owned();
        let sum = checksum(&sums, TOOL).ok_or_else(|| Error::Broken("в выпуске yt-dlp нет контрольной суммы".into()))?;
        let target = self.dir.join(TOOL);
        if std::fs::read(&target).is_ok_and(|bytes| digest(&bytes).eq_ignore_ascii_case(sum)) {
            // Уже последняя версия: отмечаем, что проверили.
            let _ = std::fs::File::options().write(true).open(&target).and_then(|f| f.set_modified(SystemTime::now()));
        } else {
            save(&fetch(http, &format!("{RELEASE}/{TOOL}"))?, sum, &target)?;
        }
        if cfg!(windows) && self.find(JS).is_none() {
            save(&fetch(http, JS_URL)?, JS_SHA256, &self.dir.join(JS))?;
        }
        Ok(())
    }

    /// Старый yt-dlp со временем перестаёт понимать YouTube. Обновляем только тот, что ставили сами.
    pub fn is_stale(&self) -> bool {
        let modified = self.dir.join(TOOL).metadata().and_then(|m| m.modified());
        modified.is_ok_and(|m| SystemTime::now().duration_since(m).is_ok_and(|age| age > WEEK))
    }

    /// `cancelled` проверяется, пока yt-dlp работает: переключили трек, ждать незачем.
    pub fn resolve(&self, id: &str, cancelled: impl Fn() -> bool) -> Result<Stream> {
        let tool = self.find(TOOL).ok_or(Error::NoTool)?;
        let mut run = command(&tool);
        run.args(["--ignore-config", "--no-playlist", "--no-progress", "--no-update", "--socket-timeout", "20", "-f", FORMAT]);
        run.args(["--print", "%(.{url,http_headers})j"]);
        if let Some(js) = self.find(JS) {
            run.arg("--js-runtimes").arg(format!("quickjs:{}", js.display()));
        }
        run.arg("--").arg(format!("https://www.youtube.com/watch?v={id}"));
        run.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = run.spawn().map_err(|e| Error::Broken(format!("yt-dlp не запустился: {e}")))?;
        let read = |mut pipe: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = vec![];
                let _ = pipe.read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            })
        };
        let out = read(Box::new(child.stdout.take().unwrap()));
        let err = read(Box::new(child.stderr.take().unwrap()));
        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if cancelled() || started.elapsed() > TIMEOUT {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if cancelled() { Error::Cancelled } else { Error::Network("yt-dlp не ответил".into()) });
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
        if !status.success() {
            return Err(explain(&err));
        }
        let stream = out.lines().find_map(|line| serde_json::from_str::<Stream>(line).ok());
        stream.filter(|s| s.url.starts_with("http")).ok_or_else(|| Error::Broken("yt-dlp не дал ссылку".into()))
    }
}

/// Без этого флага на Windows при каждом вызове мигало бы окно консоли.
fn command(path: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn explain(stderr: &str) -> Error {
    let line = stderr.lines().rev().find(|l| l.starts_with("ERROR:")).unwrap_or(stderr.trim());
    let lower = line.to_lowercase().replace('’', "'");
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    let unavailable = |text: &str| Error::Unavailable(text.into());
    if has(&["not a bot", "http error 429", "too many requests"]) {
        Error::Blocked
    } else if has(&["getaddrinfo", "timed out", "connection", "unable to download webpage", "network is unreachable", "failed to resolve"]) {
        Error::Network(line.into())
    } else if has(&["confirm your age", "age-restricted"]) {
        unavailable("Трек с ограничением по возрасту, без входа в аккаунт его не включить")
    } else if has(&["not available in your country", "in your country", "geo restrict"]) {
        unavailable("Правообладатель закрыл трек для вашей страны")
    } else if has(&["video unavailable", "private video", "removed", "not available", "members-only", "premieres in"]) {
        unavailable("Трек недоступен на YouTube")
    } else {
        Error::Broken(line.trim_start_matches("ERROR:").trim().chars().take(160).collect())
    }
}

fn fetch(http: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    let mut response = http.get(url).call().map_err(|e| Error::Network(e.to_string()))?;
    response.body_mut().with_config().limit(100 << 20).read_to_vec().map_err(|e| Error::Network(e.to_string()))
}

fn checksum<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let sum = parts.next()?;
        (parts.next()?.trim_start_matches('*') == name).then_some(sum)
    })
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn save(bytes: &[u8], sum: &str, target: &Path) -> Result<()> {
    if !digest(bytes).eq_ignore_ascii_case(sum) {
        return Err(Error::Network(format!("{}: файл скачался с ошибкой", target.display())));
    }
    let part = target.with_extension("part");
    std::fs::write(&part, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(part, target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_told_apart() {
        assert_eq!(explain("WARNING: x\nERROR: [youtube] abc: Sign in to confirm you’re not a bot. Use --cookies"), Error::Blocked);
        assert!(matches!(explain("ERROR: [youtube] abc: Video unavailable. This video is private"), Error::Unavailable(_)));
        assert!(matches!(explain("ERROR: [youtube] abc: The uploader has not made this video available in your country"), Error::Unavailable(t) if t.contains("страны")));
        assert!(matches!(explain("ERROR: Unable to download webpage: <urlopen error [Errno 11001] getaddrinfo failed>"), Error::Network(_)));
        assert!(matches!(explain("ERROR: [youtube] abc: Requested format is not available. nsig"), Error::Unavailable(_) | Error::Broken(_)));
    }

    #[test]
    fn a_damaged_download_is_not_kept() {
        let dir = crate::media::tests::dir("sum");
        let sums = "aa  yt-dlp\nba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  yt-dlp.exe\n";
        let sum = checksum(sums, "yt-dlp.exe").unwrap();
        assert!(save(b"abc", sum, &dir.join("tool.exe")).is_ok());
        assert!(save(b"abd", sum, &dir.join("bad.exe")).is_err());
        assert!(dir.join("tool.exe").exists() && !dir.join("bad.exe").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn talks_to_the_tool_and_stops_on_request() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::media::tests::dir("tool");
        let write = |script: &str| {
            std::fs::write(dir.join(TOOL), format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(dir.join(TOOL), std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let tool = YtDlp::new(dir.clone());
        write(r#"echo "$@" > "$(dirname "$0")/args"; echo '{"url": "https://a/b", "http_headers": {"User-Agent": "x"}}'"#);
        let stream = tool.resolve("dQw4w9WgXcQ", || false).unwrap();
        assert_eq!((stream.url.as_str(), stream.http_headers["User-Agent"].as_str()), ("https://a/b", "x"));
        assert!(std::fs::read_to_string(dir.join("args")).unwrap().trim_end().ends_with("-- https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
        write("echo 'ERROR: [youtube] x: Video unavailable' >&2; exit 1");
        assert!(matches!(tool.resolve("x", || false), Err(Error::Unavailable(_))));
        write("exec sleep 30");
        let started = Instant::now();
        assert_eq!(tool.resolve("x", || started.elapsed() > Duration::from_millis(200)).unwrap_err(), Error::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!tool.is_stale());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
