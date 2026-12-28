//! Docked downloader; external processes and credentials stay in the native host.
use crate::{FilmcraftApp, dock::PanelKind, i18n};
use filmcraft_engine::settings::DownloaderPrefs;
use filmcraft_project::{ItemId, ItemKind, MediaRef, Project};
use filmcraft_time::Tick;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

mod access;
mod panel;
pub use panel::{settings_help, show};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MediaInfo {
    pub title: String,
    pub heights: Vec<u32>,
    pub audio: bool,
    pub video: bool,
    pub duration: Option<f64>,
}
pub enum Event {
    Info(Result<MediaInfo, String>),
    Progress(f32, String),
    Finished(Result<PathBuf, String>),
}
pub trait Host {
    fn probe(&mut self, url: String, prefs: DownloaderPrefs, cookies: Option<Arc<str>>) -> Result<(), String>;
    fn download(&mut self, url: String, quality: String, folder: PathBuf, prefs: DownloaderPrefs, cookies: Option<Arc<str>>) -> Result<(), String>;
    fn cancel(&mut self);
    fn poll(&mut self) -> Option<Event>;
}
#[derive(Default)]
pub struct Downloader {
    pub host: Option<Box<dyn Host>>,
    pub url: String,
    busy: bool,
    access: Option<access::Access>,
    help: bool,
    cancelling: bool,
    status: String,
    progress: f32,
    info: Option<MediaInfo>,
    checked_url: String,
    quality: String,
    last_file: Option<PathBuf>,
    imported: Option<ItemId>,
    context: Option<Arc<Project>>,
    placement: Option<(ItemId, Tick)>,
    import_after: bool,
}
impl Downloader {
    pub fn inspect(&self) -> Value {
        json!({"busy":self.busy,"status":self.status,"progress":self.progress,"info":self.info,"quality":self.quality,"file":self.last_file})
    }
}
pub fn valid_url(url: &str) -> bool {
    access::host(url).is_some()
}
pub fn valid_quality(q: &str) -> bool {
    matches!(q, "best" | "audio")
        || (q.len() <= 4
            && !q.starts_with('0')
            && q.bytes().all(|b| b.is_ascii_digit())
            && q.parse::<u32>().is_ok_and(|n| (2..=8640).contains(&n) && n % 2 == 0))
}
fn folder(app: &FilmcraftApp) -> Result<PathBuf, String> {
    let prefs = &app.session.prefs.downloader;
    if prefs.beside_project
        && let Some(parent) = app.session.path.as_ref().and_then(|p| std::path::Path::new(p).parent())
    {
        return Ok(parent.join("Downloads"));
    }
    if !prefs.folder.trim().is_empty() {
        return Ok(PathBuf::from(&prefs.folder));
    }
    filmcraft_engine::autosave::default_data_dir().map(|p| p.join("Downloads")).ok_or_else(|| i18n::t("Choose a download folder in Settings").into())
}
pub fn command(app: &mut FilmcraftApp, id: &str, p: Value) -> Result<Value, String> {
    match id {
        "downloader.inspect" => Ok(app.downloader.inspect()),
        "downloader.cancel" => {
            if !app.downloader.busy || app.downloader.cancelling {
                return Ok(Value::Null);
            }
            app.downloader.cancelling = true;
            if let Some(host) = app.downloader.host.as_mut() {
                host.cancel();
            }
            app.downloader.status = i18n::t("Cancelling…").into();
            Ok(Value::Null)
        }
        "downloader.probe" => {
            if app.downloader.busy {
                return Err(i18n::t("A download is already running").into());
            }
            let url = p.get("url").map(|v| v.as_str().ok_or("Invalid URL")).transpose()?.unwrap_or(&app.downloader.url).trim().to_string();
            if !valid_url(&url) {
                return Err(i18n::t("Enter an HTTP or HTTPS video link").into());
            }
            app.downloader.change_link(url.clone());
            let (prefs, cookies) = app.downloader.request(app.session.prefs.downloader.clone());
            app.downloader.checked_url = url;
            app.downloader.info = None;
            app.downloader.progress = 0.0;
            app.downloader.quality = prefs.quality.clone();
            if !prefs.ask_quality {
                return start_download(app, prefs.quality);
            }
            app.downloader.host.as_mut().ok_or("Downloader requires the desktop app")?.probe(app.downloader.checked_url.clone(), prefs, cookies)?;
            app.downloader.busy = true;
            app.downloader.status = i18n::t("Checking available formats…").into();
            Ok(Value::Null)
        }
        "downloader.download" => {
            if app.downloader.busy {
                return Err(i18n::t("A download is already running").into());
            }
            let info = app.downloader.info.as_ref().ok_or("Check the link first")?;
            if app.downloader.url.trim() != app.downloader.checked_url {
                return Err(i18n::t("The link changed. Check it again.").into());
            }
            let quality = p.get("quality").map(|v| v.as_str().ok_or("Invalid quality")).transpose()?.unwrap_or(&app.downloader.quality).to_string();
            if !valid_quality(&quality) || (quality == "audio" && !info.audio) || (quality != "audio" && !info.video) {
                return Err(i18n::t("This quality is not available").into());
            }
            start_download(app, quality)
        }
        "downloader.import" => {
            if app.downloader.busy {
                return Err(i18n::t("A download is already running").into());
            }
            let at = if p.get("timeline").map(|v| v.as_bool().ok_or("Invalid timeline option")).transpose()?.unwrap_or(false) {
                Some((app.session.state.active_sequence.ok_or("Open a timeline first")?, app.session.playhead()))
            } else {
                None
            };
            import(app, at)?;
            Ok(Value::Null)
        }
        "downloader.reveal" => {
            let path = app.downloader.last_file.as_ref().ok_or("No completed download")?.to_string_lossy().to_string();
            app.hooks.open_path.as_mut().ok_or("File manager unavailable")?(&path, true)?;
            Ok(Value::Null)
        }
        _ => Err("Unknown downloader command".into()),
    }
}
fn start_download(app: &mut FilmcraftApp, quality: String) -> Result<Value, String> {
    let (prefs, cookies) = app.downloader.request(app.session.prefs.downloader.clone());
    if !valid_quality(&quality) {
        return Err(i18n::t("This quality is not available").into());
    }
    let dest = folder(app)?;
    app.downloader.host.as_mut().ok_or("Downloader requires the desktop app")?.download(
        app.downloader.checked_url.clone(),
        quality.clone(),
        dest,
        prefs.clone(),
        cookies,
    )?;
    app.downloader.context = Some(app.session.project.clone());
    app.downloader.placement = if prefs.add_to_timeline { app.session.state.active_sequence.map(|id| (id, app.session.playhead())) } else { None };
    app.downloader.import_after = prefs.import_to_project || prefs.add_to_timeline;
    app.downloader.quality = quality;
    app.downloader.progress = 0.0;
    app.downloader.busy = true;
    app.downloader.status = i18n::t("Downloading…").into();
    Ok(Value::Null)
}
fn import(app: &mut FilmcraftApp, at: Option<(ItemId, Tick)>) -> Result<(), String> {
    let path = app.downloader.last_file.clone().ok_or("No completed download")?;
    // Edits replace the project's Arc. Re-check the actual media reference instead
    // of retaining an entire old project or trusting IDs across undo or project switches.
    let item = if let Some(item) = app.downloader.imported
        && let Some(entry) = app.session.project.item(item)
        && let ItemKind::Media(clip) = &entry.kind
        && let MediaRef::File { path: source } = &clip.media
        && !clip.offline
        && std::path::Path::new(source) == path
    {
        item
    } else {
        let result = app.session.execute("file.import", json!({"paths":[path]})).map_err(|e| e.to_string())?;
        result.get("items").and_then(Value::as_array).and_then(|v| v.first()).and_then(Value::as_u64).map(ItemId).ok_or("Import returned no media")?
    };
    app.stop_source();
    app.session.execute("source.open", json!({"item":item.0})).map_err(|e| e.to_string())?;
    app.show_panel(PanelKind::Source);
    app.downloader.imported = Some(item);
    if let Some((sequence, time)) = at {
        if app.session.state.active_sequence != Some(sequence) {
            return Err(i18n::t("Imported into Project only: the active timeline changed.").into());
        }
        let (video, audio) = app.session.project.source_streams(item);
        app.session
            .execute("timeline.place", json!({"item":item.0,"time":time.0,"video":video,"audio":audio,"track":"new","audioTrack":"new"}))
            .map_err(|e| e.to_string())?;
    }
    app.downloader.status = i18n::t("Download imported").into();
    Ok(())
}
pub fn tick(app: &mut FilmcraftApp, ctx: &egui::Context) {
    // Switching tabs is fine. Closing the panel discards any temporary access,
    // including the result of a pending probe. The worker owns its own copy.
    if app.downloader.access.is_some()
        && !app.ui.dock.contains(PanelKind::Downloader)
        && !app.ui.floating.iter().any(|g| g.panels.contains(&PanelKind::Downloader))
    {
        app.downloader.access = None;
        app.downloader.drop_check();
    }
    for _ in 0..32 {
        let Some(event) = app.downloader.host.as_mut().and_then(|h| h.poll()) else { break };
        ctx.request_repaint();
        let event = if app.downloader.cancelling {
            match event {
                Event::Progress(..) => continue,
                Event::Info(_) => Event::Info(Err(i18n::t("Download cancelled").into())),
                // A download may already have reached the file system, but never
                // edit the project after the user requested cancellation.
                Event::Finished(result) => {
                    app.downloader.import_after = false;
                    Event::Finished(result)
                }
            }
        } else {
            event
        };
        if !matches!(event, Event::Progress(..)) {
            app.downloader.cancelling = false;
        }
        match event {
            Event::Info(result) => {
                app.downloader.busy = false;
                if app.downloader.checked_url != app.downloader.url.trim() {
                    app.downloader.drop_check();
                    continue;
                }
                match result {
                    Ok(info) => {
                        app.downloader.quality = available_quality(&info, &app.downloader.quality);
                        app.downloader.info = Some(info);
                        app.downloader.status = i18n::t("Choose quality, then download").into();
                    }
                    Err(e) => app.downloader.status = e,
                }
            }
            Event::Progress(n, status) => {
                if n.is_finite() {
                    app.downloader.progress = n.clamp(0.0, 1.0);
                }
                app.downloader.status = status;
            }
            Event::Finished(result) => {
                app.downloader.busy = false;
                match result {
                    Ok(path) => {
                        app.downloader.progress = 1.0;
                        app.downloader.last_file = Some(path);
                        app.downloader.imported = None;
                        app.downloader.status = i18n::t("Download complete").into();
                        if app.downloader.import_after {
                            if app.downloader.context.as_ref().is_some_and(|p| Arc::ptr_eq(p, &app.session.project)) {
                                if let Err(e) = import(app, app.downloader.placement) {
                                    app.downloader.status = format!("{}: {e}", i18n::t("File saved; automatic import failed"));
                                }
                            } else {
                                app.downloader.status = i18n::t("File saved. Project changed; use Import to add it.").into();
                            }
                        }
                    }
                    Err(e) => app.downloader.status = e,
                }
                if matches!(app.downloader.access, Some(access::Access::Pasted(_))) && app.downloader.progress >= 1. {
                    app.downloader.access = Some(access::Access::Off);
                    app.downloader.info = None;
                }
                app.downloader.context = None;
                app.downloader.placement = None;
                app.status(app.downloader.status.clone());
            }
        }
    }
    if app.downloader.busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}
