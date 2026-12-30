//! Source selection, persisted library choices, and search lifecycle.
use super::{FilmcraftApp, PanelKind, Sound, SoundPad, Source, Value, json, l};
use filmcraft_engine::settings::soundpad::{MAX_FAVORITES, MAX_FOLDERS};

pub(super) fn browseable(source: Source) -> bool {
    matches!(source, Source::Smotri | Source::Local | Source::Favorites)
}

pub(super) fn label(source: Source) -> &'static str {
    match source {
        Source::Smotri => "Smotri Sounds",
        Source::Openverse => "Openverse",
        Source::MyInstants => "MyInstants",
        Source::Local => l("Мои звуки", "My sounds"),
        Source::Favorites => l("Избранное", "Favorites"),
    }
}

pub(super) fn picker(app: &mut FilmcraftApp, ui: &mut egui::Ui, id: &str, current: Source) -> Option<Source> {
    let mut selected = current;
    let r = egui::ComboBox::from_id_salt(id).selected_text(egui::RichText::new(label(current)).size(12.5)).width(ui.available_width()).truncate().show_ui(
        ui,
        |ui| {
            for source in [Source::Smotri, Source::Openverse, Source::MyInstants, Source::Local, Source::Favorites] {
                let r = ui.selectable_value(&mut selected, source, label(source));
                app.auto.add_response(&format!("{id}.{}", json!(source).as_str().unwrap_or_default()), &r, label(source));
            }
        },
    );
    app.auto.add_response(id, &r.response, label(current));
    (current != selected).then_some(selected)
}

pub(super) fn settings(app: &mut FilmcraftApp, ui: &mut egui::Ui, values: &mut Value) {
    ui.label(l("Библиотека при открытии", "Start in"));
    if let Some(slot) = values.pointer_mut("/soundpad/source") {
        let current = serde_json::from_value(slot.clone()).unwrap_or_default();
        if let Some(next) = picker(app, ui, "settings.soundpad.source", current) {
            *slot = json!(next);
        }
    }
    ui.small(l(
        "Запросы Smotri Sounds отправляются на smotri.cc, запросы Openverse — в Openverse. В своих папках и избранном поиск работает на устройстве.",
        "Smotri Sounds searches go to smotri.cc and Openverse searches to Openverse. My sounds and favorites are searched on this device.",
    ));
    ui.separator();
    ui.strong(l("Мои звуки", "My sounds"));
    ui.small(l(
        "Поиск по папкам и подпапкам. Удаление папки из списка не затронет файлы.",
        "Search includes subfolders. Removing a folder from this list leaves its files intact.",
    ));
    let Some(folders) = values.pointer_mut("/soundpad/folders").and_then(Value::as_array_mut) else { return };
    let mut remove = None;
    for (index, folder) in folders.iter().take(MAX_FOLDERS).enumerate() {
        let Some(path) = folder.as_str() else { continue };
        ui.horizontal(|ui| {
            let r = ui.small_button(l("Убрать", "Remove"));
            app.auto.add_response(&format!("settings.soundpad.removeFolder.{index}"), &r, path);
            if r.clicked() {
                remove = Some(index);
            }
            ui.add(egui::Label::new(path).truncate()).on_hover_text(path);
        });
    }
    if let Some(index) = remove.filter(|&i| i < folders.len()) {
        folders.remove(index);
    }
    let add = l("Добавить папку…", "Add folder…");
    let r = ui.add_enabled(folders.len() < MAX_FOLDERS, egui::Button::new(add));
    app.auto.add_response("settings.soundpad.addFolder", &r, add);
    if r.clicked() {
        app.pick_ui(crate::native_dialogs::FileDialog::Folder { at: None }, move |app, paths| {
            let (Some(dir), Some(d)) = (paths.into_iter().next(), app.ui.settings.as_mut()) else { return };
            let Some(list) = d.values.pointer_mut("/soundpad/folders").and_then(Value::as_array_mut) else { return };
            if list.len() >= MAX_FOLDERS || list.iter().any(|p| p.as_str() == Some(&dir)) {
                d.message = l("Папка уже добавлена или достигнут предел в 32 папки", "Folder already added or limit of 32 reached").into();
                return;
            }
            list.push(Value::String(dir));
            d.message.clear();
        });
    }
}

impl SoundPad {
    pub(crate) fn with_library(prefs: &filmcraft_engine::settings::soundpad::SoundPadPrefs) -> Self {
        Self { source: prefs.source, folders: prefs.folders.clone(), ..Self::default() }
    }

    fn invalidate(&mut self) {
        self.stop_preview();
        self.results.clear();
        self.status.clear();
        self.page = 0;
        self.next = false;
        self.discard_results = self.busy;
        self.searched.clear();
        self.browsed = false;
    }
}

// Also covers preference changes by the control channel. A late worker completion
// cannot put a removed directory back on screen.
pub(super) fn sync(app: &mut FilmcraftApp) {
    let prefs = &app.session.prefs.soundpad;
    let pad = &mut app.soundpad;
    let switched = pad.source != prefs.source;
    if switched || (matches!(pad.source, Source::Local | Source::Favorites) && pad.folders != prefs.folders) {
        pad.invalidate();
        if switched {
            pad.category = None;
            pad.query.clear();
        }
        pad.source = prefs.source;
        pad.folders.clone_from(&prefs.folders);
    }
}

