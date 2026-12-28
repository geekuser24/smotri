//! The timeline menu and Jarvis share this draft. Only OK starts a job.
//! The little player renders a two-shot example on a disposable project.
use crate::{
    FilmcraftApp,
    frames::{FrameKey, Target},
    theme::Tokens,
};
use egui::{Align, Align2, Color32, Frame, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use filmcraft_engine::voice_auto_edit::{self as edit, Options};
use filmcraft_project::{ClipId, ItemId, Project, TrackItem};
use filmcraft_time::Tick;
use serde_json::{Value, json};
use std::sync::Arc;
use web_time::{Duration, Instant};

struct Music {
    id: ClipId,
    title: String,
    begin: Tick,
    end: Tick,
    include: bool,
}

pub(crate) struct Draft {
    original: Arc<Project>,
    sequence: ItemId,
    selection: Vec<ClipId>,
    videos: Vec<TrackItem>,
    music: Vec<Music>,
    opt: Options,
    focus: usize,
    player: Player,
    error: String,
}

impl Draft {
    fn valid(&self, app: &FilmcraftApp) -> bool {
        Arc::ptr_eq(&self.original, &app.session.project)
            && app.session.state.active_sequence == Some(self.sequence)
            && app.session.state.selection == self.selection
    }
    fn length(&self) -> Tick {
        let included = || self.music.iter().filter(|m| m.include);
        let first = included().map(|m| m.begin).min().unwrap_or(Tick::ZERO);
        included().map(|m| m.end).max().unwrap_or(first) - first
    }
    fn params(&self) -> Value {
        let mut p = json!(self.opt);
        p["audioClips"] = json!(self.music.iter().filter(|m| m.include).map(|m| m.id.0).collect::<Vec<_>>());
        p
    }
    fn validate(&self) -> Result<(), String> {
        if self.music.iter().all(|m| !m.include) {
            return Err(tl!("Select audio for EDIT").to_owned());
        }
        if !(Tick::from_units(2, 1)..=Tick::from_units(180, 1)).contains(&self.length()) {
            return Err(tl!("Choose 2–180 seconds of audio").to_owned());
        }
        Ok(())
    }
}

pub(crate) fn inspect(app: &FilmcraftApp) -> Value {
    let Some(d) = &app.beat_edit else { return Value::Null };
    json!({"sequence":d.sequence.0,"clips":d.videos.iter().map(|c|c.id.0).collect::<Vec<_>>(),
        "focus":d.videos.get(d.focus).map(|c|c.id.0),"options":d.params(),"duration":d.length().0,
        "error":d.error,"previewFrame":d.player.shown.map(|k|k.frame)})
}

pub(crate) fn command(app: &mut FilmcraftApp, id: &str, params: Value) -> Result<Value, String> {
    if !params.as_object().is_some_and(|p| p.is_empty()) {
        return Err("EDIT: expected an empty object".into());
    }
    match id {
        "beatEdit.inspect" => return Ok(inspect(app)),
        "beatEdit.cancel" => {
            app.beat_edit = None;
            return Ok(Value::Null);
        }
        "beatEdit.apply" => {
            let d = app.beat_edit.as_ref().ok_or_else(|| tl!("Open EDIT first").to_owned())?;
            if !d.valid(app) {
                return Err(tl!("Selection changed. Reopen EDIT.").to_owned());
            }
            d.validate()?;
            let result = app.session.execute("voice.autoEdit", d.params()).map_err(|e| e.to_string())?;
            app.beat_edit = None;
            return Ok(result);
        }
        "beatEdit.open" => {}
        _ => return Err("Unknown EDIT command".into()),
    }
    if app.beat_edit.is_some() {
        return Ok(inspect(app));
    }
    if app.dialog.is_some() || app.ui.clip_dialog.is_some() || app.ui.sync_dialog.is_some() || app.native_dialog.is_some() {
        return Err(tl!("Close the dialog before opening EDIT").to_owned());
    }
    if !app.session.voice_auto_edits.is_empty() {
        return Err(tl!("EDIT is already analyzing audio").into());
    }
    let selection = edit::selection(&app.session, None).map_err(|e| e.to_string())?;
    let q = app.session.active_sequence().ok_or_else(|| tl!("No sequence").to_owned())?;
    let sequence = app.session.state.active_sequence.ok_or_else(|| tl!("No sequence").to_owned())?;
    let mut music = Vec::new();
    for id in selection.audio {
        let (track, c) = q.find_item(id).ok_or_else(|| tl!("Selection changed. Reopen EDIT.").to_owned())?;
        let number = q.audio_tracks.iter().position(|t| t.id == track).map_or(1, |i| i + 1);
        music.push(Music { id, title: format!("A{number}   {}", c.name.chars().take(180).collect::<String>()), begin: c.start, end: c.end(), include: true });
    }
    app.stop();
    app.stop_source();
    app.beat_edit = Some(Draft {
        original: app.session.project.clone(),
        sequence,
        selection: app.session.state.selection.clone(),
        videos: selection.videos,
        music,
        opt: Options::default(),
        focus: 0,
        player: Default::default(),
        error: String::new(),
    });
    Ok(inspect(app))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Slow,
    Fast,
    Flash,
    Glow,
    Shake,
    Zoom,
    Pan,
    Dissolve,
    Whip,
    Push,
}
const LOOKS: [Look; 10] = [Look::Slow, Look::Fast, Look::Flash, Look::Glow, Look::Shake, Look::Zoom, Look::Pan, Look::Dissolve, Look::Whip, Look::Push];
impl Look {
    fn field(self, o: &mut Options) -> (&'static str, &'static str, &mut bool) {
        match self {
            Self::Slow => ("slow", tl!("Slow motion"), &mut o.slow),
            Self::Fast => ("fast", tl!("Speed up"), &mut o.fast),
            Self::Flash => ("flash", tl!("Flash"), &mut o.flash),
            Self::Glow => ("glow", tl!("Glow"), &mut o.glow),
            Self::Shake => ("shake", tl!("Camera shake"), &mut o.shake),
            Self::Zoom => ("zoom", tl!("Punch zoom"), &mut o.zoom),
            Self::Pan => ("pan", tl!("Pan across"), &mut o.pan),
            Self::Dissolve => ("dissolve", tl!("Dissolve"), &mut o.dissolve),
            Self::Whip => ("whip", tl!("Whip pan"), &mut o.whip),
            Self::Push => ("push", tl!("Push"), &mut o.push),
        }
    }
    fn solo(self, mut opt: Options) -> Options {
        for effect in LOOKS {
            *effect.field(&mut opt).2 = effect == self;
        }
        opt
    }
}

fn randomize(opt: &mut Options) {
    // Vary the palette, shot offsets and directions, leaving rhythm and audio alone.
    let mut x = opt.seed.wrapping_add(0x9e37_79b9);
    if x == 0 {
        x = 1;
    }
    opt.seed = x;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    for effect in LOOKS {
        *effect.field(opt).2 = next() & 1 == 1;
    }
    if !opt.slow && !opt.fast && !opt.flash && !opt.glow && !opt.shake && !opt.zoom && !opt.pan {
        opt.zoom = true;
    }
    if !opt.dissolve && !opt.whip && !opt.push {
        opt.dissolve = true;
    }
}

#[derive(Default)]
struct Player {
    example: Option<(Arc<Project>, ItemId, Tick)>,
    config: Option<(usize, Options)>,
    revision: u64,
    shown: Option<FrameKey>,
    next: Tick,
    last: Option<Instant>,
    paused: bool,
    hover: Option<(Look, Instant)>,
    error: String,
}

impl Player {
    fn sample(&mut self, app: &mut FilmcraftApp, ui: &Ui, d: &Draft, area: Rect, look: Option<Look>) {
        let now = Instant::now();
        if self.hover.map(|h| h.0) != look {
            self.hover = look.map(|l| (l, now));
        }
        let solo = self.hover.filter(|(_, t)| t.elapsed() >= Duration::from_millis(170)).map(|h| h.0);
        if solo != look {
            ui.ctx().request_repaint_after(Duration::from_millis(180));
        }
        let mut options = solo.map_or(d.opt, |effect| effect.solo(d.opt));
        // Rhythm doesn't affect a sample. Avoid rebuilding while dragging its sliders.
        options.threshold_db = 0;
        options.gap_ms = 330;
        options.kicks = false;
        options.hats = false;
        options.peaks = false;
        if self.config != Some((d.focus, options)) {
            if ui.ctx().input(|i| i.pointer.any_down()) {
                self.paint(app, ui, area);
                return;
            }
            self.config = Some((d.focus, options));
            self.next = Tick::ZERO;
            self.last = None;
            self.shown = None;
            self.error.clear();
            let pair = d.videos.iter().cycle().skip(d.focus).take(2).cloned().collect::<Vec<_>>();
            self.example = match edit::example(&d.original, d.sequence, &pair, &options) {
                Ok(result) => Some(result),
                Err(e) => {
                    self.error = e.to_string();
                    None
                }
            };
            // Unique across dialog reopenings, independent of the timeline revision.
            let salt = egui::Id::new("beat-edit-revision");
            self.revision = ui.ctx().data_mut(|m| {
                let r = m.get_temp::<u64>(salt).unwrap_or_default().wrapping_add(1);
                m.insert_temp(salt, r);
                r
            });
        }
        let Some((project, id, duration)) = &self.example else {
            ui.painter().text(area.center(), Align2::CENTER_CENTER, tl!("Preview unavailable"), Tokens::semibold(12.), Color32::WHITE);
            return;
        };
        let Some(seq) = project.sequence(*id) else { return };
        let rate = seq.frame_rate();
        let scale = (416. / seq.settings.width.max(seq.settings.height).max(1) as f32).min(1.);
        let key = FrameKey { target: Target::BeatExample(*id), frame: rate.frame_at(self.next), size: 416, revision: self.revision, draft: false };
        let ctx = ui.ctx();
        let stride = rate.frame_at(rate.snap_nearest(Tick::from_units(1, 15))).max(1);
        let interval = Duration::from_secs_f64(rate.tick_of(stride).seconds().clamp(0.01, 1.));
        if let Some(frame) = app.frames.get(&key) {
            if self.shown.is_none() || (!self.paused && self.last.is_none_or(|t| t.elapsed() >= interval)) {
                app.texture_for(ctx, "beat-edit-example", key, &frame);
                self.shown = Some(key);
                self.last = Some(now);
                self.next = rate.tick_of(key.frame.saturating_add(stride));
                if self.next >= *duration {
                    self.next = Tick::ZERO;
                }
            }
        } else if !self.paused || self.shown.is_none() {
            app.frames.request(key, rate.tick_of(key.frame), scale, project, 50);
        }
        if !self.paused || self.shown.is_none() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        self.paint(app, ui, area);
        if let Some(effect) = solo {
            let name = effect.field(&mut options).1;
            ui.painter().text(area.left_bottom() + vec2(8., -7.), Align2::LEFT_BOTTOM, name, Tokens::semibold(13.), Color32::WHITE);
        }
    }
    fn paint(&self, app: &FilmcraftApp, ui: &Ui, r: Rect) {
        if self.shown.is_some()
            && let Some((id, size)) = app.texture_existing("beat-edit-example")
        {
            image(ui, r, id, size);
        }
    }
}

fn image(ui: &Ui, r: Rect, tex: egui::TextureId, size: egui::Vec2) {
    let fit = super::monitor::fit(r, size.x.max(1.), size.y.max(1.));
    ui.painter().image(tex, fit, Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)), Color32::WHITE);
}

