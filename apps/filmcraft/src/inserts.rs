//! Bounded, asynchronous GIPHY transport; keys never enter URLs shown in errors or saved UI state.
use filmcraft_ui_egui::i18n;
use filmcraft_ui_egui::inserts::{Event, Gif, Host, preview};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver},
    },
    time::Duration,
};
#[cfg(target_os = "macos")]
const SERVICE: &str = "FilmCraft.Inserts.GIPHY";
#[cfg(target_os = "macos")]
const ACCOUNT: &str = "api-key";
fn l(ru: &'static str, en: &'static str) -> &'static str {
    if i18n::current() == i18n::Language::Ru { ru } else { en }
}

pub struct NativeInserts {
    key: String,
    search: Latest,
    preview: Latest,
    download: Option<Receiver<Event>>,
}
impl NativeInserts {
    pub fn new() -> Self {
        #[cfg(target_os = "macos")]
        let key = if std::env::var_os("SMOTRI_NO_SAVED_CREDENTIALS").is_some() {
            None
        } else {
            security_framework::passwords::get_generic_password(SERVICE, ACCOUNT).ok()
        }
        .and_then(|v| String::from_utf8(v).ok())
        .unwrap_or_default();
        #[cfg(not(target_os = "macos"))]
        let key = std::env::var("GIPHY_API_KEY").unwrap_or_default();
        Self { key, search: Latest::default(), preview: Latest::default(), download: None }
    }
}
// One worker per lane. Replacing the receiver discards even already queued old replies.
// While a request is in flight, only the most recent successor is retained.
type Task = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Queue {
    active: bool,
    next: Option<Task>,
}
#[derive(Default)]
struct Latest {
    queue: Arc<Mutex<Queue>>,
    rx: Option<Receiver<Event>>,
}
impl Latest {
    fn start(&mut self, job: impl FnOnce(&mpsc::SyncSender<Event>) -> Result<(), String> + Send + 'static, failure: fn(String) -> Event) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(4);
        let mut state = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.active {
            let queue = self.queue.clone();
            std::thread::Builder::new()
                .name("GIPHY browser".into())
                .spawn(move || {
                    loop {
                        let task = {
                            let mut state = queue.lock().unwrap_or_else(PoisonError::into_inner);
                            let Some(task) = state.next.take() else {
                                state.active = false;
                                break;
                            };
                            task
                        };
                        task();
                    }
                })
                .map_err(|_| l("Не удалось запустить GIPHY", "Could not start GIPHY."))?;
            state.active = true;
        }
        let language = i18n::current();
        state.next = Some(Box::new(move || {
            i18n::set_current(language);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&tx)))
                .unwrap_or_else(|_| Err(l("Ошибка фоновой загрузки GIPHY", "GIPHY background download failed.").into()));
            if let Err(e) = result {
                let _ = tx.send(failure(e));
            }
        }));
        self.rx = Some(rx);
        Ok(())
    }
    fn cancel(&mut self) {
        self.rx = None;
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).next = None;
    }
    fn poll(&mut self, failure: fn(String) -> Event) -> Option<Event> {
        let event = match self.rx.as_ref()?.try_recv() {
            Ok(event) => event,
            Err(mpsc::TryRecvError::Disconnected) => failure(l("Соединение с GIPHY прервано", "GIPHY connection interrupted.").into()),
            Err(mpsc::TryRecvError::Empty) => return None,
        };
        if matches!(event, Event::Results(Err(_)) | Event::SearchFinished | Event::Preview(_)) {
            self.rx = None;
        }
        Some(event)
    }
}
fn search_failed(e: String) -> Event {
    Event::Results(Err(e))
}
fn preview_failed(e: String) -> Event {
    Event::Preview(Err(e))
}

