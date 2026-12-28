use super::{FilmcraftApp, command, i18n, l};
use crate::{
    icons::{self, Icon},
    panels::settings,
    theme::Tokens,
};
use egui::{Align, Rect, Sense, Ui, UiBuilder, vec2};
use serde_json::{Value, json};

const GAP: f32 = 8.;
const BUTTON: f32 = 26.;

pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let inner = rect.shrink(8.);
    if !inner.is_finite() || inner.width() < 46. || inner.height() < 12. {
        return;
    }
    let mut ui = ui.new_child(UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(Align::Min)));
    ui.set_clip_rect(ui.clip_rect().intersect(inner));
    ui.spacing_mut().item_spacing = vec2(GAP, 6.);
    // In a short dock the whole panel scrolls, so none of the controls become inaccessible.
    let compact = inner.height() < 185.;
    if !compact {
        header(app, &mut ui);
    }
    let mut scroll = egui::ScrollArea::vertical().id_salt("inserts.results").min_scrolled_height(0.).auto_shrink([false, false]);
    if std::mem::take(&mut app.inserts.reset_scroll) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    let mut action = None;
    scroll.show(&mut ui, |ui| {
        if compact {
            header(app, ui);
        }
        if !app.inserts.giphy {
            ui.label(i18n::t("Enable GIPHY in Sources"));
            return;
        }
        let status = if app.inserts.downloading {
            i18n::t("Downloading GIF…")
        } else if app.inserts.busy {
            i18n::t("Searching GIPHY…")
        } else if !app.inserts.status.is_empty() {
            &app.inserts.status
        } else if !app.inserts.host.as_ref().is_some_and(|host| host.has_key()) {
            l("Для поиска GIF добавь API-ключ GIPHY в параметрах вставок.", "Add your GIPHY API key in Inserts settings to search for GIFs.")
        } else if app.inserts.results.is_empty() {
            l("Введи тему и нажми Enter для поиска GIF.", "Enter a topic and press Enter to search for GIFs.")
        } else {
            ""
        };
        if !status.is_empty() {
            ui.vertical_centered(|ui| {
                if app.inserts.busy || app.inserts.downloading {
                    ui.spinner();
                }
                ui.label(egui::RichText::new(status).color(app.tokens.text_dim));
            });
        }
        if app.inserts.busy {
            return;
        }
        let width = (ui.available_width() - 4.).max(1.);
        let columns = (((width + GAP) / (142. + GAP)).floor() as usize).clamp(1, 6);
        let card_width = ((width - GAP * (columns.saturating_sub(1) as f32)) / columns as f32).min(258.);
        let image_height = (card_width * 0.68).clamp(52., 158.);
        let stacked = card_width < 120.;
        let height = image_height + 28. + BUTTON + if stacked { 22. } else { 0. };
        for row in 0..app.inserts.results.len().div_ceil(columns) {
            let start = row.saturating_mul(columns);
            let count = app.inserts.results.len().saturating_sub(start).min(columns);
            let (strip, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if !ui.is_rect_visible(strip) {
                continue;
            }
            let used = count as f32 * (card_width + GAP) - GAP;
            let x = strip.center().x - used * 0.5;
            for column in 0..count {
                let origin = egui::pos2(x + column as f32 * (card_width + GAP), strip.top());
                let bounds = Rect::from_min_size(origin, vec2(card_width, height));
                if let Some(selected) = card(app, ui, start.saturating_add(column), bounds, image_height, stacked) {
                    action = Some(selected);
                }
            }
        }
        if app.inserts.offset > 0 || app.inserts.next {
            let w = if width >= 160. { (width - GAP) * 0.5 } else { width };
            let mut page = |ui: &mut Ui| {
                for (id, label, offset, enabled) in [
                    ("previous", "Previous", app.inserts.offset.saturating_sub(24), app.inserts.offset > 0),
                    ("next", "Next", app.inserts.offset.saturating_add(24), app.inserts.next),
                ] {
                    let r = ui
                        .allocate_ui_with_layout(vec2(w, BUTTON), egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                            ui.add_enabled(enabled, egui::Button::new(i18n::t(label)).truncate())
                        })
                        .inner;
                    if ui.is_rect_visible(r.rect) {
                        app.auto.add_response(&format!("inserts.{id}"), &r, label);
                    }
                    if r.clicked() {
                        action = Some(("inserts.search", json!({"query":app.inserts.searched_query,"offset":offset})));
                    }
                }
            };
            if width >= 160. {
                ui.horizontal(page);
            } else {
                page(ui);
            }
        }
    });
    if let Some((id, p)) = action
        && let Err(e) = command(app, id, p)
    {
        app.inserts.status = e;
    }
}

