use super::*;

const MODES: [&str; 8] = ["auto", "fill", "background", "cameraTop", "cameraBottom", "pip", "reaction", "split"];

pub(super) fn name(mode: &str) -> &'static str {
    match mode {
        "auto" => l("Автомикс", "Auto mix"),
        "fill" => l("Заполнение", "Fill"),
        "background" => l("Размытие", "Blurred fit"),
        "cameraTop" => l("Камера сверху", "Camera top"),
        "cameraBottom" => l("Камера снизу", "Camera bottom"),
        "pip" => l("В углу", "In corner"),
        "reaction" => l("Реакция", "Reaction"),
        "split" => l("Два плана", "Split screen"),
        _ => "—",
    }
}

pub(super) fn layouts(o: &Options) -> Vec<&str> {
    if o.layouts.is_empty() { vec![o.layout.as_str()] } else { o.layouts.iter().take(3).map(String::as_str).collect() }
}

pub(super) fn needs_camera(o: &Options) -> bool {
    layouts(o).iter().any(|mode| matches!(*mode, "cameraTop" | "cameraBottom" | "pip" | "reaction"))
}

fn toggle_layout(o: &mut Options, mode: &str) {
    let mut chosen: Vec<String> = layouts(o).iter().map(|s| s.to_string()).collect();
    if chosen.iter().any(|m| m == mode) {
        if chosen.len() > 1 {
            chosen.retain(|m| m != mode);
        }
    } else if chosen.len() < 3 {
        chosen.push(mode.into());
    }
    if let Some(first) = chosen.first() {
        o.layout.clone_from(first);
        o.layouts = if chosen.len() == 1 { Vec::new() } else { chosen };
    }
}