fn clips(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut Draft, width: f32) -> Option<(ItemId, Tick)> {
    let mut scrub = None;
    let columns = d.videos.len().clamp(3, 4) as f32;
    let card = ((width - 7. * (columns - 1.)) / columns).max(64.);
    let height = card * 9. / 16.;
    egui::ScrollArea::horizontal().id_salt("beat-strip").max_width(width).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 7.;
        ui.horizontal(|ui| {
            for (i, c) in d.videos.iter().enumerate() {
                let (cell, r) = ui.allocate_exact_size(vec2(card, height + 23.), Sense::click());
                if !ui.is_rect_visible(cell) {
                    continue;
                }
                let rect = Rect::from_min_size(cell.min, vec2(card, height));
                let title = c.name.chars().take(160).collect::<String>();
                app.auto.add_response(&format!("beatEdit.clip.{}", c.id.0), &r, &title);
                let r = r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(&title);
                if r.clicked() {
                    d.focus = i;
                }
                let mut fraction = 0.28;
                if r.hovered()
                    && let Some(p) = ui.ctx().pointer_hover_pos()
                {
                    fraction = ((p.x - rect.left()) / card).clamp(0., 1.);
                }
                let rel = c.duration.mul_ratio((fraction * 1000.).round() as i64, 1000).min(c.duration - Tick(1));
                let time = c.source_time_at(c.start + rel);
                ui.painter().rect_filled(rect, 4., Color32::BLACK);
                if let Some((tex, size)) = app.thumbnail(ui.ctx(), c.item, time, 160) {
                    image(ui, rect, tex, size);
                }
                if r.hovered() {
                    scrub = Some((c.item, time));
                    let x = rect.left() + fraction * rect.width();
                    ui.painter().vline(x, rect.y_range(), Stroke::new(1.5, Color32::WHITE));
                }
                if d.focus == i || r.hovered() {
                    ui.painter().rect_stroke(rect, 3., Stroke::new(2., app.tokens.accent), StrokeKind::Inside);
                }
                let font = egui::FontId::proportional(11.5);
                let mut job = egui::text::LayoutJob::simple_singleline(title, font, app.tokens.text_dim);
                job.wrap = egui::text::TextWrapping::truncate_at_width(card);
                let g = ui.painter().layout_job(job);
                ui.painter().with_clip_rect(cell.intersect(ui.clip_rect())).galley(cell.left_bottom() - vec2(0., 19.), g, app.tokens.text_dim);
            }
        });
    });
    scrub
}

