//! Preference drafts contain configuration only. Credential fields live outside
//! the serialized dialog, and the same OpenAI draft is shared with Shorts.
use super::*;
use filmcraft_engine::settings::VOICE_PROVIDERS;
use serde_json::{Value, json};
pub(super) fn name(s: &str) -> &str {
    if s.is_empty() { i18n::t("Jarvis") } else { s }
}
impl Jarvis {
    pub(crate) fn begin_install(&mut self) -> Result<(), String> {
        if self.installing.is_some() {
            return Err("Download in progress".into());
        }
        self.host.as_mut().ok_or("Voice control requires the desktop app")?.install()?;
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
                app.jarvis.install_message = outcome.map_or_else(|e| e, |_| tl!("Whisper base is installed").to_owned());
                app.status(app.jarvis.install_message.clone());
                break;
            }
            None => break,
        }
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
    let eleven = app.jarvis.host.as_ref().is_some_and(|h| h.has_key()) || !app.jarvis.key.trim().is_empty();
    let effective = match provider.as_str() {
        "auto" if eleven => "eleven",
        "auto" => "local",
        p => p,
    };
    ui.small(match effective {
        "eleven" => tl!("Microphone audio streams to ElevenLabs while listening."),
        "local" => tl!("Whisper recognizes speech on this computer. No API key required."),
        "live" => tl!("Speech streams to OpenAI. A pause ends the command."),
        _ => tl!("Each spoken phrase is sent to OpenAI after a pause."),
    });
    if matches!(provider.as_str(), "local" | "auto") {
        let installed = app.jarvis.host.as_ref().is_some_and(|h| h.local_installed());
        ui.horizontal(|ui| {
            if let Some(percent) = app.jarvis.installing {
                ui.add(egui::ProgressBar::new(f32::from(percent) / 100.).show_percentage().desired_width(240.));
            } else {
                let label = if installed { tl!("Verify and repair") } else { tl!("Install Whisper base") };
                let r = ui.button(label);
                app.auto.add_response("jarvis.install", &r, label);
                if r.clicked()
                    && let Err(e) = menus::invoke(app, ui.ctx(), "jarvis.install", json!({}))
                {
                    app.jarvis.install_message = e
                }
                if installed {
                    ui.label(tl!("Whisper base is installed"));
                } else {
                    ui.small("Whisper base · 293 MB");
                }
            }
        });
        if !app.jarvis.install_message.is_empty() && (!installed || app.jarvis.install_message != tl!("Whisper base is installed")) {
            ui.small(&app.jarvis.install_message);
        }
    }
    if matches!(provider.as_str(), "eleven" | "auto") {
        shared_key_ui(app, ui);
    }
    ui.separator();
    for (field, title) in [("verifyChains", tl!("Confirm command chains")), ("interpret", tl!("Use OpenAI for unrecognized requests"))] {
        let mut on = values["jarvis"][field].as_bool().unwrap_or(false);
        let r = ui.checkbox(&mut on, title);
        app.auto.add_response(&format!("settings.jarvis.{field}"), &r, title);
        if r.changed() {
            values["jarvis"][field] = json!(on)
        }
    }
    let interpret = values["jarvis"]["interpret"] == true;
    if interpret {
        ui.small(tl!("Only unmatched addressed text goes to GPT for interpretation. Review and confirm before editing. API fees may apply."));
    }
    if interpret || matches!(provider.as_str(), "live" | "gpt" | "whisper") {
        let configured = app.session.shorts_analyst.as_ref().is_some_and(|s| s.configured());
        ui.label(format!("OpenAI · {}", if configured { tl!("API key configured") } else { tl!("API key not configured") }));
        let r = ui.add_enabled(
            !app.jarvis.active,
            egui::TextEdit::singleline(&mut app.shorts.key).char_limit(512).password(true).hint_text("OpenAI API key").desired_width(420.),
        );
        app.auto.add_response("jarvis.openaiKey", &r, "OpenAI API key");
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
        } else {
            ui.small(tl!("No exact match. Try another phrase."));
        }
    }
    ui.add_space(6.);
    ui.label(i18n::t("Menu commands also accept their English or Russian menu name. Dialogs still require manual input."));
}
