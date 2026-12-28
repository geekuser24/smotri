use super::*;

pub(super) fn clear(app: &mut FilmcraftApp, d: &mut State) {
    if let Some(looping) = d.preview_loop.take() {
        app.playback.looping = looping;
    }
    if app.playback.stop_at == d.preview_end {
        app.playback.stop_at = None;
    }
    d.preview_end = None;
    d.preview_source = None;
    d.preview_index = None;
    d.preview_queue.clear();
}

pub(super) fn parts(p: &Value) -> Result<Vec<(i64, i64)>, String> {
    let bad = l("Проверьте таймкоды сюжета", "Check the story timecodes");
    let values = match p.get("parts") {
        Some(Value::Array(v)) if !v.is_empty() => v.as_slice(),
        None | Some(Value::Null | Value::Array(_)) => std::slice::from_ref(p),
        _ => return Err(bad.into()),
    };
    if values.len() > 6 {
        return Err(bad.into());
    }
    values
        .iter()
        .map(|v| {
            let a = v["startMs"].as_i64().ok_or(bad)?;
            let b = v["endMs"].as_i64().ok_or(bad)?;
            if a < 0 || a >= b || Tick::from_units(b, 1000).to_units_floor(1000) != b {
                return Err(bad.into());
            }
            Ok((a, b))
        })
        .collect()
}

fn play(app: &mut FilmcraftApp, d: &mut State, start: Tick, end: Tick) -> Result<(), String> {
    app.session.execute("playhead.set", json!({"time":start.0})).map_err(|e| e.to_string())?;
    d.preview_source = app.session.state.active_sequence;
    // Give the transport an explicit stop before the sequence-end guard. A story may
    // show the ending first and continue with an earlier shot from the same sequence.
    let rate = app.session.sequence_rate();
    let boundary = rate.tick_of(rate.frame_at(end - Tick(1)).saturating_add(1));
    d.preview_end = Some(boundary);
    d.preview_loop.get_or_insert(app.playback.looping);
    app.playback.looping = false;
    app.playback.stop_at = Some(boundary);
    app.play(1.);
    Ok(())
}

pub fn preview(app: &mut FilmcraftApp, d: &mut State, status: &Value, index: usize) -> Result<(), String> {
    let bad = l("Выберите сюжет после анализа", "Select a story after analysis");
    if status["valid"] != true {
        return Err(bad.into());
    }
    let id = status["source"].as_u64().map(ItemId).ok_or(bad)?;
    let duration = app.session.project.sequence(id).ok_or(bad)?.duration();
    let mut next = VecDeque::new();
    for (a, b) in parts(rows(status).get(index).ok_or(bad)?)? {
        let end = Tick::from_units(b, 1000);
        if end > duration {
            return Err(bad.into());
        }
        next.push_back((Tick::from_units(a, 1000), end));
    }
    let (a, b) = next.pop_front().ok_or(bad)?;
    app.stop();
    clear(app, d);
    if app.session.state.active_sequence != Some(id) {
        app.session.execute("sequence.open", json!({"item":id})).map_err(|e| e.to_string())?;
    }
    play(app, d, a, b)?;
    d.preview_index = Some(index);
    d.preview_queue = next;
    Ok(())
}

pub fn tick(app: &mut FilmcraftApp) {
    let Some(end) = app.shorts.preview_end else { return };
    let same = app.shorts.preview_source == app.session.state.active_sequence && app.playback.speed == 1. && !app.playback.looping;
    let reached = app.session.playhead() >= end;
    if same && app.playback.playing && !reached {
        return;
    }
    let mut d = std::mem::take(&mut app.shorts);
    if same && reached {
        if app.playback.playing {
            app.stop();
        }
        if let Some((a, b)) = d.preview_queue.pop_front() {
            if let Err(e) = play(app, &mut d, a, b) {
                clear(app, &mut d);
                d.message = e;
            }
        } else {
            clear(app, &mut d);
        }
    } else {
        clear(app, &mut d);
    }
    app.shorts = d;
}

fn time_edit(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, value: &mut i64) {
    // Store exact milliseconds. The seconds representation is only for the numeric editor.
    let r = ui.add(
        egui::DragValue::new(value)
            .speed(20)
            .range(0..=Tick::MAX.to_units_floor(1000))
            .custom_formatter(|n, _| format!("{:.3}", n / 1000.))
            .custom_parser(|s| s.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0. && *n <= 1e10).map(|n| (n * 1000.).round())),
    );
    app.auto.add_response(id, &r, "Time in seconds");
}

