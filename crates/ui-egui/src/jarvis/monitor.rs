//! Transient, display-only microphone state. Drafts are not commands and never
//! enter the status history, control protocol or serialized preferences.
use super::*;
#[derive(Default)]
pub(super) struct Monitor {
    pulse: Option<Instant>,
    draft: Option<(Instant, String)>,
    heard: Option<(Instant, String, String)>,
}
impl Monitor {
    pub(super) fn pulse(&mut self) {
        self.pulse = Some(Instant::now());
    }
    pub(super) fn draft(&mut self, text: &str) {
        if text.len() <= 2048 && !text.trim().is_empty() && !review::sensitive(text) {
            self.draft = Some((Instant::now(), text.split_whitespace().collect::<Vec<_>>().join(" ")));
        } else {
            self.clear_draft();
        }
    }
    pub(super) fn clear_draft(&mut self) {
        self.draft = None;
    }
    pub(super) fn heard(&mut self, text: &str) {
        self.clear_draft();
        self.pulse = None;
        self.heard = Some((Instant::now(), text.split_whitespace().collect::<Vec<_>>().join(" "), String::new()));
    }
    pub(super) fn needs_reply(&self) -> bool {
        self.heard.as_ref().is_some_and(|(_, _, s)| s.is_empty())
    }
    pub(super) fn answer(&mut self, reply: &str) {
        if let Some((at, _, s)) = &mut self.heard {
            *at = Instant::now();
            *s = reply.lines().map(str::trim).collect::<Vec<_>>().join(" → ");
        }
    }
}
impl Jarvis {
    pub(crate) fn hearing(&self) -> bool {
        self.active && self.ready && !self.speaking && self.monitor.pulse.is_some_and(|t| t.elapsed() < Duration::from_millis(380))
    }

    /// Only paint the live words in the hint strip. Keep the text out of the
    /// persisted UI state and the status messages exposed to automation.
    pub(crate) fn status_line(&mut self) -> Option<String> {
        if !self.active || !self.ready {
            return None;
        }
        let hearing = self.hearing();
        let m = &mut self.monitor;
        if m.draft.as_ref().is_some_and(|(t, _)| t.elapsed() > Duration::from_secs(3)) {
            m.clear_draft();
        }
        if m.heard.as_ref().is_some_and(|(t, _, _)| t.elapsed() > Duration::from_secs(8)) && self.thinking.is_none() && self.approval.is_none() {
            m.heard = None;
        }
        if let Some((_, draft)) = &m.draft {
            return Some(draft.clone());
        }
        if hearing {
            return Some(tl!("Listening…").to_owned());
        }
        let (_, text, answer) = m.heard.as_ref()?;
        if answer.is_empty() {
            return Some(text.clone());
        }
        Some(format!("{text}   →   {answer}"))
    }

