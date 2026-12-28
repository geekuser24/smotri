//! A single replaceable draft and speech pulse per microphone session.
//! Never enqueue provisional words on the command channel.
use super::{Arc, Duration, Event, Instant, Mutex, above_floor, rms};

#[derive(Clone, Default)]
pub(in crate::jarvis) struct Preview(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    floor: f64,
    hot: bool,
    pulse: Option<Instant>,
    draft: Option<(Instant, String)>,
    last_pulse: Option<Instant>,
    last_draft: Option<Instant>,
}

impl Preview {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    // Called on the worker, never in the audio device callback. Require two
    // consecutive hot packets, as in the utterance detector, to ignore clicks.
    pub fn observe(&self, data: &[u8]) {
        let Some(level) = rms(data) else { return };
        let mut state = self.state();
        let voiced = above_floor(level, state.floor);
        if voiced && state.hot {
            state.pulse = Some(Instant::now());
        } else if !voiced {
            state.floor = 0.85 * state.floor + 0.15 * level;
        }
        state.hot = voiced;
    }

    pub fn partial(&self, text: &str) {
        if text.len() > 2048 || text.trim().is_empty() {
            self.clear();
            return;
        }
        self.state().draft = Some((Instant::now(), text.trim().to_owned()));
    }

    pub fn clear(&self) {
        let mut state = self.state();
        state.draft = None;
        state.last_draft = None;
    }

    pub fn poll(&self) -> Option<Event> {
        let mut state = self.state();
        let now = Instant::now();
        let age = |t| now.saturating_duration_since(t);
        if state.last_pulse.is_none_or(|t| age(t) >= Duration::from_millis(100)) && state.pulse.take().is_some_and(|t| age(t) < Duration::from_millis(250)) {
            state.last_pulse = Some(now);
            return Some(Event::Activity);
        }
        if state.last_draft.is_none_or(|t| age(t) >= Duration::from_millis(50))
            && let Some((at, text)) = state.draft.take()
            && age(at) < Duration::from_secs(2)
        {
            state.last_draft = Some(now);
            return Some(Event::Partial(text));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_rejects_silence_bad_packets_and_single_clicks() {
        let meter = Preview::default();
        let loud = i16::MIN.to_le_bytes().repeat(1600);
        for data in [vec![], vec![255], vec![128; 9602], loud.clone(), vec![0; 3200], loud.clone()] {
            meter.observe(&data);
            assert!(meter.poll().is_none());
        }
        meter.observe(&loud);
        assert!(matches!(meter.poll(), Some(Event::Activity)));
        assert!(meter.poll().is_none());
    }

    #[test]
    fn only_latest_snapshot_survives_and_clear_drops_delayed_drafts() {
        let preview = Preview::default();
        let worker = preview.clone();
        for _ in 0..10_000 {
            worker.partial("удали");
        }
        worker.partial("  удали дубли  ");
        assert!(matches!(preview.poll(), Some(Event::Partial(t)) if t == "удали дубли"));
        assert!(preview.poll().is_none());
        worker.partial("не удаляй");
        worker.clear();
        assert!(preview.poll().is_none());
        worker.partial(&"я".repeat(1025));
        assert!(preview.poll().is_none());
        worker.partial("стоп");
        assert!(matches!(preview.poll(), Some(Event::Partial(t)) if t == "стоп"));
    }
}