fn header(app: &mut FilmcraftApp, ui: &mut Ui) {
    let width = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(width, BUTTON), Sense::hover());
    let stacked = width < 122.;
    let search = if stacked {
        ui.allocate_exact_size(vec2(width, BUTTON), Sense::hover()).0
    } else {
        Rect::from_min_max(egui::pos2(row.right() - if width < 200. { BUTTON } else { 74. }, row.top()), row.max)
    };
    let mut field = row;
    if !stacked {
        field.max.x = search.left() - GAP;
    }
    let r = ui.place(
        field,
        egui::TextEdit::singleline(&mut app.inserts.query)
            .id_salt("inserts.query")
            .hint_text(i18n::t("Search GIFs…"))
            .char_limit(50)
            .desired_width(field.width()),
    );
    app.auto.add_response("inserts.query", &r, "Search GIFs");
    if r.changed() {
        app.inserts.invalidate();
    }
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let enabled = app.inserts.giphy && !app.inserts.busy && !app.inserts.query.trim().is_empty();
    let mut button = ui.new_child(UiBuilder::new().max_rect(search));
    if !enabled {
        button.disable();
    }
    let icon_only = search.width() < 60.;
    let r = button
        .place(
            search,
            egui::Button::new(egui::RichText::new(if icon_only { "" } else { i18n::t("Search") }).color(egui::Color32::WHITE))
                .fill(app.tokens.accent)
                .truncate(),
        )
        .on_hover_text(i18n::t("Search"));
    if icon_only {
        icons::paint(button.painter(), search.shrink(5.), Icon::Search, egui::Color32::WHITE);
    }
    app.auto.add_response("inserts.search", &r, "Search");
    if enabled && (r.clicked() || enter) {
        let q = app.inserts.query.clone();
        if let Err(e) = command(app, "inserts.search", json!({"query":q})) {
            app.inserts.status = e;
        }
    }
    if width > 105. {
        ui.horizontal(|ui| {
            controls(app, ui);
            if width >= 244. {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| attribution(app, ui));
            }
        });
    } else {
        controls(app, ui);
    }
    if width < 244. {
        ui.vertical_centered(|ui| attribution(app, ui));
    }
    ui.separator();
}

fn controls(app: &mut FilmcraftApp, ui: &mut Ui) {
    let r = ui.checkbox(&mut app.inserts.giphy, "GIPHY").on_hover_text(i18n::t("Sources"));
    app.auto.add_response("inserts.source.giphy", &r, "GIPHY");
    if r.changed() {
        app.inserts.invalidate();
    }
    let r = icons::button(ui, Icon::Gear, 24., false, &app.tokens, i18n::t("Settings"));
    app.auto.add_response("inserts.settings", &r, "Settings");
    if r.clicked()
        && let Err(e) = settings::open(app, "inserts")
    {
        app.inserts.status = e;
    }
}

fn attribution(app: &mut FilmcraftApp, ui: &mut Ui) {
    let r = ui.hyperlink_to(egui::RichText::new("Powered By GIPHY").small(), "https://giphy.com/");
    app.auto.add_response("inserts.attribution", &r, "Powered By GIPHY");
}

