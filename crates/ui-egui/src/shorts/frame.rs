//! Fast layout mock-up using the editor's background thumbnail renderer.
//! No second decoder, project edits or frame reads on the UI thread.
use super::*;
use egui::{Pos2, Sense, TextureId, Vec2, pos2};

fn unit() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
}

fn camera([x, y, w, h]: [u32; 4]) -> Rect {
    let a = x.min(99);
    let b = y.min(99);
    Rect::from_min_size(pos2(a as f32, b as f32) * 0.01, vec2(w.clamp(1, 100 - a) as f32, h.clamp(1, 100 - b) as f32) * 0.01)
}

fn percent(v: f32) -> u32 {
    if v.is_finite() { (v.clamp(0., 1.) * 100.).round() as u32 } else { 0 }
}

fn project(outer: Rect, inner: Rect) -> Rect {
    Rect::from_min_max(outer.lerp_inside(inner.min.to_vec2()), outer.lerp_inside(inner.max.to_vec2()))
}

/// A pointer down outside the box draws a replacement. Inside moves it; the bottom right corner resizes.
fn edit_crop(app: &mut FilmcraftApp, ui: &mut Ui, o: &mut Options, r: Rect, response: egui::Response) {
    let id = response.id;
    app.auto.add_response("shorts.cameraRect", &response, "Draw webcam area");
    let crop = project(r, camera(o.camera_rect));
    let handle = Rect::from_center_size(crop.right_bottom(), vec2(16., 16.));
    if response.drag_started() {
        ui.data_mut(|mem| mem.insert_temp(id, o.camera_rect));
    }
    if let Some(delta) = response.total_drag_delta()
        && let Some(p) = response.interact_pointer_pos()
        && let Some(initial) = ui.data(|mem| mem.get_temp::<[u32; 4]>(id))
        && r.is_positive()
    {
        let start = p - delta;
        let old = project(r, camera(initial));
        let resize = Rect::from_center_size(old.right_bottom(), vec2(16., 16.)).contains(start);
        let new = if resize {
            Rect::from_min_max(old.min, r.clamp(p).max(old.min))
        } else if old.contains(start) {
            let min = (old.min + delta).max(r.min).min(r.max - old.size());
            Rect::from_min_size(min, old.size())
        } else {
            Rect::from_two_pos(r.clamp(start), r.clamp(p))
        };
        let uv = (new.min - r.min) / r.size();
        let size = new.size() / r.size();
        let x = percent(uv.x).min(99);
        let y = percent(uv.y).min(99);
        o.camera_rect = [x, y, percent(size.x).clamp(1, 100 - x), percent(size.y).clamp(1, 100 - y)];
    }
    let pointer = response.hover_pos();
    response.on_hover_cursor(if pointer.is_some_and(|p| handle.contains(p)) {
        egui::CursorIcon::ResizeNwSe
    } else if pointer.is_some_and(|p| crop.contains(p)) {
        egui::CursorIcon::Grab
    } else {
        egui::CursorIcon::Crosshair
    });
    let crop = project(r, camera(o.camera_rect));
    let paint = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    for shade in [
        Rect::from_min_max(r.min, pos2(r.right(), crop.top())),
        Rect::from_min_max(pos2(r.left(), crop.bottom()), r.max),
        Rect::from_min_max(pos2(r.left(), crop.top()), crop.left_bottom()),
        Rect::from_min_max(crop.right_top(), pos2(r.right(), crop.bottom())),
    ] {
        paint.rect_filled(shade, 0., Color32::from_black_alpha(95));
    }
    paint.rect_stroke(crop, 1., egui::Stroke::new(2., app.tokens.hot_text), egui::StrokeKind::Inside);
    paint.circle_filled(crop.right_bottom(), 5., Color32::WHITE);
}

#[derive(Clone, Copy)]
struct Picture {
    tex: Option<TextureId>,
    size: Vec2,
}