fn heading(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).font(Tokens::semibold(14.)));
}

fn sources(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut Draft, hover: Option<Look>) {
    let width = ui.available_width();
    ui.horizontal(|ui| {
        heading(ui, tl!("Effect preview"));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if d.player.paused { tl!("Play") } else { tl!("Pause") };
            let r = ui.small_button(label);
            app.auto.add_response("beatEdit.play", &r, label);
            if r.clicked() {
                d.player.paused = !d.player.paused;
            }
        });
    });
    let (screen, _) = ui.allocate_exact_size(vec2(width, width * 9. / 16.), Sense::hover());
    app.auto.add("beatEdit.preview", screen, tl!("Effect preview"));
    ui.painter().rect_filled(screen, 5., Color32::BLACK);
    ui.add_space(6.);
    heading(ui, &format!("{}  ·  {}", tl!("Selected clips"), d.videos.len()));
    let scrub = clips(app, ui, d, width);
    if let Some((item, time)) = scrub {
        if let Some((tex, size)) = app.thumbnail(ui.ctx(), item, time, 320).or_else(|| app.thumbnail(ui.ctx(), item, time, 160)) {
            image(ui, screen, tex, size);
        } else {
            d.player.paint(app, ui, screen);
        }
    } else {
        let mut player = std::mem::take(&mut d.player);
        player.sample(app, ui, d, screen, hover);
        d.player = player;
    }
    ui.add_space(4.);
    ui.small(tl!("Hover over a clip to scrub or an effect to preview it."));
    ui.add_space(5.);
    heading(ui, &format!("{}  ·  {:.1} {}", tl!("Music"), d.length().seconds(), tl!("sec")));
    egui::ScrollArea::vertical().id_salt("beat-music").max_height(68.).show(ui, |ui| {
        for music in &mut d.music {
            let r = ui.add(egui::Checkbox::new(&mut music.include, &music.title));
            app.auto.add_response(&format!("beatEdit.audio.{}", music.id.0), &r, &music.title);
        }
    });
}