fn agent(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider()))
                .build(),
        )
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .into()
}
fn error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(429) => l("GIPHY: лимит запросов исчерпан. Повтори поиск позже.", "GIPHY rate limit reached. Try again later.").into(),
        ureq::Error::StatusCode(401 | 403) => {
            l("GIPHY: доступ запрещён. Проверь API-ключ в настройках «Вставки».", "GIPHY denied access. Check your API key in Inserts settings.").into()
        }
        ureq::Error::StatusCode(c) => format!("GIPHY: HTTP {c}"),
        _ => l("Не удалось подключиться к GIPHY. Проверь сеть и повтори поиск.", "Could not connect to GIPHY. Check the network and try again.").into(),
    }
}
fn trusted(url: &str) -> bool {
    if url.len() > 2048 {
        return false;
    }
    let Ok(uri) = url.parse::<tungstenite::http::Uri>() else { return false };
    uri.scheme_str() == Some("https")
        && uri.authority().is_some_and(|a| Some(a.as_str()) == uri.host())
        && uri.host().is_some_and(|h| h == "giphy.com" || h.ends_with(".giphy.com"))
}
fn parse(bytes: &[u8], offset: u32) -> Result<(Vec<Gif>, bool), String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| l("GIPHY вернул некорректный ответ", "Invalid GIPHY response."))?;
    let data = value.get("data").and_then(|v| v.as_array()).ok_or(l("GIPHY: нет списка результатов", "Missing GIPHY results."))?;
    let has_next =
        offset <= 4968 && value.pointer("/pagination/total_count").and_then(|v| v.as_u64()).map_or(data.len() >= 24, |total| total > u64::from(offset) + 24);
    let mut out: Vec<Gif> = Vec::with_capacity(data.len().min(24));
    for g in data.iter().take(24) {
        let Some(id) = g["id"].as_str().filter(|s| !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric())) else { continue };
        if out.iter().any(|g| g.id == id) {
            continue;
        }
        let Some(download) = g["images"]["original"]["url"].as_str().filter(|s| trusted(s)) else { continue };
        let rendition = |names: &[&str]| names.iter().find_map(|name| g["images"][*name]["url"].as_str().filter(|s| trusted(s))).map(str::to_owned);
        let thumbnail = rendition(&["fixed_width_small_still", "fixed_height_small_still", "fixed_width_still"]);
        let preview = rendition(&["fixed_width_small", "fixed_height_small", "preview_gif", "fixed_width_downsampled"]);
        let page = g["url"].as_str().filter(|s| trusted(s)).unwrap_or("https://giphy.com/");
        let title: String = g["title"].as_str().unwrap_or("GIF").chars().take(200).filter(|c| !c.is_control()).collect();
        let title = if title.trim().is_empty() { "GIF".into() } else { title };
        out.push(Gif { id: id.into(), title, page: page.into(), thumbnail, preview, download: download.into() });
    }
    Ok((out, has_next))
}
impl Host for NativeInserts {
    fn has_key(&self) -> bool {
        !self.key.is_empty()
    }
    fn save_key(&mut self, key: &str) -> Result<(), String> {
        if !(16..=256).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return Err(l("Некорректный API-ключ GIPHY", "Invalid GIPHY API key.").into());
        }
        #[cfg(target_os = "macos")]
        security_framework::passwords::set_generic_password(SERVICE, ACCOUNT, key.as_bytes())
            .map_err(|_| l("Не удалось сохранить ключ GIPHY в связке ключей", "Could not save your GIPHY key in Keychain."))?;
        self.key = key.into();
        Ok(())
    }
    fn search(&mut self, query: &str, offset: u32) -> Result<(), String> {
        if self.key.is_empty() {
            return Err(l("Введи API-ключ GIPHY в Настройки → Вставки", "Enter your GIPHY API key in Settings → Inserts.").into());
        }
        if query.len() > 200 || query.trim().is_empty() || query.chars().count() > 50 || query.chars().any(char::is_control) || offset > 4992 {
            return Err(l("Некорректные параметры поиска", "Invalid search parameters.").into());
        }
        let key = self.key.clone();
        let query = query.to_string();
        self.search.start(
            move |tx| {
                let agent = agent(10);
                let mut res = agent
                    .get("https://api.giphy.com/v1/gifs/search")
                    .query("api_key", &key)
                    .query("q", &query)
                    .query("limit", "24")
                    .query("offset", offset.to_string())
                    .query("rating", "pg-13")
                    .query("lang", if query.chars().any(|c| ('А'..='я').contains(&c) || matches!(c, 'Ё' | 'ё')) { "ru" } else { "en" })
                    .call()
                    .map_err(error)?;
                let bytes = res
                    .body_mut()
                    .with_config()
                    .limit(4 * 1024 * 1024)
                    .read_to_vec()
                    .map_err(|_| l("Ответ GIPHY слишком большой", "Could not read the GIPHY response within the 4 MiB limit."))?;
                let (rows, has_next) = parse(&bytes, offset)?;
                if tx.send(Event::Results(Ok((rows.clone(), has_next)))).is_err() {
                    return Ok(());
                }
                let started = std::time::Instant::now();
                for row in rows {
                    if started.elapsed() > Duration::from_secs(30) {
                        break;
                    }
                    let image = row.thumbnail.and_then(|url| {
                        let mut res = agent.get(&url).call().ok()?;
                        let bytes = res.body_mut().with_config().limit(1024 * 1024).read_to_vec().ok()?;
                        preview::thumbnail(&bytes)
                    });
                    if tx.send(Event::Thumbnail(row.id, image)).is_err() {
                        break;
                    }
                }
                let _ = tx.send(Event::SearchFinished);
                Ok(())
            },
            search_failed,
        )
    }
    fn cancel_search(&mut self) {
        self.search.cancel();
    }
    fn cancel_preview(&mut self) {
        self.preview.cancel();
    }
    fn preview(&mut self, gif: &Gif) -> Result<(), String> {
        let url = gif.preview.as_ref().filter(|url| trusted(url)).ok_or(l("Предпросмотр недоступен", "Preview unavailable."))?.clone();
        self.preview.start(
            move |tx| {
                let mut response = agent(10).get(&url).call().map_err(error)?;
                let bytes = response
                    .body_mut()
                    .with_config()
                    .limit(preview::MAX_BYTES as u64)
                    .read_to_vec()
                    .map_err(|_| l("Не удалось загрузить предпросмотр GIF", "Could not load the GIF preview."))?;
                let animation = preview::decode(&bytes).ok_or(l("Предпросмотр недоступен", "Preview unavailable."))?;
                let _ = tx.send(Event::Preview(Ok(animation)));
                Ok(())
            },
            preview_failed,
        )
    }
    fn download(&mut self, gif: &Gif, folder: PathBuf) -> Result<(), String> {
        if self.download.is_some() {
            return Err(l("Загрузка GIF уже выполняется", "A GIF download is already running.").into());
        }
        if !trusted(&gif.download) || gif.id.is_empty() || gif.id.len() > 100 || !gif.id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(l("Некорректная ссылка GIPHY", "Invalid GIPHY URL.").into());
        }
        let gif = gif.clone();
        let language = i18n::current();
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("GIPHY download".into())
            .spawn(move || {
                i18n::set_current(language);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<PathBuf, String> {
                    let mut res = agent(30).get(&gif.download).call().map_err(error)?;
                    let bytes = res
                        .body_mut()
                        .with_config()
                        .limit(25 * 1024 * 1024)
                        .read_to_vec()
                        .map_err(|_| l("GIF превышает лимит 25 МБ или загрузка прервана", "GIF exceeds 25 MiB or the download was interrupted."))?;
                    if !preview::valid_original(&bytes) {
                        return Err(
                            l("GIPHY вернул некорректный GIF или изображение больше 4096 пикселей", "Invalid GIF or dimensions over 4096 pixels.").into()
                        );
                    }
                    std::fs::create_dir_all(&folder).map_err(|_| l("Не удалось создать папку вставок", "Could not create the Inserts folder."))?;
                    let path = folder.join(format!("GIPHY-{}-{}.gif", gif.id, chrono::Utc::now().timestamp_millis()));
                    use std::io::Write;
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                        .map_err(|_| l("Не удалось создать файл GIF", "Could not create the GIF file."))?;
                    if let Err(_e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
                        drop(file);
                        let _ = std::fs::remove_file(&path);
                        return Err(l("Не удалось сохранить GIF", "Could not save the GIF.").into());
                    }
                    Ok(path)
                }))
                .unwrap_or_else(|_| Err(l("Ошибка фоновой загрузки GIPHY", "GIPHY background download failed.").into()));
                let _ = tx.send(Event::Downloaded(result));
            })
            .map_err(|_| l("Не удалось запустить загрузку", "Could not start the download."))?;
        self.download = Some(rx);
        Ok(())
    }
    fn poll(&mut self) -> Option<Event> {
        if let Some(rx) = self.download.as_ref() {
            match rx.try_recv() {
                Ok(e) => {
                    self.download = None;
                    return Some(e);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.download = None;
                    return Some(Event::Downloaded(Err(l("Загрузка прервана", "Download interrupted.").into())));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.preview.poll(preview_failed).or_else(|| self.search.poll(search_failed))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inserts_rejects_untrusted_urls_and_hostile_results() {
        for u in [
            "http://media.giphy.com/a.gif",
            "https://giphy.com.evil.test/a",
            "https://127.0.0.1/a",
            "https://giphy.com:443/a",
            "file:///tmp/a",
            "https://evil.test@giphy.com/a",
            "https://media.giphy.com:65536/a",
        ] {
            assert!(!trusted(u), "{u}");
        }
        assert!(trusted("https://media2.giphy.com/media/abc/giphy.gif"));
        for b in [b"null".as_slice(), b"{}", b"{\"data\":false}"] {
            assert!(parse(b, 0).is_err());
        }
        assert!(parse(br#"{"data":[{"id":"../../bad"}]}"#, 0).unwrap().0.is_empty());
    }

    #[test]
    fn inserts_uses_server_pagination_and_only_safe_renditions() {
        let row = serde_json::json!({"id":"A","images":{"original":{"url":"https://media.giphy.com/original.gif"},
            "fixed_width_small":{"url":"https://bad.test/preview.gif"},
            "fixed_height_small":{"url":"https://media.giphy.com/preview.gif"}}});
        let data = serde_json::to_vec(&serde_json::json!({"data":[row,row],"pagination":{"total_count":25}})).unwrap();
        let (rows, next) = parse(&data, 0).unwrap();
        assert!(next);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].thumbnail.is_none());
        assert_eq!(rows[0].preview.as_deref(), Some("https://media.giphy.com/preview.gif"));
        assert!(!parse(&data, 24).unwrap().1);
        assert!(!parse(&data, 4992).unwrap().1);
    }
    #[test]
    fn inserts_new_search_replaces_stale_results_and_coalesces_pending_tasks() {
        let mut latest = Latest::default();
        let (ready, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        latest
            .start(
                move |tx| {
                    let _ = tx.send(Event::Results(Err("stale".into())));
                    let _ = ready.send(());
                    let _ = wait.recv_timeout(Duration::from_secs(5));
                    Ok(())
                },
                search_failed,
            )
            .unwrap();
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        let (skipped, detect) = mpsc::channel();
        latest
            .start(
                move |_| {
                    let _ = skipped.send(());
                    Ok(())
                },
                search_failed,
            )
            .unwrap();
        latest.start(|_| Err("current".into()), search_failed).unwrap();
        release.send(()).unwrap();
        assert!(matches!(latest.rx.as_ref().unwrap().recv_timeout(Duration::from_secs(5)),Ok(Event::Results(Err(e))) if e=="current"));
        assert!(detect.try_recv().is_err());
        latest.cancel();
        assert!(latest.poll(search_failed).is_none());
    }
}
