use super::*;

pub(super) fn source(app: &FilmcraftApp, d: &State) -> Option<ItemId> {
    if d.scope == "sequence" { d.source } else { app.session.state.active_sequence }
}

pub fn analysis_params(app: &FilmcraftApp, d: &State) -> Value {
    let mut p = json!({"sequence":source(app,d),"duration":d.duration,
        "scope":if d.scope=="active"{"sequence"}else{d.scope.as_str()},
        "analyst":d.analyst,"trackCamera":d.options.auto_camera,"speech":d.speech,"limit":d.limit});
    if !d.model.trim().is_empty() && d.analyst != "local" {
        p["model"] = json!(d.model.trim());
    }
    if d.speech == "auto" && !d.srt.trim().is_empty() {
        p["srt"] = json!(d.srt.trim());
    }
    p
}

pub fn start_analysis(app: &mut FilmcraftApp, d: &mut State) -> Result<Value, String> {
    let id = source(app, d).ok_or(l("Выберите исходную секвенцию", "Select a source sequence"))?;
    let params = analysis_params(app, d);
    let r = app.session.execute("shorts.analyze", params).map_err(|e| e.to_string())?;
    if d.preview_end.is_some() {
        app.stop();
        review::clear(app, d);
    }
    d.current_job = r["job"].as_u64();
    d.source = Some(id);
    d.message.clear();
    d.selected.clear();
    d.edit_index = None;
    d.edit_parts.clear();
    d.sample_part = 0;
    d.page = "review".into();
    Ok(r)
}

fn range(app: &FilmcraftApp, d: &State) -> Option<(Tick, Tick)> {
    let seq = app.session.project.sequence(source(app, d)?)?;
    if d.scope != "selection" {
        return Some((Tick::ZERO, seq.duration()));
    }
    let mut from = Tick::MAX;
    let mut to = Tick::ZERO;
    for (_, clip) in app.session.state.selection.iter().filter_map(|id| seq.find_item(*id)) {
        from = from.min(clip.start);
        to = to.max(clip.end());
    }
    (to > from).then_some((from, to))
}

pub(super) fn ready(app: &FilmcraftApp, d: &State) -> bool {
    range(app, d).is_some_and(|(a, b)| b > a)
}

fn input(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State) {
    ui.strong(l("Что анализировать", "Source"));
    choice(
        app,
        ui,
        "shorts.scope",
        &mut d.scope,
        &[
            ("active", l("Текущая секвенция целиком", "Entire active sequence")),
            ("selection", l("Выделенные клипы", "Selected clips")),
            ("sequence", l("Другая секвенция", "Choose a sequence")),
        ],
    );
    if d.scope != "sequence" || d.source.is_none() {
        d.source = app.session.state.active_sequence;
    }
    if d.scope == "sequence" {
        let title = d.source.and_then(|id| app.session.project.item(id)).map(|i| i.name.as_str()).unwrap_or("—");
        let r = combo(ui, "shorts.sequence", title).show_ui(ui, |ui| {
            for item in app.session.project.sequences() {
                let r = ui.selectable_value(&mut d.source, Some(item.id), &item.name);
                app.auto.add_response(&format!("shorts.sequence.{}", item.id.0), &r, &item.name);
            }
        });
        app.auto.add_response("shorts.sequence", &r.response, "Source sequence");
    }
    if let Some((from, to)) = range(app, d) {
        let name = d.source.and_then(|id| app.session.project.item(id)).map(|i| i.name.as_str()).unwrap_or("—");
        let times = format!("{} – {}", clock(from.to_units_floor(1000)), clock(to.to_units_floor(1000)));
        ui.label(RichText::new(format!("{name}  ·  {times}")).color(app.tokens.hot_text));
        if d.scope == "selection" {
            ui.small(l(
                "Весь интервал от первого до последнего выделенного клипа со всеми видимыми слоями и звуком.",
                "The full range from the first to the last selected clip, with visible layers and mixed audio.",
            ));
        }
        if to <= from {
            ui.small(l("Секвенция пуста", "Empty sequence"));
        }
    } else {
        ui.small(if d.scope == "selection" {
            l("Выделите клип на таймлайне", "Select a clip on the timeline")
        } else {
            l("Откройте секвенцию", "Open a sequence")
        });
    }
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.label(l("Длина до", "Length up to"));
        for sec in [30, 60, 90] {
            let r = ui.selectable_value(&mut d.duration, sec, format!("{sec} {}", l("с", "s")));
            app.auto.add_response(&format!("shorts.duration.{sec}"), &r, "Maximum duration");
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(l("Лучших сюжетов", "Top stories"));
        ui.spacing_mut().slider_width = (ui.available_width() - 50.).clamp(50., 160.);
        let r = ui.add(egui::Slider::new(&mut d.limit, 1..=12));
        app.auto.add_response("shorts.limit", &r, "Number of stories");
    });
    check(app, ui, "shorts.trackCamera", &mut d.options.auto_camera, l("Найти веб-камеру на устройстве", "Find webcam on this device"));
}