fn available_quality(info: &MediaInfo, preferred: &str) -> String {
    if info.audio && (!info.video || preferred == "audio") {
        return "audio".into();
    }
    if let Ok(limit) = preferred.parse::<u32>()
        && let Some(n) = info.heights.iter().copied().filter(|n| *n <= limit).max()
    {
        return n.to_string();
    }
    "best".into()
}

fn quality_label(q: &str) -> String {
    match q {
        "best" => i18n::t("Best available").into(),
        "audio" => i18n::t("Audio only (WAV)").into(),
        _ => format!("{q}p"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_quality_starts_without_waiting_for_a_ui_frame() {
        struct FakeHost;
        impl Host for FakeHost {
            fn probe(&mut self, _: String, _: DownloaderPrefs, _: Option<Arc<str>>) -> Result<(), String> {
                Err("automatic mode must not queue a probe".into())
            }
            fn download(&mut self, _: String, quality: String, _: PathBuf, _: DownloaderPrefs, _: Option<Arc<str>>) -> Result<(), String> {
                assert_eq!(quality, "audio");
                Ok(())
            }
            fn cancel(&mut self) {}
            fn poll(&mut self) -> Option<Event> {
                None
            }
        }
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.session.prefs.downloader.ask_quality = false;
        app.session.prefs.downloader.quality = "audio".into();
        app.downloader.host = Some(Box::new(FakeHost));
        command(&mut app, "downloader.probe", json!({"url":"https://example.com/test.mp4"})).unwrap();
        assert!(app.downloader.busy);
        assert!(app.downloader.info.is_none());
    }
    #[test]
    fn quality_never_shows_a_video_or_audio_option_missing_in_the_response() {
        let mut info = MediaInfo { title: "Demo".into(), heights: vec![2160, 720, 360], video: true, audio: false, duration: None };
        assert_eq!(available_quality(&info, "1080"), "720");
        assert_eq!(available_quality(&info, "audio"), "best");
        info.audio = true;
        info.video = false;
        assert_eq!(available_quality(&info, "1080"), "audio");
    }
    #[test]
    fn hostile_links_and_qualities() {
        for u in [
            "file:///etc/passwd",
            "--exec=hello",
            "https://user:secret@example.org",
            "https://a\n--exec=x",
            "https:///empty",
            "http://?watch",
            "http://a:0",
            "https://bad\\@abc",
            "http://.host",
            "https://site:90000",
            "",
        ] {
            assert!(!valid_url(u));
        }
        assert!(valid_url("https://www.youtube.com/watch?v=abc&x=1"));
        for q in ["0", "-1", "361", "99999999999999", "1080;echo x"] {
            assert!(!valid_quality(q));
        }
        for q in ["audio", "best", "1080"] {
            assert!(valid_quality(q));
        }
    }
}