fn edit(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value, i: usize) {
    ui.separator();
    ui.small(l("Порядок монтажа / начало и конец в секундах", "Playback order / start and end in seconds"));
    let mut remove = None;
    let mut up = None;
    let many = d.edit_parts.len() > 1;
    for (j, (from, to)) in d.edit_parts.iter_mut().enumerate() {
        let id = format!("shorts.part.{i}.{j}");
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{}", j + 1));
            time_edit(app, ui, &format!("{id}.start"), from);
            ui.label("–");
            time_edit(app, ui, &format!("{id}.end"), to);
            if button(app, ui, &format!("{id}.up"), "↑", j > 0) {
                up = Some(j);
            }
            if button(app, ui, &format!("{id}.delete"), "×", many) {
                remove = Some(j);
            }
        });
    }
    if let Some(j) = remove.filter(|j| *j < d.edit_parts.len()) {
        d.edit_parts.remove(j);
    }
    if let Some(j) = up.filter(|j| *j > 0 && *j < d.edit_parts.len()) {
        d.edit_parts.swap(j - 1, j);
    }
    let total = d.edit_parts.iter().fold(0_i64, |sum, (a, b)| sum.saturating_add(b.saturating_sub(*a).max(0)));
    ui.label(format!("{:.2} / {} {}", total as f64 / 1000., status["duration"].as_u64().unwrap_or(60), l("с", "s")));
    ui.horizontal_wrapped(|ui| {
        if button(app, ui, &format!("shorts.addPart.{i}"), l("+ Отрезок", "+ Part"), d.edit_parts.len() < 6) {
            let limit = status["endMs"].as_i64().unwrap_or(i64::MAX);
            let start = d.edit_parts.last().map(|(_, b)| *b).unwrap_or_default().min(limit.saturating_sub(1000)).max(0);
            d.edit_parts.push((start, start.saturating_add(1000).min(limit)));
        }
        if button(app, ui, &format!("shorts.recut.{i}"), l("Применить", "Apply"), !d.edit_parts.is_empty()) {
            let cuts: Vec<_> = d.edit_parts.iter().map(|(a, b)| json!({"startMs":a,"endMs":b})).collect();
            match app.session.execute("shorts.recut", json!({"index":i,"parts":cuts})) {
                Ok(_) => {
                    if d.preview_index == Some(i) {
                        app.stop();
                        clear(app, d);
                    }
                    d.edit_index = None;
                    d.message.clear();
                    d.sample_part = 0;
                }
                Err(e) => d.message = e.to_string(),
            }
        }
        if button(app, ui, &format!("shorts.keepParts.{i}"), l("Отмена", "Cancel"), true) {
            d.edit_index = None;
            d.message.clear();
        }
    });
    if !d.message.is_empty() {
        ui.colored_label(ui.visuals().error_fg_color, &d.message);
    }
}

