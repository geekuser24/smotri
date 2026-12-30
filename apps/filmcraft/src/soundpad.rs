//! Desktop SoundPad: independent remote providers, local libraries and cancellable playback.
mod library;
mod providers;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
use filmcraft_ui_egui::i18n;
use filmcraft_ui_egui::soundpad::{Event, Host, Sound, Source};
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
    folders: Vec<PathBuf>,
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
        Self { key, folders: Vec::new(), search: None, download: None, previews: Previews::default(), last: None }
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
    pending: Option<(Sound, Vec<PathBuf>)>,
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

    fn replace(&mut self, sound: &Sound, roots: &[PathBuf]) -> Result<(), String> {
        self.stop();
        self.pending = Some((sound.clone(), roots.to_vec()));
        self.start_pending()
    }

    fn start_pending(&mut self) -> Result<(), String> {
        if self.jobs.len() >= 2 {
            return Ok(());
        }
        let Some((sound, roots)) = self.pending.take() else { return Ok(()) };
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let cache = self.cache.clone();
        let event = worker(move || Event::PreviewFinished(play_sound(&sound, &roots, &flag, &cache)))?;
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
fn trusted(url: &str) -> bool {
    if url.len() > 2048 {
        return false;
    }
    let Ok(uri) = url.parse::<tungstenite::http::Uri>() else { return false };
    let Some(file) = uri.path().strip_prefix("/media/sounds/") else { return false };
    uri.scheme_str() == Some("https")
        && uri.authority().is_some_and(|a| a.as_str() == "www.myinstants.com")
        && uri.query().is_none()
        && !url.contains('#')
        && file.len() > 4
        && file.ends_with(".mp3")
        && !file.contains(['/', '\\'])
        && !file.contains("%25")
        && !file.contains("%00")
        && !file.to_ascii_lowercase().contains("%2f")
        && !file.to_ascii_lowercase().contains("%5c")
}
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 200 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn checked_bytes(mut reader: impl Read, cancel: &AtomicBool, max: u64) -> Result<Arc<[u8]>, String> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 16 * 1024];
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        let n = reader.read(&mut chunk).map_err(|_| l("Чтение звука прервано", "Sound read interrupted"))?;
        if n == 0 {
            break;
        }
        if (bytes.len() as u64).saturating_add(n as u64) > max {
            return Err(l("Аудиофайл слишком большой.", "Audio file too large.").into());
        }
        bytes.extend_from_slice(chunk.get(..n).ok_or("Invalid audio chunk")?);
    }
    if bytes.is_empty() {
        return Err(l("Пустой аудиофайл", "Empty audio file").into());
    }
    Ok(bytes.into())
}

fn audio(sound: &Sound, cancel: &AtomicBool, cache: &PreviewCache) -> Result<Arc<[u8]>, String> {
    let ext = providers::remote_extension(sound).ok_or("Invalid sound URL")?;
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    if let Some((url, bytes)) = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()
        && *url == sound.url
    {
        return Ok(bytes.clone());
    }
    let mut response = agent().get(&sound.url).call().map_err(|e| providers::error(e, sound.source))?;
    if response.status() != 200 {
        return Err("Unexpected sound response".into());
    }
    let limit = if sound.source == Source::Smotri { MAX_BYTES } else { 20 * 1024 * 1024 };
    let reader = response.body_mut().with_config().limit(limit + 1).reader();
    let bytes = checked_bytes(reader, cancel, limit)?;
    let valid = match ext {
        "mp3" => bytes.starts_with(b"ID3") || (bytes.first() == Some(&255) && bytes.get(1).is_some_and(|b| b & 0xe0 == 0xe0)),
        "wav" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
        "m4a" => bytes.get(4..8) == Some(b"ftyp"),
        _ => false,
    };
    if !valid || (sound.source == Source::Smotri && library::digest(&bytes) != sound.id) {
        return Err(l("Звук повреждён или имеет неожиданный формат.", "Damaged or unexpected sound file.").into());
    }
    Ok(bytes)
}