fn layout(app: &mut FilmcraftApp, ui: &mut Ui, o: &mut Options) {
    ui.strong(l("Формат кадра", "Frame format"));
    choice(
        app,
        ui,
        "shorts.format",
        &mut o.format,
        &[("9:16", "9:16  ·  1080 × 1920"), ("4:5", "4:5  ·  1080 × 1350"), ("1:1", "1:1  ·  1080 × 1080"), ("16:9", "16:9  ·  1920 × 1080")],
    );
    // Keep saved pixel offsets valid when switching to a shorter frame with captions disabled.
    let limit = o.caption_offset_limit();
    o.caption_offset_y = o.caption_offset_y.clamp(-limit, limit);
    ui.horizontal_wrapped(|ui| {
        ui.strong(l("Компоновки", "Layouts"));
        ui.label(format!("{} / 3", layouts(o).len()));
        if button(app, ui, "shorts.stream", l("Три для стрима", "Stream trio"), true) {
            o.layout = "cameraTop".into();
            o.layouts = vec![o.layout.clone(), "cameraBottom".into(), "pip".into()];
            o.camera_percent = 30;
        }
        if button(app, ui, "shorts.layout", l("Оставить первую", "Keep first"), !o.layouts.is_empty()) {
            if let Some(first) = o.layouts.first() {
                o.layout.clone_from(first);
            }
            o.layouts.clear();
        }
    });
    ui.small(l("Выберите до трёх. Каждая станет отдельной секвенцией.", "Choose up to three. Each becomes a separate sequence."));
    ui.horizontal_wrapped(|ui| {
        for mode in MODES {
            let chosen = layouts(o);
            let selected = chosen.contains(&mode);
            let title = name(mode);
            let r = ui.add_enabled(if selected { chosen.len() > 1 } else { chosen.len() < 3 }, egui::Button::new(title).selected(selected));
            app.auto.add_response(&format!("shorts.layout.{mode}"), &r, title);
            if r.clicked() {
                toggle_layout(o, mode);
            }
        }
    });
    if layouts(o).iter().any(|m| matches!(*m, "cameraTop" | "cameraBottom" | "pip")) {
        let split = layouts(o).iter().any(|m| matches!(*m, "cameraTop" | "cameraBottom"));
        ui.horizontal_wrapped(|ui| {
            ui.label(l("Камера", "Webcam"));
            ui.spacing_mut().slider_width = (ui.available_width() - 50.).clamp(60., 150.);
            let r = ui.add(egui::Slider::new(&mut o.camera_percent, 15..=60).suffix("%"));
            app.auto.add_response("shorts.cameraPercent", &r, "Camera share");
            if split {
                ui.label(format!("{} {}%", l("Игра", "Game"), 100u32.saturating_sub(o.camera_percent)));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(l("Центр игры по X", "Game center X"));
            ui.spacing_mut().slider_width = (ui.available_width() - 50.).clamp(60., 150.);
            let r = ui.add(egui::Slider::new(&mut o.game_x, 0..=100).suffix("%"));
            app.auto.add_response("shorts.gameX", &r, "Gameplay center");
        });
    }
}

pub(super) fn camera_controls(app: &mut FilmcraftApp, ui: &mut Ui, o: &mut Options) {
    let [x, y, w, h] = &mut o.camera_rect;
    ui.horizontal_wrapped(|ui| {
        for (field, title, value, max) in [("x", "X", x, 100u32.saturating_sub(*w)), ("y", "Y", y, 100u32.saturating_sub(*h))] {
            ui.label(title);
            let r = ui.add(egui::DragValue::new(value).suffix("%").range(0..=max));
            app.auto.add_response(&format!("shorts.camera.{field}"), &r, title);
        }
    });
    let [x, y, w, h] = &mut o.camera_rect;
    ui.horizontal_wrapped(|ui| {
        for (field, title, value, max) in
            [("width", l("Ширина", "Width"), w, 100u32.saturating_sub(*x).max(1)), ("height", l("Высота", "Height"), h, 100u32.saturating_sub(*y).max(1))]
        {
            ui.label(title);
            let r = ui.add(egui::DragValue::new(value).suffix("%").range(1..=max));
            app.auto.add_response(&format!("shorts.camera.{field}"), &r, title);
        }
    });
    if button(app, ui, "shorts.camera.reset", l("Сбросить рамку", "Reset crop"), true) {
        o.camera_rect = Options::default().camera_rect;
    }
}

fn font(app: &mut FilmcraftApp, ui: &mut Ui, o: &mut Options) {
    ui.label(l("Шрифт", "Font"));
    let r = combo(ui, "shorts.font", &o.font).height(340.).show_ui(ui, |ui| {
        if !filmcraft_text::fonts::system_scanned() {
            filmcraft_text::fonts::scan_system();
        }
        for (family, _) in filmcraft_text::families().into_iter().filter(|(name, _)| !name.starts_with('.') && name.len() <= 128) {
            let r = ui.selectable_label(o.font.eq_ignore_ascii_case(&family), &family);
            let visible = r.rect.intersect(ui.clip_rect());
            if visible.is_positive() {
                app.auto.add(&format!("shorts.font.{family}"), visible, &family);
            }
            if r.clicked() {
                o.font = family;
            }
        }
    });
    app.auto.add_response("shorts.font", &r.response, "Caption font");
}

fn captions(app: &mut FilmcraftApp, ui: &mut Ui, o: &mut Options) {
    check(app, ui, "shorts.captions", &mut o.captions, l("Субтитры", "Captions"));
    if !o.captions {
        return;
    }
    let old = o.caption_preset.clone();
    choice(
        app,
        ui,
        "shorts.captionPreset",
        &mut o.caption_preset,
        &[
            ("bold", l("Крупные", "Bold")),
            ("minimal", l("Минимализм", "Minimal")),
            ("boxed", l("Подложка", "Boxed")),
            ("accent", l("Акцент на слове", "Word highlight")),
        ],
    );
    if old != o.caption_preset {
        (o.size, o.outline) = match o.caption_preset.as_str() {
            "minimal" => (36, 1),
            "boxed" => (46, 0),
            _ => (52, 4),
        };
    }
    font(app, ui, o);
    ui.horizontal_wrapped(|ui| {
        ui.label(l("Размер", "Size"));
        let r = ui.add(egui::DragValue::new(&mut o.size).range(16..=140).suffix(" px"));
        app.auto.add_response("shorts.size", &r, "Caption size");
        ui.label(l("Обводка", "Outline"));
        let r = ui.add(egui::DragValue::new(&mut o.outline).range(0..=16).suffix(" px"));
        app.auto.add_response("shorts.outline", &r, "Outline width");
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(l("Текст", "Text"));
        let r = ui.color_edit_button_srgb(&mut o.color);
        app.auto.add_response("shorts.color", &r, "Text color");
        ui.label(l("Акцент", "Highlight"));
        let r = ui.color_edit_button_srgb(&mut o.accent);
        app.auto.add_response("shorts.accent", &r, "Accent color");
        if r.changed() {
            o.caption_preset = "accent".into();
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(l("Слов в кадре", "Words on screen"));
        for n in 1..=4 {
            let r = ui.selectable_value(&mut o.words, n, n.to_string());
            app.auto.add_response(&format!("shorts.words.{n}"), &r, "Words per group");
        }
    });
    ui.label(l("Положение", "Position"));
    choice(app, ui, "shorts.position", &mut o.position, &[("top", l("Сверху", "Top")), ("center", l("По центру", "Center")), ("bottom", l("Снизу", "Bottom"))]);
    ui.horizontal_wrapped(|ui| {
        let limit = o.caption_offset_limit();
        ui.label(l("Смещение по Y", "Vertical offset"));
        let r = ui
            .add(egui::DragValue::new(&mut o.caption_offset_y).range(-limit..=limit).speed(1.).suffix(l(" пикс.", " px")))
            .on_hover_text(l("Минус — выше, плюс — ниже. В пикселях готового видео.", "Negative moves up, positive moves down. Measured in output pixels."));
        app.auto.add_response("shorts.captionOffsetY", &r, "Caption Y offset (px)");
        if button(app, ui, "shorts.captionOffsetY.reset", l("Сбросить", "Reset"), o.caption_offset_y != 0) {
            o.caption_offset_y = 0;
        }
    });
    ui.label(l("Появление", "Entrance"));
    choice(
        app,
        ui,
        "shorts.animation",
        &mut o.animation,
        &[("none", l("Без анимации", "No animation")), ("pop", l("Увеличение", "Pop")), ("fade", l("Проявление", "Fade"))],
    );
}

fn versions(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State) {
    let o = &mut d.options;
    ui.strong(l("Версии и уникализация", "Variants"));
    ui.horizontal_wrapped(|ui| {
        ui.label(l("На компоновку", "Per layout"));
        ui.spacing_mut().slider_width = (ui.available_width() - 50.).clamp(60., 140.);
        let r = ui.add(egui::Slider::new(&mut o.versions, 1..=5));
        app.auto.add_response("shorts.versions", &r, "Versions per layout");
    });
    if o.versions > 1 {
        ui.small(l("Первая версия без изменений. Для остальных менять", "Keep the first version unchanged. For others, vary"));
        ui.horizontal_wrapped(|ui| {
            check(app, ui, "shorts.varyColor", &mut o.vary_color, l("Цвет видео", "Video color"));
            ui.add_enabled_ui(o.captions, |ui| check(app, ui, "shorts.varyCaptions", &mut o.vary_captions, l("Субтитры", "Captions")));
            check(app, ui, "shorts.varySpeed", &mut o.vary_speed, l("Скорость", "Speed"));
        });
    }
    ui.label(format!("{} × {} × {} = {}", d.selected.len(), layouts(&d.options).len(), d.options.versions, count(d)));
    if count(d) > 40 {
        ui.colored_label(
            ui.visuals().error_fg_color,
            l("За раз можно создать до 40 секвенций. Уменьшите число версий или сюжетов.", "Up to 40 sequences per batch. Choose fewer stories or versions."),
        );
    }
    if let Err(e) = d.options.validate() {
        ui.colored_label(ui.visuals().error_fg_color, e.to_string());
    }
}

fn update_templates(app: &mut FilmcraftApp, d: &mut State, cmd: &str, p: Value) {
    let response =
        app.session.execute(cmd, p).map_err(|e| e.to_string()).and_then(|v| serde_json::from_value::<BTreeMap<String, Options>>(v).map_err(|e| e.to_string()));
    match response {
        Ok(map) => {
            d.templates = Some(map);
            d.message = match cmd {
                "shorts.saveTemplate" => l("Шаблон сохранён", "Template saved"),
                "shorts.deleteTemplate" => l("Шаблон удалён", "Template deleted"),
                _ => "",
            }
            .into();
            if cmd == "shorts.deleteTemplate" {
                d.template_name.clear();
            }
        }
        Err(e) => {
            d.templates.get_or_insert_with(BTreeMap::new);
            d.message = e;
        }
    }
    d.confirm_delete = None;
}

fn templates(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State) {
    if d.templates.is_none() {
        update_templates(app, d, "shorts.templates", json!({}));
    }
    ui.strong(l("Мои шаблоны", "My templates"));
    let list = combo(ui, "shorts.templates", l("Применить шаблон…", "Apply template…")).show_ui(ui, |ui| {
        if button(app, ui, "shorts.template.default", l("Стандартные настройки", "Defaults"), true) {
            d.options = Options::default();
            d.template_name.clear();
            d.confirm_delete = None;
        }
        if let Some(map) = d.templates.as_ref() {
            for (name, o) in map {
                let r = ui.selectable_label(d.template_name == *name, name);
                app.auto.add_response(&format!("shorts.template.{name}"), &r, name);
                if r.clicked() {
                    match o.validate() {
                        Ok(()) => {
                            d.options = o.clone();
                            d.template_name = name.clone();
                            d.confirm_delete = None;
                            d.message.clear();
                        }
                        Err(e) => d.message = e.to_string(),
                    }
                }
            }
        }
    });
    app.auto.add_response("shorts.templates", &list.response, "Apply a saved design");
    let r = ui.add(
        egui::TextEdit::singleline(&mut d.template_name)
            .char_limit(64)
            .hint_text(l("Название нового шаблона", "New template name"))
            .desired_width(f32::INFINITY),
    );
    app.auto.add_response("shorts.templateName", &r, "Template name");
    if r.changed() {
        d.confirm_delete = None;
    }
    let name = d.template_name.trim().to_owned();
    let exists = d.templates.as_ref().is_some_and(|m| m.contains_key(&name));
    ui.horizontal_wrapped(|ui| {
        let title = if exists { l("Обновить шаблон", "Update template") } else { l("Сохранить как новый", "Save as new") };
        if button(app, ui, "shorts.saveTemplate", title, !name.is_empty() && d.options.validate().is_ok()) {
            let p = json!({"name":name,"options":d.options});
            update_templates(app, d, "shorts.saveTemplate", p);
        }
        if exists && button(app, ui, "shorts.deleteTemplate", l("Удалить", "Delete"), true) {
            d.confirm_delete = Some(name.clone());
        }
        if button(app, ui, "shorts.refreshTemplates", l("Обновить список", "Refresh list"), true) {
            update_templates(app, d, "shorts.templates", json!({}));
        }
    });
    if d.confirm_delete.as_deref() == Some(&name) {
        ui.label(format!("{} «{name}»?", l("Удалить шаблон", "Delete template")));
        ui.horizontal_wrapped(|ui| {
            if button(app, ui, "shorts.confirmDeleteTemplate", l("Да, удалить", "Yes, delete"), true) {
                update_templates(app, d, "shorts.deleteTemplate", json!({"name":name}));
            }
            if button(app, ui, "shorts.cancelDeleteTemplate", l("Отмена", "Cancel"), true) {
                d.confirm_delete = None;
            }
        });
    }
}

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value) {
    if d.selected.is_empty() || status["valid"] != true {
        ui.small(l(
            "Настройки можно сохранить сейчас. Для сборки выберите сюжеты в разделе «Отбор».",
            "Save your design now. Choose stories in Review before creating sequences.",
        ));
    }
    if d.edit_index.is_some() {
        ui.small(l("Примените или отмените правки в разделе «Отбор».", "Apply or cancel your edits in Review."));
    }
    if status["transcriptSource"] == "visual" && d.options.captions {
        ui.small(l("У этого анализа нет текста для субтитров.", "No caption text is available for this analysis."));
    }
    if ui.available_width() >= 575. {
        ui.columns_const(|[a, b]| {
            card(app.tokens, false).show(a, |ui| layout(app, ui, &mut d.options));
            card(app.tokens, false).show(a, |ui| frame::show(app, ui, d, status));
            card(app.tokens, false).show(b, |ui| captions(app, ui, &mut d.options));
            card(app.tokens, false).show(b, |ui| versions(app, ui, d));
            card(app.tokens, false).show(b, |ui| templates(app, ui, d));
        });
    } else {
        card(app.tokens, false).show(ui, |ui| layout(app, ui, &mut d.options));
        card(app.tokens, false).show(ui, |ui| frame::show(app, ui, d, status));
        card(app.tokens, false).show(ui, |ui| captions(app, ui, &mut d.options));
        card(app.tokens, false).show(ui, |ui| versions(app, ui, d));
        card(app.tokens, false).show(ui, |ui| templates(app, ui, d));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_combinations_are_bounded_and_match_batch_size() {
        let mut d = State::default();
        for mode in ["cameraTop", "cameraBottom", "pip"] {
            toggle_layout(&mut d.options, mode);
        }
        assert_eq!(layouts(&d.options), ["auto", "cameraTop", "cameraBottom"]);
        assert!(needs_camera(&d.options));
        d.selected = (0..4).collect();
        d.options.versions = 4;
        assert_eq!(count(&d), 48);
        toggle_layout(&mut d.options, "auto");
        assert_eq!(count(&d), 32);
        toggle_layout(&mut d.options, "cameraBottom");
        assert!(d.options.layouts.is_empty());
        assert_eq!(d.options.layout, "cameraTop");
        assert_eq!(count(&d), 16);
    }
}
