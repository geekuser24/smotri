//! Transient, display-only microphone state. Drafts are not commands and never
//! enter the status history, control protocol or serialized preferences.
use super::*;
use crate::theme::Tokens;
use egui::{Color32, Rect, pos2, vec2};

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
        self.heard = Some((Instant::now(), text.to_owned(), String::new()));
    }
    pub(super) fn needs_reply(&self) -> bool {
        self.heard.as_ref().is_some_and(|(_, _, s)| s.is_empty())
    }
    pub(super) fn answer(&mut self, reply: &str) {
        if let Some((at, _, s)) = &mut self.heard {
            *at = Instant::now();
            *s = reply.replace('\n', " → ");
        }
    }
}
impl Jarvis {
    pub(crate) fn hearing(&self) -> bool {
        self.active && self.ready && !self.speaking && self.monitor.pulse.is_some_and(|t| t.elapsed() < Duration::from_millis(380))
    }
}
pub(crate) fn draw_feedback(app: &mut FilmcraftApp, ui: &egui::Ui, body: Rect) {
    if !app.jarvis.active || !app.jarvis.ready || body.width() < 145. || body.height() < 96. {
        return;
    }
    let hearing = app.jarvis.hearing();
    let m = &mut app.jarvis.monitor;
    if m.draft.as_ref().is_some_and(|(t, _)| t.elapsed() > Duration::from_secs(3)) {
        m.clear_draft();
    }
    if m.heard.as_ref().is_some_and(|(t, _, _)| t.elapsed() > Duration::from_secs(8)) && app.jarvis.thinking.is_none() && app.jarvis.approval.is_none() {
        m.heard = None;
    }
    let (query, reply) = if let Some((_, draft)) = &m.draft {
        (draft.as_str(), "")
    } else if hearing {
        (tl!("Listening…"), "")
    } else if let Some((_, text, answer)) = &m.heard {
        (text.as_str(), answer.as_str())
    } else {
        return;
    };
    let p = ui.painter();
    let accent = Color32::from_rgb(128, 235, 202);
    let width = (body.width() - 42.).min(580.);
    let layout = |text: String, color, rows| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, Tokens::ui(13.), color);
        job.wrap.max_width = width;
        job.wrap.max_rows = rows;
        p.layout_job(job)
    };
    // Keep the newest words visible even on narrow timelines.
    let max_chars = ((width / 8.) as usize).max(8);
    let mut query = query.to_owned();
    if m.draft.is_some() && query.chars().count() > max_chars {
        query = format!("…{}", query.chars().skip(query.chars().count().saturating_sub(max_chars)).collect::<String>());
    }
    let top = layout(query, Color32::WHITE, 1);
    let bottom = (!reply.is_empty()).then(|| layout(format!("{} · {reply}", options::name(&app.jarvis.config.wake_name)), accent, 2));
    let size = vec2(top.size().x.max(bottom.as_ref().map_or(0., |g| g.size().x)) + 26., top.size().y + bottom.as_ref().map_or(0., |g| g.size().y + 4.) + 16.);
    let rect = Rect::from_min_size(pos2(body.left() + 8., body.bottom() - size.y - 8.), size);
    p.rect_filled(rect, 7., Color32::from_black_alpha(229));
    p.rect_filled(Rect::from_min_size(rect.min + vec2(5., 7.), vec2(2., size.y - 14.)), 1., accent);
    let at = rect.min + vec2(14., 8.);
    let row = at + vec2(0., top.size().y + 4.);
    p.galley(at, top, Color32::WHITE);
    if let Some(g) = bottom {
        p.galley(row, g, accent);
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
