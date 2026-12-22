//! Запросы к YouTube от имени вошедшего человека: лайки и плейлисты.
//! Поиск, звук и скачивание идут без аккаунта, сюда они не заходят.

use crate::error::{Error, Result};
use crate::model::{Collection, Track};
use crate::youtube::{first, next_page, parse_collections, parse_tracks, text};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Другой адрес подставляют только при сборке для проверок.
pub const SITE: &str = match option_env!("OHANG_SITE") {
    Some(site) => site,
    None => "https://www.youtube.com",
};
const VERSION: &str = "2.20261221.00.00";
const MAX_PAGES: usize = 100;

/// Cookies входа. На диске зашифрованы для текущего пользователя Windows.
#[derive(Default)]
pub struct Cookies {
    values: BTreeMap<String, String>,
    path: Option<PathBuf>,
}

impl Cookies {
    /// Из строки вида `a=1; b=2`.
    pub fn parse(header: &str) -> Self {
        let pairs = header.split(';').filter_map(|part| part.split_once('='));
        let values = pairs.map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).filter(|(k, _)| !k.is_empty()).collect();
        Self { values, path: None }
    }

    pub fn load(path: &Path) -> Option<Self> {
        let plain = crate::system::unprotect(&std::fs::read(path).ok()?)?;
        let cookies = Self::parse(std::str::from_utf8(&plain).ok()?);
        cookies.signed_in().then(|| Self { path: Some(path.to_owned()), ..cookies })
    }

    pub fn save_to(&mut self, path: &Path) -> Result<()> {
        self.path = Some(path.to_owned());
        self.save()
    }

    fn save(&self) -> Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let secret = crate::system::protect(self.header().as_bytes()).ok_or_else(|| Error::Disk("Windows не зашифровала данные входа".into()))?;
        let part = path.with_extension("part");
        std::fs::write(&part, secret)?;
        std::fs::rename(part, path)?;
        Ok(())
    }

    fn header(&self) -> String {
        self.values.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    }

    pub fn signed_in(&self) -> bool {
        self.sid().is_some()
    }

    fn sid(&self) -> Option<&String> {
        self.values.get("SAPISID").or_else(|| self.values.get("__Secure-3PAPISID"))
    }

    /// Google время от времени меняет cookies: без этого вход скоро истечёт.
    fn renew<'a>(&mut self, lines: impl Iterator<Item = &'a str>) {
        let before = self.values.clone();
        for line in lines {
            let mut parts = line.split(';').map(str::trim);
            let Some((name, value)) = parts.next().and_then(|p| p.split_once('=')) else { continue };
            let gone = value.is_empty() || value == "EXPIRED" || parts.any(|p| p.eq_ignore_ascii_case("max-age=0"));
            if gone { self.values.remove(name) } else { self.values.insert(name.to_owned(), value.to_owned()) };
        }
        if self.values != before {
            let _ = self.save(); // Не записалось: до перезапуска хватит и тех, что в памяти.
        }
    }

    /// Подпись запроса, как её считает сам сайт.
    fn authorization(&self, origin: &str, now: u64, user: Option<&str>) -> Option<String> {
        let schemes = [("SAPISIDHASH", Some(self.sid()?)), ("SAPISID1PHASH", self.values.get("__Secure-1PAPISID")), ("SAPISID3PHASH", self.values.get("__Secure-3PAPISID"))];
        let sign = |sid: &str| {
            let now = now.to_string();
            let text = user.into_iter().chain([now.as_str(), sid, origin]).collect::<Vec<_>>().join(" ");
            let hash: String = Sha1::digest(text).iter().map(|b| format!("{b:02x}")).collect();
            format!("{now}_{hash}{}", if user.is_some() { "_u" } else { "" })
        };
        Some(schemes.into_iter().filter_map(|(name, sid)| Some(format!("{name} {}", sign(sid?)))).collect::<Vec<_>>().join(" "))
    }
}

