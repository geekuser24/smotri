//! Manual audio cleanup and take review, backed by the same command system as automation.
use crate::FilmcraftApp;
use filmcraft_time::Tick;
use serde_json::{Value, json};
#[derive(Default)]
pub struct State {
    silence: Option<Dialog>,
    duplicates: Option<Dialog>,
    preview_end: Option<Tick>,
}
pub struct Dialog {
    duplicates: bool,
    threshold: f32,
    minimum: f32,
    similarity: f64,
    analysis_settings: Option<(u64, f64)>,
    padding: f32,
    auto: bool,
    protect: bool,
    page: usize,
    last_job: Option<u64>,
    excluded: std::collections::BTreeSet<usize>,
    error: String,
    message: String,
}
fn label(ru: &'static str, en: &'static str) -> &'static str {
    if crate::i18n::current() == crate::i18n::Language::Ru { ru } else { en }
}
impl Dialog {
    fn new(duplicates: bool) -> Self {
        Self {
            duplicates,
            threshold: -42.,
            minimum: 400.,
            similarity: 80.,
            analysis_settings: None,
            padding: 120.,
            auto: true,
            protect: false,
            page: 0,
            last_job: None,
            excluded: Default::default(),
            error: String::new(),
            message: String::new(),
        }
    }
}
pub fn open(app: &mut FilmcraftApp, duplicates: bool) -> Result<Value, String> {
    app.show_panel(if duplicates { crate::dock::PanelKind::DuplicateTakes } else { crate::dock::PanelKind::SilenceRemoval });
    Ok(Value::Null)
}
pub fn tick(app: &mut FilmcraftApp) {
    if app.audio_cleanup.preview_end.is_some() && !app.playback.playing {
        app.audio_cleanup.preview_end = None;
    }
    if app.audio_cleanup.preview_end.is_some_and(|end| app.session.playhead() >= end) {
        app.stop();
        app.audio_cleanup.preview_end = None;
    }
}
fn button(app: &mut FilmcraftApp, ui: &mut egui::Ui, duplicates: bool, id: &str, text: &str, enabled: bool) -> bool {
    let r = ui.add_enabled(enabled, egui::Button::new(text));
    let id = id.replacen("cleanup.", if duplicates { "cleanup.duplicates." } else { "cleanup.silence." }, 1);
    app.auto.add_response(&id, &r, text);
    r.clicked()
}
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: egui::Rect, duplicates: bool) {
    let ctx = ui.ctx().clone();
    let mut d = if duplicates { app.audio_cleanup.duplicates.take() } else { app.audio_cleanup.silence.take() }.unwrap_or_else(|| Dialog::new(duplicates));
    let mut status = filmcraft_engine::audio_cleanup::inspect(&mut app.session, &Value::Null).unwrap_or(Value::Null);
    let busy = !status.is_null() && !status["finished"].as_bool().unwrap_or(true);
    if status["duplicates"].as_bool() != Some(duplicates) {
        status = Value::Null;
    }
    let job = status["job"].as_u64();
    if d.last_job != job {
        d.last_job = job;
        d.excluded.clear();
        d.page = 0;
        d.analysis_settings = None;
    }
    let analysis = status.get("analysis").filter(|a| !a.is_null());
    if d.auto
        && let Some(value) = analysis.and_then(|a| a["threshold_db"].as_f64())
    {
        d.threshold = value as f32;
    }
    let running = !status.is_null() && !status["finished"].as_bool().unwrap_or(true);
    let valid = status["valid"].as_bool().unwrap_or(false);
    if running {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if duplicates && let Some(a) = analysis {
        let settings = (status["job"].as_u64().unwrap_or(0), a["similarity_percent"].as_f64().unwrap_or(80.));
        if d.analysis_settings != Some(settings) {
            d.similarity = settings.1;
            d.analysis_settings = Some(settings);
        }
    }
    let mut regroup = false;
    let mut pending_similarity = false;
    let mut cancel = false;
    let mut analyze = false;
    let mut apply = None;
    let mut preview = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(8.)), |ui| {
        egui::ScrollArea::vertical().id_salt(("cleanup", duplicates)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.heading(if d.duplicates {
                label("Удалить дубли", "Remove duplicate takes")
            } else {
                label("Удалить тишину", "Remove silence")
            });
            ui.label(format!("{}: {}", label("Выделено клипов", "Selected clips"), app.session.state.selection.len()));
            if d.duplicates {
                ui.label(label(
                    "Прослушай варианты и оставь нужный дубль. Остальные удалятся со сдвигом. Cmd+Z — отменить.",
                    "Preview takes and keep one. The others are ripple-deleted. Undo is available.",
                ));
                let r = ui.add_enabled(
                    !busy && (analysis.is_none() || status["canRegroup"].as_bool().unwrap_or(false)),
                    egui::Slider::new(&mut d.similarity, 50.0..=100.0).integer().suffix(" %")
                        .text(label("Совпадение дублей", "Take similarity")),
                );
                app.auto.add_response("cleanup.duplicates.similarity", &r, "Take similarity");
                ui.small(label(
                    "Регистр и пунктуация не учитываются. Ниже процент — больше вариантов с отличающимися словами. Смысл может различаться: прослушай перед удалением.",
                    "Case and punctuation are ignored. Lower percentages allow more word differences. Meaning may differ: preview before deleting.",
                ));
                pending_similarity = analysis.and_then(|a| a["similarity_percent"].as_f64()).is_some_and(|v| (v - d.similarity).abs() > 0.001);
                if analysis.is_some() {
                    regroup = button(app, ui, true, "cleanup.regroup", label("Пересчитать совпадения", "Recalculate matches"),
                        valid && !busy && pending_similarity && status["canRegroup"].as_bool().unwrap_or(false));
                    if pending_similarity {
                        ui.small(label("Пересчитай совпадения перед выбором дубля. Повторная расшифровка не нужна.",
                            "Recalculate before choosing a take. No new transcription is needed."));
                    }
                    if !status["canRegroup"].as_bool().unwrap_or(false) {
                        ui.small(label("Чтобы изменить порог после удаления дублей, запусти новый анализ.",
                            "Analyze again to change the threshold after deleting takes."));
                    }
                }

            } else {
                let mut changed = false;
                ui.add_enabled_ui(!running, |ui| {
                    let r = ui.checkbox(&mut d.auto, label("Автоподбор порога по звуку (локально)", "Auto-detect threshold from audio (local)"));
                    changed |= r.changed();
                    app.auto.add_response("cleanup.auto", &r, "Auto threshold");
                    let r = ui
                        .add_enabled(!d.auto, egui::Slider::new(&mut d.threshold, -80.0..=-10.0).text(label("Порог тишины, dBFS", "Silence threshold, dBFS")));
                    changed |= r.changed();
                    app.auto.add_response("cleanup.threshold", &r, "Threshold");
                    let r = ui.add(egui::Slider::new(&mut d.minimum, 100.0..=3000.0).text(label("Минимальная пауза, мс", "Minimum silence, ms")));
                    changed |= r.changed();
                    app.auto.add_response("cleanup.minimum", &r, "Minimum silence");
                    let r = ui.add(egui::Slider::new(&mut d.padding, 40.0..=500.0).text(label("Отступ от звука, мс", "Sound padding, ms")));
                    changed |= r.changed();
                    app.auto.add_response("cleanup.padding", &r, "Padding");
                    let r =
                        ui.checkbox(&mut d.protect, label("Защитить слова по расшифровке", "Protect words using transcription"));
                    changed |= r.changed();
                    app.auto.add_response("cleanup.protectSpeech", &r, "Protect speech");
                });
                ui.small(label(
                    "Без расшифровки паузы определяются на устройстве.",
                    "Without transcription, pauses are detected on this device.",
                ));
                if changed && !status.is_null() {
                    let _ = app.session.execute("audioCleanup.cancel", json!({}));
                }
            }
            if (d.duplicates || d.protect) && app.session.speech_host.is_some() {
                let name = crate::panels::settings::speech_label(app);
                let r = ui.link(&name);
                app.auto.add_response(if duplicates {"cleanup.duplicates.model"} else {"cleanup.silence.model"}, &r, &name);
                if r.clicked() && let Err(e)=crate::menus::invoke(app,&ctx,"app.settings.mediaAnalysis",json!({})){ d.error=e; }
            }
            ui.horizontal_wrapped(|ui| {
                analyze = button(
                    app,
                    ui,
                    d.duplicates,
                    "cleanup.analyze",
                    label("Анализ выделенных клипов", "Analyze selected clips"),
                    !busy && !app.session.state.selection.is_empty(),
                );
                if running {
                    ui.spinner();
                    ui.label(format!("{}%", status["progress"].as_u64().unwrap_or(0)));
                }
            });
            if running && let Some(stage) = status["status"].as_str() {
                ui.small(crate::i18n::t(stage));
            }
            if let Some(e) = status["error"].as_str() {
                ui.colored_label(egui::Color32::LIGHT_RED, crate::i18n::t(e));
            }
            if !d.message.is_empty() {
                ui.label(&d.message);
            }
            if !d.error.is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, crate::i18n::t(&d.error));
            }
            if !status.is_null() && !valid {
                ui.colored_label(egui::Color32::YELLOW, label("Проект изменился. Запусти анализ заново.", "Project changed. Analyze again."));
            }
            if let Some(a) = analysis {
                if !d.duplicates {
                    let ranges = a["ranges"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                    let selected = ranges.len().saturating_sub(d.excluded.len());
                    let total:f64 = ranges.iter().enumerate().filter(|(i,_)| !d.excluded.contains(i))
                        .filter_map(|(_,range)| range["duration"].as_i64()).map(|n| Tick(n).seconds()).sum();
                    ui.label(format!("{} {selected} / {}  ·  {total:.2} {}", label("Пауз к удалению", "Silences to remove"), ranges.len(),label("с","s")));
                    if !ranges.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            if button(app,ui,false,"cleanup.selectAll",label("Выбрать все","Select all"),selected<ranges.len()){
                                d.excluded.clear();
                            }
                            if button(app,ui,false,"cleanup.selectNone",label("Снять все","Deselect all"),selected>0){
                                d.excluded=(0..ranges.len()).collect();
                            }
                        });
                        egui::ScrollArea::vertical().id_salt("cleanup_silences").max_height(190.).show_rows(ui,26.,ranges.len(),|ui,rows| {
                            for i in rows {
                                let Some(range)=ranges.get(i) else{continue};
                                let (Some(a),Some(n))=(range["start"].as_i64(),range["duration"].as_i64()) else{continue};
                                ui.horizontal(|ui| {
                                    let mut include=!d.excluded.contains(&i);
                                    let r=ui.checkbox(&mut include,format!("{:02}:{:05.2}  ·  {:.2} {}",(Tick(a).seconds()/60.).floor().max(0.) as u64,Tick(a).seconds()%60.,Tick(n).seconds(),label("с","s")));
                                    app.auto.add_response(&format!("cleanup.silence.include.{i}"),&r,"Remove pause");
                                    if r.changed() {if include{d.excluded.remove(&i);}else{d.excluded.insert(i);}}
                                    if button(app,ui,false,&format!("cleanup.preview.{i}"),label("▶ Слушать","▶ Preview"),valid && !busy){
                                        preview=Some(json!({"range":i,"job":job}));
                                    }
                                });
                            }
                        });
                    }
                    ui.label(format!(
                        "{}: {:.1} dBFS · {}: {:.1} dBFS · {}: {:.1} dBFS",
                        label("Тихие участки", "Quiet level"),
                        a["noise_db"].as_f64().unwrap_or(-120.),
                        label("Звук", "Sound level"),
                        a["peak_db"].as_f64().unwrap_or(-120.),
                        label("Порог", "Threshold"),
                        a["threshold_db"].as_f64().unwrap_or(-42.)
                    ));
                    if button(
                        app,
                        ui,
                        d.duplicates,
                        "cleanup.apply",
                        label("OK — удалить тишину со сдвигом", "OK — ripple-delete silence"),
                        valid && !busy && d.excluded.len()<ranges.len(),
                    ) {
                        apply = Some(json!({"job":job,"exclude":d.excluded}));
                    }
                } else {
                    let groups = a["groups"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                    d.page = d.page.min(groups.len().saturating_sub(1));
                    if groups.is_empty() {
                        ui.label(label("Безопасных повторных дублей не найдено.", "No safely bounded repeated takes found."));
                    }
                    ui.small(format!("{} {}", label("Найдено фраз","Phrases found"),status["candidateCount"].as_u64().unwrap_or(0)));
                    if !groups.is_empty() {
                        ui.horizontal(|ui| {
                            if button(app, ui, d.duplicates, "cleanup.previous", "←", d.page > 0) {
                                d.page -= 1;
                            }
                            ui.label(format!("{} {} / {}", label("Группа", "Group"), d.page + 1, groups.len()));
                            if button(app, ui, d.duplicates, "cleanup.next", "→", d.page + 1 < groups.len()) {
                                d.page += 1;
                            }
                        });
                    }
                    if let Some(group) = groups.get(d.page) {
                        ui.label(format!("{}: {:.1}%", label("Минимальное совпадение в группе", "Minimum match in group"),
                            group["similarity_percent"].as_f64().unwrap_or(100.)));
                        let resolved = group["resolved"].as_bool().unwrap_or(false);
                        if resolved {
                            ui.label(label("Готово — выбранный дубль сохранён.", "Done — selected take kept."));
                        }
                        egui::ScrollArea::vertical().max_height(270.).show(ui, |ui| {
                            if let Some(takes) = group["takes"].as_array() {
                                for (i, t) in takes.iter().enumerate() {
                                    ui.group(|ui| {
                                        let length=Tick(t["end"].as_i64().unwrap_or_default().saturating_sub(t["start"].as_i64().unwrap_or_default())).seconds();
                                        ui.label(format!("{} {}  ·  {:.2} {}", label("Дубль", "Take"), i + 1,length,label("с","s")));
                                        ui.label(t["text"].as_str().unwrap_or(""));
                                        ui.horizontal_wrapped(|ui| {
                                            if button(
                                                app,
                                                ui,
                                                d.duplicates,
                                                &format!("cleanup.preview.{i}"),
                                                label("▶ Прослушать / посмотреть", "▶ Preview"),
                                                valid && !resolved && !pending_similarity,
                                            ) {
                                                preview = Some(json!({"job":job,"similarityPercent":d.similarity,"group":d.page,"take":i}));
                                            }
                                            if button(
                                                app,
                                                ui,
                                                d.duplicates,
                                                &format!("cleanup.keep.{i}"),
                                                label("Оставить этот дубль", "Keep this take"),
                                                valid && !resolved && !pending_similarity,
                                            ) {
                                                apply = Some(json!({"job":job,"similarityPercent":d.similarity,"group":d.page,"keep":i}));
                                            }
                                        });
                                    });
                                }
                            }
                        });
                    }
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                if button(app, ui, d.duplicates, "cleanup.stop", label("■ Стоп", "■ Stop"), app.playback.playing) {
                    app.stop();
                    app.audio_cleanup.preview_end = None;
                }
                cancel = button(app, ui, d.duplicates, "cleanup.cancel", label("Сбросить анализ", "Reset analysis"), !status.is_null());
            });
        });
    });
    if analyze {
        app.stop();
        app.audio_cleanup.preview_end = None;
        d.message.clear();
        let p = json!({"duplicates":d.duplicates,"similarityPercent":d.similarity,"thresholdDb":d.threshold,"minimumMs":d.minimum,"paddingMs":d.padding,"autoThreshold":d.auto,"protectSpeech":d.protect});
        match app.session.execute("audioCleanup.analyze", p) {
            Ok(_) => {
                d.error.clear();
                d.page = 0;
            }
            Err(e) => d.error = e.to_string(),
        }
    }
    if regroup {
        app.stop();
        app.audio_cleanup.preview_end = None;
        match app.session.execute("audioCleanup.regroup", json!({"job":job,"similarityPercent":d.similarity})) {
            Ok(_) => {
                d.page = 0;
                d.error.clear();
                d.message = label("Совпадения пересчитаны без повторной расшифровки.", "Matches recalculated without retranscription.").into();
            }
            Err(e) => d.error = e.to_string(),
        }
    }
    if let Some(p) = preview
        && let Err(e) = preview_command(app, &p)
    {
        d.error = e;
    }
    if let Some(p) = apply {
        app.stop();
        app.audio_cleanup.preview_end = None;
        match app.session.execute("audioCleanup.apply", p) {
            Ok(_) => {
                d.error.clear();
                if d.duplicates {
                    d.page += 1;
                } else {
                    d.message = label("Готово. Тишина удалена. Cmd+Z — отменить.", "Done. Silence removed. Undo is available.").into();
                }
            }
            Err(e) => d.error = e.to_string(),
        }
    }
    if cancel {
        app.stop();
        app.audio_cleanup.preview_end = None;
        let _ = app.session.execute("audioCleanup.cancel", json!({}));
        d.error.clear();
        d.message.clear();
    }
    if duplicates {
        app.audio_cleanup.duplicates = Some(d);
    } else {
        app.audio_cleanup.silence = Some(d);
    }
}

