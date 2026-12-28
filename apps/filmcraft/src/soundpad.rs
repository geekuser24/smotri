//! Bounded MyInstants API transport; no audio assets or credentials are bundled.
use filmcraft_ui_egui::i18n;
use filmcraft_ui_egui::soundpad::{Event, Host, Sound};
use std::{
    io::Read,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant},
};
#[cfg(target_os = "macos")]
const SERVICE: &str = "Smotri.SoundPad.MyInstants";
pub struct NativeSoundPad {
    key: String,
    search: Option<Receiver<Event>>,
    download: Option<Receiver<Event>>,
    previews: Previews,
    last: Option<Instant>,
}
impl NativeSoundPad {
    pub fn new() -> Self {
        let key = std::env::var("MYINSTANTS_API_TOKEN").unwrap_or_default();
        #[cfg(target_os = "macos")]
        let key = if key.is_empty() && std::env::var_os("SMOTRI_NO_SAVED_CREDENTIALS").is_none() {
            security_framework::passwords::get_generic_password(SERVICE, "api-key").ok().and_then(|v| String::from_utf8(v).ok()).unwrap_or_default()
        } else {
            key
        };
        Self { key, search: None, download: None, previews: Previews::default(), last: None }
    }
}
fn l(ru: &'static str, en: &'static str) -> &'static str {
    if i18n::current() == i18n::Language::Ru { ru } else { en }
}

// One active request, with room for a previous blocked HTTP read to drain.
// Rapid selections coalesce into one pending sound. A cancelled worker retains
// its own token and receiver, so late errors can never end a newer preview.
#[derive(Default)]
struct Previews {
    jobs: Vec<PreviewJob>,
    pending: Option<Sound>,
    cache: PreviewCache,
}
struct PreviewJob {
    event: Option<Receiver<Event>>,
    cancel: Arc<AtomicBool>,
}
type PreviewCache = Arc<Mutex<Option<(String, Arc<[u8]>)>>>;

impl Previews {
    fn stop(&mut self) {
        self.pending = None;
        for job in &self.jobs {
            job.cancel.store(true, Ordering::Release);
        }
    }

    fn replace(&mut self, sound: &Sound) -> Result<(), String> {
        self.stop();
        self.pending = Some(sound.clone());
        self.start_pending()
    }

    fn start_pending(&mut self) -> Result<(), String> {
        if self.jobs.len() >= 2 {
            return Ok(());
        }
        let Some(sound) = self.pending.take() else { return Ok(()) };
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let cache = self.cache.clone();
        let event = worker(move || Event::PreviewFinished(play_sound(&sound, &flag, &cache)))?;
        self.jobs.push(PreviewJob { event: Some(event), cancel });
        Ok(())
    }

    fn poll(&mut self) -> Option<Event> {
        let mut finished = None;
        self.jobs.retain_mut(|job| {
            let Some(event) = poll(&mut job.event, 2) else { return true };
            if !job.cancel.load(Ordering::Acquire) {
                finished = Some(event);
            }
            false
        });
        if let Err(e) = self.start_pending() {
            return Some(Event::PreviewFinished(Err(e)));
        }
        finished
    }
}
impl Drop for Previews {
    fn drop(&mut self) {
        self.stop();
    }
}

