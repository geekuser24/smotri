//! Vertical videos. Keep analysis, editorial selection, design and export independent:
//! changing a template must never restart recognition or change the source sequence.
use crate::{FilmcraftApp, native_dialogs::FileDialog};
use egui::{Color32, Rect, RichText, Ui, vec2};
use filmcraft_engine::shorts::Options;
use filmcraft_project::ItemId;
use filmcraft_time::Tick;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod analysis;
mod design;
mod export;
mod frame;
mod review;

pub use analysis::{analysis_params, start_analysis};
pub use review::{preview, tick};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct State {
    #[serde(skip)]
    pub key: String,
    pub page: String,
    pub scope: String,
    pub source: Option<ItemId>,
    pub duration: u32,
    pub limit: u32,
    pub analyst: String,
    pub model: String,
    pub speech: String,
    pub srt: String,
    pub options: Options,
    pub selected: BTreeSet<usize>,
    pub created: Vec<ItemId>,
    pub export_selected: BTreeSet<ItemId>,
    pub folder: String,
    pub message: String,
    pub preview_source: Option<ItemId>,
    pub preview_end: Option<Tick>,
    pub preview_index: Option<usize>,
    pub top: u32,
    pub edit_index: Option<usize>,
    pub edit_parts: Vec<(i64, i64)>,
    pub template_name: String,
    #[serde(skip)]
    preview_queue: VecDeque<(Tick, Tick)>,
    #[serde(skip)]
    preview_loop: Option<bool>,
    #[serde(skip)]
    templates: Option<BTreeMap<String, Options>>,
    #[serde(skip)]
    confirm_delete: Option<String>,
    #[serde(skip)]
    current_job: Option<u64>,
    #[serde(skip)]
    sample: Option<(String, egui::TextureHandle)>,
    #[serde(skip)]
    sample_story: usize,
    #[serde(skip)]
    sample_part: usize,
}

impl State {
    /// Control edits change user choices only. Retain the credential draft,
    /// transport and active job which are deliberately not exposed via JSON.
    pub(crate) fn update_controls(&mut self, mut next: Self) -> Result<(), String> {
        next.options.validate().map_err(|e| e.to_string())?;
        if !matches!(next.scope.as_str(), "selection" | "active" | "sequence")
            || !matches!(next.page.as_str(), "analysis" | "review" | "design" | "export")
            || next.edit_parts.len() > 6
            || next.edit_parts.iter().any(|(a, b)| *a < 0 || b <= a)
            || !matches!(next.duration, 30 | 60 | 90)
            || !(1..=12).contains(&next.limit)
            || next.selected.len() > 20
        {
            return Err("Invalid vertical video controls".into());
        }
        next.key = std::mem::take(&mut self.key);
        next.current_job = self.current_job;
        next.sample_part = self.sample_part;
        next.sample_story = self.sample_story;
        next.preview_loop = self.preview_loop;
        next.preview_queue = std::mem::take(&mut self.preview_queue);
        next.preview_source = self.preview_source;
        next.preview_end = self.preview_end;
        next.preview_index = self.preview_index;
        *self = next;
        Ok(())
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            key: String::new(),
            page: "analysis".into(),
            scope: "active".into(),
            source: None,
            duration: 60,
            limit: 12,
            analyst: "local".into(),
            model: String::new(),
            speech: "auto".into(),
            srt: String::new(),
            options: Options::default(),
            selected: BTreeSet::new(),
            created: Vec::new(),
            export_selected: BTreeSet::new(),
            folder: String::new(),
            message: String::new(),
            preview_source: None,
            preview_end: None,
            preview_index: None,
            top: 3,
            edit_index: None,
            edit_parts: Vec::new(),
            template_name: String::new(),
            preview_queue: VecDeque::new(),
            preview_loop: None,
            templates: None,
            confirm_delete: None,
            current_job: None,
            sample: None,
            sample_story: 0,
            sample_part: 0,
        }
    }
}

