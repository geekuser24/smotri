//! Preference drafts contain configuration only. Credential fields live outside
//! the serialized dialog, and the same OpenAI draft is shared with Shorts.
use super::*;
use filmcraft_engine::settings::{INTERPRETERS, VOICE_PROVIDERS};
use serde_json::{Value, json};
pub(super) fn name(s: &str) -> &str {
    if s.is_empty() { i18n::t("Jarvis") } else { s }
}
impl Jarvis {
    pub(crate) fn begin_install(&mut self, model: &str) -> Result<(), String> {
        if self.installing.is_some() {
            return Err("Download in progress".into());
        }
        self.host.as_mut().ok_or("Voice control requires the desktop app")?.install(model)?;
        self.install_model = model.to_owned();
        self.install_message.clear();
        self.installing = Some(0);
        Ok(())
    }
}
pub(super) fn progress(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if app.jarvis.installing.is_none() {
        return;
    }
    ctx.request_repaint_after(Duration::from_millis(150));
    for _ in 0..104 {
        match app.jarvis.host.as_mut().and_then(|h| h.installation()) {
            Some(Ok(p)) if p < 100 => app.jarvis.installing = Some(p),
            Some(outcome) => {
                app.jarvis.installing = None;
                app.jarvis.install_message =
                    outcome.map_or_else(|e| i18n::t(&e).to_owned(), |_| format!("{} · {}", app.jarvis.install_model, tl!("Model installed")));
                app.status(app.jarvis.install_message.clone());
                break;
            }
            None => break,
        }
    }
}
fn effective_provider<'a>(app: &FilmcraftApp, provider: &'a str) -> &'a str {
    match provider {
        "auto" if !app.jarvis.key.trim().is_empty() || app.jarvis.host.as_ref().is_some_and(|h| h.has_key()) => "eleven",
        "auto" => "local",
        p => p,
    }
}