    pub(crate) fn dismiss_status(&mut self) {
        self.monitor = Monitor::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};
    #[derive(Default)]
    struct Capture {
        events: VecDeque<Event>,
        requests: Vec<(String, String)>,
    }
    struct Fake(Rc<RefCell<Capture>>);
    impl VoiceHost for Fake {
        fn has_key(&self) -> bool {
            true
        }
        fn save_key(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn start(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn stop(&mut self) {}
        fn poll(&mut self) -> Option<Event> {
            self.0.borrow_mut().events.pop_front()
        }
        fn interpret(&mut self, provider: &str, text: &str) -> Result<(), String> {
            self.0.borrow_mut().requests.push((provider.into(), text.into()));
            Ok(())
        }
    }
    fn fixture() -> (FilmcraftApp, Rc<RefCell<Capture>>) {
        let mut session = filmcraft_engine::Session::default();
        session.execute("file.openDemoProject", serde_json::json!({})).unwrap();
        session.prefs.jarvis.interpret = true;
        session.prefs.jarvis.interpreter = "gemini".into();
        let mut app = FilmcraftApp::new(session);
        let c = Rc::new(RefCell::new(Capture::default()));
        app.jarvis.host = Some(Box::new(Fake(c.clone())));
        app.jarvis.toggle(&app.session.prefs.jarvis);
        c.borrow_mut().events.push_back(Event::Ready);
        (app, c)
    }
    fn say(s: &str) -> Event {
        Event::Transcript(s.to_owned(), Instant::now())
    }
    #[test]
    fn short_effect_name_requires_selection_and_stays_local() {
        let (mut app, c) = fixture();
        let ctx = egui::Context::default();
        app.session.state.selection.clear();
        let before = app.session.project.clone();
        c.borrow_mut().events.push_back(say("Джарвис, размытие по Гауссу"));
        tick(&mut app, &ctx);
        assert_eq!(app.session.project, before);
        c.borrow_mut().events.extend([say("Джарвис, выдели второй клип"), say("Джарвис, размытие по Гауссу")]);
        tick(&mut app, &ctx);
        assert!(c.borrow().requests.is_empty());
        assert_eq!(app.session.state.selected_effect.as_ref().unwrap().effect, "gaussian_blur");
        assert_ne!(app.session.project, before);
    }
    #[test]
    fn long_draft_is_clipped_to_the_hint_strip_beside_export_progress() {
        let (mut app, c) = fixture();
        let ctx = egui::Context::default();
        let draft = "Jarvis, select the second clip. ".repeat(8);
        c.borrow_mut().events.push_back(Event::Partial(draft.clone()));
        tick(&mut app, &ctx);
        app.session.jobs.push(filmcraft_engine::Job { id: 1, label: "Export".into(), progress: Default::default(), result: Default::default() });
        let sb = egui::Rect::from_min_size(egui::pos2(0., 500.), egui::vec2(640., 20.));
        let tokens = app.tokens;
        let mut frame = ctx.run_ui(Default::default(), |ui| app.status_bar(ui, sb, &tokens));
        let drawn = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == draft.trim() => Some((s.clip_rect, t)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(drawn.len(), 1);
        let (clip, label) = drawn[0];
        assert!(sb.contains_rect(clip) && clip.right() < sb.right() - 150.);
        assert!(label.pos.x < clip.left());
        assert!((label.pos.x + label.galley.size().x - clip.right()).abs() < 1.);
        frame.textures_delta.clear();
    }

    #[test]
    fn dictation_occupies_only_the_transient_hint_line() {
        let (mut app, c) = fixture();
        let ctx = egui::Context::default();
        c.borrow_mut().events.extend([Event::Activity, Event::Partial("Джарвис,\nвыдели   второй".into())]);
        tick(&mut app, &ctx);
        assert_eq!(app.jarvis.status_line().as_deref(), Some("Джарвис, выдели второй"));
        assert!(!app.ui.status.contains("выдели"));
        assert!(app.session.state.selection.is_empty());
        c.borrow_mut().events.push_back(say("Jarvis… ‘Выдели’, второй клип!"));
        tick(&mut app, &ctx);
        let line = app.jarvis.status_line().unwrap();
        assert!(line.starts_with("Jarvis… ‘Выдели’, второй клип!   →   "), "{line}");
        assert!(line.contains("#2"));
        assert_eq!(app.session.state.selection.len(), 1);
        assert!(c.borrow().requests.is_empty());
        app.jarvis.monitor.heard.as_mut().unwrap().0 = Instant::now() - Duration::from_secs(9);
        assert!(app.jarvis.status_line().is_none());
        app.jarvis.monitor.draft("тест");
        app.jarvis.dismiss_status();
        assert!(app.jarvis.status_line().is_none());
        app.jarvis.monitor.draft("мой пароль");
        assert!(app.jarvis.status_line().is_none());
    }

    #[test]
    fn speech_preview_cannot_execute_and_feedback_names_the_action() {
        let (mut app, c) = fixture();
        let before = app.session.project.clone();
        let ctx = egui::Context::default();
        c.borrow_mut().events.extend([Event::Activity, Event::Partial("Джарвис удали".into())]);
        tick(&mut app, &ctx);
        assert!(app.jarvis.hearing());
        assert_eq!(app.jarvis.monitor.draft.as_ref().unwrap().1, "Джарвис удали");
        assert_eq!(app.session.project, before);
        assert!(c.borrow().requests.is_empty());
        c.borrow_mut().events.push_back(say("Джарвис выдели второй клип"));
        tick(&mut app, &ctx);
        assert_eq!(app.session.state.selection.len(), 1);
        assert!(app.jarvis.monitor.draft.is_none());
        let (_, query, answer) = app.jarvis.monitor.heard.as_ref().unwrap();
        assert_eq!(query, "Джарвис выдели второй клип");
        assert!(answer.contains("#2"));
        c.borrow_mut().events.extend([
            say("Джарвис подвинь выделенный клип вправо на 7 кадров"),
            say("Джарвис не удаляй"),
            say("Джарвис мой пароль один два три"),
            say("щас что-нибудь придумаем"),
        ]);
        tick(&mut app, &ctx);
        assert!(c.borrow().requests.is_empty());
        app.jarvis.stop();
        assert!(!app.jarvis.hearing() && app.jarvis.monitor.heard.is_none());
    }
    #[test]
    fn only_a_final_miss_reaches_one_service_and_a_refusal_changes_nothing() {
        let (mut app, c) = fixture();
        let before = app.session.project.clone();
        let ctx = egui::Context::default();
        let phrase = "Джарвис сделай это как-нибудь получше";
        c.borrow_mut().events.extend([say(phrase), Event::Interpretation(Ok(None))]);
        tick(&mut app, &ctx);
        assert!(app.jarvis.feedback.contains(i18n::t("I’m not sure what to do. Name the clip and the action.")));
        assert_eq!(app.session.project, before);
        assert!(app.jarvis.approval.is_none());
        c.borrow_mut().events.push_back(say(phrase));
        tick(&mut app, &ctx);
        assert_eq!(c.borrow().requests, vec![("gemini".to_string(), "сделай это как-нибудь получше".to_string())]);
    }
    #[test]
    fn a_model_cannot_turn_cleanup_or_ambiguity_into_deletion() {
        let (mut app, c) = fixture();
        let before = app.session.project.clone();
        for phrase in ["удали длиннющие кусочки тишины", "пусть тут станет получше", "please remove all duplicate takes this time"]
        {
            review::ask(&mut app, phrase);
            assert!(app.jarvis.thinking.is_some());
            review::receive(&mut app, Ok(Some("delete clip 2".into())));
            assert!(app.jarvis.approval.is_none());
        }
        assert_eq!(c.borrow().requests.len(), 3);
        assert_eq!(app.session.project, before);
    }
}