fn l(ru: &'static str, en: &'static str) -> &'static str {
    if crate::i18n::current() == crate::i18n::Language::Ru { ru } else { en }
}

fn button(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, text: &str, on: bool) -> bool {
    let r = ui.add_enabled(on, egui::Button::new(text));
    app.auto.add_response(id, &r, text);
    r.clicked()
}

fn primary(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, text: &str, on: bool) -> bool {
    let widget = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
        .fill(app.tokens.accent)
        .min_size(vec2(ui.available_width().max(1.), 29.))
        .truncate();
    let r = ui.add_enabled(on, widget);
    app.auto.add_response(id, &r, text);
    r.on_hover_text(text).clicked()
}

fn check(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, value: &mut bool, label: &str) {
    let r = ui.checkbox(value, label);
    app.auto.add_response(id, &r, label);
}

fn combo(ui: &Ui, id: &str, text: &str) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(id).selected_text(text).width(ui.available_width().max(1.)).truncate()
}

fn choice(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, value: &mut String, choices: &[(&str, &str)]) {
    let selected = choices.iter().find(|(v, _)| *v == value).map(|(_, t)| *t).unwrap_or("—");
    let r = combo(ui, id, selected).show_ui(ui, |ui| {
        for &(v, t) in choices {
            let r = ui.selectable_value(value, v.to_owned(), t);
            app.auto.add_response(&format!("{id}.{v}"), &r, t);
        }
    });
    app.auto.add_response(id, &r.response, selected);
}

fn card(tokens: crate::theme::Tokens, selected: bool) -> egui::Frame {
    egui::Frame::new()
        .inner_margin(9)
        .corner_radius(6)
        .fill(if selected { tokens.row_selected } else { tokens.control_surface })
        .stroke(egui::Stroke::new(1., if selected { tokens.focus } else { tokens.field_border }))
}

fn clock(ms: i64) -> String {
    let secs = ms.max(0) / 1000;
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60) } else { format!("{:02}:{:02}", secs / 60, secs % 60) }
}

