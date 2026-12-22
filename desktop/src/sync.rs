//! Синхронизация с аккаунтом, правила те же, что в телефоне:
//! сначала отправляем свои правки, потом забираем состояние с YouTube.

use crate::account::Account;
use crate::error::{Error, Result};
use crate::store::{Edit, Library};
use std::collections::HashSet;

const LIKED_MUSIC: &str = "LM";
const LIKED_VIDEOS: &str = "LL";
const SYSTEM: [&str; 3] = [LIKED_MUSIC, LIKED_VIDEOS, "WL"];
/// Столько треков добавляем в плейлист одним запросом.
const BATCH: usize = 50;

/// Библиотекой владеет поток управления, синхронизация просит его выполнить действие.
pub trait Access {
    fn with<R: Send + 'static>(&self, action: impl FnOnce(&mut Library) -> R + Send + 'static) -> Result<R>;
}

/// Что ушло на YouTube за этот раз. В списках оно появляется с задержкой, поэтому его бережём.
#[derive(Clone, Default)]
struct Sent {
    edits: Vec<Edit>,
    playlists: HashSet<String>,
}

/// `full: false` только отправляет правки: незачем перечитывать всё из-за одного лайка.
pub fn run(account: &Account, library: &impl Access, full: bool) -> Result<()> {
    let sent = push(account, library)?;
    if full {
        pull_likes(account, library, &sent)?;
        pull_playlists(account, library, &sent)?;
        push(account, library)?; // Правки, сделанные за это время.
    }
    Ok(())
}

fn push(account: &Account, library: &impl Access) -> Result<Sent> {
    let mut sent = Sent::default();
    loop {
        let batch = library.with(next_batch)?;
        if batch.is_empty() {
            return Ok(sent);
        }
        if !try_send(account, library, &batch, &mut sent)? && batch.len() > 1 {
            // Одно удалённое видео не должно отменить добавление остальных.
            for edit in &batch {
                try_send(account, library, std::slice::from_ref(edit), &mut sent)?;
            }
        }
        sent.edits.extend(batch.iter().cloned());
        library.with(move |l| batch.iter().for_each(|edit| l.sent(edit)))?;
    }
}

/// Идущие подряд добавления в один плейлист уходят вместе.
fn next_batch(library: &mut Library) -> Vec<Edit> {
    let same = |edit: &&Edit| matches!((&library.edits[0], edit), (Edit::Add(a, _), Edit::Add(b, _)) if a == b);
    match library.edits.first() {
        Some(Edit::Add(..)) => library.edits.iter().take_while(same).take(BATCH).cloned().collect(),
        first => first.cloned().into_iter().collect(),
    }
}

/// `false`: YouTube отверг правку, видео или плейлиста больше нет, повтор не поможет.
fn try_send(account: &Account, library: &impl Access, batch: &[Edit], sent: &mut Sent) -> Result<bool> {
    let foreign = matches!(batch[0], Edit::Add(..) | Edit::Remove(..)); // Чужой плейлист менять нельзя, код 403.
    match send(account, library, batch, sent) {
        Err(Error::Refused(code, _)) if matches!(code, 400 | 404) || code == 403 && foreign => Ok(false),
        result => result.map(|_| true),
    }
}

fn send(account: &Account, library: &impl Access, batch: &[Edit], sent: &mut Sent) -> Result<()> {
    let remote = |id: u64| library.with(move |l| l.playlists.iter().find(|p| p.id == id).and_then(|p| p.remote.clone()));
    match &batch[0] {
        Edit::Like(track) => account.like(track, true)?,
        Edit::Unlike(track) => account.like(track, false)?,
        Edit::Add(id, _) => {
            let Some(remote) = remote(*id)? else { return Ok(()) };
            let tracks: Vec<String> = batch.iter().filter_map(|e| if let Edit::Add(_, track) = e { Some(track.clone()) } else { None }).collect();
            account.add(&remote, &tracks)?;
            sent.playlists.insert(remote);
        }
        Edit::Remove(id, track) => {
            let Some(remote) = remote(*id)? else { return Ok(()) };
            account.remove(&remote, track)?;
            sent.playlists.insert(remote);
        }
        Edit::Create(id) => {
            let id = *id;
            let title = library.with(move |l| l.playlists.iter().find(|p| p.id == id && p.remote.is_none()).map(|p| p.title.clone()))?;
            let Some(title) = title else { return Ok(()) };
            let remote = account.create(&title)?;
            sent.playlists.insert(remote.clone());
            // Сразу запоминаем адрес: если добавление треков сорвётся, второй плейлист не создастся.
            library.with(move |l| l.created(id, remote))?;
        }
    }
    Ok(())
}