/// Данные страницы youtube.com, без которых запросы не принимаются.
#[derive(Clone, Debug, PartialEq)]
struct Session {
    version: String,
    visitor: Option<String>,
    index: String,
    /// Канал бренда, если выбран не основной.
    page: Option<String>,
    user: Option<String>,
}

impl Session {
    /// `None`: страница открылась как для гостя.
    fn parse(html: &str) -> Option<Self> {
        let value = |key: &str| {
            let rest = html.split_once(&format!("\"{key}\":"))?.1;
            let text = match rest.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next()?,
                None => rest.split(|c: char| !c.is_ascii_digit()).next()?,
            };
            (!text.is_empty()).then(|| text.to_owned())
        };
        html.contains("\"LOGGED_IN\":true").then(|| Self {
            version: value("INNERTUBE_CLIENT_VERSION").unwrap_or_else(|| VERSION.into()),
            visitor: value("VISITOR_DATA"),
            index: value("SESSION_INDEX").unwrap_or_else(|| "0".into()),
            page: value("DELEGATED_SESSION_ID"),
            user: value("USER_SESSION_ID"),
        })
    }
}

pub struct Account {
    http: ureq::Agent,
    site: String,
    cookies: Mutex<Cookies>,
    session: Mutex<Option<Session>>,
}

impl Account {
    pub fn new(http: ureq::Agent, cookies: Cookies) -> Self {
        Self { http, site: SITE.into(), cookies: Mutex::new(cookies), session: Mutex::default() }
    }

    #[cfg(test)]
    pub fn at(site: String, cookies: Cookies) -> Self {
        Self { site, ..Self::new(crate::youtube::http(), cookies) }
    }