fn rows(status: &Value) -> &[Value] {
    status["proposals"].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn count(d: &State) -> usize {
    d.selected.len().saturating_mul(d.options.layouts.len().max(1)).saturating_mul(d.options.versions as usize)
}

fn busy(status: &Value) -> bool {
    status["finished"] == false
}

pub fn settings(app: &mut FilmcraftApp, ui: &mut Ui) {
    ui.heading(l("Вертикальные видео", "Vertical Videos"));
    ui.label(l(
        "Локальная оценка работает без ключа. Для Ollama нужна установленная модель. Облачные сервисы могут взимать плату.",
        "Local scoring needs no key. Install a model to use Ollama. Cloud services may charge for use.",
    ));
    ui.small(l(
        "Выбрать сервис и скачать TinyASR или Whisper можно в разделе «Анализ медиа и расшифровка».",
        "Choose a speech service or download TinyASR or Whisper in Media Analysis & Transcription.",
    ));
    ui.separator();
    ui.strong(l("Общие ключи с Jarvis", "API keys shared with Jarvis"));
    ui.label(if app.session.shorts_analyst.as_ref().is_some_and(|a| a.configured()) {
        l("OpenAI · ключ сохранён", "OpenAI · key configured")
    } else {
        l("OpenAI · нет ключа", "OpenAI · no key")
    });
    let r = ui.add_enabled(
        !app.jarvis.active,
        egui::TextEdit::singleline(&mut app.shorts.key).char_limit(512).password(true).hint_text("OpenAI API key").desired_width(420.),
    );
    app.auto.add_response("shorts.apiKey", &r, "OpenAI API key");
    crate::jarvis::shared_interpreter_keys_ui(app, ui);
    ui.separator();
    ui.label(l("ElevenLabs · распознавание речи", "ElevenLabs · speech recognition"));
    crate::jarvis::shared_key_ui(app, ui);
    ui.small(l(
        "Оценка помогает отобрать сюжеты. Число просмотров и уникальность вариантов не гарантированы.",
        "Scores help you choose stories. Views and uniqueness are not guaranteed.",
    ));
}

pub fn apply_key(app: &mut FilmcraftApp) -> Result<(), String> {
    if !app.shorts.key.trim().is_empty() {
        app.session.shorts_analyst.as_ref().ok_or("OpenAI requires desktop app")?.save_key(app.shorts.key.trim())?;
        app.shorts.key.clear();
    }
    Ok(())
}

#[derive(Default)]
enum Action {
    #[default]
    None,
    Srt,
    Folder,
    Settings(&'static str),
    Analyze,
    Back,
    Review,
    Design,
    Create,
    Export,
}

fn navigate(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State) {
    let tabs = [("analysis", l("Поиск", "Find")), ("review", l("Отбор", "Review")), ("design", l("Стиль", "Style")), ("export", "MP4")];
    let wide = ui.available_width() >= 295.;
    let narrow = ui.available_width() < 220.;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        let w = ((ui.available_width() - 9.) / 4.).max(1.);
        for (i, (page, title)) in tabs.into_iter().enumerate() {
            let num = i + 1;
            let selected = d.page == page;
            let text = if wide {
                format!("{num}  {title}")
            } else if narrow && !selected {
                num.to_string()
            } else {
                title.into()
            };
            let r = ui.add_sized([w, 25.], egui::Button::new(text).selected(selected).truncate());
            app.auto.add_response(&format!("shorts.page.{page}"), &r, title);
            if page == "design" {
                app.auto.add_response("shorts.options", &r, title);
            }
            if r.on_hover_text(title).clicked() {
                d.page = page.to_owned();
                d.message.clear();
                d.confirm_delete = None;
            }
        }
    });
}

fn footer(app: &mut FilmcraftApp, ui: &mut Ui, d: &State, status: &Value, action: &mut Action) {
    let valid = status["valid"] == true && !busy(status);
    match d.page.as_str() {
        "review" if rows(status).is_empty() || !valid => {
            if primary(app, ui, "shorts.toAnalysis", l("К поиску", "Go to search"), true) {
                *action = Action::Back;
            }
        }
        "review" => {
            let label = format!("{}  ·  {}", l("Оформить выбранные", "Style selected"), d.selected.len());
            if primary(app, ui, "shorts.toDesign", &label, !d.selected.is_empty() && d.edit_index.is_none()) {
                *action = Action::Design;
            }
        }
        "design" => {
            let total = count(d);
            let title = format!("{}  ·  {total} / 40", l("Создать секвенции", "Create sequences"));
            if primary(app, ui, "shorts.create", &title, valid && d.edit_index.is_none() && (1..=40).contains(&total) && d.options.validate().is_ok()) {
                *action = Action::Create;
            }
        }
        "export" => {
            let title = format!("{} MP4  ·  {}", l("Экспорт", "Export"), d.export_selected.len());
            if primary(app, ui, "shorts.export", &title, (1..=40).contains(&d.export_selected.len()) && !d.folder.trim().is_empty()) {
                *action = Action::Export;
            }
        }
        _ => {
            if busy(status) {
                if primary(app, ui, "shorts.toProgress", l("Показать ход анализа", "View analysis progress"), true) {
                    *action = Action::Review;
                }
            } else if primary(app, ui, "shorts.analyze", l("Найти лучшие моменты", "Find highlights"), analysis::ready(app, d)) {
                *action = Action::Analyze;
            }
        }
    }
}

pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    if !rect.is_finite() {
        return;
    }
    let rect = rect.shrink(7.);
    if !rect.is_positive() {
        return;
    }
    let mut d = std::mem::take(&mut app.shorts);
    let status = match app.session.execute("shorts.status", json!({})) {
        Ok(s) => s,
        Err(e) => {
            d.message = e.to_string();
            Value::Null
        }
    };
    if status["job"].as_u64() != d.current_job {
        d.current_job = status["job"].as_u64();
        d.edit_index = None;
        d.edit_parts.clear();
        d.selected.clear();
        d.sample_part = 0;
    }
    let n = rows(&status).len();
    d.selected.retain(|i| *i < n);
    d.created = app.session.project.sequences().filter(|s| s.metadata.contains_key("SmotriShort")).map(|s| s.id).collect();
    d.export_selected.retain(|id| app.session.project.item(*id).is_some_and(|s| s.metadata.contains_key("SmotriShort")));
    let mut action = Action::None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt("shorts"), |ui| {
        ui.shrink_clip_rect(rect);
        ui.set_width(rect.width());
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().item_spacing = vec2(6., 6.);
        ui.spacing_mut().interact_size.y = 22.;
        if rect.height() >= 120. {
            navigate(app, ui, &mut d);
        }
        let sticky = rect.height() >= 120.;
        let body = (ui.available_height() - if sticky { 36. } else { 0. }).max(1.);
        egui::ScrollArea::vertical().id_salt(("shorts.panel", d.page.clone())).auto_shrink([false, false]).max_height(body).show(ui, |ui| {
            if !sticky {
                navigate(app, ui, &mut d);
            }
            if !d.message.is_empty() {
                ui.label(RichText::new(crate::i18n::t(&d.message)).color(app.tokens.text));
            }
            if busy(&status) {
                analysis::progress(app, ui, &mut d, &status);
            }
            if matches!(d.page.as_str(), "analysis" | "review")
                && let Some(e) = status["error"].as_str()
            {
                ui.colored_label(ui.visuals().error_fg_color, crate::i18n::t(e));
            }
            match d.page.as_str() {
                "review" => review::show(app, ui, &mut d, &status),
                "design" => design::show(app, ui, &mut d, &status),
                "export" => export::show(app, ui, &mut d, &status, &mut action),
                _ => {
                    ui.add_enabled_ui(!busy(&status), |ui| analysis::show(app, ui, &mut d, &mut action));
                }
            }
            if !sticky {
                footer(app, ui, &d, &status, &mut action);
            }
        });
        if sticky {
            // A wrapped slider or very long source name may widen the scroll
            // contents. Anchor the action to the dock itself, independently.
            let bar = Rect::from_min_size(egui::pos2(rect.left(), rect.bottom() - 30.), vec2(rect.width(), 30.));
            ui.scope_builder(egui::UiBuilder::new().id_salt("shorts.footer").max_rect(bar), |ui| {
                ui.set_width(bar.width());
                footer(app, ui, &d, &status, &mut action);
            });
        }
    });
    if let Err(e) = dispatch(app, &mut d, &action) {
        app.ui.status = e.clone();
        d.message = e;
    }
    app.shorts = d;
    match action {
        Action::Folder => app.pick_ui(FileDialog::Folder { at: None }, |app, paths| {
            if let Some(path) = paths.into_iter().next() {
                app.shorts.folder = path;
            }
        }),
        Action::Srt => app.pick_ui(FileDialog::open_file("SubRip", &["srt"]), |app, paths| {
            if let Some(path) = paths.into_iter().next() {
                app.shorts.srt = path;
                app.shorts.speech = "auto".into();
            }
        }),
        Action::Settings(page) => {
            if let Err(e) = crate::panels::settings::open(app, page) {
                app.shorts.message = e;
            }
        }
        _ => {}
    }
}

