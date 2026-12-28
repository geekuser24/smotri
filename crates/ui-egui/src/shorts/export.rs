use super::*;
use filmcraft_engine::export_tools::QueueStatus;

fn queue(app: &FilmcraftApp, ui: &mut Ui, d: &State) {
    for job in app.session.export_queue.items.iter().rev().filter(|j| d.created.contains(&j.sequence)).take(40) {
        let label = match job.status {
            QueueStatus::Ready => l("В очереди", "Queued"),
            QueueStatus::Encoding => l("Экспорт", "Encoding"),
            QueueStatus::Done => l("Готово", "Done"),
            QueueStatus::Failed => l("Ошибка", "Failed"),
            QueueStatus::Cancelled => l("Отменено", "Cancelled"),
        };
        ui.label(format!("{label}  ·  {}", job.sequence_name));
        if matches!(job.status, QueueStatus::Ready | QueueStatus::Encoding) {
            if let Some(p) = job.job.and_then(|id| app.session.jobs.iter().find(|j| j.id == id)) {
                ui.add(egui::ProgressBar::new(p.progress.fraction()).show_percentage());
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(180));
        }
        if let Some(error) = &job.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
    }
}

fn sequence(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value, id: ItemId) {
    let Some(item) = app.session.project.item(id) else {
        return;
    };
    let name = item.name.clone();
    let matched = (|| {
        if status["valid"] != true || item.metadata.get("ShortSource")?.parse::<u64>().ok() != status["source"].as_u64() {
            return None;
        }
        let start = item.metadata.get("ShortStartMs")?.parse::<i64>().ok()?;
        let end = item.metadata.get("ShortEndMs")?.parse::<i64>().ok()?;
        rows(status).iter().position(|p| p["startMs"].as_i64() == Some(start) && p["endMs"].as_i64() == Some(end))
    })();
    let mut selected = d.export_selected.contains(&id);
    card(app.tokens, selected).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        check(app, ui, &format!("shorts.exportSelect.{}", id.0), &mut selected, &name);
        if selected {
            d.export_selected.insert(id);
        } else {
            d.export_selected.remove(&id);
        }
        if let Some(seq) = app.session.project.sequence(id) {
            let t = seq.duration().to_units_floor(1000);
            let resolution = format!("{} × {}  ·  {}", seq.settings.width, seq.settings.height, clock(t));
            ui.horizontal_wrapped(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(47., 66.), egui::Sense::hover());
                if ui.is_rect_visible(r)
                    && let Some((tex, size)) = app.thumbnail(ui.ctx(), id, Tick::from_units(t / 2, 1000), 96)
                {
                    let rect = Rect::from_center_size(r.center(), size * (r.width() / size.x.max(1.)).min(r.height() / size.y.max(1.)));
                    ui.painter().image(tex, rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)), Color32::WHITE);
                }
                ui.vertical(|ui| {
                    ui.small(resolution);
                    if button(app, ui, &format!("shorts.open.{}", id.0), l("Открыть секвенцию", "Open sequence"), true) {
                        app.stop();
                        review::clear(app, d);
                        if let Err(e) = app.session.execute("sequence.open", json!({"item":id})) {
                            d.message = e.to_string();
                        }
                    }
                    if let Some(index) = matched
                        && button(app, ui, &format!("shorts.moreVariants.{}", id.0), l("Ещё версии", "More variants"), true)
                    {
                        d.selected = BTreeSet::from([index]);
                        d.page = "design".into();
                        d.message.clear();
                    }
                });
            });
        }
    });
}

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value, action: &mut Action) {
    if d.created.is_empty() {
        ui.label(l(
            "Создайте секвенции в разделе «Стиль», затем отметьте нужные версии для экспорта.",
            "Create sequences in Style, then choose which versions to export.",
        ));
        return;
    }
    card(app.tokens, false).show(ui, |ui| {
        ui.strong(l("Папка экспорта", "Export folder"));
        let r = ui.add(egui::TextEdit::singleline(&mut d.folder).desired_width(f32::INFINITY).char_limit(4096));
        app.auto.add_response("shorts.folder", &r, "Export folder");
        ui.horizontal_wrapped(|ui| {
            if button(app, ui, "shorts.chooseFolder", l("Выбрать папку", "Choose folder"), true) {
                *action = Action::Folder;
            }
            ui.small(l("MP4 · H.264 · субтитры в кадре", "MP4 · H.264 · captions burned in"));
        });
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{} / {}", d.export_selected.len(), d.created.len()));
        if button(app, ui, "shorts.exportAll", l("Все", "All"), true) {
            d.export_selected = d.created.iter().copied().collect();
        }
        if button(app, ui, "shorts.exportNone", l("Снять", "Clear"), true) {
            d.export_selected.clear();
        }
    });
    if d.export_selected.len() > 40 {
        ui.colored_label(ui.visuals().error_fg_color, l("Выберите до 40 секвенций", "Choose up to 40 sequences"));
    }
    queue(app, ui, d);
    let ids = d.created.clone();
    if ui.available_width() >= 575. {
        for pair in ids.rchunks(2) {
            ui.columns_const(|[a, b]| {
                if let Some(&id) = pair.last() {
                    a.push_id(id.0, |ui| sequence(app, ui, d, status, id));
                }
                if let [id, _] = pair {
                    b.push_id(id.0, |ui| sequence(app, ui, d, status, *id));
                }
            });
        }
    } else {
        for id in ids.into_iter().rev() {
            ui.push_id(id.0, |ui| sequence(app, ui, d, status, id));
        }
    }
}
