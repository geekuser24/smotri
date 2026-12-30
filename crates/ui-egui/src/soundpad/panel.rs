//! SoundPad's controls stay in fixed lanes. Only the results scroll.
use super::{FilmcraftApp, Source, categories, command, l, library};
use crate::{
    i18n,
    icons::{self, Icon},
    theme::Tokens,
};
use egui::{Align, Color32, Rect, RichText, Sense, Ui, UiBuilder, pos2, vec2};
use serde_json::json;

fn lane(row: Rect, left: f32, width: f32) -> Rect {
    Rect::from_min_size(pos2(row.left() + left, row.top()), vec2(width, row.height()))
}

fn caption(ui: &mut Ui, rect: Rect, text: &str, color: Color32) {
    if rect.width() < 12. {
        return;
    }
    ui.place(rect, egui::Label::new(RichText::new(text).font(Tokens::ui(12.)).color(color)).halign(Align::Center).truncate()).on_hover_text(text);
}

/// Draw the editor's existing icons, adding a caption only if it fits next to the icon.
fn button(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect, id: &str, label: &str, icon: Icon, enabled: bool) -> bool {
    let t = app.tokens;
    let builder = UiBuilder::new().id_salt(id).max_rect(rect);
    let child = ui.new_child(if enabled { builder } else { builder.disabled() });
    let r = child.interact(rect, child.id().with("button"), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, r.enabled(), label));
    let p = child.painter();
    let hover = r.hovered() || r.has_focus();
    let color = if hover {
        t.accent_hover
    } else if matches!(icon, Icon::Play | Icon::Search | Icon::Square) {
        t.accent
    } else {
        t.text
    };
    p.rect_filled(
        rect,
        t.radius_sm,
        if r.is_pointer_button_down_on() {
            t.pressed
        } else if hover {
            t.hover
        } else {
            t.control_surface
        },
    );
    if r.has_focus() {
        p.rect_stroke(rect, t.radius_sm, egui::Stroke::new(1., t.focus), egui::StrokeKind::Inside);
    }
    let size = rect.height().min(rect.width()).min(16.);
    let galley = if rect.width() >= 58. {
        Some(p.layout_no_wrap(label.to_owned(), Tokens::ui(12.), color)).filter(|g| g.size().x + size + 12. <= rect.width())
    } else {
        None
    };
    let extra = galley.as_ref().map_or(0., |g| g.size().x + 4.);
    let center = rect.center() - vec2(extra / 2., 0.);
    icons::paint(p, Rect::from_center_size(center, vec2(size, size)), icon, color);
    if let Some(g) = galley {
        p.galley(center + vec2(size / 2. + 4., -g.size().y / 2.), g, color);
    }
    if ui.clip_rect().contains(rect.center()) {
        let visible = r.rect.intersect(ui.clip_rect());
        app.auto.add_response(id, &r.clone().with_new_rect(visible), label);
    }
    r.on_hover_text(label).on_disabled_hover_text(label).clicked()
}

fn run(app: &mut FilmcraftApp, id: &str, params: serde_json::Value) {
    if let Err(e) = command(app, id, params) {
        app.soundpad.status = e;
    }
}

fn website_search(query: &str) -> String {
    use std::fmt::Write as _;
    let mut url = String::from("https://www.myinstants.com/en/search/?name=");
    for byte in query.trim().chars().take(100).collect::<String>().bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    url
}