fn dispatch(app: &mut FilmcraftApp, d: &mut State, action: &Action) -> Result<(), String> {
    match action {
        Action::Analyze => {
            start_analysis(app, d)?;
        }
        Action::Back => d.page = "analysis".into(),
        Action::Review => d.page = "review".into(),
        Action::Design => {
            d.page = "design".into();
            d.message.clear();
        }
        Action::Create => {
            d.options.validate().map_err(|e| e.to_string())?;
            let v = app.session.execute("shorts.create", json!({"selected":d.selected,"options":d.options})).map_err(|e| e.to_string())?;
            d.export_selected = v["sequences"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(ItemId).collect();
            d.page = "export".into();
            d.message = format!(
                "{}  ·  {}  ·  {}",
                l("Создано", "Created"),
                d.export_selected.len(),
                l("Папка Shorts. Отмена через Cmd/Ctrl+Z.", "Shorts bin. Undo with Cmd/Ctrl+Z.")
            );
        }
        Action::Export => {
            app.session.execute("shorts.export", json!({"sequences":d.export_selected,"folder":d.folder})).map_err(|e| e.to_string())?;
            d.message = l("Экспорт запущен. Прогресс виден в очереди.", "Export started. Follow progress in the queue.").into();
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn demo() -> FilmcraftApp {
        let mut s = filmcraft_engine::Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        FilmcraftApp::new(s)
    }

    #[test]
    fn drafts_never_serialize_api_keys_and_pin_source_explicitly() {
        let app = demo();
        let other = ItemId(8888);
        let mut d = State { key: "fake-secret".into(), source: Some(other), srt: "test.srt".into(), ..Default::default() };
        let value = serde_json::to_value(&d).unwrap();
        assert!(!value.to_string().contains("fake-secret"));
        assert_eq!(analysis_params(&app, &d)["sequence"], json!(app.session.state.active_sequence));
        d.scope = "sequence".into();
        assert_eq!(analysis_params(&app, &d)["sequence"], json!(other));
        d.scope = "selection".into();
        d.speech = "visual".into();
        let p = analysis_params(&app, &d);
        assert!(p.get("srt").is_none());
        assert_eq!(p["scope"], "selection");
        assert_eq!(p["sequence"], json!(app.session.state.active_sequence));
        assert_eq!(p["analyst"], "local");
        let restored: State = serde_json::from_value(value).unwrap();
        assert!(restored.key.is_empty());
    }
    #[test]
    fn preview_jumps_back_after_end_and_restores_loop() {
        let mut app = demo();
        app.playback.looping = true;
        let end = app.session.active_sequence().unwrap().duration().to_units_floor(1000);
        let s = json!({"source":app.session.state.active_sequence,"valid":true,"proposals":[{"parts":[{"startMs":end-500,"endMs":end},{"startMs":0,"endMs":500}]}]});
        let mut d = State::default();
        preview(&mut app, &mut d, &s, 0).unwrap();
        app.shorts = d;
        assert!(!app.playback.looping);
        app.session.set_playhead(app.playback.stop_at.unwrap());
        app.stop();
        tick(&mut app);
        assert_eq!(app.session.playhead(), Tick::ZERO);
        assert!(app.playback.playing);
        app.stop();
        tick(&mut app);
        assert!(app.playback.looping);
        assert!(app.shorts.preview_end.is_none());
    }
    #[test]
    fn dock_and_wide_design_retain_primary_actions() {
        let mut app = demo();
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &app.tokens);
        app.shorts.options.layout = "cameraTop".into();
        app.shorts.templates = Some(BTreeMap::new());
        for width in [245., 740.] {
            for (page, id) in [("analysis", "shorts.analyze"), ("design", "shorts.create"), ("export", "shorts.export")] {
                app.shorts.page = page.into();
                app.auto.elements.clear();
                let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 420.));
                ctx.run_ui(egui::RawInput::default(), |ui| show(&mut app, ui, rect)).textures_delta.clear();
                let action = app.auto.elements.iter().find(|e| e.id == id).unwrap();
                let [x, y, w, h] = action.rect;
                assert!(x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= width + 1. && y + h <= 421., "{page}: {width} {:?}", action.rect);
            }
        }
    }
}