/// Shared voice/UI take preview with an explicit playback stop boundary.
pub fn preview_command(app: &mut FilmcraftApp, p: &Value) -> Result<Value, String> {
    let v = app.session.execute("audioCleanup.preview", p.clone()).map_err(|e| e.to_string())?;
    let a = v["start"].as_i64().ok_or("Invalid take start")?;
    let b = v["end"].as_i64().ok_or("Invalid take end")?;
    app.stop();
    let margin = if p.get("range").is_some() { Tick::from_units(500, 1000).0 } else { 0 };
    let begin = Tick(a.saturating_sub(margin).max(0));
    let end = Tick(b.saturating_add(margin)).min(app.session.active_sequence().map_or(Tick(b), |seq| seq.duration()));
    app.session.set_playhead(begin);
    app.audio_cleanup.preview_end = Some(end);
    app.play(1.);
    Ok(v)
}

/// Voice commands from a visible review must respect the same choices as its button.
pub(crate) fn review_params(app: &mut FilmcraftApp, params: &mut Value) -> Result<(), String> {
    if !params.is_object() {
        return Err("Invalid review parameters".to_owned());
    }
    let status = filmcraft_engine::audio_cleanup::inspect(&mut app.session, &Value::Null).map_err(|e| e.to_string())?;
    if let Some(d) = app.audio_cleanup.silence.as_ref()
        && d.last_job.is_some()
        && d.last_job == status["job"].as_u64()
        && !d.excluded.is_empty()
        && params.as_object().is_some_and(|p| p.is_empty())
    {
        *params = json!({"job":d.last_job,"exclude":d.excluded});
    }
    if let Some(d) = app.audio_cleanup.duplicates.as_ref()
        && d.last_job.is_some()
        && d.last_job == status["job"].as_u64()
        && params.get("group").is_some()
        && params.get("similarityPercent").is_none()
    {
        params["similarityPercent"] = json!(d.similarity);
    }
    Ok(())
}