impl Picture {
    fn draw(self, ui: &Ui, rect: Rect, uv: Rect, tint: Color32) {
        if let Some(tex) = self.tex {
            ui.painter().image(tex, rect, uv, tint);
        } else {
            ui.painter().rect_filled(rect, 1., ui.visuals().extreme_bg_color);
        }
    }
    fn fill(self, ui: &Ui, rect: Rect, uv: Rect, x: f32, zoom: f32) {
        let size = (self.size * uv.size()).max(vec2(0.001, 0.001));
        let scale = (rect.width() / size.x).max(rect.height() / size.y) * zoom;
        let visible = (rect.size() / scale.max(0.00001) / self.size).min(uv.size());
        let center_x = (uv.left() + uv.width() * x).max(uv.left() + visible.x * 0.5).min(uv.right() - visible.x * 0.5);
        self.draw(ui, rect, Rect::from_center_size(pos2(center_x, uv.center().y), visible), Color32::WHITE);
    }

    fn compose(self, ui: &Ui, o: &Options, r: Rect, mode: &str, cam: Rect, focus: f32) {
        let share = o.camera_percent.clamp(15, 60) as f32 * 0.01;
        let x = o.game_x.min(100) as f32 * 0.01;
        match mode {
            "cameraTop" | "cameraBottom" => {
                let top = mode == "cameraTop";
                let y = r.top() + r.height() * if top { share } else { 1. - share };
                let a = Rect::from_min_max(r.min, pos2(r.right(), y));
                let b = Rect::from_min_max(pos2(r.left(), y), r.max);
                self.fill(ui, if top { b } else { a }, unit(), x, 1.);
                self.fill(ui, if top { a } else { b }, cam, focus, 1.);
            }
            "pip" => {
                self.fill(ui, r, unit(), x, 1.);
                let size = cam.size() * self.size;
                let scale = (r.width() * share / size.x.max(0.001)).min(r.height() * 0.4 / size.y.max(0.001));
                self.draw(ui, Rect::from_min_size(r.min + r.size() * 0.04, size * scale), cam, Color32::WHITE);
            }
            "reaction" => self.fill(ui, r, cam, focus, 1.),
            "split" => {
                self.fill(ui, Rect::from_min_size(r.min, vec2(r.width(), r.height() * 0.5)), unit(), 0.5, 1.);
                self.fill(ui, Rect::from_min_max(pos2(r.left(), r.center().y), r.max), unit(), 0.5, 1.45);
            }
            "background" => {
                self.fill(ui, r, unit(), 0.5, 1.);
                ui.painter().rect_filled(r, 0., Color32::from_black_alpha(130));
                let scale = (r.width() / self.size.x).min(r.height() / self.size.y);
                self.draw(ui, Rect::from_center_size(r.center(), self.size * scale), unit(), Color32::WHITE);
            }
            _ => self.fill(ui, r, unit(), x, 1.),
        }
    }
}

fn caption_texture(d: &mut State, ctx: &egui::Context, w: usize, h: usize) -> Option<TextureId> {
    let o = &d.options;
    if !o.captions || o.validate().is_err() {
        return None;
    }
    let words = l("Вот это был момент", "What a great moment").split_whitespace().take(o.words as usize).collect::<Vec<_>>().join(" ");
    // Only style changes invalidate this texture. Dragging a camera crop should
    // not allocate and composite another caption image every frame.
    let key = serde_json::to_string(&(
        &words,
        &o.format,
        &o.font,
        &o.caption_preset,
        o.size,
        o.outline,
        o.color,
        o.accent,
        &o.animation,
        &o.position,
        o.caption_offset_y,
    ))
    .ok()?;
    if let Some((saved, tex)) = &d.sample
        && saved == &key
    {
        return Some(tex.id());
    }
    let overlay = filmcraft_engine::shorts::preview_captions(o, &words, w, h)?;
    let len = w.checked_mul(h)?.checked_mul(4)?;
    if len > 960 * 540 * 4 {
        return None;
    }
    let mut px = vec![0.; len];
    overlay.composite_onto(&mut px, w, h);
    let mut rgba = vec![0; len];
    filmcraft_frame::linear_premul_to_srgb8(&px, &mut rgba);
    let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
    let tex = ctx.load_texture("shorts.caption", img, egui::TextureOptions::LINEAR);
    let id = tex.id();
    d.sample = Some((key, tex));
    Some(id)
}