fn toolbar(app: &mut FilmcraftApp, ui: &mut Ui, ready: bool, wait: Option<u64>) {
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, 26.), Sense::hover());
    let icon = (w / 4.).min(28.);
    let search = if w >= 290. { 84. } else { icon };
    let entry = lane(row, 0., w - icon - search - 8.);
    let r = ui.place(
        entry,
        egui::TextEdit::singleline(&mut app.soundpad.query)
            .hint_text(l("Поиск звуков…", "Search sounds…"))
            .font(Tokens::ui(12.))
            .char_limit(100)
            .desired_width(entry.width())
            .vertical_align(Align::Center)
            .clip_text(true),
    );
    app.auto.add_response("soundpad.query", &r, "Search sounds");
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let label = wait.map_or_else(|| i18n::t("Search").to_string(), |s| format!("{s} {}", l("с", "s")));
    let can_search = ready && (library::browseable(app.soundpad.source) || !app.soundpad.query.trim().is_empty());
    let clicked = button(app, ui, lane(row, entry.width() + 4., search), "soundpad.search", &label, Icon::Search, can_search);
    if clicked || (enter && can_search) {
        let params = json!({"query":app.soundpad.query});
        run(app, "soundpad.search", params);
    }
    if button(app, ui, lane(row, w - icon, icon), "soundpad.settings", i18n::t("Settings"), Icon::Gear, true)
        && let Err(e) = crate::panels::settings::open(app, "soundpad")
    {
        app.soundpad.status = e;
    }

    if ui.available_height() < 23. {
        return;
    }
    let (sub, _) = ui.allocate_exact_size(vec2(w, 23.), Sense::hover());
    let stop = if w >= 350. { 72. } else { icon };
    let smotri = app.soundpad.source == Source::Smotri;
    let together = smotri && w >= 255.;
    let provider = if together { ((w - stop - 8.) * 0.48).min(157.) } else { (w - stop - 4.).clamp(20., 164.) };
    let mut chooser = ui.new_child(UiBuilder::new().max_rect(lane(sub, 0., provider)));
    let current = app.soundpad.source;
    if let Some(source) = chooser.add_enabled_ui(!app.soundpad.busy, |ui| library::picker(app, ui, "soundpad.provider", current)).inner {
        run(app, "soundpad.source", json!({"source":source}));
    }
    if button(app, ui, lane(sub, w - stop, stop), "soundpad.stop", l("Стоп", "Stop"), Icon::Square, app.soundpad.previewing) {
        run(app, "soundpad.stop", json!({}));
    }
    let mut used = provider;
    if smotri && app.soundpad.source == Source::Smotri && (together || ui.available_height() >= 23.) {
        let area = if together {
            let category_width = (w - provider - stop - 8.).min(169.);
            used += category_width + 4.;
            lane(sub, provider + 4., category_width)
        } else {
            ui.allocate_exact_size(vec2(w, 23.), Sense::hover()).0
        };
        let mut row = ui.new_child(UiBuilder::new().max_rect(area));
        if let Some(id) = row.add_enabled_ui(!app.soundpad.busy, |ui| categories::picker(app, ui)).inner {
            let params = json!({"query":app.soundpad.query,"category":id});
            run(app, "soundpad.search", params);
        }
    }
    let remaining = (w - used - stop - 8.).max(0.);
    let mut status =
        if remaining < 85. && ui.available_height() >= 78. { ui.allocate_exact_size(vec2(w, 18.), Sense::hover()).0 } else { lane(sub, used + 4., remaining) };
    if (app.soundpad.busy || app.soundpad.downloading) && status.width() >= 40. {
        ui.place(lane(status, 0., 18.), egui::Spinner::new().size(14.));
        status.min.x += 20.;
    }
    if let Some(sound) = app.soundpad.active.and_then(|i| app.soundpad.results.get(i)) {
        caption(ui, status, &sound.title, app.tokens.text);
    } else if w < 290. && wait.is_some() && !app.soundpad.busy && !app.soundpad.downloading && !app.soundpad.results.is_empty() {
        caption(ui, status, &format!("{} · {label}", i18n::t("Search")), app.tokens.text_dim);
    } else if app.soundpad.status.is_empty() {
        let hint = if smotri {
            l("Поиск по названию и тегам", "Search names and tags")
        } else {
            l("Поиск по названию", "Search by name")
        };
        caption(ui, status, hint, app.tokens.text_dim);
    } else {
        caption(ui, status, &app.soundpad.status, app.tokens.text_dim);
    }
    if app.soundpad.source == Source::MyInstants && ui.available_height() >= 22. {
        let relay = app.soundpad.host.as_ref().is_some_and(|h| !h.configured());
        let credit = if relay { "Powered by Myinstants · smotri.cc" } else { "Powered by Myinstants" };
        let r = ui.add(egui::Label::new(egui::RichText::new(credit).size(12.).color(app.tokens.accent)).truncate().sense(Sense::click())).on_hover_text(credit);
        app.auto.add_response("soundpad.myinstants", &r, credit);
        if r.clicked() {
            crate::links::open(app, ui.ctx(), "https://www.myinstants.com/");
        }
    }
}