fn agent() -> ureq::Agent {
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
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}
fn error(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(401 | 403) => {
            l("MyInstants отклонил запрос. Проверьте токен в настройках SoundPad.", "MyInstants denied access. Check the token in SoundPad settings.").into()
        }
        ureq::Error::StatusCode(429) => l("MyInstants: лимит запросов. Повторите позже.", "MyInstants: rate limit reached. Try again later.").into(),
        ureq::Error::StatusCode(c) => format!("MyInstants: HTTP {c}"),
        _ => l("Не удалось подключиться к MyInstants. Проверьте сеть.", "MyInstants connection failed. Check your network.").into(),
    }
}
fn trusted(url: &str) -> bool {
    if url.len() > 2048 {
        return false;
    }
    let Ok(uri) = url.parse::<tungstenite::http::Uri>() else { return false };
    let Some(file) = uri.path().strip_prefix("/media/sounds/") else { return false };
    uri.scheme_str() == Some("https")
        && uri.authority().is_some_and(|a| a.as_str() == "www.myinstants.com")
        && file.len() > 4
        && file.ends_with(".mp3")
        && !file.contains(['/', '\\'])
        && !file.to_ascii_lowercase().contains("%2f")
        && !file.to_ascii_lowercase().contains("%5c")
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn parse(bytes: &[u8]) -> Result<(Vec<Sound>, bool), String> {
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "Invalid MyInstants response")?;
    let rows = v["results"].as_array().ok_or("Missing MyInstants results")?;
    let results = rows
        .iter()
        .take(50)
        .filter_map(|r| {
            let id = r["slug"].as_str().filter(|s| valid_id(s))?;
            let url = r["sound"].as_str().filter(|s| trusted(s))?;
            let title = r["name"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(id).chars().filter(|c| !c.is_control()).take(200).collect();
            Some(Sound { id: id.into(), title, url: url.into() })
        })
        .collect();
    Ok((results, v["next"].as_str().is_some_and(|s| !s.is_empty())))
}
fn audio(sound: &Sound, cancel: &AtomicBool, cache: &PreviewCache) -> Result<Arc<[u8]>, String> {
    if !trusted(&sound.url) || !valid_id(&sound.id) {
        return Err("Invalid MyInstants sound URL".into());
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    if let Some((url, bytes)) = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
        && *url == sound.url
    {
        return Ok(bytes.clone());
    }
    let mut response = agent().get(&sound.url).call().map_err(error)?;
    let mut reader = response.body_mut().with_config().limit(20 * 1024 * 1024).reader();
    let mut bytes = Vec::new();
    let mut chunk = [0; 16 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        let count = reader.read(&mut chunk).map_err(|_| l("Загрузка прервана или файл больше 20 МБ", "Sound exceeds 20 MB or download interrupted"))?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(chunk.get(..count).ok_or("Invalid audio chunk")?);
    }
    if !bytes.starts_with(b"ID3") && !(bytes.first() == Some(&255) && bytes.get(1).is_some_and(|b| b & 0xe0 == 0xe0)) {
        return Err(l("MyInstants не вернул MP3", "MyInstants did not return MP3 audio").into());
    }
    Ok(bytes.into())
}

fn play_sound(sound: &Sound, cancel: &Arc<AtomicBool>, cache: &PreviewCache) -> Result<(), String> {
    let bytes = audio(sound, cancel, cache)?;
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let pool = filmcraft_engine::media_pool::MediaPool::default();
    let decode_error = |e| format!("{}: {e}", l("Не удалось прочитать звук", "Cannot decode sound"));
    let source = pool.open_bytes("preview.mp3", bytes.clone()).map_err(decode_error)?;
    let frames = (source.info().duration.0 as i128 * 24000 / filmcraft_time::TICKS_PER_SECOND as i128).clamp(0, 24000 * 60) as usize;
    if frames == 0 {
        return Err(l("В файле нет звука", "Sound contains no audio").into());
    }
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let buffer = source.audio(0, frames, 24000).map_err(decode_error)?;
    if buffer.channels.is_empty() || buffer.channels.len() > 32 {
        return Err("Invalid audio channels".into());
    }
    let mut mono = vec![0.; frames];
    let gain = 1.0 / buffer.channels.len() as f32;
    for ch in &buffer.channels {
        if cancel.load(Ordering::Acquire) {
            return Ok(());
        }
        for (out, v) in mono.iter_mut().zip(ch) {
            *out += v * gain;
            if !out.is_finite() {
                return Err("Invalid audio sample".into());
            }
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    // Reuse only the last successfully decoded original MP3, never the truncated preview.
    *cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((sound.url.clone(), bytes));
    crate::jarvis_reply::play(mono, cancel)
}

fn worker(f: impl FnOnce() -> Event + Send + 'static) -> Result<Receiver<Event>, String> {
    let (tx, rx) = mpsc::sync_channel(1);
    let language = i18n::current();
    std::thread::Builder::new()
        .name("SoundPad".into())
        .spawn(move || {
            // The receiver reports a disconnected worker as an actionable error if a decoder panics.
            if let Ok(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                i18n::set_current(language);
                f()
            })) {
                let _ = tx.send(e);
            }
        })
        .map_err(|_| "Could not start SoundPad worker")?;
    Ok(rx)
}
fn poll(rx: &mut Option<Receiver<Event>>, kind: u8) -> Option<Event> {
    let r = rx.as_ref()?.try_recv();
    match r {
        Ok(e) => {
            *rx = None;
            Some(e)
        }
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => {
            *rx = None;
            let e = Err("SoundPad worker stopped unexpectedly".into());
            Some(match kind {
                0 => Event::Results(Err("SoundPad search stopped unexpectedly".into())),
                1 => Event::Downloaded(Err("SoundPad download stopped unexpectedly".into())),
                _ => Event::PreviewFinished(e),
            })
        }
    }
}
impl Host for NativeSoundPad {
    fn configured(&self) -> bool {
        !self.key.is_empty()
    }
    fn save_key(&mut self, key: &str) -> Result<(), String> {
        if !(16..=256).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return Err("Invalid MyInstants token".into());
        }
        #[cfg(target_os = "macos")]
        security_framework::passwords::set_generic_password(SERVICE, "api-key", key.as_bytes()).map_err(|_| "Could not save MyInstants token to Keychain")?;
        self.key = key.into();
        self.last = None;
        Ok(())
    }
    fn search_wait(&self) -> Option<Duration> {
        Duration::from_secs(7).checked_sub(self.last?.elapsed()).filter(|wait| !wait.is_zero())
    }
    fn search(&mut self, query: &str, page: u32) -> Result<(), String> {
        if self.search.is_some() {
            return Err("Search already running".into());
        }
        if query.trim().is_empty() || query.chars().count() > 100 || !(1..=1000).contains(&page) {
            return Err("Invalid search parameters".into());
        }
        if !self.configured() {
            return Err(
                l("Для поиска нужен токен MyInstants. Откройте настройки SoundPad.", "Search requires a MyInstants token. Open SoundPad settings.").into()
            );
        }
        if let Some(wait) = self.search_wait() {
            return Err(format!("MyInstants: {} {} {}", l("повторите через", "try again in"), wait.as_secs() + 1, l("с", "s")));
        }
        let query = query.to_owned();
        let key = self.key.clone();
        self.search = Some(worker(move || {
            Event::Results((|| {
                let agent = agent();
                let req = agent
                    .get("https://www.myinstants.com/api/v1/instants/")
                    .query("name", query)
                    .query("page", page.to_string())
                    .query("format", "json")
                    .header("Authorization", format!("Token {key}"));
                let mut res = req.call().map_err(error)?;
                let bytes = res.body_mut().with_config().limit(1024 * 1024).read_to_vec().map_err(|_| "MyInstants response too large")?;
                parse(&bytes)
            })())
        })?);
        self.last = Some(Instant::now());
        Ok(())
    }
    fn download(&mut self, sound: &Sound, folder: PathBuf) -> Result<(), String> {
        if self.download.is_some() {
            return Err("Download already running".into());
        }
        if !trusted(&sound.url) || !valid_id(&sound.id) {
            return Err("Invalid sound".into());
        }
        let sound = sound.clone();
        let cache = self.previews.cache.clone();
        self.download = Some(worker(move || {
            Event::Downloaded((|| {
                let bytes = audio(&sound, &AtomicBool::new(false), &cache)?;
                std::fs::create_dir_all(&folder).map_err(|_| "Cannot create SoundPad folder")?;
                let path = folder.join(format!("MyInstants-{}-{}.mp3", sound.id, chrono::Utc::now().timestamp_millis()));
                use std::io::Write;
                let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|_| "Cannot create sound file")?;
                if file.write_all(&bytes).and_then(|_| file.sync_all()).is_err() {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err("Cannot save sound file".into());
                }
                Ok(path)
            })())
        })?);
        Ok(())
    }
    fn preview(&mut self, sound: &Sound) -> Result<(), String> {
        if !trusted(&sound.url) || !valid_id(&sound.id) {
            return Err("Invalid sound".into());
        }
        self.previews.replace(sound)
    }
    fn stop(&mut self) {
        self.previews.stop();
    }
    fn poll(&mut self) -> Option<Event> {
        poll(&mut self.search, 0).or_else(|| poll(&mut self.download, 1)).or_else(|| self.previews.poll())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_hostile_inputs() {
        for u in [
            "http://www.myinstants.com/media/sounds/x.mp3",
            "https://www.myinstants.com.evil.test/media/sounds/x.mp3",
            "https://127.0.0.1/media/sounds/x.mp3",
            "https://www.myinstants.com:443/media/sounds/x.mp3",
            "https://user@www.myinstants.com/media/sounds/x.mp3",
            "https://www.myinstants.com/media/sounds/../x.mp3",
            "https://www.myinstants.com/media/sounds/..%2fx.mp3",
            "https://www.myinstants.com/media/sounds/x.html",
        ] {
            assert!(!trusted(u));
        }
        assert!(trusted("https://www.myinstants.com/media/sounds/x.mp3"));
        for bytes in [b"null".as_slice(), b"{}", b"{", b"{\"results\":42}"] {
            assert!(std::panic::catch_unwind(|| parse(bytes)).unwrap().is_err());
        }
        assert!(parse(br#"{"results":[{"slug":"../bad","sound":"https://www.myinstants.com/media/sounds/x.mp3"}]}"#).unwrap().0.is_empty());
    }
    fn fake_job() -> (PreviewJob, mpsc::Sender<Event>) {
        let (tx, rx) = mpsc::channel();
        (PreviewJob { event: Some(rx), cancel: Arc::new(AtomicBool::new(false)) }, tx)
    }

    #[test]
    fn cancelled_completions_never_end_the_new_preview() {
        let (old, old_tx) = fake_job();
        let (new, new_tx) = fake_job();
        let mut previews = Previews::default();
        previews.jobs.push(old);
        previews.stop();
        previews.jobs.push(new);
        old_tx.send(Event::PreviewFinished(Err("late".into()))).unwrap();
        assert!(previews.poll().is_none());
        assert_eq!(previews.jobs.len(), 1);
        new_tx.send(Event::PreviewFinished(Ok(()))).unwrap();
        assert!(matches!(previews.poll(), Some(Event::PreviewFinished(Ok(())))));
        assert!(previews.jobs.is_empty());
    }

    #[test]
    fn rapid_switch_keeps_only_last_selection_and_stop_clears_it() {
        let (first, tx) = fake_job();
        let (second, other_tx) = fake_job();
        let mut previews = Previews::default();
        previews.jobs.extend([first, second]);
        for id in ["third", "fourth"] {
            previews.replace(&Sound { id: id.into(), title: id.into(), url: String::new() }).unwrap();
            assert!(previews.jobs.iter().all(|job| job.cancel.load(Ordering::Acquire)));
            assert_eq!(previews.pending.as_ref().unwrap().id, id);
        }
        previews.stop();
        drop((tx, other_tx));
        assert!(previews.poll().is_none());
        assert!(previews.pending.is_none() && previews.jobs.is_empty());
    }

    #[test]
    #[ignore = "Requires default output device and SMOTRI_SILENT_MP3 pointing to a 1.4 second silent MP3 fixture"]
    fn switch_cached_previews_on_device() {
        let bytes = std::fs::read(std::env::var_os("SMOTRI_SILENT_MP3").unwrap()).unwrap();
        let mut sound = Sound { id: "first".into(), title: "Test".into(), url: "https://www.myinstants.com/media/sounds/fixture.mp3".into() };
        let mut previews = Previews::default();
        *previews.cache.lock().unwrap() = Some((sound.url.clone(), bytes.into()));
        previews.replace(&sound).unwrap();
        let first = previews.jobs.first().unwrap().cancel.clone();
        std::thread::sleep(Duration::from_millis(400));
        assert!(previews.poll().is_none());
        sound.id = "second".into();
        previews.replace(&sound).unwrap();
        assert!(first.load(Ordering::Acquire));
        let start = Instant::now();
        let mut completions = 0;
        while !previews.jobs.is_empty() && start.elapsed() < Duration::from_secs(6) {
            if let Some(Event::PreviewFinished(result)) = previews.poll() {
                result.unwrap();
                completions += 1;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(previews.jobs.is_empty() && start.elapsed() > Duration::from_secs(1));
        assert_eq!(completions, 1);
    }

    #[test]
    fn missing_token_does_not_send_query_or_use_search_quota() {
        let mut host = NativeSoundPad { key: String::new(), search: None, download: None, previews: Previews::default(), last: None };
        let message = host.search("private test query", 1).unwrap_err();
        assert!(message.contains("SoundPad") && !message.contains("private test query"));
        assert!(host.search.is_none() && host.last.is_none());
        assert!(error(ureq::Error::StatusCode(401)).contains("SoundPad"));
    }

    #[test]
    #[ignore = "Opt-in MyInstants metadata check using MYINSTANTS_API_TOKEN"]
    fn live_search() {
        let token = std::env::var("MYINSTANTS_API_TOKEN").unwrap();
        let mut r = agent()
            .get("https://www.myinstants.com/api/v1/instants/")
            .query("name", "notification")
            .query("format", "json")
            .header("Authorization", format!("Token {token}"))
            .call()
            .unwrap();
        let bytes = r.body_mut().with_config().limit(1024 * 1024).read_to_vec().unwrap();
        let (rows, _) = parse(&bytes).unwrap();
        assert!(!rows.is_empty());
    }
}
