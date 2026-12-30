//! Sound library browser. Network and preview playback are provided by the desktop host.
use crate::{FilmcraftApp, dock::PanelKind, i18n};
mod categories;
mod library;
mod panel;
pub use filmcraft_engine::settings::soundpad::{Sound, Source};
pub use panel::show;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
pub enum Event {
    Results(Result<(Vec<Sound>, bool), String>),
    Downloaded(Result<PathBuf, String>),
    PreviewFinished(Result<(), String>),
}
pub trait Host {
    fn configured(&self) -> bool;
    fn save_key(&mut self, key: &str) -> Result<(), String>;
    fn search_wait(&self) -> Option<std::time::Duration> {
        None
    }
    fn search(&mut self, source: Source, query: &str, page: u32, folders: &[PathBuf], favorites: &[Sound]) -> Result<(), String>;
    fn download(&mut self, sound: &Sound, folder: PathBuf) -> Result<(), String>;
    /// Replace the previous request, suppressing its eventual completion (including errors).
    fn preview(&mut self, sound: &Sound) -> Result<(), String>;
    fn stop(&mut self);
    fn poll(&mut self) -> Option<Event>;
}
#[derive(Default)]
pub struct SoundPad {
    pub host: Option<Box<dyn Host>>,
    pub query: String,
    pub status: String,
    pub busy: bool,
    pub downloading: bool,
    pub previewing: bool,
    pub preview_tail: Option<web_time::Instant>,
    pub key: String,
    pub results: Vec<Sound>,
    source: Source,
    category: Option<&'static str>,
    folders: Vec<PathBuf>,
    browsed: bool,
    discard_results: bool,
    active: Option<usize>,
    reset_scroll: bool,
    page: u32,
    next: bool,
    searched: String,
    context: Option<Arc<filmcraft_project::Project>>,
    placement: Option<(filmcraft_project::ItemId, filmcraft_time::Tick)>,
}
impl SoundPad {
    pub fn inspect(&self) -> Value {
        json!({"source":self.source,"category":self.category.unwrap_or("all"),"searched":self.searched,"query":self.query,"status":self.status,"busy":self.busy,"downloading":self.downloading,
               "previewing":self.previewing,"previewIndex":self.active.and_then(|n| n.checked_add(1)),
               "previewId":self.active.and_then(|n| self.results.get(n)).map(|s| &s.id),
               "page":self.page,"next":self.next,"results":self.results})
    }
    fn clear_preview(&mut self) {
        self.previewing = false;
        self.active = None;
        self.preview_tail = Some(web_time::Instant::now());
    }
    fn stop_preview(&mut self) {
        if self.previewing {
            if let Some(host) = self.host.as_mut() {
                host.stop();
            }
            self.clear_preview();
        }
    }
    pub fn apply_key(&mut self) -> Result<(), String> {
        if !self.key.trim().is_empty() {
            self.host.as_mut().ok_or("SoundPad requires desktop app")?.save_key(self.key.trim())?;
            self.key.clear();
            self.status.clear();
        }
        Ok(())
    }
}
fn l(ru: &'static str, en: &'static str) -> &'static str {
    if i18n::current() == i18n::Language::Ru { ru } else { en }
}
pub fn command(app: &mut FilmcraftApp, id: &str, p: Value) -> Result<Value, String> {
    library::sync(app);
    match id {
        "soundpad.inspect" => Ok(app.soundpad.inspect()),
        "soundpad.stop" => {
            app.soundpad.stop_preview();
            Ok(Value::Null)
        }
        "soundpad.source" => library::switch(app, &p),
        "soundpad.search" => library::search(app, &p),
        "soundpad.favorite" | "soundpad.preview" | "soundpad.import" => {
            let index = match (p.get("index"), p.get("id")) {
                (Some(index), None) => index.as_u64().and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_sub(1)),
                (None, Some(Value::String(id))) => {
                    let mut matches = app.soundpad.results.iter().enumerate().filter(|(_, s)| &s.id == id);
                    let first = matches.next().map(|(index, _)| index);
                    if matches.next().is_some() {
                        return Err("Ambiguous sound ID, use the result number".into());
                    }
                    first
                }
                _ => None,
            };
            let (index, sound) = index
                .and_then(|n| app.soundpad.results.get(n).cloned().map(|sound| (n, sound)))
                .ok_or(l("Выберите звук из текущих результатов поиска", "Choose a sound from the current search"))?;
            if id == "soundpad.favorite" {
                return library::favorite(app, &sound, &p);
            }
            if id == "soundpad.preview" {
                app.soundpad.stop_preview();
                app.soundpad.host.as_mut().ok_or("SoundPad requires desktop app")?.preview(&sound)?;
                app.stop();
                app.stop_source();
                app.soundpad.previewing = true;
                app.soundpad.active = Some(index);
                if !visible(app) {
                    app.show_panel(PanelKind::SoundPad);
                }
            } else {
                if app.soundpad.downloading {
                    return Err(l("Уже загружается другой звук", "Sound download already running").into());
                }
                let timeline =
                    p.get("timeline").map(|v| v.as_bool().ok_or("timeline must be boolean")).transpose()?.unwrap_or(app.session.prefs.soundpad.add_to_timeline);
                let folder = app
                    .session
                    .path
                    .as_ref()
                    .and_then(|p| std::path::Path::new(p).parent())
                    .map(|p| p.join("SoundPad"))
                    .or_else(|| filmcraft_engine::autosave::default_data_dir().map(|p| p.join("SoundPad")))
                    .ok_or("No download folder")?;
                app.soundpad.host.as_mut().ok_or("SoundPad requires desktop app")?.download(&sound, folder)?;
                app.soundpad.context = Some(app.session.project.clone());
                app.soundpad.placement = if timeline { app.session.state.active_sequence.map(|s| (s, app.session.playhead())) } else { None };
                app.soundpad.downloading = true;
                app.soundpad.status = l("Загрузка звука…", "Downloading sound…").into();
            }
            Ok(Value::Null)
        }
        _ => Err("Unknown SoundPad command".into()),
    }
}
pub fn place(session: &mut filmcraft_engine::Session, item: filmcraft_project::ItemId, at: filmcraft_time::Tick) -> Result<(), String> {
    use filmcraft_time::{Tick, TimeRange};
    let source = session.project.item(item).ok_or("Missing sound")?;
    let duration = source.duration();
    let start = session.sequence_rate().snap_nearest(at);
    let end = session.sequence_rate().snap_nearest(Tick(start.0.checked_add(duration.0).ok_or("Sound duration overflow")?));
    if start < Tick::ZERO || end <= start {
        return Err("Invalid sound duration".into());
    }
    let range = TimeRange::new(start, end - start);
    let seq = session.active_sequence().ok_or("No active sequence")?;
    let track = seq
        .audio_tracks
        .iter()
        .find(|t| !t.locked && t.enabled && !t.items.iter().any(|c| c.range().overlaps(&range)))
        .map(|t| json!(t.id.0))
        .unwrap_or(json!("new"));
    session
        .execute("timeline.place", json!({"item":item.0,"audioTrack":track,"time":start.0,"sourceIn":0,"duration":range.duration.0,"video":false,"audio":true}))
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn visible(app: &FilmcraftApp) -> bool {
    let panel = PanelKind::SoundPad;
    app.ui.mode == crate::state::Mode::Edit
        && match app.ui.keys.maximized {
            Some(active) => active == panel,
            None => app.ui.dock.is_visible(panel) || app.ui.floating.iter().any(|g| g.panels.get(g.active) == Some(&panel)),
        }
}
pub fn tick(app: &mut FilmcraftApp, ctx: &egui::Context) {
    library::sync(app);
    if app.soundpad.previewing && (!visible(app) || app.playback.playing || app.source_playback.clock.playing) {
        app.soundpad.stop_preview();
    }
    for _ in 0..16 {
        let Some(event) = app.soundpad.host.as_mut().and_then(|h| h.poll()) else { break };
        // Events are drained after the frame. The final event also needs a redraw
        // once no busy timer remains, e.g. to clear the active preview highlight.
        ctx.request_repaint();
        match event {
            Event::Results(r) => {
                app.soundpad.busy = false;
                if std::mem::take(&mut app.soundpad.discard_results) {
                    continue;
                }
                match r {
                    Ok((rows, next)) => {
                        app.soundpad.status = if rows.is_empty() {
                            l("Ничего не найдено", "No sounds found").into()
                        } else {
                            format!("{}: {}", l("Найдено", "Results"), rows.len())
                        };
                        app.soundpad.results = rows;
                        app.soundpad.next = next && app.soundpad.page < 1000;
                        app.soundpad.reset_scroll = true;
                    }
                    Err(e) => app.soundpad.status = e,
                }
            }
            Event::PreviewFinished(r) => {
                if !app.soundpad.previewing {
                    continue;
                }
                app.soundpad.clear_preview();
                if let Err(e) = r {
                    app.soundpad.status = e;
                }
            }
            Event::Downloaded(r) => {
                app.soundpad.downloading = false;
                let context = app.soundpad.context.take();
                let placement = app.soundpad.placement.take();
                let result = r.and_then(|path| {
                    if !context.as_ref().is_some_and(|p| Arc::ptr_eq(p, &app.session.project)) {
                        return Err(format!("{}: {}", l("Проект изменился. Файл сохранён", "Project changed. File saved"), path.display()));
                    }
                    let file = path.to_str().ok_or_else(|| format!("{}: {}", l("Недопустимый путь", "Invalid path"), path.display()))?;
                    let imported = app
                        .session
                        .execute("file.import", json!({"paths":[file]}))
                        .map_err(|e| format!("{}: {file}. {e}", l("Файл сохранён, но импорт не удался", "File saved but import failed")))?;
                    let item = imported["items"].as_array().and_then(|a| a.first()).and_then(Value::as_u64).ok_or("No imported audio item")?;
                    if let Some((seq, at)) = placement {
                        if app.session.state.active_sequence != Some(seq) {
                            return Err(l("Звук в проекте; активная секвенция изменилась", "Sound imported; active sequence changed").into());
                        }
                        place(&mut app.session, filmcraft_project::ItemId(item), at)
                            .map_err(|e| format!("{}: {e}", l("Звук в проекте, но добавить на таймлайн не удалось", "Sound imported, placement failed")))?;
                        Ok(l("Звук добавлен на свободную аудиодорожку", "Sound added to a free audio track"))
                    } else {
                        Ok(l("Звук импортирован в проект", "Sound imported into Project"))
                    }
                });
                app.soundpad.status = result.map(str::to_string).unwrap_or_else(|e| e);
                app.status(app.soundpad.status.clone());
            }
        }
    }
    if app.soundpad.busy || app.soundpad.downloading || app.soundpad.previewing {
        ctx.request_repaint_after(std::time::Duration::from_millis(if app.soundpad.previewing { 40 } else { 100 }));
    }
    if app.ui.settings.is_none() {
        app.soundpad.key.clear();
    }
}
pub fn settings(app: &mut FilmcraftApp, ui: &mut egui::Ui, values: &mut Value) {
    ui.heading("SoundPad");
    let mut on = values.pointer("/soundpad/addToTimeline").and_then(Value::as_bool).unwrap_or(true);
    let r = ui.checkbox(&mut on, l("Сразу добавлять на таймлайн", "Add to timeline after import"));
    app.auto.add_response("settings.soundpad.addToTimeline", &r, "Add to timeline");
    if r.changed()
        && let Some(v) = values.pointer_mut("/soundpad/addToTimeline")
    {
        *v = json!(on);
    }
    ui.label(l(
        "На позиции курсора, на свободную аудиодорожку. Если места нет — создаётся новая. При выключении — только в проект.",
        "At the playhead on a free audio track, creating one if needed. When disabled, import into Project only.",
    ));
    ui.separator();
    library::settings(app, ui, values);
    ui.separator();
    ui.label(l("Личный токен MyInstants (необязательно)", "Personal MyInstants token (optional)"));
    if app.soundpad.host.as_ref().is_some_and(|h| h.configured()) {
        ui.label(l("Токен сохранён", "Token configured"));
    }
    let r = ui.add(egui::TextEdit::singleline(&mut app.soundpad.key).password(true).char_limit(256));
    app.auto.add_response("soundpad.apiKey", &r, "MyInstants API token");
    ui.small(l(
        "С токеном поиск идёт напрямую в MyInstants. Без него запрос передаётся через smotri.cc, когда доступ сервера подключён.",
        "A personal token sends searches directly to MyInstants. Otherwise queries go via smotri.cc when the relay is available.",
    ));
    let link = ui.link(l("Как получить токен MyInstants", "How to get a MyInstants token"));
    app.auto.add_response("soundpad.tokenHelp", &link, "MyInstants token help");
    if link.clicked() {
        crate::links::open(app, ui.ctx(), "https://www.myinstants.com/api/v1/?format=api");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Spy {
        log: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
        events: std::collections::VecDeque<Event>,
    }

    impl Host for Spy {
        fn configured(&self) -> bool {
            false
        }
        fn save_key(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn search(&mut self, source: Source, query: &str, page: u32, _: &[PathBuf], _: &[Sound]) -> Result<(), String> {
            self.log.borrow_mut().push(format!("{source:?}:{page}:{query}"));
            Ok(())
        }
        fn download(&mut self, _: &Sound, _: PathBuf) -> Result<(), String> {
            Ok(())
        }
        fn preview(&mut self, sound: &Sound) -> Result<(), String> {
            self.log.borrow_mut().push(sound.id.clone());
            Ok(())
        }
        fn stop(&mut self) {
            self.log.borrow_mut().push("stop".into());
        }
        fn poll(&mut self) -> Option<Event> {
            self.events.pop_front()
        }
    }

    fn test_app() -> FilmcraftApp {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.soundpad.results = (1..=12)
            .map(|i| Sound {
                id: format!("sound-{i}"),
                title: "Тест".repeat(50),
                url: format!("https://smotri.cc/sounds/{i}.mp3"),
                source: Source::Smotri,
                credit: String::new(),
            })
            .collect();
        app
    }

    #[test]
    fn switch_once_then_hide_stops_both_and_clears_active_row() {
        let mut app = test_app();
        let host = Spy::default();
        let log = host.log.clone();
        app.soundpad.host = Some(Box::new(host));
        let ctx = egui::Context::default();
        command(&mut app, "soundpad.preview", json!({"index":1})).unwrap();
        command(&mut app, "soundpad.preview", json!({"id":"sound-2"})).unwrap();
        tick(&mut app, &ctx);
        assert_eq!(*log.borrow(), ["sound-1", "stop", "sound-2"]);
        assert_eq!(app.soundpad.inspect()["previewIndex"], 2);
        assert_eq!(app.soundpad.inspect()["previewId"], "sound-2");
        assert!(command(&mut app, "soundpad.preview", json!({"index":0,"id":"sound-1"})).is_err());
        app.ui.dock.close(PanelKind::SoundPad);
        tick(&mut app, &ctx);
        assert_eq!(*log.borrow(), ["sound-1", "stop", "sound-2", "stop"]);
        assert!(!app.soundpad.previewing && app.soundpad.active.is_none());
        assert!(app.soundpad.preview_tail.is_some());
    }

    #[test]
    fn switch_provider_stops_audio_clears_rows_and_does_not_send_a_local_query_to_another_service() {
        let mut app = test_app();
        let host = Spy::default();
        let log = host.log.clone();
        app.soundpad.host = Some(Box::new(host));
        app.soundpad.query = "private".into();
        command(&mut app, "soundpad.preview", json!({"index":1})).unwrap();
        command(&mut app, "soundpad.source", json!({"source":"openverse"})).unwrap();
        assert_eq!(*log.borrow(), ["sound-1", "stop"]);
        assert!(app.soundpad.query.is_empty() && app.soundpad.results.is_empty());
        library::browse_on_show(&mut app);
        assert!(!app.soundpad.busy);
        assert!(command(&mut app, "soundpad.search", json!({"query":""})).is_err());
        command(&mut app, "soundpad.search", json!({"source":"smotri","query":""})).unwrap();
        assert!(app.soundpad.busy);
        assert!(command(&mut app, "soundpad.source", json!({"source":"local"})).is_err());
        assert_eq!(app.soundpad.inspect()["source"], "smotri");
    }

    #[test]
    fn smotri_filters_are_separate_from_text_and_preserve_paging_and_drafts() {
        let mut app = test_app();
        let host = Spy::default();
        let log = host.log.clone();
        app.soundpad.host = Some(Box::new(host));
        let query = "а".repeat(100);
        command(&mut app, "soundpad.search", json!({"query":query,"category":"voices","page":4})).unwrap();
        assert_eq!(app.soundpad.inspect()["category"], "voices");
        assert_eq!(app.soundpad.query, query);
        assert_eq!(app.soundpad.searched, query);
        assert_eq!(app.soundpad.page, 1);
        assert!(command(&mut app, "soundpad.search", json!({"query":"","category":"animals"})).is_err());
        assert_eq!(app.soundpad.inspect()["category"], "voices");
        app.soundpad.busy = false;
        app.soundpad.query = "draft".into();
        command(&mut app, "soundpad.search", json!({"query":query,"page":2})).unwrap();
        assert_eq!(app.soundpad.query, "draft");
        assert_eq!(app.soundpad.searched, query);
        assert_eq!(app.soundpad.page, 2);
        app.soundpad.busy = false;
        command(&mut app, "soundpad.search", json!({"query":"draft","category":"games"})).unwrap();
        assert_eq!(app.soundpad.query, "draft");
        assert_eq!(app.soundpad.page, 1);
        app.soundpad.busy = false;
        command(&mut app, "soundpad.search", json!({"query":"","category":"memes"})).unwrap();
        app.soundpad.busy = false;
        command(&mut app, "soundpad.search", json!({"query":"test","category":"all"})).unwrap();
        assert_eq!(app.soundpad.inspect()["category"], "all");
        app.soundpad.busy = false;
        command(&mut app, "soundpad.search", json!({"query":"test","category":"foley"})).unwrap();
        app.soundpad.busy = false;
        command(&mut app, "soundpad.search", json!({"source":"openverse","query":"tap"})).unwrap();
        assert_eq!(app.soundpad.inspect()["category"], "all");
        assert_eq!(
            *log.borrow(),
            [
                format!("Smotri:1:#voices {query}"),
                format!("Smotri:2:#voices {query}"),
                "Smotri:1:#games draft".into(),
                "Smotri:1:#memes ".into(),
                "Smotri:1:test".into(),
                "Smotri:1:#foley test".into(),
                "Openverse:1:tap".into()
            ]
        );
    }

    #[test]
    fn invalid_category_does_not_change_provider_or_start_a_query() {
        let mut app = test_app();
        let host = Spy::default();
        let log = host.log.clone();
        app.soundpad.host = Some(Box::new(host));
        for category in [json!("memes #games"), json!(null), json!(false), json!("../uk"), json!("unknown"), json!(["foley"]), json!("games\n")] {
            assert!(command(&mut app, "soundpad.search", json!({"query":"tap","category":category})).is_err());
        }
        assert!(command(&mut app, "soundpad.search", json!({"source":"openverse","query":"tap","category":"games"})).is_err());
        assert!(log.borrow().is_empty());
        assert_eq!(app.soundpad.source, Source::Smotri);
        assert_eq!(app.soundpad.inspect()["category"], "all");
        assert!(!app.soundpad.results.is_empty());
    }

    #[test]
    fn changing_folders_discards_late_search_and_blocks_preview_of_removed_paths() {
        let mut app = test_app();
        let stale = app.soundpad.results.clone();
        app.soundpad.host = Some(Box::new(Spy { events: [Event::Results(Ok((stale, false)))].into(), ..Spy::default() }));
        app.session.prefs.soundpad.folders = vec![std::env::temp_dir()];
        command(&mut app, "soundpad.search", json!({"source":"local","query":""})).unwrap();
        app.session.prefs.soundpad.folders.clear();
        tick(&mut app, &egui::Context::default());
        assert!(!app.soundpad.busy && app.soundpad.results.is_empty());
        assert!(command(&mut app, "soundpad.preview", json!({"index":1})).is_err());
    }

    #[test]
    fn favorites_keep_source_and_reject_untrusted_or_myinstants_entries() {
        let mut app = test_app();
        for _ in 0..2 {
            assert_eq!(command(&mut app, "soundpad.favorite", json!({"index":1,"enabled":true})).unwrap(), true);
        }
        let saved = filmcraft_engine::autosave::Preferences::from_value(app.session.prefs.to_value());
        assert_eq!(saved.soundpad.favorites, app.soundpad.results[..1]);
        assert!(command(&mut app, "soundpad.favorite", json!({"index":2,"enabled":1})).is_err());
        assert!(command(&mut app, "soundpad.favorite", json!({"url":"https://example.com/"})).is_err());
        app.soundpad.results[1].source = Source::MyInstants;
        assert!(command(&mut app, "soundpad.favorite", json!({"index":2})).is_err());
        assert_eq!(command(&mut app, "soundpad.favorite", json!({"id":"sound-1"})).unwrap(), false);
        assert!(app.session.prefs.soundpad.favorites.is_empty());
    }
    #[test]
    fn actual_preview_buttons_replace_then_toggle_playback() {
        let mut app = test_app();
        let host = Spy::default();
        let log = host.log.clone();
        app.soundpad.host = Some(Box::new(host));
        app.show_panel(PanelKind::SoundPad);
        let ctx = egui::Context::default();
        let frame = |app: &mut FilmcraftApp, events| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
                app.auto.elements.clear();
                show(app, ui, egui::Rect::from_min_size(egui::pos2(5., 5.), egui::vec2(270., 300.)));
            })
            .textures_delta
            .clear();
            tick(app, &ctx);
        };
        frame(&mut app, Vec::new());
        for index in [1, 2, 2] {
            let [x, y, w, h] = app.auto.find(&format!("soundpad.preview.{index}")).unwrap().rect;
            let pos = egui::pos2(x + w * 0.5, y + h * 0.5);
            for pressed in [true, false] {
                frame(
                    &mut app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                    ],
                );
            }
        }
        assert_eq!(*log.borrow(), ["sound-1", "stop", "sound-2", "stop"]);
        assert!(!app.soundpad.previewing);
    }

    #[test]
    fn late_import_keeps_changed_project_intact_and_releases_context() {
        let mut app = test_app();
        let path = PathBuf::from("late.mp3");
        app.soundpad.host = Some(Box::new(Spy { events: [Event::Downloaded(Ok(path))].into(), ..Spy::default() }));
        app.session.path = Some("example/project.filmcraft".into());
        command(&mut app, "soundpad.import", json!({"index":1})).unwrap();
        assert!(command(&mut app, "soundpad.import", json!({"index":2})).is_err());
        app.session.execute("file.openDemoProject", json!({})).unwrap();
        let before = app.session.project.to_json();
        tick(&mut app, &egui::Context::default());
        assert!(!app.soundpad.downloading && app.soundpad.context.is_none());
        assert!(app.soundpad.status.contains("late.mp3"));
        assert_eq!(before, app.session.project.to_json());
    }

    #[test]
    fn narrow_panels_keep_controls_inside_and_separate_in_both_languages() {
        let mut app = test_app();
        app.soundpad.page = 2;
        app.soundpad.next = true;
        app.soundpad.query = "а".repeat(100);
        let ctx = egui::Context::default();
        let saved = i18n::current();
        for lang in [i18n::Language::Ru, i18n::Language::En] {
            i18n::set_current(lang);
            for width in [100., 160., 220., 300., 360., 600.] {
                let panel = egui::Rect::from_min_size(egui::pos2(16., 20.), egui::vec2(width, 260.));
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    app.auto.elements.clear();
                    show(&mut app, ui, panel);
                })
                .textures_delta
                .clear();
                for id in ["query", "search", "settings", "provider", "category", "stop", "preview.1", "import.1", "source.1", "favorite.1", "previous", "next"]
                {
                    assert!(app.auto.find(&format!("soundpad.{id}")).is_some(), "missing {id} at {width}");
                }
                let mut controls: Vec<egui::Rect> = Vec::new();
                for e in &app.auto.elements {
                    let [x, y, w, h] = e.rect;
                    let rect = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
                    assert!(panel.contains_rect(rect), "outside {width} {e:?}");
                    assert!(controls.iter().all(|other| !other.shrink(0.5).intersects(rect)), "overlap {width} {e:?}");
                    controls.push(rect);
                }
            }
        }
        i18n::set_current(saved);
    }

    #[test]
    fn placement_uses_free_audio_track_and_undo_restores_project() {
        let mut session = filmcraft_engine::Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let item = session.active_sequence().unwrap().audio_tracks.iter().flat_map(|t| &t.items).next().unwrap().item;
        let before = session.project.to_json();
        let video = session.active_sequence().unwrap().video_tracks.clone();
        place(&mut session, item, filmcraft_time::Tick::ZERO).unwrap();
        let count = session.active_sequence().unwrap().audio_tracks.len();
        place(&mut session, item, filmcraft_time::Tick::ZERO).unwrap();
        assert_eq!(session.active_sequence().unwrap().audio_tracks.len(), count + 1);
        assert_eq!(session.active_sequence().unwrap().video_tracks, video);
        let placed = session.active_sequence().unwrap().find_item(session.state.selection[0]).unwrap().1;
        assert_eq!(placed.start, filmcraft_time::Tick::ZERO);
        session.execute("edit.undo", json!({})).unwrap();
        session.execute("edit.undo", json!({})).unwrap();
        assert_eq!(session.project.to_json(), before);
        assert!(place(&mut session, filmcraft_project::ItemId(u64::MAX), filmcraft_time::Tick::ZERO).is_err());
    }
    #[test]
    fn hostile_commands_leave_project_unchanged_and_do_not_expose_keys() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.soundpad.key = "private-token".into();
        assert!(!app.soundpad.inspect().to_string().contains("private-token"));
        let before = app.session.project.to_json();
        for (id, p) in [
            ("soundpad.source", json!({"source":42})),
            ("soundpad.source", json!({"source":"bad"})),
            ("soundpad.search", json!({"source":"myinstants","query":""})),
            ("soundpad.search", json!({"source":"openverse","query":"x".repeat(101)})),
            ("soundpad.search", json!({"source":"bad","query":"x"})),
            ("soundpad.search", json!({"query":"x\n"})),
            ("soundpad.search", json!({"query":"x","page":-1})),
            ("soundpad.import", json!({"index":0})),
            ("soundpad.preview", json!({"index":u64::MAX})),
        ] {
            assert!(command(&mut app, id, p).is_err());
        }
        assert_eq!(app.session.project.to_json(), before);
    }
}