fn pull_likes(account: &Account, library: &impl Access, sent: &Sent) -> Result<()> {
    // «Понравившаяся музыка» есть не у всех, тогда берём все понравившиеся видео.
    let music = match account.tracks(LIKED_MUSIC) {
        Err(Error::Refused(..)) => vec![],
        result => result?,
    };
    let all_videos = music.is_empty();
    let remote = if all_videos { account.tracks(LIKED_VIDEOS)? } else { music };
    // Пустой список неотличим от смены формата на стороне YouTube. Лайки дороже: не трогаем.
    if remote.is_empty() {
        return Ok(());
    }
    let mut keep: HashSet<String> = HashSet::new();
    if !all_videos {
        // Лайк мог стоять на обычном видео: в «Музыку» оно не попадает, но лайк настоящий.
        let known: HashSet<String> = remote.iter().map(|t| t.id.clone()).collect();
        let edits = sent.edits.clone();
        let stray = library.with(move |l| l.liked.iter().any(|id| !known.contains(id) && !edits.contains(&Edit::Like(id.clone()))))?;
        if stray {
            keep.extend(account.tracks(LIKED_VIDEOS)?.into_iter().map(|t| t.id));
        }
    }
    let edits = sent.edits.clone();
    library.with(move |l| {
        // Отправленное и ещё не отправленное важнее того, что показал YouTube.
        let edits = [edits.as_slice(), &l.edits].concat();
        l.replace_likes(&remote, |id| match edits.iter().rev().find(|e| matches!(e, Edit::Like(t) | Edit::Unlike(t) if t == id)) {
            Some(edit) => Some(matches!(edit, Edit::Like(_))),
            None => keep.contains(id).then_some(true),
        });
    })
}