fn palette(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut Draft) -> Option<Look> {
    let mut hover = None;
    let opt = &mut d.opt;
    ui.spacing_mut().item_spacing.y = 6.;
    heading(ui, tl!("Cut on"));
    ui.horizontal_wrapped(|ui| {
        let auto = !opt.kicks && !opt.hats && !opt.peaks;
        let r = ui.selectable_label(auto, tl!("Auto rhythm"));
        app.auto.add_response("beatEdit.auto", &r, tl!("Auto rhythm"));
        if r.clicked() {
            opt.kicks = false;
            opt.hats = false;
            opt.peaks = false;
        }
        for (k, name, flag) in
            [("kicks", tl!("Kicks"), &mut opt.kicks), ("hats", tl!("Hi-hats"), &mut opt.hats), ("peaks", tl!("Volume peaks"), &mut opt.peaks)]
        {
            let r = ui.checkbox(flag, name);
            app.auto.add_response(&format!("beatEdit.{k}"), &r, name);
        }
    });
    let slider_width = (ui.available_width() - 83.).max(60.);
    ui.spacing_mut().slider_width = slider_width;
    ui.label(tl!("Loudness threshold"));
    let r = ui.add(egui::Slider::new(&mut opt.threshold_db, -60..=0).suffix(" dBFS"));
    app.auto.add_response("beatEdit.thresholdDb", &r, tl!("Loudness threshold"));
    ui.label(tl!("Minimum time between cuts"));
    let r = ui.add(egui::Slider::new(&mut opt.gap_ms, 100..=2000).step_by(10.).suffix(format!(" {}", tl!("ms"))));
    app.auto.add_response("beatEdit.gapMs", &r, tl!("Minimum time between cuts"));
    ui.separator();
    for (group, name, looks) in [("effects", tl!("Effects"), &LOOKS[..7]), ("transitions", tl!("Transitions"), &LOOKS[7..])] {
        ui.horizontal(|ui| {
            heading(ui, name);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let all = looks.iter().all(|l| *l.field(opt).2);
                let label = if all { tl!("Disable all") } else { tl!("Enable all") };
                let r = ui.small_button(label);
                app.auto.add_response(&format!("beatEdit.{group}"), &r, label);
                if r.clicked() {
                    for l in looks {
                        *l.field(opt).2 = !all;
                    }
                }
            });
        });
        let columns = if ui.available_width() >= 265. { 2 } else { 1 };
        egui::Grid::new(("edit-grid", group))
            .num_columns(columns)
            .min_col_width((ui.available_width() / columns as f32 - 8.).max(50.))
            .spacing(vec2(8., 6.))
            .show(ui, |ui| {
                for (i, &l) in looks.iter().enumerate() {
                    let (key, label, v) = l.field(opt);
                    let r = ui.checkbox(v, label);
                    app.auto.add_response(&format!("beatEdit.{key}"), &r, label);
                    if r.hovered() {
                        hover = Some(l);
                    }
                    if (i + 1) % columns == 0 {
                        ui.end_row();
                    }
                }
            });
        if group == "effects" {
            ui.label(tl!("Intensity"));
            let r = ui.add(egui::Slider::new(&mut opt.intensity, 10..=150).suffix(" %"));
            app.auto.add_response("beatEdit.intensity", &r, tl!("Intensity"));
            ui.separator();
        }
    }
    hover
}