fn speech(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, action: &mut Action) {
    ui.strong(l("Речь и субтитры", "Speech and captions"));
    if d.srt.is_empty() {
        choice(
            app,
            ui,
            "shorts.speech",
            &mut d.speech,
            &[
                ("auto", l("Использовать готовый текст, если есть", "Reuse existing text when available")),
                ("fresh", l("Распознать речь заново", "Transcribe audio again")),
                ("visual", l("Без распознавания речи", "Skip speech recognition")),
            ],
        );
        if d.speech == "auto" {
            ui.small(l(
                "Сначала ищем расшифровку и субтитры в проекте. Если текста нет, используем модель речи.",
                "Check project transcripts and captions first. Use the speech model if neither is available.",
            ));
        }
        if d.speech != "visual" {
            let prefs = &app.session.prefs.media_analysis;
            let cloud = match prefs.provider.as_str() {
                "eleven" => Some("ElevenLabs · Scribe v2"),
                "auto" if !matches!(d.analyst.as_str(), "local" | "ollama") && app.jarvis.host.as_ref().is_some_and(|h| h.has_key()) => {
                    Some("ElevenLabs · Scribe v2")
                }
                "whisper" => Some("OpenAI · Whisper 1"),
                _ => None,
            };
            if let Some(name) = cloud {
                ui.label(name);
                ui.small(l(
                    "При распознавании аудио отправится в этот сервис. Возможна оплата.",
                    "Transcription sends audio to this provider. Charges may apply.",
                ));
            } else {
                let model = if prefs.provider == "tinyasr" { "TinyASR" } else { prefs.local_model() };
                ui.label(format!("{}  ·  {}", l("На компьютере", "On device"), model));
            }
        }
        ui.horizontal_wrapped(|ui| {
            if button(app, ui, "shorts.speechSettings", l("Модель речи и загрузка", "Speech model & download"), true) {
                *action = Action::Settings("mediaAnalysis");
            }
            if button(app, ui, "shorts.srt", l("Открыть SRT", "Open SRT"), true) {
                *action = Action::Srt;
            }
        });
    } else {
        let file = std::path::Path::new(&d.srt).file_name().and_then(|s| s.to_str()).unwrap_or("SRT");
        ui.label(file).on_hover_text(&d.srt);
        ui.small(l("Берём текст и таймкоды из SRT. Распознавание не требуется.", "Use SRT text and timings without speech recognition."));
        ui.horizontal_wrapped(|ui| {
            if button(app, ui, "shorts.srt", l("Заменить SRT", "Replace SRT"), true) {
                *action = Action::Srt;
            }
            if button(app, ui, "shorts.clearSrt", l("Отключить", "Remove"), true) {
                d.srt.clear();
            }
        });
    }
}

fn analyst(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, action: &mut Action) {
    ui.strong(l("Кто отбирает моменты", "Story selection"));
    let old = d.analyst.clone();
    choice(
        app,
        ui,
        "shorts.analyst",
        &mut d.analyst,
        &[("local", l("Smotri · локально", "Smotri · local")), ("openai", "OpenAI"), ("gemini", "Google Gemini"), ("grok", "xAI · Grok"), ("ollama", "Ollama")],
    );
    if old != d.analyst {
        d.model = if d.analyst == "ollama" { "qwen3:4b".into() } else { String::new() };
    }
    if d.analyst == "local" {
        ui.small(l(
            "Встроенный анализ без API. Модель речи настраивается отдельно.",
            "Built-in analysis needs no API. Speech recognition is configured separately.",
        ));
    } else {
        let hint = if d.analyst == "ollama" {
            l("Имя установленной модели", "Installed model name")
        } else {
            l("Модель по умолчанию", "Default model")
        };
        let r = ui.add(egui::TextEdit::singleline(&mut d.model).hint_text(hint).char_limit(128).desired_width(f32::INFINITY));
        app.auto.add_response("shorts.model", &r, "Analysis model");
        if d.analyst == "ollama" {
            ui.small(l("Запустите Ollama с нужной моделью на этом компьютере.", "Run Ollama with this model on this computer."));
        } else {
            ui.small(l(
                "Текст, таймкоды и числовые показатели движения и громкости передаются выбранному сервису. Возможна оплата.",
                "This service receives timed text, motion and loudness metrics. Charges may apply.",
            ));
            if button(app, ui, "shorts.settings", l("Настроить ключи API", "Manage API keys"), true) {
                *action = Action::Settings("verticalVideos");
            }
        }
    }
}

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, action: &mut Action) {
    if ui.available_width() >= 575. {
        ui.columns_const(|[a, b]| {
            card(app.tokens, false).show(a, |ui| input(app, ui, d));
            card(app.tokens, false).show(a, |ui| analyst(app, ui, d, action));
            card(app.tokens, false).show(b, |ui| speech(app, ui, d, action));
        });
    } else {
        card(app.tokens, false).show(ui, |ui| input(app, ui, d));
        card(app.tokens, false).show(ui, |ui| speech(app, ui, d, action));
        card(app.tokens, false).show(ui, |ui| analyst(app, ui, d, action));
    }
}

pub(super) fn progress(app: &mut FilmcraftApp, ui: &mut Ui, d: &mut State, status: &Value) {
    let done = status["progress"].as_u64().unwrap_or(0).min(100);
    ui.add(egui::ProgressBar::new(done as f32 / 100.).show_percentage());
    ui.horizontal_wrapped(|ui| {
        ui.spinner();
        ui.small(crate::i18n::t(status["status"].as_str().unwrap_or(l("Анализ…", "Analyzing…"))));
        if button(app, ui, "shorts.cancel", l("Отменить", "Cancel"), true)
            && let Err(e) = app.session.execute("jobs.cancel", json!({"job":status["job"]}))
        {
            d.message = e.to_string();
        }
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
}
