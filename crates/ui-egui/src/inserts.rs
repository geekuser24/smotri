//! Stock insert browser. Credentials and HTTP live in the desktop host, never project/UI state.
mod panel;
pub mod preview;
use crate::{FilmcraftApp, i18n};
pub use panel::show;
fn l(ru: &'static str, en: &'static str) -> &'static str {
    if i18n::current() == i18n::Language::Ru { ru } else { i18n::t(en) }
}
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct Gif {
    pub id: String,
    pub title: String,
    pub page: String,
    pub thumbnail: Option<String>,
    pub preview: Option<String>,
    pub download: String,
}
pub enum Event {
    Results(Result<(Vec<Gif>, bool), String>),
    SearchFinished,
    Thumbnail(String, Option<egui::ColorImage>),
    Preview(Result<preview::Animation, String>),
    Downloaded(Result<PathBuf, String>),
}
pub trait Host {
    fn has_key(&self) -> bool;
    fn save_key(&mut self, key: &str) -> Result<(), String>;
    fn search(&mut self, query: &str, offset: u32) -> Result<(), String>;
    fn download(&mut self, gif: &Gif, folder: PathBuf) -> Result<(), String>;
    fn preview(&mut self, gif: &Gif) -> Result<(), String>;
    fn cancel_search(&mut self);
    fn cancel_preview(&mut self);
    fn poll(&mut self) -> Option<Event>;
}
pub struct Inserts {
    pub host: Option<Box<dyn Host>>,
    pub query: String,
    pub giphy: bool,
    pub busy: bool,
    pub downloading: bool,
    pub status: String,
    key: String,
    offset: u32,
    searched_query: String,
    next: bool,
    thumbnails_pending: bool,
    preview_id: Option<String>,
    player: Option<preview::Player>,
    reset_scroll: bool,
    results: Vec<Gif>,
    textures: std::collections::HashMap<String, egui::TextureHandle>,
    context: Option<Arc<filmcraft_project::Project>>,
    placement: Option<(filmcraft_project::ItemId, filmcraft_time::Tick)>,
}
impl Default for Inserts {
    fn default() -> Self {
        Self {
            host: None,
            query: String::new(),
            giphy: true,
            busy: false,
            downloading: false,
            status: String::new(),
            key: String::new(),
            offset: 0,
            searched_query: String::new(),
            next: false,
            thumbnails_pending: false,
            preview_id: None,
            player: None,
            reset_scroll: false,
            results: Vec::new(),
            textures: Default::default(),
            context: None,
            placement: None,
        }
    }
}
impl Inserts {
    pub fn clear_key_draft(&mut self) {
        self.key.clear();
    }
    pub fn apply_key_draft(&mut self) -> Result<(), String> {
        if self.key.trim().is_empty() {
            return Ok(());
        }
        self.host.as_mut().ok_or_else(|| i18n::t("Inserts require the desktop app").to_string())?.save_key(self.key.trim())?;
        self.key.clear();
        Ok(())
    }
    fn stop_preview(&mut self) {
        if let Some(host) = self.host.as_mut() {
            host.cancel_preview();
        }
        self.player = None;
        self.preview_id = None;
    }
    fn clear_results(&mut self) {
        self.stop_preview();
        self.results.clear();
        self.textures.clear();
        self.next = false;
        self.reset_scroll = true;
        self.thumbnails_pending = false;
    }
    fn invalidate(&mut self) {
        if let Some(host) = self.host.as_mut() {
            host.cancel_search();
        }
        self.clear_results();
        self.busy = false;
        self.searched_query.clear();
        self.offset = 0;
        self.status.clear();
    }
    fn current(&self, id: &str) -> Result<Gif, String> {
        self.results
            .iter()
            .find(|g| self.giphy && self.query == self.searched_query && g.id == id)
            .cloned()
            .ok_or_else(|| l("Выбери GIF из текущих результатов поиска", "Choose a result from the current search").into())
    }
    pub fn inspect(&self) -> Value {
        json!({"query":self.query,"giphy":self.giphy,"busy":self.busy,"downloading":self.downloading,"status":self.status,
            "offset":self.offset,"next":self.next,"thumbnailsPending":self.thumbnails_pending,
            "preview":self.preview_id,"previewing":self.player.is_some(),
            "results":self.results.iter().map(|g|json!({"id":g.id,"title":g.title,"canPreview":g.preview.is_some()})).collect::<Vec<_>>()})
    }
}
pub fn command(app: &mut FilmcraftApp, id: &str, p: Value) -> Result<Value, String> {
    match id {
        "inserts.search" => {
            let query = p.get("query").and_then(Value::as_str).ok_or("query required")?;
            if query.len() > 200 || query.trim().is_empty() || query.chars().count() > 50 || query.chars().any(char::is_control) {
                return Err(i18n::t("Enter a search phrase of 1–50 characters").into());
            }
            if !app.inserts.giphy {
                return Err(i18n::t("Enable GIPHY in Sources").into());
            }
            let offset =
                p.get("offset").map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n <= 4992)).unwrap_or(Some(0)).ok_or("invalid offset")?;
            if app.inserts.busy && query == app.inserts.searched_query && offset == app.inserts.offset {
                return Err(i18n::t("Searching GIPHY…").into());
            }
            app.inserts.host.as_mut().ok_or(i18n::t("Inserts require the desktop app"))?.search(query, offset)?;
            app.inserts.clear_results();
            app.inserts.query = query.into();
            app.inserts.searched_query = query.into();
            app.inserts.offset = offset;
            app.inserts.busy = true;
            app.inserts.status = i18n::t("Searching GIPHY…").into();
            Ok(Value::Null)
        }
        "inserts.preview" => {
            let id = p.get("id").and_then(Value::as_str).ok_or("GIF id required")?;
            let gif = app.inserts.current(id)?;
            if gif.preview.is_none() {
                return Err(l("Предпросмотр недоступен", "Preview unavailable").into());
            }
            if app.inserts.preview_id.as_deref() != Some(id) {
                app.inserts.host.as_mut().ok_or(i18n::t("Inserts require the desktop app"))?.preview(&gif)?;
                app.inserts.preview_id = Some(gif.id);
                app.inserts.player = None;
                app.inserts.status.clear();
            }
            Ok(Value::Null)
        }
        "inserts.stop" => {
            app.inserts.stop_preview();
            Ok(Value::Null)
        }
        "inserts.import" => {
            if app.inserts.downloading {
                return Err(i18n::t("An insert is already downloading").into());
            }
            let id = p.get("id").and_then(Value::as_str).ok_or("GIF id required")?;
            let gif = app.inserts.current(id)?;
            let folder = app
                .session
                .path
                .as_ref()
                .and_then(|p| std::path::Path::new(p).parent())
                .map(|p| p.join("Inserts"))
                .or_else(|| filmcraft_engine::autosave::default_data_dir().map(|p| p.join("Inserts")))
                .ok_or(l("Нет доступной папки для загрузки GIF", "No download folder available"))?;
            app.inserts.host.as_mut().ok_or(i18n::t("Inserts require the desktop app"))?.download(&gif, folder)?;
            app.inserts.stop_preview();
            app.inserts.context = Some(app.session.project.clone());
            app.inserts.placement =
                if app.session.prefs.inserts.add_to_timeline { app.session.state.active_sequence.map(|id| (id, app.session.playhead())) } else { None };
            app.inserts.downloading = true;
            app.inserts.status = i18n::t("Downloading GIF…").into();
            Ok(Value::Null)
        }
        "inserts.inspect" => Ok(app.inserts.inspect()),
        _ => Err("unknown inserts command".into()),
    }
}
pub fn tick(app: &mut FilmcraftApp, ctx: &egui::Context) {
    for _ in 0..6 {
        let Some(event) = app.inserts.host.as_mut().and_then(|h| h.poll()) else { break };
        ctx.request_repaint();
        match event {
            Event::Results(result) if app.inserts.busy => {
                app.inserts.busy = false;
                match result {
                    Ok((rows, next)) => {
                        app.inserts.status = if rows.is_empty() { i18n::t("No GIFs found").into() } else { String::new() };
                        app.inserts.results = rows;
                        app.inserts.next = next;
                        app.inserts.thumbnails_pending = true;
                    }
                    Err(e) => app.inserts.status = e,
                }
            }
            Event::SearchFinished => app.inserts.thumbnails_pending = false,
            Event::Results(Err(e)) if app.inserts.thumbnails_pending => {
                app.inserts.thumbnails_pending = false;
                app.inserts.status = e;
            }
            Event::Thumbnail(id, Some(image)) if app.inserts.thumbnails_pending && app.inserts.results.iter().any(|g| g.id == id) => {
                let tex = ctx.load_texture(format!("giphy-{id}"), image, egui::TextureOptions::LINEAR);
                app.inserts.textures.insert(id, tex);
            }
            Event::Preview(result) if app.inserts.preview_id.is_some() => match result {
                Ok(animation) => app.inserts.player = Some(preview::Player::new(animation)),
                Err(e) => {
                    app.inserts.stop_preview();
                    app.inserts.status = e;
                }
            },
            Event::Results(_) | Event::Thumbnail(..) | Event::Preview(_) => {}
            Event::Downloaded(result) => {
                app.inserts.downloading = false;
                let context = app.inserts.context.take();
                let placement = app.inserts.placement.take();
                let result = result.and_then(|path| {
                    if !context.as_ref().is_some_and(|p| Arc::ptr_eq(p, &app.session.project)) {
                        return Err(i18n::t("Project changed during download. Search and import again.").into());
                    }
                    let path = path.to_str().ok_or_else(|| l("Недопустимый путь к GIF", "Invalid GIF file path").to_owned())?;
                    let imported = app.session.execute("file.import", json!({"paths":[path],"imageSequence":false})).map_err(|e| e.to_string())?;
                    let item = imported_id(&imported)?;
                    app.stop_source();
                    app.session.execute("source.open", json!({"item":item})).map_err(|e| {
                        format!("{}: {e}", l("GIF импортирована, но не открылась в мониторе исходника", "GIF imported but could not open in Source"))
                    })?;
                    app.show_panel(crate::dock::PanelKind::Source);
                    if let Some((sequence, at)) = placement {
                        if app.session.state.active_sequence != Some(sequence) {
                            return Err(i18n::t("GIF imported into Project only: the active timeline changed.").into());
                        }
                        let id = filmcraft_project::ItemId(item);
                        place_insert(&mut app.session, id, at)
                            .map_err(|e| format!("{}: {e}", i18n::t("GIF imported into Project; timeline placement failed")))?;
                        return Ok(true);
                    }
                    Ok(false)
                });
                app.inserts.status = match result {
                    Ok(true) => i18n::t("GIF imported and added to the timeline.").into(),
                    Ok(false) => i18n::t("GIF imported. Drag it from Project to the timeline.").into(),
                    Err(e) => e,
                };
                app.status(app.inserts.status.clone());
            }
        }
    }
    if app.inserts.busy || app.inserts.downloading || app.inserts.thumbnails_pending || (app.inserts.preview_id.is_some() && app.inserts.player.is_none()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(75));
    }
    if app.ui.settings.is_none() {
        app.inserts.clear_key_draft();
    }
}
fn imported_id(report: &Value) -> Result<u64, String> {
    report
        .pointer("/items/0")
        .and_then(Value::as_u64)
        .ok_or_else(|| report.pointer("/errors/0").and_then(Value::as_str).unwrap_or(l("Не удалось импортировать GIF", "GIF import failed")).to_owned())
}
/// Use ordinary placement so adding a track and clip is one undoable operation.
fn place_insert(session: &mut filmcraft_engine::Session, item: filmcraft_project::ItemId, at: filmcraft_time::Tick) -> Result<(), String> {
    use filmcraft_time::{Tick, TimeRange};
    let source = session.project.item(item).ok_or("Imported item not found")?;
    let duration = match &source.kind {
        filmcraft_project::ItemKind::Media(m) if matches!(m.info.kind, filmcraft_media::MediaKind::Still) => {
            session.prefs.timeline.still_duration(session.sequence_rate())
        }
        _ => source.duration(),
    };
    let rate = session.sequence_rate();
    let start = rate.snap_nearest(at);
    let end = rate.snap_nearest(Tick(start.0.checked_add(duration.0).ok_or("Insert time exceeds timeline limits")?));
    if start < Tick::ZERO || end <= start {
        return Err("Invalid insert duration or position".into());
    }
    let range = TimeRange::new(start, end - start);
    let seq = session.active_sequence().ok_or("No active timeline")?;
    // Stay above overlapping footage so an insert is visible, and never overwrite any clip.
    let bottom = seq.video_tracks.iter().rposition(|tr| tr.items.iter().any(|c| c.range().overlaps(&range))).map_or(0, |i| i.saturating_add(1));
    let track = seq
        .video_tracks
        .iter()
        .skip(bottom)
        .find(|tr| !tr.locked && tr.enabled && !tr.items.iter().any(|c| c.range().overlaps(&range)))
        .map(|tr| json!(tr.id.0))
        .unwrap_or(json!("new"));
    session
        .execute("timeline.place", json!({"item":item.0,"track":track,"time":start.0,"sourceIn":0,"duration":range.duration.0,"video":true,"audio":false}))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn settings_page(app: &mut FilmcraftApp, ui: &mut egui::Ui, values: &mut Value) {
    ui.heading(i18n::t("Inserts"));
    let mut enabled = values.pointer("/inserts/addToTimeline").and_then(Value::as_bool).unwrap_or(true);
    let r = ui.checkbox(&mut enabled, i18n::t("Add to timeline after import"));
    app.auto.add("settings.inserts.addToTimeline", r.rect, "Add to timeline after import");
    if r.changed()
        && let Some(slot) = values.pointer_mut("/inserts/addToTimeline")
    {
        *slot = serde_json::json!(enabled);
    }
    ui.label(i18n::t("Places the GIF at the playhead on a free video track, creating one if needed."));
    ui.add_space(12.0);
    ui.heading(i18n::t("Clipboard"));
    let mut clipboard = values.pointer("/clipboard/addToTimeline").and_then(Value::as_bool).unwrap_or(true);
    let r = ui.checkbox(&mut clipboard, i18n::t("Add clipboard media to timeline"));
    app.auto.add("settings.clipboard.addToTimeline", r.rect, "Add clipboard media to timeline");
    if r.changed()
        && let Some(slot) = values.pointer_mut("/clipboard/addToTimeline")
    {
        *slot = json!(clipboard);
    }
    ui.label(i18n::t("Paste images or GIF files with Cmd+V on Mac or Ctrl+V on Windows/Linux. Turn off to import into the project only."));
    ui.label(i18n::t("Uses a free track at the playhead. Without an active sequence, imports into the project."));
    ui.add_space(12.0);
    ui.label("GIPHY · GIF");
    ui.add_space(12.);
    let configured = app.inserts.host.as_ref().is_some_and(|h| h.has_key());
    ui.label(i18n::t(if configured { "API key configured" } else { "API key not configured" }));
    ui.label(tl!("GIPHY API key"));
    let r = ui.add(
        egui::TextEdit::singleline(&mut app.inserts.key)
            .password(true)
            .hint_text(i18n::t("Enter a new key to replace the saved key"))
            .desired_width((ui.available_width() - 12.).clamp(0., 420.))
            .char_limit(256),
    );
    app.auto.add("inserts.apiKey", r.rect, "GIPHY API key");
    ui.label(i18n::t("Click OK to save the key. Cancel discards changes."));
    #[cfg(target_os = "macos")]
    ui.label(i18n::t("The GIPHY key is stored in macOS Keychain. Search terms are sent to GIPHY."));
    #[cfg(not(target_os = "macos"))]
    ui.label(l(
        "Введённый ключ действует до закрытия приложения. Запросы отправляются в GIPHY.",
        "The entered key lasts until you quit the app. Queries are sent to GIPHY.",
    ));
    ui.add_space(12.);
    ui.label(l(
        "Открой Окно → Вставки. Нажми на миниатюру, чтобы посмотреть GIF перед импортом.",
        "Open Window → Inserts. Click a thumbnail to preview the GIF before importing.",
    ));
}
#[cfg(test)]
mod tests {
    use super::*;
    struct FakeHost;
    impl Host for FakeHost {
        fn has_key(&self) -> bool {
            true
        }
        fn save_key(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn search(&mut self, _: &str, _: u32) -> Result<(), String> {
            Ok(())
        }
        fn download(&mut self, _: &Gif, _: PathBuf) -> Result<(), String> {
            Ok(())
        }
        fn preview(&mut self, _: &Gif) -> Result<(), String> {
            Ok(())
        }
        fn cancel_search(&mut self) {}
        fn cancel_preview(&mut self) {}
        fn poll(&mut self) -> Option<Event> {
            None
        }
    }
    #[test]
    fn auto_insert_uses_free_tracks_creates_when_full_and_undoes() {
        let mut s = filmcraft_engine::Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let item = s.active_sequence().unwrap().video_tracks.iter().flat_map(|t| &t.items).next().unwrap().item;
        let at = filmcraft_time::Tick::ZERO;
        let before = s.project.to_json();
        let tracks = s.active_sequence().unwrap().video_tracks.len();
        place_insert(&mut s, item, at).unwrap();
        let placed = s.active_sequence().unwrap().find_item(s.state.selection[0]).unwrap().1;
        assert_eq!(placed.start, at);
        assert!(s.active_sequence().unwrap().video_tracks.len() >= tracks);
        let count = s.active_sequence().unwrap().video_tracks.len();
        place_insert(&mut s, item, at).unwrap();
        assert_eq!(s.active_sequence().unwrap().video_tracks.len(), count + 1);
        s.execute("edit.undo", json!({})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.to_json(), before);
        assert!(place_insert(&mut s, filmcraft_project::ItemId(u64::MAX), at).is_err());
        assert_eq!(s.project.to_json(), before);
    }

    #[test]
    fn inserts_commands_validate_inputs_and_do_not_expose_keys() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.inserts.host = Some(Box::new(FakeHost));
        app.inserts.key = "private-draft".into();
        assert!(!app.inserts.inspect().to_string().contains("private-draft"));
        for p in [json!({}), json!({"query":""}), json!({"query":"x".repeat(51)}), json!({"query":"cat","offset":-1}), json!({"query":"cat","offset":u64::MAX})]
        {
            assert!(command(&mut app, "inserts.search", p).is_err());
        }
        app.inserts.giphy = false;
        assert!(command(&mut app, "inserts.search", json!({"query":"cat"})).is_err());
        app.inserts.giphy = true;
        command(&mut app, "inserts.search", json!({"query":"кот"})).unwrap();
        assert_eq!(app.inserts.query, "кот");
        assert!(app.inserts.busy);
        assert!(command(&mut app, "inserts.import", json!({"id":"unknown"})).is_err());
    }
    #[test]
    fn inserts_invalid_thumbnails_do_not_panic() {
        for bytes in [vec![], vec![0; 50], b"GIF89a".to_vec(), vec![255; 1000]] {
            assert!(std::panic::catch_unwind(|| preview::thumbnail(&bytes)).unwrap().is_none());
        }
    }

    fn sample(id: &str) -> Gif {
        Gif {
            id: id.to_owned(),
            title: "long".repeat(50),
            page: "https://giphy.com/".into(),
            thumbnail: None,
            preview: Some("private-preview-url".into()),
            download: "private-download-url".into(),
        }
    }
    #[test]
    fn stale_results_cannot_preview_or_import_after_edit() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.inserts.host = Some(Box::new(FakeHost));
        app.inserts.results.push(sample("A"));
        let id = json!({"id":"A"});
        command(&mut app, "inserts.preview", id.clone()).unwrap();
        assert_eq!(app.inserts.inspect()["preview"], "A");
        assert!(!app.inserts.inspect().to_string().contains("private-"));
        command(&mut app, "inserts.stop", json!({})).unwrap();
        assert!(app.inserts.preview_id.is_none());
        app.inserts.query = "new".into();
        for cmd in ["inserts.preview", "inserts.import"] {
            assert!(command(&mut app, cmd, id.clone()).is_err());
        }
        app.inserts.invalidate();
        assert!(app.inserts.results.is_empty());
        command(&mut app, "inserts.search", json!({"query":"new"})).unwrap();
        assert!(command(&mut app, "inserts.search", json!({"query":"new"})).is_err());
        command(&mut app, "inserts.search", json!({"query":"next"})).unwrap();
        assert_eq!(app.inserts.searched_query, "next");
    }
    #[test]
    fn empty_import_reports_are_not_success() {
        assert_eq!(imported_id(&json!({"items":[7]})).unwrap(), 7);
        assert_eq!(imported_id(&json!({"items":[],"errors":["bad GIF"]})).unwrap_err(), "bad GIF");
        assert!(imported_id(&json!({})).is_err());
    }
    #[test]
    fn dock_controls_fit_in_russian_and_english() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.inserts.host = Some(Box::new(FakeHost));
        app.inserts.query = "кот".into();
        app.inserts.searched_query = "кот".into();
        app.inserts.results = (0..24).map(|i| sample(&i.to_string())).collect();
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &app.tokens);
        let lang = i18n::current();
        for locale in [i18n::Language::En, i18n::Language::Ru] {
            i18n::set_current(locale);
            for width in [128., 165., 220., 286., 340., 740.] {
                app.auto.elements.clear();
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 420.));
                ctx.run_ui(egui::RawInput::default(), |ui| show(&mut app, ui, rect)).textures_delta.clear();
                for id in ["query", "search", "source.giphy", "settings", "attribution", "preview.0", "import.0", "source.0"] {
                    let action = app.auto.elements.iter().find(|e| e.id == format!("inserts.{id}")).unwrap_or_else(|| panic!("missing {id} at {width}"));
                    let [x, y, w, h] = action.rect;
                    assert!(x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= width + 1. && y + h <= 421., "{id} at {width}: {:?}", action.rect);
                }
            }
        }
        i18n::set_current(lang);
    }
}