fn button(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, label: &str, enabled: bool) -> bool {
    let t = app.tokens;
    let mut b = egui::Button::new(label).corner_radius(15).min_size(vec2(82., 30.));
    if id == "ok" {
        b = egui::Button::new(RichText::new(label).color(Color32::WHITE)).corner_radius(15).min_size(vec2(86., 30.)).fill(t.accent);
    }
    let r = ui.add_enabled(enabled, b);
    app.auto.add_response(&format!("beatEdit.{id}"), &r, label);
    r.clicked()
}

pub fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    let Some(mut d) = app.beat_edit.take() else { return };
    if !d.valid(app) {
        app.status(tl!("Selection changed. Reopen EDIT."));
        return;
    }
    let tokens = app.tokens;
    crate::widgets::revert_drag_on_escape(ctx, egui::Id::new("beat-edit-options"), &mut d.opt);
    let mut cancel = false;
    let mut apply = false;
    let size = ctx.content_rect().size();
    let w = (size.x - 60.).clamp(290., 832.);
    let height = (size.y - 200.).clamp(130., 526.);
    let frame = Frame::new().fill(tokens.panel_bg).stroke(Stroke::new(1., tokens.separator)).corner_radius(12).inner_margin(18);
    let resp = egui::Modal::new(egui::Id::new("beat-edit")).frame(frame).show(ctx, |ui| {
        ui.set_width(w);
        ui.horizontal(|ui| {
            ui.label(RichText::new("EDIT").font(Tokens::semibold(21.)));
            ui.label(RichText::new(tl!("Edit to music")).color(tokens.text_dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = ui.small_button(tl!("Reset"));
                app.auto.add_response("beatEdit.reset", &r, tl!("Reset"));
                if r.clicked() {
                    d.opt = Options::default();
                    for m in &mut d.music {
                        m.include = true;
                    }
                    d.error.clear();
                }
            });
        });
        ui.separator();
        ui.add_space(5.);
        egui::ScrollArea::vertical().id_salt("edit-body").max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            if w >= 680. {
                ui.spacing_mut().item_spacing.x = 24.;
                ui.columns(2, |cols| {
                    let [left, right] = cols else { return };
                    right.spacing_mut().item_spacing.x = 8.;
                    left.spacing_mut().item_spacing.x = 8.;
                    let hover = palette(app, right, &mut d);
                    sources(app, left, &mut d, hover);
                });
            } else {
                let hover = d.player.hover.map(|p| p.0);
                sources(app, ui, &mut d, hover);
                ui.separator();
                let next = palette(app, ui, &mut d);
                if hover != next {
                    d.player.hover = next.map(|l| (l, Instant::now()));
                }
            }
        });
        ui.add_space(6.);
        ui.separator();
        let problem = d.validate().err();
        let error = problem.as_deref().unwrap_or(&d.error);
        if error.is_empty() {
            ui.small(tl!("Creates a new sequence. The original stays unchanged."));
        } else {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(5.);
        let ok = problem.is_none();
        let mut actions = |ui: &mut Ui| {
            if button(app, ui, "randomize", tl!("Randomize"), true) {
                randomize(&mut d.opt);
                d.error.clear();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                apply = button(app, ui, "ok", tl!("OK"), ok) || (ok && !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel = button(app, ui, "cancel", tl!("Cancel"), true);
            });
        };
        if w < 360. {
            actions(ui);
        } else {
            ui.horizontal(actions);
        }
    });
    if cancel || crate::widgets::escape_closes(ctx) || (resp.should_close() && !ctx.input(|i| i.pointer.any_down())) {
        return;
    }
    app.beat_edit = Some(d);
    if apply
        && let Err(e) = command(app, "beatEdit.apply", json!({}))
        && let Some(d) = app.beat_edit.as_mut()
    {
        d.error = e;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_engine::Session;
    fn fixture() -> FilmcraftApp {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let seq = s.active_sequence().unwrap();
        s.state.selection = vec![seq.video_tracks[0].items[0].id, seq.video_tracks[0].items[1].id, seq.audio_tracks[1].items[0].id];
        FilmcraftApp::new(s)
    }
    #[test]
    fn edit_menu_and_speech_only_open_a_draft() {
        let mut app = fixture();
        let before = app.session.project.clone();
        let ctx = egui::Context::default();
        for phrase in ["edit", "сделай эдит", "сделай монтаж под музыку", "make an edit"] {
            let intent = crate::jarvis::preview_command(phrase).unwrap();
            assert_eq!(intent["id"], "beatEdit.open");
            crate::menus::invoke(&mut app, &ctx, "beatEdit.open", json!({})).unwrap();
            let d = app.beat_edit.as_ref().unwrap();
            assert_eq!(d.videos.len(), 2);
            assert_eq!(d.opt, Options::default());
            assert_eq!(d.params()["audioClips"].as_array().unwrap().len(), 1);
            let (scratch, id, _) = edit::example(&d.original, d.sequence, &d.videos, &d.opt).unwrap();
            assert_eq!(scratch.sequence(id).unwrap().video_tracks[0].items.len(), 2);
            command(&mut app, "beatEdit.cancel", json!({})).unwrap();
            assert!(app.beat_edit.is_none());
            assert_eq!(app.session.project, before);
            assert!(app.session.voice_auto_edits.is_empty());
        }
    }
    #[test]
    fn draft_rejects_stale_input_and_randomization_leaves_the_mix_alone() {
        let mut app = fixture();
        assert!(command(&mut app, "beatEdit.open", json!({"automatic":true})).is_err());
        command(&mut app, "beatEdit.open", json!({})).unwrap();
        let d = app.beat_edit.as_mut().unwrap();
        d.opt.kicks = true;
        d.opt.threshold_db = -22;
        d.music[0].include = false;
        for _ in 0..15 {
            let prev = d.opt;
            randomize(&mut d.opt);
            assert_ne!(prev.seed, d.opt.seed);
            assert!(d.opt.kicks && !d.opt.hats && d.opt.threshold_db == -22);
            assert!(d.validate().is_err());
        }
        d.music[0].include = true;
        app.session.state.selection.clear();
        assert!(command(&mut app, "beatEdit.apply", json!({})).is_err());
        assert!(app.session.voice_auto_edits.is_empty());
    }
}