fn sample_time(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value, id: ItemId) -> Tick {
    let fallback = app.session.state.playheads.get(&id).copied().unwrap_or(Tick::ZERO);
    if !d.selected.contains(&d.sample_story) {
        d.sample_story = d.selected.first().copied().unwrap_or_default();
        d.sample_part = 0;
    }
    if d.selected.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.small(l("Сюжет", "Story"));
            for &i in d.selected.iter().take(12) {
                let r = ui.selectable_value(&mut d.sample_story, i, i.saturating_add(1).to_string());
                app.auto.add_response(&format!("shorts.sampleStory.{i}"), &r, "Preview story");
                if r.clicked() {
                    d.sample_part = 0;
                }
            }
        });
    }
    let Some(i) = d.selected.get(&d.sample_story).copied() else {
        return fallback;
    };
    let Some(parts) = rows(status).get(i).and_then(|p| review::parts(p).ok()) else {
        return fallback;
    };
    if parts.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.small(l("Отрезок", "Part"));
            for j in 0..parts.len() {
                let r = ui.selectable_value(&mut d.sample_part, j, (j + 1).to_string());
                app.auto.add_response(&format!("shorts.samplePart.{j}"), &r, "Preview part");
            }
        });
    }
    if d.sample_part >= parts.len() {
        d.sample_part = 0;
    }
    let Some(&(a, b)) = parts.get(d.sample_part) else { return fallback };
    let mut time = a.midpoint(b);
    if design::needs_camera(&d.options) && b > a {
        let id = ui.make_persistent_id(("webcamTime", d.current_job, i, d.sample_part, a, b));
        time = ui.data(|mem| mem.get_temp::<i64>(id)).unwrap_or(time).clamp(a, b - 1);
        let mut seconds = (time - a) as f64 / 1000.;
        ui.horizontal_wrapped(|ui| {
            ui.small(l("Просмотр", "Preview"));
            ui.spacing_mut().slider_width = (ui.available_width() - 68.).clamp(50., 188.);
            let r = ui.add(egui::Slider::new(&mut seconds, 0.0..=(b - a - 1) as f64 / 1000.).fixed_decimals(2).suffix(l(" с", " s")));
            app.auto.add_response("shorts.cameraTime", &r, "Preview tracking");
            if r.changed() {
                time = a.saturating_add((seconds * 1000.).round() as i64).clamp(a, b - 1);
                ui.data_mut(|mem| mem.insert_temp(id, time));
            }
        });
    }
    Tick::from_units(time, 1000)
}

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value) {
    let selected = !d.selected.is_empty() && status["valid"] == true;
    let id = if selected { status["source"].as_u64().map(ItemId) } else { analysis::source(app, d) };
    let Some(id) = id else {
        ui.small(l("Откройте секвенцию для просмотра", "Open a sequence to preview"));
        return;
    };
    let t = sample_time(app, ui, d, status, id);
    let Some(seq) = app.session.project.sequence(id) else {
        return;
    };
    let size = vec2(seq.settings.width.max(1) as f32, seq.settings.height.max(1) as f32);
    let portrait = size.y > size.x;
    let width = if portrait { 240 } else { 480 };
    let pic = Picture { tex: app.thumbnail(ui.ctx(), id, t, width).map(|(tex, _)| tex), size };
    let camera_on = design::needs_camera(&d.options);
    let mut local = d.options.clone();
    let mut focus = 0.5;
    let mut exact = None;
    if camera_on {
        let part = rows(status).get(d.sample_story).and_then(|p| p["parts"].as_array()).and_then(|v| v.get(d.sample_part)).filter(|_| selected);
        let saved = part.and_then(|p| serde_json::from_value::<[u32; 4]>(p["cameraRect"].clone()).ok());
        let mut custom = saved.is_some();
        if part.is_some() {
            check(app, ui, "shorts.frameOverride", &mut custom, l("Своя рамка для этого отрезка", "Override crop for this part"));
        }
        let keys = status["cameraTracks"].get(d.sample_story).and_then(|row| row.get(d.sample_part)).and_then(Value::as_array);
        let found = keys.filter(|v| !v.is_empty()).filter(|_| selected);
        if part.is_some() && status["trackCamera"] == true {
            check(app, ui, "shorts.autoCamera", &mut d.options.auto_camera, l("Следить за веб-камерой", "Track webcam"));
        }
        let tracked = found.filter(|_| d.options.auto_camera).and_then(|keys| {
            let ms = t.to_units_floor(1000);
            let point = keys.iter().rev().find(|k| k["atMs"].as_i64().is_some_and(|at| at <= ms)).or_else(|| keys.first())?;
            let rect = serde_json::from_value::<[u32; 4]>(point["rect"].clone()).ok()?;
            let [x, y, w, h] = serde_json::from_value::<[f32; 4]>(point["bounds"].clone()).ok()?;
            Some((rect, Rect::from_min_size(pos2(x, y), vec2(w, h)), point["focus"].as_u64().unwrap_or(50).min(100) as f32 / 100.))
        });
        if let Some(rect) = saved.filter(|_| custom) {
            local.camera_rect = rect;
        } else if let Some((rect, bounds, x)) = tracked {
            local.camera_rect = rect;
            if !custom {
                focus = x;
                exact = Some(bounds);
            }
        }
        let before = local.camera_rect;
        if part.is_some() && !custom && d.options.auto_camera {
            if tracked.is_some() {
                ui.small(l("Веб-камера найдена · перемотайте для проверки", "Webcam found · scrub to check"));
            } else if status["trackCamera"] == true {
                ui.small(l("Окно камеры не найдено. Задайте рамку вручную.", "No webcam detected. Draw the crop manually."));
            } else {
                ui.small(l("Для отслеживания повторите поиск с веб-камерой.", "Run search with webcam detection to track."));
            }
        } else {
            ui.label(l("Область веб-камеры", "Webcam region"));
        }
        let fit = (ui.available_width().max(1.) / size.x).min(210. / size.y);
        let (r, response) = ui.allocate_exact_size(size * fit, Sense::click_and_drag());
        pic.draw(ui, r, unit(), Color32::WHITE);
        edit_crop(app, ui, &mut local, r, response);
        ui.small(l("Обведите камеру. Перетащите рамку или потяните за угол.", "Draw around the camera. Drag the box to move or its corner to resize."));
        design::camera_controls(app, ui, &mut local);
        if tracked.is_some() && before != local.camera_rect {
            custom = true;
            focus = 0.5;
            exact = None;
        } else if !custom && tracked.is_none() {
            d.options.camera_rect = local.camera_rect;
        }
        let crop = custom.then_some(local.camera_rect);
        if saved != crop {
            let args = json!({"index":d.sample_story,"part":d.sample_part,"cameraRect":crop});
            if let Err(e) = app.session.execute("shorts.frame", args) {
                d.message = e.to_string();
            }
        }
    }
    let (w, h) = match d.options.format.as_str() {
        "1:1" => (540, 540),
        "4:5" => (432, 540),
        "16:9" => (960, 540),
        _ => (304, 540),
    };
    let caption = caption_texture(d, ui.ctx(), w, h);
    let modes = design::layouts(&d.options);
    let n = modes.len().max(1) as f32;
    let max_w = ((ui.available_width() - 5. * (n - 1.)) / n).max(1.);
    let scale = (max_w / w as f32).min(215. / h as f32);
    let item = vec2(w as f32, h as f32) * scale;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width().max(1.), item.y + 20.), Sense::hover());
    let x = area.center().x - (item.x * n + 5. * (n - 1.)) * 0.5;
    for (i, mode) in modes.iter().enumerate() {
        let r = Rect::from_min_size(pos2(x + (item.x + 5.) * i as f32, area.top()), item);
        pic.compose(ui, &local, r, mode, exact.unwrap_or_else(|| camera(local.camera_rect)), focus);
        if let Some(tex) = caption {
            ui.painter().image(tex, r, unit(), Color32::WHITE);
        }
        let text = design::name(mode);
        let font = egui::FontId::proportional(11.);
        let label =
            if ui.painter().layout_no_wrap(text.into(), font.clone(), app.tokens.text_dim).size().x > item.x { (i + 1).to_string() } else { text.to_string() };
        ui.painter().text(r.center_bottom() + vec2(0., 3.), egui::Align2::CENTER_TOP, label, font, app.tokens.text_dim);
    }
    if pic.tex.is_none() {
        ui.small(l("Загрузка кадра…", "Loading frame…"));
    }
    ui.small(l(
        "Эскиз компоновки. Анимацию и эффекты проверьте в созданной секвенции.",
        "Layout preview. Check effects and animation in the created sequence.",
    ));
}

#[cfg(test)]
mod tests {
    #[test]
    fn bounded_crop() {
        for value in [[0, 0, 0, 0], [u32::MAX; 4], [99, 99, 10, 10], [0, 0, 100, 100]] {
            let r = super::camera(value);
            assert!(r.is_positive());
            assert!(super::unit().contains_rect(r));
        }
    }
}