fn pull_playlists(account: &Account, library: &impl Access, sent: &Sent) -> Result<()> {
    let remote: Vec<_> = account.playlists()?.into_iter().filter(|p| !SYSTEM.contains(&p.id.as_str())).collect();
    if remote.is_empty() {
        return Ok(());
    }
    for list in &remote {
        // Только что изменённые не затираем: сервер ещё может отдавать старую версию.
        if sent.playlists.contains(&list.id) {
            continue;
        }
        let tracks = match account.tracks(&list.id) {
            Err(Error::Refused(..)) => continue,
            result => result?,
        };
        let (id, title) = (list.id.clone(), list.title.clone());
        library.with(move |l| l.replace_playlist(&id, &title, &tracks))?;
    }
    let order: Vec<String> = remote.into_iter().map(|p| p.id).collect();
    let sent = sent.playlists.clone();
    library.with(move |l| l.keep_playlists(&order, &sent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Cookies;
    use crate::model::Track;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    impl Access for Mutex<Library> {
        fn with<R: Send + 'static>(&self, action: impl FnOnce(&mut Library) -> R + Send + 'static) -> Result<R> {
            Ok(action(&mut self.lock().unwrap()))
        }
    }

    /// Поддельный YouTube: отдаёт заданные списки и запоминает, что ему прислали.
    #[derive(Default)]
    struct Site {
        lists: HashMap<String, (u16, Value)>,
        writes: Vec<String>,
        write_code: Option<u16>,
        rejected: Option<String>,
        guest: bool,
    }

    impl Site {
        fn answer(&mut self, path: &str, body: &str) -> (u16, String) {
            if path == "/" {
                return (200, format!(r#"{{"LOGGED_IN":{},"INNERTUBE_CLIENT_VERSION":"2.1"}}"#, !self.guest));
            }
            let mut json: Value = serde_json::from_str(body).unwrap();
            json.as_object_mut().unwrap().remove("context");
            let endpoint = path.split("/v1/").nth(1).unwrap().split('?').next().unwrap();
            if endpoint == "browse" {
                let key = json["browseId"].as_str().or(json["continuation"].as_str()).unwrap();
                let missing = || (200, json!({"alertRenderer": {"type": "ERROR", "text": {"simpleText": "Плейлист не существует."}}}));
                let (code, body) = self.lists.get(key).cloned().unwrap_or_else(missing);
                return (code, body.to_string());
            }
            self.writes.push(format!("{endpoint} {json}"));
            let refused = self.rejected.as_ref().is_some_and(|r| body.contains(r.as_str())).then_some(400);
            let answer = if endpoint == "playlist/create" { json!({"playlistId": "PLnew"}) } else { json!({}) };
            (refused.or(self.write_code).unwrap_or(200), answer.to_string())
        }
    }

    struct Test {
        site: Arc<Mutex<Site>>,
        account: Account,
        library: Mutex<Library>,
    }

    impl Test {
        fn new() -> Self {
            let site = Arc::new(Mutex::new(Site::default()));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let shared = site.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut reader = BufReader::new(stream);
                    let (mut path, mut length, mut signed) = (String::new(), 0, false);
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if path.is_empty() {
                            path = line.split(' ').nth(1).unwrap().to_owned();
                        }
                        let lower = line.to_lowercase();
                        length = lower.strip_prefix("content-length:").map_or(length, |v| v.trim().parse().unwrap());
                        signed |= lower.starts_with("authorization: sapisidhash ");
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    assert!(signed, "каждый запрос подписан");
                    let (code, body) = shared.lock().unwrap().answer(&path, &String::from_utf8(body).unwrap());
                    let _ = write!(reader.get_mut(), "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                }
            });
            let test = Self { site, account: Account::at(address, Cookies::parse("SAPISID=x")), library: Mutex::default() };
            test.list("FEplaylist_aggregation", json!([]));
            test
        }

        fn list(&self, id: &str, body: Value) {
            self.site.lock().unwrap().lists.insert(id.into(), (200, body));
        }

        fn run(&self) -> Result<()> {
            super::run(&self.account, &self.library, true)
        }

        fn liked(&self) -> Vec<String> {
            self.library.lock().unwrap().liked.clone()
        }

        fn change<R>(&self, action: impl FnOnce(&mut Library) -> R) -> R {
            action(&mut self.library.lock().unwrap())
        }

        fn writes(&self) -> Vec<String> {
            self.site.lock().unwrap().writes.clone()
        }
    }

    fn track(id: &str) -> Track {
        Track { id: id.into(), title: format!("Песня {id}"), seconds: 180, ..Default::default() }
    }

    fn videos(ids: &[&str], next: Option<&str>) -> Value {
        let mut items: Vec<Value> = ids
            .iter()
            .map(|id| json!({"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_VIDEO", "contentId": id, "contentImage": {"thumbnailBadgeViewModel": {"text": "3:00"}}, "metadata": {"lockupMetadataViewModel": {"title": {"content": format!("Песня {id}")}}}}}))
            .collect();
        items.extend(next.map(|token| json!({"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": token}}}})));
        json!({ "contents": items })
    }

    fn cards(ids: &[&str]) -> Value {
        ids.iter().map(|id| json!({"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentId": id, "metadata": {"lockupMetadataViewModel": {"title": {"content": format!("Список {id}")}}}}})).collect()
    }

    #[test]
    fn takes_likes_with_all_pages_in_order() {
        let t = Test::new();
        t.list("VLLM", videos(&["a", "b"], Some("P2")));
        t.list("P2", videos(&["c"], None));
        t.run().unwrap();
        assert_eq!(t.liked(), ["a", "b", "c"]);
        // Нет «Понравившейся музыки»: берём все понравившиеся видео.
        let t = Test::new();
        t.list("VLLL", videos(&["a"], None));
        t.run().unwrap();
        assert_eq!(t.liked(), ["a"]);
    }

    #[test]
    fn sends_own_likes_and_keeps_them_while_the_site_lags() {
        let t = Test::new();
        t.list("VLLM", videos(&["old", "dropped"], None));
        t.change(|l| {
            l.toggle_like(&track("new"));
            l.toggle_like(&track("dropped"));
            l.toggle_like(&track("dropped"));
        });
        t.run().unwrap();
        assert_eq!(t.writes(), [r#"like/like {"target":{"videoId":"new"}}"#, r#"like/removelike {"target":{"videoId":"dropped"}}"#]);
        assert_eq!(t.liked(), ["new", "old"]);
        assert!(t.change(|l| l.edits.is_empty()));
    }

    #[test]
    fn a_like_goes_away_only_when_the_site_really_has_none() {
        let t = Test::new();
        t.list("VLLM", videos(&["song"], None));
        t.list("VLLL", videos(&["song", "clip"], None));
        t.change(|l| {
            for id in ["song", "clip", "unliked"] {
                l.toggle_like(&track(id));
            }
            l.edits.clear();
        });
        t.run().unwrap();
        let mut liked = t.liked();
        liked.sort();
        assert_eq!(liked, ["clip", "song"]);
    }

    #[test]
    fn never_wipes_the_library() {
        let t = Test::new();
        t.change(|l| {
            for id in ["a", "z"] {
                l.toggle_like(&track(id));
            }
            l.replace_playlist("PL1", "Мой", &[track("a")]);
            l.edits.clear();
        });
        let intact = |what: &str| assert_eq!(t.change(|l| (l.liked.clone(), l.playlists[0].tracks.clone())), (vec!["z".to_owned(), "a".into()], vec!["a".to_owned()]), "{what}");

        // На всё один ответ: «плейлист не существует».
        t.site.lock().unwrap().lists.clear();
        assert_eq!(t.run(), Err(Error::Refused(200, "Плейлист не существует.".into())));
        intact("ошибка");
        // Формат сменился: ответ есть, знакомого в нём нет.
        for id in ["VLLM", "VLLL", "FEplaylist_aggregation", "VLPL1"] {
            t.list(id, json!([]));
        }
        t.run().unwrap();
        intact("пустые списки");
        t.list("FEplaylist_aggregation", cards(&["PL1"]));
        t.run().unwrap();
        intact("плейлист пуст");
        // Вторая страница не пришла.
        t.list("VLLM", videos(&["a"], Some("P2")));
        t.list("VLLL", videos(&["a"], Some("P2")));
        t.site.lock().unwrap().lists.insert("P2".into(), (500, json!({})));
        assert!(t.run().is_err());
        intact("часть списка");
    }

    #[test]
    fn mirrors_playlists_and_forgets_deleted_ones() {
        let t = Test::new();
        t.list("VLLM", videos(&["a"], None));
        t.list("FEplaylist_aggregation", cards(&["LL", "PL2", "PL1"]));
        t.list("VLPL1", videos(&["x", "y"], None));
        t.list("VLPL2", videos(&["y"], None));
        let draft = t.change(|l| {
            l.replace_playlist("PLgone", "Удалён", &[track("x")]);
            let id = l.create_playlist("Черновик", &[track("x")]);
            l.edits.clear();
            id
        });
        t.run().unwrap();
        t.run().unwrap();
        let lists = t.change(|l| l.playlists.iter().map(|p| (p.title.clone(), p.tracks.len())).collect::<Vec<_>>());
        assert_eq!(lists, [("Черновик".to_owned(), 1), ("Список PL2".into(), 1), ("Список PL1".into(), 2)]);
        assert_eq!(t.change(|l| l.playlists[0].id), draft);
    }

    #[test]
    fn a_local_playlist_is_created_once() {
        let t = Test::new();
        t.list("VLLM", videos(&["a"], None));
        t.list("FEplaylist_aggregation", cards(&["PL1"]));
        t.list("VLPL1", videos(&["x"], None));
        let id = t.change(|l| l.create_playlist("Дорога", &[track("x"), track("y")]));
        t.run().unwrap();
        let expected = [
            r#"playlist/create {"privacyStatus":"PRIVATE","title":"Дорога"}"#,
            r#"browse/edit_playlist {"actions":[{"action":"ACTION_ADD_VIDEO","addedVideoId":"x"},{"action":"ACTION_ADD_VIDEO","addedVideoId":"y"}],"playlistId":"PLnew"}"#,
        ];
        assert_eq!(t.writes(), expected);
        assert!(t.change(|l| l.playlists.iter().any(|p| p.id == id && p.tracks == ["x", "y"])), "YouTube ещё не показывает новый, но он на месте");
        t.change(|l| {
            l.add_to_playlist(id, &[track("z"), track("x")]);
            l.remove_from_playlist(id, "y");
        });
        super::run(&t.account, &t.library, false).unwrap();
        assert_eq!(t.writes()[2..], [
            r#"browse/edit_playlist {"actions":[{"action":"ACTION_ADD_VIDEO","addedVideoId":"z"}],"playlistId":"PLnew"}"#,
            r#"browse/edit_playlist {"actions":[{"action":"ACTION_REMOVE_VIDEO_BY_VIDEO_ID","removedVideoId":"y"}],"playlistId":"PLnew"}"#,
        ]);
        assert!(t.change(|l| l.edits.is_empty()));
    }

    #[test]
    fn impossible_edits_are_dropped_and_the_rest_wait() {
        let t = Test::new();
        t.list("VLLM", videos(&["a"], None));
        t.change(|l| l.toggle_like(&track("deleted")));
        t.site.lock().unwrap().write_code = Some(404);
        t.run().unwrap();
        assert!(t.change(|l| l.edits.is_empty()));
        t.change(|l| l.toggle_like(&track("ok")));
        for code in [503, 403] {
            t.site.lock().unwrap().write_code = Some(code);
            assert!(t.run().is_err());
            assert_eq!(t.change(|l| l.edits.clone()), [Edit::Like("ok".into())]);
        }

        let t = Test::new();
        t.site.lock().unwrap().rejected = Some("gone".into());
        t.change(|l| {
            l.replace_playlist("PL1", "Мой", &[]);
            l.add_to_playlist(1, &["x", "gone", "y"].map(track));
        });
        super::run(&t.account, &t.library, false).unwrap();
        assert_eq!(t.writes().len(), 4, "вместе, потом каждый отдельно");
        assert!(t.change(|l| l.edits.is_empty()));
    }

    #[test]
    fn an_expired_sign_in_is_reported() {
        let t = Test::new();
        t.site.lock().unwrap().guest = true;
        assert_eq!(t.run(), Err(Error::SignedOut));
    }
}
