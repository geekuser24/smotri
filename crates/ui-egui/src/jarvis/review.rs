//! A cloud result is always a proposal. It cannot be accepted after the
//! selection, playhead, active sequence or project changes.
use super::*;
use filmcraft_project::{ClipId, ItemId, Project};
use serde_json::Value;
use std::sync::Arc;

pub(super) struct Context {
    project: Arc<Project>,
    revision: u64,
    sequence: Option<ItemId>,
    selected: Vec<ClipId>,
    playhead: filmcraft_time::Tick,
    time: Instant,
    effect: Option<filmcraft_engine::EffectSel>,
    request: String,
}
impl Context {
    fn new(app: &FilmcraftApp) -> Self {
        Self {
            project: app.session.project.clone(),
            revision: app.session.revision,
            sequence: app.session.state.active_sequence,
            selected: app.session.state.selection.clone(),
            playhead: app.session.playhead(),
            time: Instant::now(),
            effect: app.session.state.selected_effect.clone(),
            request: String::new(),
        }
    }
    fn valid(&self, app: &FilmcraftApp) -> bool {
        Arc::ptr_eq(&self.project, &app.session.project)
            && self.revision == app.session.revision
            && self.sequence == app.session.state.active_sequence
            && self.selected == app.session.state.selection
            && self.playhead == app.session.playhead()
            && self.time.elapsed() < Duration::from_secs(30)
            && self.effect == app.session.state.selected_effect
            && !dialog_open(app)
            && !app.soundpad.previewing
    }
}
pub(super) struct Approval {
    context: Context,
    phrase: String,
    intent: Intent,
}
fn action(id: &str, p: &Value) -> String {
    let title = match id {
        "voice.deleteClip" if p["ripple"] == true => "Ripple Delete",
        "voice.deleteClip" => "Delete clip",
        "voice.selectClip" => "Select clip",
        "voice.reorder" if p["position"] == "deleted" => "Move to the deleted clip’s start",
        "voice.reorder" | "voice.moveClip" => "Move clip",
        "voice.effect" => "Add effect",
        "voice.selectEffect" => "Select effect",
        "jarvis.cleanupDuplicates" => "Analyze duplicate takes",
        "jarvis.cleanupSilence" => "Analyze silence",
        "edit.rippleDelete" | "voice.rippleDelete" => "Ripple Delete",
        "voice.splitHalf" => "Split in half",
        "voice.duration" => "Duration",
        "voice.parameter" => "Effect parameter",
        "voice.shake" => "Shaker",
        "jarvis.play" => "Play",
        "jarvis.pause" => "Pause",
        "jarvis.stop" => "Stop listening",
        "jarvis.askEffect" => "Name the effect",
        "playhead.set" if p.get("seconds").is_some() => "Go to time",
        "playhead.set" => "Go to frame",
        _ => filmcraft_engine::find_command(id).map(|s| s.label).or_else(|| menus::UI_COMMANDS.iter().find(|c| c.id == id).map(|c| c.label)).unwrap_or(id),
    };
    let mut parts = vec![i18n::t(title).to_owned()];
    let t = &p["target"];
    if let Some(n) = t["ordinal"].as_u64() {
        parts.push(format!("#{n}"))
    }
    if let Some(n) = t["track"].as_u64() {
        parts.push(format!("{}{n}", if t["kind"] == "audio" { "A" } else { "V" }))
    }
    if let Some(name) = t["name"].as_str() {
        parts.push(name.to_string())
    }
    if let Some(n) = p["frame"].as_i64() {
        parts.push(n.saturating_add(1).to_string())
    }
    if let Some(n) = p["position"].as_i64() {
        parts.push(format!("→ {n}"))
    }
    for key in ["effect", "param", "op", "value", "preset", "seconds", "frames"] {
        if let Some(v) = p.get(key) {
            let item = v.as_str().map_or_else(|| v.to_string(), |name| i18n::t(name).to_owned());
            parts.push(match key {
                "value" if p["effect"] == "volume" && p["param"] == "level" && v.is_number() => {
                    format!("{:.2} {}", v.as_f64().unwrap_or_default(), tl!("dB"))
                }
                "seconds" => format!("{} {}", item, tl!("sec")),
                "frames" => format!("{} {}", item, tl!("frames")),
                _ => item,
            });
        }
    }
    parts.join(" ")
}
pub(super) fn describe(intent: &Intent) -> String {
    if let Some(steps) = intent.params["steps"].as_array() {
        steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {}", i + 1, action(s["id"].as_str().unwrap_or_default(), &s["params"])))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        action(intent.id, &intent.params)
    }
}
pub(super) fn executed(intent: &Intent) -> String {
    format!("{} · {}", tl!("Command executed"), describe(intent).replace('\n', " → "))
}
pub(super) fn sensitive(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "sk-",
        "sk_",
        "aiza",
        "xai-",
        "api key",
        "api ключ",
        "api-ключ",
        "пароль",
        "password",
        "secret",
        "токен",
        "bearer ",
        "://",
        "www.",
        "/users/",
        "/home/",
        "@",
        "\\",
        "ignore previous",
        "игнорируй инструк",
    ]
    .iter()
    .any(|needle| t.contains(needle))
        || t.split_whitespace().any(|token| token.len() >= 32 && token.is_ascii() && token.chars().any(|c| c.is_ascii_digit()))
}
pub(super) fn eligible(text: &str) -> bool {
    if text.len() > 2048 || text.chars().count() > 512 || text.chars().any(char::is_control) || sensitive(text) {
        return false;
    }
    let n = normalize(text);
    n.chars().count() >= 3
        && !n.split_whitespace().any(|w| {
            matches!(
                w,
                "не" | "нет"
                    | "никак"
                    | "нельзя"
                    | "стоп"
                    | "остановись"
                    | "отмени"
                    | "отмена"
                    | "отменила"
                    | "подтверждаю"
                    | "подтверди"
                    | "cancel"
                    | "confirm"
                    | "never"
                    | "no"
                    | "stop"
                    | "not"
                    | "don't"
                    | "dont"
                    | "don"
                    | "ignore"
                    | "instead"
                    | "если"
                    | "if"
            )
        })
        && !matches!(n.as_str(), "ага" | "давай" | "пожалуйста" | "yes" | "okay" | "please")
}
fn feedback(app: &mut FilmcraftApp, s: &str) {
    app.jarvis.feedback = i18n::t(s).to_owned();
    app.jarvis.monitor.answer(&app.jarvis.feedback);
    app.status(app.jarvis.feedback.clone());
}
pub(super) fn ask(app: &mut FilmcraftApp, text: &str) {
    if app.jarvis.thinking.is_some()
        || app.jarvis.approval.is_some()
        || !app.jarvis.config.interpret
        || !eligible(text)
        || dialog_open(app)
        || app.soundpad.previewing
    {
        return;
    }
    let Some(host) = app.jarvis.host.as_mut() else { return };
    let now = Instant::now();
    if app.jarvis.last_ask.as_ref().is_some_and(|(key, at)| key == &normalize(text) && now.saturating_duration_since(*at) < Duration::from_secs(3)) {
        return;
    }
    match host.interpret(&app.jarvis.config.interpreter, text) {
        Ok(()) => {
            app.jarvis.last_ask = Some((normalize(text), now));
            app.jarvis.thinking = Some(Context { request: text.into(), ..Context::new(app) });
            feedback(app, "Preparing a suggestion…");
        }
        Err(e) => feedback(app, &e),
    }
}
pub(super) fn receive(app: &mut FilmcraftApp, value: Result<Option<String>, String>) {
    let Some(context) = app.jarvis.thinking.take() else { return };
    if !context.valid(app) {
        feedback(app, "Timeline changed. Repeat your request.");
        return;
    }
    let line = match value {
        Ok(Some(v)) if v.len() <= 2048 => v,
        Ok(_) => {
            feedback(app, "I’m not sure what to do. Name the clip and the action.");
            return;
        }
        Err(e) => {
            feedback(app, &e);
            return;
        }
    };
    let Some(intent) = parse(&line) else {
        feedback(app, "No exact match. Try another phrase.");
        return;
    };
    // An implicit selected clip must not turn into a different clip under the playhead.
    let mut selection = !app.session.state.selection.is_empty();
    let original = normalize(&context.request);
    let explicit_delete = original.contains("get rid of ")
        || original.split_whitespace().any(|w| {
            ["удал", "убер", "выкин", "сотри", "выреж", "избав", "delete", "remove", "discard", "erase", "drop"].iter().any(|prefix| w.starts_with(prefix))
        });
    let cleanup = matches!(intent.id, "jarvis.cleanupSilence" | "jarvis.cleanupDuplicates");
    let mut check = |id: &str, p: &Value| {
        if cleanup {
            return selection
                && if id == "jarvis.cleanupDuplicates" {
                    ["дубл", "повтор", "take", "duplicate", "repeat"].iter().any(|w| original.contains(w))
                } else {
                    ["тишин", "пауз", "молчан", "без звук", "silent", "silence", "pause", "quiet", "gap"].iter().any(|w| original.contains(w))
                };
        }
        if matches!(id, "markers.clearCurrent" | "edit.clear") {
            return false;
        }
        if matches!(id, "voice.selectClip" | "timeline.selectClipAtPlayhead" | "timeline.selectNextClip" | "timeline.selectPrevClip") {
            selection = true;
        }
        if matches!(
            id,
            "voice.splitHalf"
                | "voice.deleteClip"
                | "voice.moveClip"
                | "voice.duration"
                | "voice.parameter"
                | "voice.shake"
                | "voice.shakerHit"
                | "voice.effect"
                | "voice.reorder"
                | "edit.clear"
                | "voice.rippleDelete"
                | "edit.rippleDelete"
        ) && !selection
            && !p["target"].as_object().is_some_and(|t| !t.is_empty())
        {
            return false;
        }
        if matches!(id, "voice.deleteClip" | "voice.rippleDelete" | "edit.rippleDelete") {
            if !explicit_delete || ["дубл", "повтор", "тишин", "пауз", "эффект", "duplicate", "silence", "pause", "effect"].iter().any(|w| original.contains(w))
            {
                return false;
            }
            selection = false
        }
        filmcraft_engine::voice_edit::plan_command_allowed(id) || id == "edit.rippleDelete"
    };
    let safe = if intent.id == "voice.plan" {
        intent.params["steps"]
            .as_array()
            .is_some_and(|s| (1..=8).contains(&s.len()) && s.iter().all(|v| check(v["id"].as_str().unwrap_or_default(), &v["params"])))
    } else {
        check(intent.id, &intent.params)
    };
    if safe { propose(app, context.request, intent) } else { feedback(app, "Check the selection and repeat your request.") }
}
pub(super) fn propose(app: &mut FilmcraftApp, phrase: String, intent: Intent) {
    app.jarvis.approval = Some(Approval { context: Context::new(app), phrase, intent });
    feedback(app, "Review voice actions");
}
fn decide(app: &mut FilmcraftApp, ctx: &egui::Context, yes: bool) {
    let Some(p) = app.jarvis.approval.take() else { return };
    if !yes {
        feedback(app, "Choice cancelled");
        return;
    }
    if !p.context.valid(app) {
        feedback(app, "Timeline changed. Repeat your request.");
        return;
    }
    match execute(app, ctx, &p.intent) {
        Ok(_) => feedback(app, &executed(&p.intent)),
        Err(e) => feedback(app, &e),
    }
}
pub(super) fn answer(app: &mut FilmcraftApp, ctx: &egui::Context, text: &str, at: Instant) -> bool {
    if app.jarvis.approval.is_none() && app.jarvis.thinking.is_none() {
        return false;
    }
    if text.chars().count() > 512 {
        app.jarvis.thinking = None;
        app.jarvis.approval = None;
        feedback(app, "Choice cancelled");
        return true;
    }
    if at.elapsed() > Duration::from_secs(3) {
        return true;
    }
    let rest = wake(&app.jarvis.config.wake_name, text);
    let phrase = normalize(rest.as_deref().unwrap_or(text));
    if phrase
        .split_whitespace()
        .any(|w| matches!(w, "cancel" | "отмена" | "не" | "нет" | "отмени" | "stop" | "стоп" | "no" | "not" | "dont" | "don't" | "never" | "don" | "нельзя"))
    {
        app.jarvis.thinking = None;
        app.jarvis.approval = None;
        feedback(app, "Choice cancelled");
    } else if matches!(phrase.as_str(), "подтверждаю" | "подтверди" | "confirm" | "confirm edit")
        && app.jarvis.approval.as_ref().is_some_and(|a| at >= a.context.time)
    {
        decide(app, ctx, true);
    } else if rest.is_some() {
        app.jarvis.thinking = None;
        app.jarvis.approval = None;
        return false;
    }
    true
}
pub(super) fn show(app: &mut FilmcraftApp, ctx: &egui::Context) {
    if app.jarvis.thinking.as_ref().is_some_and(|c| !c.valid(app)) {
        app.jarvis.thinking = None;
        feedback(app, "Timeline changed. Repeat your request.");
    }
    let Some(p) = &app.jarvis.approval else { return };
    if !p.context.valid(app) {
        app.jarvis.approval = None;
        feedback(app, "Timeline changed. Repeat your request.");
        return;
    }
    let mut decision = None;
    egui::Window::new(tl!("Review voice actions")).id(egui::Id::new("jarvis.review")).collapsible(false).resizable(false).default_width(380.).show(ctx, |ui| {
        ui.weak(&p.phrase);
        ui.separator();
        ui.label(describe(&p.intent));
        ui.small(tl!("Say “confirm” or “cancel” within 30 seconds."));
        ui.horizontal(|ui| {
            for (id, label, yes) in [("jarvis.reject", tl!("Cancel"), false), ("jarvis.confirm", tl!("Confirm"), true)] {
                let r = ui.button(label);
                app.auto.add_response(id, &r, label);
                if r.clicked() {
                    decision = Some(yes)
                }
            }
        });
    });
    if let Some(yes) = decision {
        decide(app, ctx, yes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renamed_and_bounded() {
        let mut j = Jarvis { active: true, ..Default::default() };
        j.config.wake_name = "Мой монтажёр".into();
        assert_eq!(final_command(&mut j, "Эй, мой монтажер, скопируй", Instant::now()).unwrap().id, "edit.copy");
        for msg in ["Jarvis copy", "Джарвис удали", "Мой монтажёрский удали", "Мой монтажер не удаляй", "Мой монтажер, скорость -50 процентов"]
        {
            assert!(final_command(&mut j, msg, Instant::now()).is_none(), "{msg}");
        }
        let mut s = filmcraft_engine::Session::default();
        for name in ["", "Джонни", "Редактор 42", "Ava", "Пи-Пи"] {
            s.execute("prefs.set", serde_json::json!({"key":"jarvis.wakeName","value":name})).unwrap();
            assert_eq!(s.prefs.jarvis.wake_name, name);
        }
        for name in ["   ", "a b c d e", "\n", "💥", "a!"] {
            assert!(s.execute("prefs.set", serde_json::json!({"key":"jarvis.wakeName","value":name})).is_err());
        }
        let older: filmcraft_engine::settings::JarvisPrefs = serde_json::from_str(r#"{"interpret":true}"#).unwrap();
        assert_eq!(older.interpreter, "openai");
        assert!(!s.prefs.jarvis.interpret);
        for (key, _) in filmcraft_engine::settings::INTERPRETERS {
            s.execute("prefs.set", serde_json::json!({"key":"jarvis.interpreter","value":key})).unwrap();
            assert_eq!(s.prefs.jarvis.interpreter, *key);
        }
        assert!(s.execute("prefs.set", serde_json::json!({"key":"jarvis.interpreter","value":"https://example.invalid"})).is_err());
        for (provider, _) in filmcraft_engine::settings::VOICE_PROVIDERS {
            s.execute("prefs.set", serde_json::json!({"key":"jarvis.provider","value":provider})).unwrap();
        }
        assert!(s.execute("prefs.set", serde_json::json!({"key":"jarvis.provider","value":"bad"})).is_err());
    }
    #[test]
    fn preview_is_inert_and_context_bound() {
        let mut s = filmcraft_engine::Session::default();
        s.execute("file.openDemoProject", serde_json::json!({})).unwrap();
        let initial = s.project.clone();
        let mut app = FilmcraftApp::new(s);
        let ctx = egui::Context::default();
        app.jarvis.active = true;
        let phrase = "delete clip 2 then move clip 3 in its place";
        for text in ["file.newProject", "split the selected clip in half", "select first clip then touch the sun"] {
            app.jarvis.thinking = Some(Context { request: phrase.into(), ..Context::new(&app) });
            receive(&mut app, Ok(Some(text.into())));
            assert!(app.jarvis.approval.is_none());
        }
        let long = format!("confirm{}no", " ".repeat(512));
        for answer_text in ["отмена", "не подтверждаю", "нет", "no", "do not confirm", &long, "поменялся контекст", "подтверждаю"]
        {
            app.jarvis.thinking = Some(Context { request: phrase.into(), ..Context::new(&app) });
            receive(&mut app, Ok(Some(phrase.into())));
            assert!(app.jarvis.approval.is_some());
            assert_eq!(app.session.project, initial);
            if answer_text == "поменялся контекст" {
                app.session.execute("playhead.step", serde_json::json!({"frames":1})).unwrap();
                decide(&mut app, &ctx, true);
            } else {
                assert!(answer(&mut app, &ctx, answer_text, Instant::now()));
            }
            assert!(app.jarvis.approval.is_none());
        }
        assert_ne!(app.session.project, initial);
        app.session.execute("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(app.session.project, initial);
    }
}