fn result_row(app: &mut FilmcraftApp, ui: &mut Ui, row: Rect, index: usize, compact: bool) {
    let Some(sound) = app.soundpad.results.get(index) else { return };
    let number = index.saturating_add(1);
    let t = app.tokens;
    let active = app.soundpad.active == Some(index);
    ui.painter().rect_filled(row, t.radius, if active { t.row_selected } else { t.row_alt });
    let inner = row.shrink(4.);
    let w = inner.width();
    let info = if sound.credit.is_empty() { library::label(sound.source) } else { &sound.credit };
    let star = sound.source != Source::MyInstants;
    let source_label =
        if sound.source == Source::Local { l("Скопировать путь к файлу", "Copy file path") } else { l("Источник", "Source") };
    let marked = app.session.prefs.soundpad.favorites.iter().any(|saved| library::matches(saved, sound));
    let buttons = if star { 4. } else { 3. };
    let control = 28.;
    let import = if w >= 365. { 94. } else { control };
    let (title, controls) = if compact {
        let title = Rect::from_min_size(inner.min, vec2(w, 36.));
        (title, Rect::from_min_max(pos2(inner.left(), title.bottom() + 2.), inner.max))
    } else {
        (lane(inner, control + 4., w - (buttons - 1.) * control - import - 4. * (buttons - 1.)), inner)
    };
    let control = if compact { ((w - 4. * (buttons - 1.)) / buttons).max(0.) } else { control };
    let import = if compact { control } else { import };
    let play = lane(controls, 0., control);
    let source = lane(controls, w - control, control);
    let save = lane(controls, w - control - import - 4., import);
    let favorite = lane(controls, w - 2. * control - import - 8., control);
    let mut name = title;
    name.max.y = title.top() + 19.;
    caption(ui, name, &format!("{number}. {}", sound.title), t.text);
    let mut credit = title;
    credit.min.y = name.bottom();
    caption(ui, credit, info, t.text_dim);
    let (icon, label) = if active { (Icon::Square, l("Стоп", "Stop")) } else { (Icon::Play, l("Слушать", "Listen")) };
    if button(app, ui, play, &format!("soundpad.preview.{number}"), label, icon, true) {
        run(app, if active { "soundpad.stop" } else { "soundpad.preview" }, json!({"index":number}));
    }
    if button(app, ui, save, &format!("soundpad.import.{number}"), i18n::t("Import"), Icon::Import, !app.soundpad.downloading) {
        run(app, "soundpad.import", json!({"index":number}));
    }
    if button(app, ui, source, &format!("soundpad.source.{number}"), source_label, Icon::Link, true)
        && let Some(sound) = app.soundpad.results.get(index)
    {
        let link = match sound.source {
            Source::Smotri => "https://smotri.cc/".to_owned(),
            Source::MyInstants => format!("https://www.myinstants.com/en/instant/{}/", sound.id),
            Source::Openverse if sound.id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') => format!("https://openverse.org/audio/{}/", sound.id),
            Source::Local => {
                ui.ctx().copy_text(sound.url.clone());
                app.soundpad.status = l("Путь к файлу скопирован", "File path copied").into();
                return;
            }
            _ => return,
        };
        crate::links::open(app, ui.ctx(), &link);
    }
    if star {
        let label = if marked { l("Убрать из избранного", "Remove from favorites") } else { l("В избранное", "Add to favorites") };
        let clicked = button(app, ui, favorite, &format!("soundpad.favorite.{number}"), label, Icon::Star, true);
        if marked {
            ui.painter().rect_stroke(favorite, t.radius_sm, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        if clicked {
            run(app, "soundpad.favorite", json!({"index":number}));
        }
    }
}

fn pages(app: &mut FilmcraftApp, ui: &mut Ui, row: Rect, ready: bool) {
    let w = row.width();
    let width = if w >= 290. { 104. } else { (w * 0.3).min(30.) };
    let page = app.soundpad.page;
    let label = if w > 210. { format!("{} {page}", l("Стр.", "Page")) } else { page.to_string() };
    caption(ui, lane(row, width, w - 2. * width), &label, app.tokens.text_dim);
    let previous = button(app, ui, lane(row, 0., width), "soundpad.previous", i18n::t("Previous"), Icon::ChevronLeft, ready && page > 1);
    let next = button(app, ui, lane(row, w - width, width), "soundpad.next", i18n::t("Next"), Icon::ChevronRight, ready && app.soundpad.next);
    if previous || next {
        let target = if previous { page.saturating_sub(1) } else { page.saturating_add(1) };
        let params = json!({"query":app.soundpad.searched,"page":target});
        run(app, "soundpad.search", params);
    }
}

pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    if !rect.is_finite() || rect.width() < 80. || rect.height() < 38. {
        return;
    }
    let frame = rect.shrink(if rect.width() < 160. || rect.height() < 140. { 4. } else { 8. });
    let mut ui = ui.new_child(UiBuilder::new().max_rect(frame).layout(egui::Layout::top_down(Align::Min)));
    ui.set_clip_rect(ui.clip_rect().intersect(frame));
    ui.spacing_mut().item_spacing = vec2(4., 4.);
    library::browse_on_show(app);
    let wait =
        app.soundpad.host.as_ref().filter(|_| app.soundpad.source == Source::MyInstants).and_then(|h| h.search_wait()).map(|d| d.as_secs().saturating_add(1));
    if wait.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    let ready = !app.soundpad.busy && wait.is_none();
    toolbar(app, &mut ui, ready, wait);
    let mut body = ui.available_rect_before_wrap();
    if body.height() < 20. {
        return;
    }
    if (app.soundpad.page > 1 || app.soundpad.next) && body.height() >= 64. {
        let footer = Rect::from_min_max(pos2(body.left(), body.bottom() - 24.), body.max);
        pages(app, &mut ui, footer, ready);
        body.max.y = footer.top() - 4.;
    }
    if app.soundpad.results.is_empty() {
        if app.soundpad.busy {
            return;
        }
        if app.soundpad.source == Source::Local && app.soundpad.folders.is_empty() {
            let r = Rect::from_center_size(body.center(), vec2(body.width().min(250.), 25.));
            if button(app, &mut ui, r, "soundpad.folders", l("Подключить папку", "Connect a folder"), Icon::Folder, true)
                && let Err(e) = crate::panels::settings::open(app, "soundpad")
            {
                app.soundpad.status = e;
            }
        } else if app.soundpad.source == Source::MyInstants && app.soundpad.host.as_ref().is_some_and(|host| !host.configured()) {
            let w = body.width().min(410.);
            let area = Rect::from_center_size(body.center(), vec2(w, body.height().min(116.)));
            let row = |top: f32| Rect::from_min_size(area.min + vec2(0., top), vec2(w, 24.));
            let top = if area.height() >= 116. && !app.soundpad.status.is_empty() {
                let box_rect = Rect::from_min_size(area.min, vec2(w, 56.));
                let mut note = ui.new_child(UiBuilder::new().max_rect(box_rect));
                note.set_clip_rect(note.clip_rect().intersect(box_rect));
                note.add(egui::Label::new(RichText::new(&app.soundpad.status).size(12.).color(app.tokens.text_dim)).halign(Align::Center).wrap())
                    .on_hover_text(&app.soundpad.status);
                62.
            } else if area.height() >= 84. {
                caption(&mut ui, row(0.), l("Поиск через smotri.cc → MyInstants", "Search via smotri.cc → MyInstants"), app.tokens.text_dim);
                30.
            } else {
                0.
            };
            if area.height() >= 24.
                && button(app, &mut ui, row(top), "soundpad.configure", l("Указать личный токен", "Use personal token"), Icon::Gear, true)
                && let Err(e) = crate::panels::settings::open(app, "soundpad")
            {
                app.soundpad.status = e;
            }
            if area.height() >= top + 54.
                && button(
                    app,
                    &mut ui,
                    row(top + 30.),
                    "soundpad.websiteSearch",
                    l("Искать на сайте", "Search on website"),
                    Icon::Globe,
                    !app.soundpad.query.trim().is_empty(),
                )
            {
                let url = website_search(&app.soundpad.query);
                crate::links::open(app, ui.ctx(), &url);
            }
        } else {
            let hint = if app.soundpad.source == Source::Favorites && app.session.prefs.soundpad.favorites.is_empty() {
                l("Нажмите звезду рядом со звуком", "Click the star beside a sound")
            } else if app.soundpad.status.is_empty() {
                l("Введите название звука", "Type a sound name")
            } else {
                &app.soundpad.status
            };
            caption(&mut ui, body, hint, app.tokens.text_dim);
        }
        return;
    }
    let compact = body.width() < 245.;
    let height = if compact { 72. } else { 46. };
    let mut scroll = egui::ScrollArea::vertical().id_salt("soundpad.results").auto_shrink([false, false]).min_scrolled_height(0.);
    if std::mem::take(&mut app.soundpad.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    let mut results = ui.new_child(UiBuilder::new().max_rect(body));
    results.set_clip_rect(results.clip_rect().intersect(body));
    scroll.show_rows(&mut results, height, app.soundpad.results.len(), |ui, rows| {
        for index in rows {
            let (row, _) = ui.allocate_exact_size(vec2((ui.available_width() - 5.).max(0.), height), Sense::hover());
            if ui.is_rect_visible(row) && row.width() >= 48. {
                result_row(app, ui, row, index, compact);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn website_search_always_uses_a_single_encoded_parameter() {
        assert_eq!(super::website_search(" а &x=1# "), "https://www.myinstants.com/en/search/?name=%D0%B0%20%26x%3D1%23");
    }
}