    /// Стирает вход с диска. Запрос, который ещё идёт, его уже не запишет.
    pub fn forget(&self) {
        if let Some(path) = self.cookies.lock().unwrap().path.take() {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Имя только для показа. Не нашлось: вход всё равно действителен.
    pub fn name(&self) -> Result<String> {
        let json = self.post("account/account_menu", json!({}))?;
        let name = first(&json, "activeAccountHeaderRenderer").map(|a| text(&a["accountName"])).filter(|n| !n.is_empty());
        Ok(name.unwrap_or_else(|| "Аккаунт YouTube".into()))
    }

    pub fn playlists(&self) -> Result<Vec<Collection>> {
        let mut seen = HashSet::new();
        Ok(self.pages("FEplaylist_aggregation", parse_collections)?.into_iter().filter(|c| seen.insert(c.id.clone())).collect())
    }

    pub fn tracks(&self, playlist: &str) -> Result<Vec<Track>> {
        let mut seen = HashSet::new();
        let mut tracks = self.pages(&format!("VL{playlist}"), parse_tracks)?;
        tracks.retain(|t| seen.insert(t.id.clone()));
        for track in &mut tracks {
            if let Some(name) = track.artist.strip_suffix(" - Topic") {
                track.artist = name.to_owned();
            }
        }
        Ok(tracks)
    }

    pub fn like(&self, id: &str, liked: bool) -> Result<()> {
        self.post(if liked { "like/like" } else { "like/removelike" }, json!({"target": {"videoId": id}})).map(drop)
    }

    /// Возвращает идентификатор нового закрытого плейлиста.
    pub fn create(&self, title: &str) -> Result<String> {
        let json = self.post("playlist/create", json!({"title": title, "privacyStatus": "PRIVATE"}))?;
        json["playlistId"].as_str().map(str::to_owned).ok_or_else(|| Error::Refused(200, "YouTube не создал плейлист".into()))
    }

    pub fn add(&self, playlist: &str, ids: &[String]) -> Result<()> {
        self.edit(playlist, ids.iter().map(|id| json!({"action": "ACTION_ADD_VIDEO", "addedVideoId": id})).collect())
    }

    pub fn remove(&self, playlist: &str, id: &str) -> Result<()> {
        self.edit(playlist, vec![json!({"action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID", "removedVideoId": id})])
    }

    fn edit(&self, playlist: &str, actions: Vec<Value>) -> Result<()> {
        self.post("browse/edit_playlist", json!({"playlistId": playlist, "actions": actions})).map(drop)
    }

    /// Список целиком или ошибка. Часть вернуть нельзя: по неполному списку синхронизация удалила бы лишнее.
    fn pages<T>(&self, id: &str, parse: fn(&Value) -> Vec<T>) -> Result<Vec<T>> {
        let mut found = vec![];
        let mut seen = HashSet::new();
        let mut body = json!({"browseId": id});
        loop {
            let page = self.post("browse", body)?;
            // «Плейлист не существует» приходит с кодом 200.
            if let Some(alert) = first(&page, "alertRenderer").filter(|a| a["type"] == "ERROR") {
                return Err(Error::Refused(200, text(&alert["text"])));
            }
            found.extend(parse(&page));
            match next_page(&page) {
                Some(token) if seen.insert(token.clone()) => body = json!({"continuation": token}),
                _ => return Ok(found),
            }
            if seen.len() >= MAX_PAGES {
                return Err(Error::Refused(200, "Список на YouTube слишком длинный".into()));
            }
        }
    }

    fn post(&self, endpoint: &str, mut body: Value) -> Result<Value> {
        let session = self.session()?;
        body["context"] = json!({
            // Регион не настоящий: на часть стран сервер отвечает ошибкой 400.
            "client": {"clientName": "WEB", "clientVersion": session.version, "hl": "ru", "gl": "US", "visitorData": session.visitor},
            "user": {"lockedSafetyMode": false}});
        let url = format!("{}/youtubei/v1/{endpoint}?prettyPrint=false", self.site);
        let mut headers = vec![("X-Youtube-Client-Name", "1".to_owned()), ("X-Youtube-Client-Version", session.version), ("X-Goog-AuthUser", session.index)];
        headers.extend(session.page.map(|page| ("X-Goog-PageId", page)));
        headers.extend(session.visitor.map(|visitor| ("X-Goog-Visitor-Id", visitor)));
        let answer = self.send(&url, session.user.as_deref(), headers, Some(body))?;
        serde_json::from_str(&answer).map_err(|_| Error::Refused(200, "Не удалось разобрать ответ YouTube".into()))
    }

    fn session(&self) -> Result<Session> {
        let mut session = self.session.lock().unwrap();
        if session.is_none() {
            let page = self.send(&format!("{}/", self.site), None, vec![], None)?;
            *session = Some(Session::parse(&page).ok_or(Error::SignedOut)?);
        }
        Ok(session.clone().expect("только что открыта"))
    }

    fn send(&self, url: &str, user: Option<&str>, headers: Vec<(&str, String)>, body: Option<Value>) -> Result<String> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let (cookie, sign) = {
            let cookies = self.cookies.lock().unwrap();
            (cookies.header(), cookies.authorization(&self.site, now, user).ok_or(Error::SignedOut)?)
        };
        let mut request = ureq::http::Request::builder().method(if body.is_some() { "POST" } else { "GET" }).uri(url);
        let referer = format!("{}/", self.site);
        let common = [("Accept-Language", "ru"), ("Cookie", &cookie), ("Authorization", &sign), ("Origin", &self.site), ("X-Origin", &self.site), ("Referer", &referer), ("Content-Type", "application/json")];
        for (name, value) in common.into_iter().chain(headers.iter().map(|(n, v)| (*n, v.as_str()))) {
            request = request.header(name, value);
        }
        let request = request.body(body.map(|b| b.to_string()).unwrap_or_default()).map_err(|e| Error::Broken(e.to_string()))?;
        // Перенаправления не выполняем: вместе с ними cookies ушли бы на другой сайт.
        let request = self.http.configure_request(request).max_redirects(0).max_redirects_will_error(false).http_status_as_error(false);
        let mut response = self.http.run(request.timeout_global(Some(Duration::from_secs(40))).build())?;
        self.cookies.lock().unwrap().renew(response.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok()));
        match response.status().as_u16() {
            200..=299 => response.body_mut().with_config().limit(30 << 20).read_to_string().map_err(Error::from),
            300..=399 | 401 => Err(Error::SignedOut),
            code => Err(Error::Refused(code, format!("YouTube ответил ошибкой {code}"))),
        }
    }
}