fn card(app: &mut FilmcraftApp, ui: &mut Ui, index: usize, bounds: Rect, height: f32, stacked: bool) -> Option<(&'static str, Value)> {
    let gif = app.inserts.results.get(index)?;
    let t = &app.tokens;
    let selected = app.inserts.preview_id.as_ref() == Some(&gif.id);
    let mut ui = ui.new_child(UiBuilder::new().id_salt(("inserts.card", &gif.id)).max_rect(bounds));
    ui.set_clip_rect(ui.clip_rect().intersect(bounds));
    let view = Rect::from_min_size(bounds.min, vec2(bounds.width(), height));
    let r = ui.interact(view, ui.id().with("preview"), if gif.preview.is_some() { Sense::click() } else { Sense::hover() });
    let mut action = None;
    if gif.preview.is_some() && ui.is_rect_visible(view) {
        let label = if selected { l("Остановить просмотр", "Stop GIF preview") } else { l("Предпросмотр GIF", "Preview GIF") };
        app.auto.add_response(&format!("inserts.preview.{}", gif.id), &r, label);
        if selected {
            app.auto.add_response("inserts.stop", &r, label);
        }
        if r.clicked() {
            action = Some((if selected { "inserts.stop" } else { "inserts.preview" }, json!({"id":gif.id})));
        }
        r.clone().on_hover_text(label).on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    let painter = ui.painter();
    painter.rect_filled(view, t.radius, t.field_bg);
    if ui.is_rect_visible(view) {
        let animated = if selected { app.inserts.player.as_mut().and_then(|p| p.texture(ui.ctx())) } else { None };
        let loading = selected && animated.is_none();
        if let Some(tex) = animated.or_else(|| app.inserts.textures.get(&gif.id)) {
            let dest = fit(view, tex.size_vec2());
            painter.image(tex.id(), dest, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE);
        } else {
            painter.text(view.center(), egui::Align2::CENTER_CENTER, "GIF", Tokens::ui(14.), t.text_faint);
        }
        if selected || r.hovered() || r.has_focus() {
            painter.rect_stroke(view, t.radius, egui::Stroke::new(1.5, t.focus), egui::StrokeKind::Inside);
        }
        if gif.preview.is_some() {
            let center = view.right_bottom() - vec2(16., 16.);
            painter.circle_filled(center, 11., egui::Color32::from_black_alpha(185));
            let icon = Rect::from_center_size(center, vec2(14., 14.));
            if loading {
                egui::Spinner::new().color(egui::Color32::WHITE).paint_at(&ui, icon);
            } else {
                icons::paint(painter, icon, if selected { Icon::Square } else { Icon::Play }, egui::Color32::WHITE);
            }
        }
    }
    let title = Rect::from_min_size(view.left_bottom() + vec2(0., 2.), vec2(bounds.width(), 22.));
    ui.place(title, egui::Label::new(egui::RichText::new(&gif.title).color(t.text)).truncate()).on_hover_text(&gif.title);
    let w = if stacked { bounds.width() } else { bounds.width() - 55. };
    let import = Rect::from_min_size(title.left_bottom(), vec2(w, BUTTON));
    let source = if stacked {
        Rect::from_min_max(import.left_bottom(), bounds.max)
    } else {
        Rect::from_min_max(import.right_top() + vec2(4., 0.), bounds.max - vec2(0., 4.))
    };
    let mut button = ui.new_child(UiBuilder::new().max_rect(import));
    if app.inserts.downloading {
        button.disable();
    }
    let r = button.place(import, egui::Button::new(i18n::t("Import")).truncate()).on_hover_text(i18n::t("Import GIF"));
    if ui.is_rect_visible(r.rect) {
        app.auto.add_response(&format!("inserts.import.{}", gif.id), &r, "Import GIF");
    }
    if r.clicked() {
        action = Some(("inserts.import", json!({"id":gif.id})));
    }
    let r = ui.place(source, egui::Hyperlink::from_label_and_url("GIPHY", &gif.page));
    if ui.is_rect_visible(r.rect) {
        app.auto.add_response(&format!("inserts.source.{}", gif.id), &r, "View on GIPHY");
    }
    action
}

fn fit(bounds: Rect, size: egui::Vec2) -> Rect {
    let scale = (bounds.width() / size.x.max(1.)).min(bounds.height() / size.y.max(1.));
    Rect::from_center_size(bounds.center(), size * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portrait_and_landscape_thumbnails_are_centered_without_stretching() {
        let bounds = Rect::from_min_size(egui::pos2(5., 7.), vec2(144., 94.));
        for size in [vec2(160., 90.), vec2(90., 160.), vec2(1., 1.)] {
            let dest = fit(bounds, size);
            assert!(bounds.expand(0.01).contains_rect(dest));
            assert!(dest.center().distance(bounds.center()) < 0.01);
            assert!((dest.width() / dest.height() - size.x / size.y).abs() < 0.001);
        }
    }
}