fn play_sound(sound: &Sound, roots: &[PathBuf], cancel: &Arc<AtomicBool>, cache: &PreviewCache) -> Result<(), String> {
    let (name, bytes) = if sound.source == Source::Local {
        let path = library::resolve(sound, roots)?;
        let file = std::fs::File::open(&path).map_err(|_| l("Не удалось открыть звук", "Cannot open sound file"))?;
        (sound.url.clone(), checked_bytes(file, cancel, MAX_BYTES)?)
    } else {
        let ext = providers::remote_extension(sound).ok_or("Invalid sound URL")?;
        (format!("preview.{ext}"), audio(sound, cancel, cache)?)
    };
    if cancel.load(Ordering::Acquire) {
        return Ok(());
    }
    let pool = filmcraft_engine::media_pool::MediaPool::default();
    let decode_error = |e| format!("{}: {e}", l("Не удалось прочитать звук", "Cannot decode sound"));
    let source = pool.open_bytes(&name, bytes.clone()).map_err(decode_error)?;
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
    // Never cache local files. A user can edit them, or remove a folder during playback.
    if sound.source != Source::Local {
        *cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some((sound.url.clone(), bytes));
    }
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
    fn search(&mut self, source: Source, query: &str, page: u32, folders: &[PathBuf], favorites: &[Sound]) -> Result<(), String> {
        if self.search.is_some() {
            return Err("Search already running".into());
        }
        let term = if source == Source::Smotri { providers::split_filter(query).1 } else { query };
        if query.len() > 420
            || term.chars().count() > 100
            || query.chars().any(char::is_control)
            || !(1..=1000).contains(&page)
            || (matches!(source, Source::MyInstants | Source::Openverse) && query.trim().is_empty())
            || folders.len() > 32
            || favorites.len() > 500
        {
            return Err("Invalid search parameters".into());
        }
        if source == Source::MyInstants
            && let Some(wait) = self.search_wait()
        {
            return Err(format!("MyInstants: {} {} {}", l("повторите через", "try again in"), wait.as_secs() + 1, l("с", "s")));
        }
        let query = query.trim().to_owned();
        self.folders.clear();
        let receiver = if matches!(source, Source::Favorites | Source::Local) {
            self.folders = folders.to_vec();
            let folders = self.folders.clone();
            let favorites = if source == Source::Favorites { favorites.to_vec() } else { Vec::new() };
            worker(move || Event::Results(library::search(source, &query, page, &folders, &favorites)))?
        } else {
            let key = if source == Source::MyInstants { self.key.clone() } else { String::new() };
            worker(move || Event::Results(providers::search(source, &query, page, &key)))?
        };
        self.search = Some(receiver);
        if source == Source::MyInstants {
            self.last = Some(Instant::now())
        }
        Ok(())
    }
    fn download(&mut self, sound: &Sound, folder: PathBuf) -> Result<(), String> {
        if self.download.is_some() {
            return Err("Download already running".into());
        }
        let sound = sound.clone();
        let folders = self.folders.clone();
        let cache = self.previews.cache.clone();
        self.download = Some(worker(move || {
            Event::Downloaded((|| {
                if sound.source == Source::Local {
                    return library::resolve(&sound, &folders);
                }
                let ext = providers::remote_extension(&sound).ok_or("Invalid sound URL")?;
                let bytes = audio(&sound, &AtomicBool::new(false), &cache)?;
                std::fs::create_dir_all(&folder).map_err(|_| "Cannot create SoundPad folder")?;
                let provider = match sound.source {
                    Source::Smotri => "Smotri",
                    Source::Openverse => "Openverse",
                    _ => "MyInstants",
                };
                let title: String = sound.title.chars().take(32).map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
                let path = folder.join(format!("{provider}-{title}-{}.{}", chrono::Utc::now().timestamp_millis(), ext));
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
        if sound.source != Source::Local && providers::remote_extension(sound).is_none() {
            return Err("Invalid sound".into());
        }
        self.previews.replace(sound, &self.folders)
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
    fn parse(data: &[u8]) -> Result<(Vec<Sound>, bool), String> {
        providers::parse(data, Source::MyInstants, 1)
    }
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
            previews.replace(&Sound { source: Source::MyInstants, credit: String::new(), id: id.into(), title: id.into(), url: String::new() }, &[]).unwrap();
            assert!(previews.jobs.iter().all(|job| job.cancel.load(Ordering::Acquire)));
            assert_eq!(previews.pending.as_ref().unwrap().0.id, id);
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
        let mut sound = Sound {
            source: Source::MyInstants,
            credit: String::new(),
            id: "first".into(),
            title: "Test".into(),
            url: "https://www.myinstants.com/media/sounds/fixture.mp3".into(),
        };
        let mut previews = Previews::default();
        *previews.cache.lock().unwrap() = Some((sound.url.clone(), bytes.into()));
        previews.replace(&sound, &[]).unwrap();
        let first = previews.jobs.first().unwrap().cancel.clone();
        std::thread::sleep(Duration::from_millis(400));
        assert!(previews.poll().is_none());
        sound.id = "second".into();
        previews.replace(&sound, &[]).unwrap();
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
    fn invalid_queries_never_use_network_and_offline_sources_need_no_token() {
        let mut host = NativeSoundPad { key: String::new(), folders: vec![], search: None, download: None, previews: Previews::default(), last: None };
        for src in [Source::MyInstants, Source::Openverse] {
            assert!(host.search(src, "", 1, &[], &[]).is_err());
            assert!(host.search(src, "hello", u32::MAX, &[], &[]).is_err());
            assert!(host.search(src, "hello\n", 1, &[], &[]).is_err());
        }
        assert!(host.search.is_none() && host.last.is_none());
        assert!(host.search(Source::Favorites, "", 1, &[], &[]).is_ok());
        assert!(host.last.is_none());
        assert!(providers::error(ureq::Error::StatusCode(401), Source::MyInstants).contains("SoundPad"));
    }
    #[test]
    fn bounded_audio_read_honors_cancel_and_actual_limit() {
        let cancel = AtomicBool::new(false);
        assert!(checked_bytes(&b"abc"[..], &cancel, 3).is_ok());
        assert!(checked_bytes(&b"abcd"[..], &cancel, 3).is_err());
        assert!(checked_bytes(&b""[..], &cancel, 3).is_err());
        cancel.store(true, Ordering::Release);
        assert!(checked_bytes(&b"a"[..], &cancel, 3).is_err());
    }
    #[test]
    #[ignore = "Live keyless sound catalog and audio decode"]
    fn keyless_catalog() {
        let mut sources = vec![(Source::Smotri, "")];
        if std::env::var_os("SMOTRI_TEST_OPENVERSE").is_some() {
            sources.push((Source::Openverse, "knock"))
        }
        for (src, q) in sources {
            let (rows, more) = providers::search(src, q, 1, "").unwrap();
            println!("{src:?}: {} sounds next={more}", rows.len());
            let sound = rows.iter().find(|r| src == Source::Smotri || r.title.to_lowercase().contains("knock")).unwrap();
            let data = audio(sound, &AtomicBool::new(false), &PreviewCache::default()).unwrap();
            let pool = filmcraft_engine::media_pool::MediaPool::default();
            let name = format!("test.{}", providers::remote_extension(sound).unwrap());
            let media = pool.open_bytes(&name, data).unwrap();
            assert!(media.info().duration.0 > 0);
            let audio = media.audio(0, 480, 24000).unwrap();
            assert!(!audio.channels.is_empty());
        }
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