pub(super) fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, values: &mut Value) {
    let mut wake_name = values["jarvis"]["wakeName"].as_str().unwrap_or_default().to_owned();
    ui.horizontal(|ui| {
        ui.label(tl!("Wake name"));
        let r = ui.add(egui::TextEdit::singleline(&mut wake_name).char_limit(32).hint_text(tl!("Jarvis")).desired_width(200.));
        app.auto.add_response("settings.jarvis.wakeName", &r, "Wake name");
        if r.changed() {
            values["jarvis"]["wakeName"] = json!(wake_name);
        }
        let r = ui.button(tl!("Reset name"));
        app.auto.add_response("jarvis.resetName", &r, "Reset name");
        if r.clicked() {
            wake_name.clear();
            values["jarvis"]["wakeName"] = json!("");
        }
    });
    let mut provider = values["jarvis"]["provider"].as_str().unwrap_or("auto").to_string();
    ui.horizontal(|ui| {
        ui.label(tl!("Speech recognition"));
        let title = VOICE_PROVIDERS.iter().find(|(k, _)| *k == provider).map(|p| p.1).unwrap_or("—");
        let r = egui::ComboBox::from_id_salt("jarvis.provider").width(275.).selected_text(i18n::t(title)).show_ui(ui, |ui| {
            for &(id, label) in VOICE_PROVIDERS {
                let r = ui.selectable_value(&mut provider, id.to_string(), i18n::t(label));
                app.auto.add_response(&format!("jarvis.provider.{id}"), &r, label);
                if r.clicked() {
                    values["jarvis"]["provider"] = json!(id)
                }
            }
        });
        app.auto.add_response("settings.jarvis.provider", &r.response, "Speech recognition");
    });
    ui.small(match effective_provider(app, &provider) {
        "eleven" => tl!("Microphone audio streams to ElevenLabs while listening."),
        "tinyasr" => tl!("TinyASR detects the language offline. Say commands in Russian or English. No API key required."),
        "local" => tl!("Whisper recognizes speech on this computer. No API key required."),
        "live" => tl!("Speech streams to OpenAI. A pause ends the command."),
        _ => tl!("Each spoken phrase is sent to OpenAI after a pause."),
    });
    if provider == "tinyasr" {
        model_install(app, ui, "tinyasr", "speech.install");
    } else if matches!(provider.as_str(), "local" | "auto") {
        model_install(app, ui, "whisper-base", "jarvis.install");
    }
    if matches!(provider.as_str(), "eleven" | "auto") {
        shared_key_ui(app, ui);
    }
    ui.separator();
    for (field, title) in [("verifyChains", tl!("Confirm command chains")), ("interpret", tl!("Interpret unrecognized phrases with AI"))] {
        let mut on = values["jarvis"][field].as_bool().unwrap_or(false);
        let r = ui.checkbox(&mut on, title);
        app.auto.add_response(&format!("settings.jarvis.{field}"), &r, title);
        if r.changed() {
            values["jarvis"][field] = json!(on)
        }
    }
    let interpret = values["jarvis"]["interpret"] == true;
    let mut interpreter = values["jarvis"]["interpreter"].as_str().unwrap_or("openai").to_string();
    if interpret {
        ui.horizontal(|ui| {
            ui.label(tl!("Interpretation service"));
            let title = INTERPRETERS.iter().find(|(k, _)| *k == interpreter).map(|p| p.1).unwrap_or("—");
            let r = egui::ComboBox::from_id_salt("jarvis.interpreter").width(200.).selected_text(title).show_ui(ui, |ui| {
                for &(id, label) in INTERPRETERS {
                    let r = ui.selectable_value(&mut interpreter, id.to_owned(), label);
                    app.auto.add_response(&format!("jarvis.interpreter.{id}"), &r, label);
                    if r.changed() {
                        values["jarvis"]["interpreter"] = json!(id);
                    }
                }
            });
            app.auto.add_response("settings.jarvis.interpreter", &r.response, "Interpretation service");
        });
        ui.small(tl!("Only unrecognized requests addressed to the assistant are sent as text. Confirm each suggestion before editing. API fees may apply."));
        if matches!(interpreter.as_str(), "gemini" | "grok") {
            interpreter_key(app, ui, &interpreter);
        }
    }
    if (interpret && interpreter == "openai") || matches!(provider.as_str(), "live" | "gpt" | "whisper") {
        openai_field(app, ui, "jarvis.openaiKey");
        ui.small(tl!("Shared with Vertical Videos. OK saves the key. Cancel discards changes."));
    }
    ui.separator();
    ui.strong(tl!("Test a phrase without making changes"));
    let example = if i18n::current() == i18n::Language::Ru {
        "выдели второй клип, удали его, на его место поставь третий"
    } else {
        "select second clip then delete it then move the third clip in its place"
    };
    let r = ui.add(
        egui::TextEdit::singleline(&mut app.jarvis.probe).char_limit(512).desired_width(f32::INFINITY).hint_text(format!("{}, {example}", name(&wake_name))),
    );
    app.auto.add_response("jarvis.probe", &r, "Preview voice command");
    if !app.jarvis.probe.is_empty() {
        let text = wake(&wake_name, &app.jarvis.probe);
        let command = text.as_deref().unwrap_or(&app.jarvis.probe);
        if let Some(i) = parse(command) {
            ui.label(review::describe(&i));
        } else if interpret && review::eligible(command) {
            ui.small(tl!("No local match. This preview never calls the API."));
        } else {
            ui.small(tl!("No exact match. Try another phrase."));
        }
    }
    ui.add_space(6.);
    ui.label(i18n::t("Menu commands also accept their English or Russian menu name. Dialogs still require manual input."));
}