fn story(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value, i: usize, p: &Value) {
    let valid = status["valid"] == true;
    let mut selected = d.selected.contains(&i);
    card(app.tokens, selected).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let cuts = match parts(p) {
            Ok(v) => v,
            Err(e) => {
                ui.label(e);
                return;
            }
        };
        let total = cuts.iter().fold(0_i64, |sum, (a, b)| sum.saturating_add(b.saturating_sub(*a)));
        let title = p["title"].as_str().unwrap_or("—");
        let score = p["score"].as_u64().unwrap_or(0);
        ui.horizontal_top(|ui| {
            let w = (ui.available_width() * 0.32).clamp(54., 135.);
            let (r, _) = ui.allocate_exact_size(vec2(w, w * 9. / 16.), egui::Sense::hover());
            if ui.is_rect_visible(r) {
                ui.painter().rect_filled(r, 4., app.tokens.field_bg);
                if let Some(id) = status["source"].as_u64().map(ItemId)
                    && let Some(&(a, b)) = cuts.first()
                    && let Some((tex, size)) = app.thumbnail(ui.ctx(), id, Tick::from_units(a.midpoint(b), 1000), 240)
                {
                    let rect = egui::Rect::from_center_size(r.center(), size * (w / size.x.max(1.)).min(r.height() / size.y.max(1.)));
                    ui.painter().image(tex, rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), Color32::WHITE);
                }
            }
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width().max(1.));
                let r = ui.checkbox(&mut selected, RichText::new(title).strong());
                app.auto.add_response(&format!("shorts.select.{i}"), &r, title);
                if selected {
                    d.selected.insert(i);
                } else {
                    d.selected.remove(&i);
                }
                ui.label(RichText::new(format!("#{}   ·   {score}/100   ·   {:.1} {}", i + 1, total as f64 / 1000., l("с", "s"))).color(app.tokens.hot_text));
            });
        });
        let times = cuts.iter().map(|(a, b)| format!("{}–{}", clock(*a), clock(*b))).collect::<Vec<_>>().join("  /  ");
        ui.label(RichText::new(times).monospace().small());
        if let Some(reason) = p["reason"].as_str().filter(|s| !s.is_empty()) {
            ui.label(reason);
        }
        ui.horizontal_wrapped(|ui| {
            let playing = d.preview_index == Some(i);
            let label = if playing { l("Стоп", "Stop") } else { l("Смотреть", "Preview") };
            if button(app, ui, &format!("shorts.preview.{i}"), label, valid) {
                if playing {
                    app.stop();
                    clear(app, d);
                } else if let Err(e) = preview(app, d, status, i) {
                    d.message = e;
                }
            }
            if button(app, ui, &format!("shorts.edit.{i}"), l("Склейки", "Edit cuts"), valid && d.edit_index.is_none()) {
                d.edit_parts = cuts.clone();
                d.edit_index = Some(i);
                d.message.clear();
            }
            if button(app, ui, &format!("shorts.variants.{i}"), l("Версии", "Variants"), valid && d.edit_index.is_none()) {
                d.selected = BTreeSet::from([i]);
                d.page = "design".into();
                d.sample_part = 0;
            }
        });
        if d.edit_index == Some(i) {
            edit(app, ui, d, status, i);
        }
    });
}

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value) {
    if busy(status) {
        return;
    }
    let proposals = rows(status);
    if proposals.is_empty() {
        ui.label(l("Запустите поиск, чтобы здесь появились сюжеты.", "Run a search to see stories here."));
        return;
    }
    if status["valid"] != true {
        ui.colored_label(ui.visuals().error_fg_color, l("Исходник изменился. Повторите анализ.", "The source changed. Analyze again."));
    }
    let source = status["source"].as_u64().and_then(|id| app.session.project.item(ItemId(id))).map(|s| s.name.as_str()).unwrap_or("—");
    let speech = match status["transcriptSource"].as_str() {
        Some("project") => l("Текст из проекта", "Project transcript"),
        Some("captions") => l("Субтитры", "Captions"),
        Some("srt") => "SRT",
        Some("visual") => l("Без речи", "No transcript"),
        Some("cache") => l("Сохранённая расшифровка", "Cached transcript"),
        _ => l("Распознанная речь", "Transcribed audio"),
    };
    ui.strong(format!("{source}  ·  {speech}"));
    ui.small(l(
        "Оценка отражает интерес и связность сюжета. При просмотре отрезки идут в порядке монтажа.",
        "Scores reflect interest and coherence. Preview plays the parts in edit order.",
    ));
    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::DragValue::new(&mut d.top).range(1..=12));
        app.auto.add_response("shorts.top", &r, "Top N");
        if button(app, ui, "shorts.selectTop", l("Лучшие", "Select top"), true) {
            d.selected = (0..proposals.len()).take(d.top as usize).collect();
        }
        if button(app, ui, "shorts.selectAll", l("Все", "All"), true) {
            d.selected = (0..proposals.len()).collect();
        }
        if button(app, ui, "shorts.clearSelection", l("Снять", "Clear"), !d.selected.is_empty()) {
            d.selected.clear();
        }
        ui.label(format!("{} / {}", d.selected.len(), proposals.len()));
    });
    for (i, p) in proposals.iter().enumerate() {
        ui.push_id(i, |ui| story(app, ui, d, status, i, p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_single_ranges_and_ordered_stories() {
        assert_eq!(parts(&json!({"startMs":200,"endMs":800,"parts":[]})).unwrap(), vec![(200, 800)]);
        assert_eq!(parts(&json!({"parts":[{"startMs":900,"endMs":1300},{"startMs":30,"endMs":500}]})).unwrap(), vec![(900, 1300), (30, 500)]);
    }
    #[test]
    fn rejects_invalid_and_oversized_timecodes() {
        for p in [json!({"parts":[null]}), json!({"startMs":3,"endMs":3}), json!({"startMs":-1,"endMs":20}), json!({"startMs":1,"endMs":i64::MAX})] {
            assert!(parts(&p).is_err());
        }
    }
}