// Do not retain hundreds of full sound URLs and local paths on each toggle
// in the project command journal. soundpad.source/favorite are UI commands.
fn save(app: &mut FilmcraftApp, key: &str, value: Value) -> Result<(), String> {
    let previous = app.session.prefs.soundpad.clone();
    let mut next = app.session.prefs.clone();
    next.set(key, value)?;
    if let Err(e) = app.session.set_prefs(next) {
        app.session.prefs.soundpad = previous;
        return Err(format!("{}: {e}", l("Не удалось сохранить настройки SoundPad", "Cannot save SoundPad settings")));
    }
    Ok(())
}

fn select(app: &mut FilmcraftApp, source: Source) -> Result<(), String> {
    if app.soundpad.busy {
        return Err(l("Дождись завершения поиска", "Wait for the search to finish").into());
    }
    if source != app.soundpad.source {
        save(app, "soundpad.source", json!(source))?;
        sync(app);
    }
    Ok(())
}

pub(super) fn switch(app: &mut FilmcraftApp, params: &Value) -> Result<Value, String> {
    let source = serde_json::from_value(params["source"].clone()).map_err(|_| "Invalid sound source")?;
    select(app, source)?;
    app.show_panel(PanelKind::SoundPad);
    Ok(json!(source))
}

fn start(app: &mut FilmcraftApp, query: &str, page: u32, category: Option<&'static str>) -> Result<(), String> {
    let prefs = &app.session.prefs.soundpad;
    let pad = &mut app.soundpad;
    pad.browsed = true;
    // Encode only at the host boundary. Neither pagination nor Jarvis should re-apply a prefix.
    let wire = match (pad.source, category) {
        (Source::Smotri, Some(id)) => format!("#{id} {query}"),
        _ => query.to_owned(),
    };
    pad.host.as_mut().ok_or("SoundPad requires desktop app")?.search(pad.source, &wire, page, &prefs.folders, &prefs.favorites)?;
    pad.stop_preview();
    pad.next = false;
    pad.category = category;
    pad.query = query.into();
    pad.searched = query.into();
    pad.page = page;
    pad.busy = true;
    pad.results.clear();
    pad.status = l("Поиск…", "Searching…").into();
    Ok(())
}

pub(super) fn browse_on_show(app: &mut FilmcraftApp) {
    sync(app);
    let pad = &app.soundpad;
    if !pad.browsed
        && pad.results.is_empty()
        && !pad.busy
        && pad.host.is_some()
        && browseable(pad.source)
        && pad.query.trim().is_empty()
        && (pad.source != Source::Local || !pad.folders.is_empty())
        && let Err(e) = start(app, "", 1, None)
    {
        app.soundpad.status = e;
    }
}

pub(super) fn search(app: &mut FilmcraftApp, params: &Value) -> Result<Value, String> {
    let source = params.get("source").cloned().map(serde_json::from_value).transpose().map_err(|_| "Invalid sound source")?.unwrap_or(app.soundpad.source);
    let q = params["query"]
        .as_str()
        .filter(|s| s.len() <= 400 && s.chars().count() <= 100 && !s.chars().any(char::is_control))
        .map(str::trim)
        .filter(|s| browseable(source) || !s.is_empty())
        .ok_or(l("Проверьте запрос, максимум 100 символов", "Check the query, up to 100 characters"))?;
    let page = params.get("page").map(|v| v.as_u64().filter(|n| (1..=1000).contains(n))).unwrap_or(Some(1)).ok_or("invalid page")?;
    let switched = app.soundpad.source != source;
    let category = match params.get("category") {
        Some(value) => super::categories::parse(value)?,
        None if switched => None,
        None => app.soundpad.category,
    };
    if category.is_some() && source != Source::Smotri {
        return Err("Categories apply only to Smotri Sounds".into());
    }
    let reset = switched || category != app.soundpad.category;
    let draft = (!reset && params.get("page").is_some() && q == app.soundpad.searched).then(|| app.soundpad.query.clone());
    select(app, source)?;
    start(app, q, if reset { 1 } else { page as u32 }, category)?;
    if let Some(text) = draft {
        app.soundpad.query = text;
    }
    if !super::visible(app) {
        app.show_panel(PanelKind::SoundPad);
    }
    Ok(Value::Null)
}

pub(super) fn matches(a: &Sound, b: &Sound) -> bool {
    a.source == b.source && a.id == b.id
}

pub(super) fn favorite(app: &mut FilmcraftApp, sound: &Sound, params: &Value) -> Result<Value, String> {
    if !matches!(sound.source, Source::Local | Source::Smotri | Source::Openverse) {
        return Err(l("Звуки этого источника нельзя сохранять в избранное", "This source does not support favorites").into());
    }
    let mut favorites = app.session.prefs.soundpad.favorites.clone();
    let found = favorites.iter().position(|f| matches(f, sound));
    let on = params.get("enabled").map(|v| v.as_bool().ok_or("enabled must be boolean")).transpose()?.unwrap_or(found.is_none());
    if on == found.is_some() {
        return Ok(json!(on));
    }
    if let Some(index) = found {
        favorites.remove(index);
    } else {
        if favorites.len() >= MAX_FAVORITES {
            return Err(l("В избранном уже 500 звуков", "Favorites already contains 500 sounds").into());
        }
        favorites.insert(0, sound.clone());
    }
    save(app, "soundpad.favorites", json!(favorites))?;
    if app.soundpad.source == Source::Favorites {
        let last = app.soundpad.results.len() == 1 && !app.soundpad.next;
        let page = app.soundpad.page.saturating_sub(u32::from(last)).max(1);
        let q = app.soundpad.searched.clone();
        app.soundpad.invalidate();
        start(app, &q, page, None)?;
    }
    Ok(json!(on))
}