fn openai_field(app: &mut FilmcraftApp, ui: &mut egui::Ui, widget: &str) {
    let configured = app.session.shorts_analyst.as_ref().is_some_and(|s| s.configured());
    ui.label(format!("OpenAI · {}", if configured { tl!("API key configured") } else { tl!("API key not configured") }));
    let r = ui.add_enabled(
        !app.jarvis.active,
        egui::TextEdit::singleline(&mut app.shorts.key).char_limit(512).password(true).hint_text(tl!("OpenAI API key")).desired_width(420.),
    );
    app.auto.add_response(widget, &r, "OpenAI API key");

    if app.jarvis.active {
        ui.small(tl!("Turn Jarvis off before changing the API key"));
    }
}
fn model_install(app: &mut FilmcraftApp, ui: &mut egui::Ui, id: &str, widget: &str) {
    let Some(host) = app.jarvis.host.as_ref() else {
        ui.small(tl!("Speech models and API keys require the desktop app."));
        return;
    };
    let installed = host.local_installed(id);
    ui.horizontal_wrapped(|ui| {
        if let Some(percent) = app.jarvis.installing {
            ui.label(if app.jarvis.install_model == "tinyasr" { "TinyASR" } else { app.jarvis.install_model.as_str() });
            ui.add(egui::ProgressBar::new(f32::from(percent) / 100.).show_percentage().desired_width(220.));
        } else {
            let label = if installed {
                tl!("Verify and repair")
            } else if id == "tinyasr" {
                tl!("Install TinyASR")
            } else if id == "whisper-base" {
                tl!("Install Whisper base")
            } else {
                tl!("Install model")
            };
            let r = ui.button(label);
            app.auto.add_response(widget, &r, label);
            if r.clicked()
                && let Err(e) = menus::invoke(app, ui.ctx(), widget, json!({"model":id}))
            {
                app.jarvis.install_message = i18n::t(&e).to_owned();
                app.jarvis.install_model = id.to_owned();
            }
            if installed {
                ui.label(match id {
                    "tinyasr" => tl!("TinyASR is installed"),
                    "whisper-base" => tl!("Whisper base is installed"),
                    _ => tl!("Model installed"),
                });
            } else if let Some(size) = filmcraft_engine::settings::speech_model_size(id) {
                let mb = if id == "tinyasr" { format!("{:.2}", size as f64 / 1_000_000.) } else { size.div_ceil(1_000_000).to_string() };
                ui.small(tlf!("{mb} MB", mb = if i18n::current() == i18n::Language::Ru { mb.replace('.', ",") } else { mb }));
            }
        }
    });
    if id == "tinyasr" {
        ui.small(tl!("One download for Jarvis and media transcription."));
    }
    if id == app.jarvis.install_model && !app.jarvis.install_message.is_empty() && (!installed || !app.jarvis.install_message.ends_with(tl!("Model installed")))
    {
        ui.small(&app.jarvis.install_message);
    }
}
pub(crate) fn batch_settings(app: &mut FilmcraftApp, ui: &mut egui::Ui, values: &Value) {
    let provider = values["mediaAnalysis"]["provider"].as_str().unwrap_or("auto");
    let model = values["mediaAnalysis"]["whisperModel"].as_str().unwrap_or("whisper-base");
    if app.session.speech_host.is_none() {
        ui.small(tl!("Speech models and API keys require the desktop app."));
        return;
    }
    ui.small(tl!("Applies to transcripts, duplicate takes, speech protection and the audio step of Vertical Videos. Microphone recognition is configured separately in Jarvis."));
    if provider == "tinyasr" {
        ui.small(tl!("TinyASR works offline without an API key. Detect Russian, English or Ukrainian automatically, or choose a language below."));
        model_install(app, ui, "tinyasr", "speech.install");
    } else if effective_provider(app, provider) == "local" {
        ui.small(tl!("Audio is transcribed locally. No API key is needed."));
    } else {
        let service = if provider == "whisper" { "OpenAI · Whisper 1" } else { "ElevenLabs · Scribe v2" };
        ui.small(format!("{} · {}", service, tl!("Selected audio will be sent to this service. Charges may apply.")));
    }
    if provider == "whisper" {
        openai_field(app, ui, "settings.mediaAnalysis.openaiKey");
        ui.small(tl!("The OpenAI key is shared with Jarvis and Vertical Videos. Click OK to save."));
    }
    if matches!(provider, "auto" | "local") {
        model_install(app, ui, model, "speech.install");
    }
    if matches!(provider, "auto" | "eleven") {
        shared_key_ui(app, ui);
    }
}