/// Файлы *_page.json: настоящие ответы YouTube, общие с тестами телефона.
#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src/test/resources").join(name);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn real_pages() {
        let tracks = parse_tracks(&fixture("playlist_page.json"));
        assert_eq!(tracks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["Ddm7VUgw5Vw", "xvT1jH8B9AM", "aAkMkVFwAoo"]);
        assert_eq!((tracks[2].artist.as_str(), tracks[0].seconds), ("Mariah Carey", 178));
        let page = fixture("playlists_page.json");
        let lists = parse_collections(&page);
        assert_eq!((lists.len(), lists[0].id.as_str()), (3, "PLAXmquqAJW9xX1bsJc4xHqpRsydMpPYYg"));
        assert_eq!(next_page(&page).as_deref(), Some("NEXT_TOKEN"), "а не токен кнопки-фильтра");
        assert!(parse_tracks(&page).is_empty(), "плейлисты не должны попасть в треки");
    }

    #[test]
    fn session_from_the_page() {
        let html = r#"ytcfg.set({"LOGGED_IN":true,"INNERTUBE_CLIENT_VERSION":"2.1","SESSION_INDEX":1,"DELEGATED_SESSION_ID":"77","USER_SESSION_ID":"88","VISITOR_DATA":"vis"})"#;
        let expected = Session { version: "2.1".into(), visitor: Some("vis".into()), index: "1".into(), page: Some("77".into()), user: Some("88".into()) };
        assert_eq!(Session::parse(html), Some(expected));
        assert_eq!(Session::parse(&html.replace("true", "false")), None);
    }

    #[test]
    fn signature_matches_the_site() {
        // Хэши посчитаны отдельно через hashlib.
        let origin = "https://www.youtube.com";
        let cookies = Cookies::parse("SAPISID=SID/abc; HSID=1; __Secure-3PAPISID=SID/abc");
        let hash = "1700000000_b02b0fc52a71c1f97dd62e45c31bb9d0550916fe";
        assert_eq!(cookies.authorization(origin, 1_700_000_000, None).unwrap(), format!("SAPISIDHASH {hash} SAPISID3PHASH {hash}"));
        assert!(cookies.authorization(origin, 1_700_000_000, Some("100200300")).unwrap().starts_with("SAPISIDHASH 1700000000_037b45de04eaa8fbd666be77a9f02387b620e7c1_u"));
        assert!(Cookies::parse("HSID=1").authorization(origin, 1, None).is_none());
    }

    #[test]
    fn cookies_are_renewed_and_kept() {
        let dir = crate::media::tests::dir("cookies");
        let path = dir.join("account");
        let mut cookies = Cookies::parse("SAPISID=a=b; OLD=1; SIDCC=1");
        cookies.save_to(&path).unwrap();
        cookies.renew(["SIDCC=2; Path=/; Secure", "OLD=; Expires=Mon, 01-Jan-1990 00:00:00 GMT", "NEW=3; Max-Age=0"].into_iter());
        assert_eq!(Cookies::load(&path).unwrap().header(), "SAPISID=a=b; SIDCC=2");
        std::fs::write(&path, "мусор").unwrap();
        assert!(Cookies::load(&path).is_none());

        // После выхода запоздавший ответ не возвращает файл на диск.
        let account = Account::new(crate::youtube::http(), cookies);
        account.forget();
        account.cookies.lock().unwrap().renew(["SIDCC=9"].into_iter());
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