fn interpreter_key(app: &mut FilmcraftApp, ui: &mut egui::Ui, interpreter: &str) {
    let configured = app.jarvis.host.as_ref().is_some_and(|h| h.has_interpreter_key(interpreter));
    let (label, key) = if interpreter == "gemini" { ("Google Gemini", &mut app.jarvis.gemini_key) } else { ("xAI · Grok", &mut app.jarvis.grok_key) };
    ui.label(format!("{label} · {}", if configured { tl!("API key configured") } else { tl!("API key not configured") }));
    let r = ui.add_enabled(
        !app.jarvis.active,
        egui::TextEdit::singleline(key)
            .id_salt(("interpreter-key", interpreter))
            .char_limit(512)
            .password(true)
            .hint_text(format!("{label} · API"))
            .desired_width(420.),
    );
    app.auto.add(&format!("settings.jarvis.{interpreter}Key"), r.rect, label);
    if app.jarvis.active {
        ui.small(tl!("Turn Jarvis off before changing the API key"));
    }
    ui.small(tl!("Click OK to save the key. Cancel discards changes."));
}

pub(crate) fn shared_interpreter_keys_ui(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    for provider in ["gemini", "grok"] {
        interpreter_key(app, ui, provider);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[derive(Default)]
    struct Host {
        installed: bool,
    }

    impl VoiceHost for Host {
        fn has_key(&self) -> bool {
            panic!("local setup must not access cloud credentials")
        }
        fn save_key(&mut self, _: &str) -> Result<(), String> {
            panic!("local setup must not change any key")
        }
        fn start(&mut self) -> Result<(), String> {
            panic!("install must not activate the microphone")
        }
        fn stop(&mut self) {}
        fn poll(&mut self) -> Option<Event> {
            None
        }
        fn local_installed(&self, id: &str) -> bool {
            self.installed && id == "tinyasr"
        }
        fn install(&mut self, id: &str) -> Result<(), String> {
            assert_eq!(id, "tinyasr");
            Ok(())
        }
        fn installation(&mut self) -> Option<Result<u8, String>> {
            self.installed = true;
            Some(Ok(100))
        }
    }

    impl filmcraft_engine::SpeechHost for Host {
        fn recognizer(&self, _: &str, _: &str) -> Arc<dyn filmcraft_speech::Transcriber> {
            panic!("settings must not start a transcription")
        }
    }

    #[test]
    fn tinyasr_install_in_jarvis_is_shared_with_media_settings() {
        use egui_kittest::{Harness, kittest::Queryable};
        i18n::set_current(i18n::Language::En);
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.jarvis.host = Some(Box::new(Host::default()));
        app.session.speech_host = Some(Arc::new(Host::default()));
        let mut h = Harness::builder().with_size(egui::vec2(850., 720.)).build_ui_state(
            |ui, app: &mut FilmcraftApp| {
                app.auto.begin_frame();
                progress(app, ui.ctx());
                let mut values = app.session.prefs.to_value();
                if app.jarvis.install_model.is_empty() {
                    show(app, ui, &mut values);
                } else {
                    batch_settings(app, ui, &values);
                }
            },
            app,
        );
        h.run_steps(3);
        assert!(h.state().auto.find("jarvis.apiKey").is_none());
        h.get_by_label("Install TinyASR").click();
        h.run_steps(4);
        assert_eq!(h.state().jarvis.install_model, "tinyasr");
        assert!(h.state().auto.find("jarvis.apiKey").is_none());
        assert!(h.query_by_label("TinyASR is installed").is_some());
        h.get_by_label("Verify and repair").click();
        h.run_steps(4);
        assert!(h.state().jarvis.installing.is_none());
        assert!(!h.state().jarvis.active);
    }
}
