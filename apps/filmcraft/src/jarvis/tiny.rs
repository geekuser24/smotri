//! One local streaming session per microphone turn. TinyASR may freeze a
//! sentence mid-command. Only the host's end-of-phrase can release an edit.
use super::{Arc, AtomicBool, Duration, Event, Instant, Ordering, SyncSender, audio, local, mpsc};
use filmcraft_speech::tiny::{
    LocalModels, load_verified,
    tinyasr::{Event as Update, Options, Session, Word},
};
use filmcraft_ui_egui::i18n::{self, Language};

const CHUNK: usize = 1600; // 100 ms of 16 kHz mono
const FIRST: usize = 10 * CHUNK;
const RECHECK: usize = 24 * CHUNK;
const MAX_TEXT: usize = 2048;

fn append(text: &mut String, words: impl IntoIterator<Item = Word>) -> Result<(), String> {
    for word in words {
        let part = word.text.trim();
        if part.is_empty() {
            continue;
        }
        let space = !word.join && !text.is_empty();
        if text.len().saturating_add(usize::from(space)).saturating_add(part.len()) > MAX_TEXT {
            return Err("TinyASR transcript too long. Use shorter phrases and reconnect.".into());
        }
        if space {
            text.push(' ');
        }
        text.push_str(part);
    }
    Ok(())
}

#[derive(Default)]
struct Transcript(String);

impl Transcript {
    fn update(&mut self, updates: Vec<Update>, preview: &audio::Preview) -> Result<(), String> {
        for update in updates {
            match update {
                Update::Partial { open, tail } => {
                    let mut draft = self.0.clone();
                    append(&mut draft, open.into_iter().chain(tail))?;
                    preview.partial(&draft);
                    continue;
                }
                Update::Commit(words) => append(&mut self.0, words)?,
                Update::Replace(words) => {
                    self.0.clear();
                    append(&mut self.0, words)?;
                }
                Update::Eou { .. } => continue,
            }
            preview.partial(&self.0);
        }
        Ok(())
    }

    fn finish(&mut self, preview: &audio::Preview) -> Option<String> {
        preview.clear();
        let text = std::mem::take(&mut self.0);
        (!text.is_empty()).then_some(text)
    }
}

fn language(code: &str, confidence: f32, ui: Language) -> &str {
    // A name alone can be ambiguous. Only break low-confidence ties.
    match ui {
        // Short Russian commands often differ from Ukrainian by one vowel.
        // Prefer the command language unless the classifier is very confident.
        _ if ui != Language::Uk && code == "uk" && confidence < 0.9 => "ru",
        Language::Uk if code == "ru" && confidence < 0.65 => "uk",
        Language::En if confidence < 0.2 => "en",
        _ => code,
    }
}

fn hotwords<'a>(lang: &str, name: &'a str) -> [&'a str; 4] {
    let name = match name {
        "" if lang == "en" => "Jarvis",
        "" if lang == "uk" => "Джарвіс",
        "" => "Джарвис",
        custom => custom,
    };
    // Bias names and editing terminology, never an entire executable command.
    match lang {
        "en" => [name, "Smotri", "timeline", "keyframe"],
        "uk" => [name, "Смотрі", "таймлайн", "шейкер"],
        _ => [name, "Смотри", "таймлайн", "шейкер"],
    }
}

#[derive(Default)]
struct Turn<'m> {
    prefix: Vec<f32>,
    session: Option<Session<'m>>,
    text: Transcript,
}

impl<'m> Turn<'m> {
    fn push(
        &mut self,
        models: &'m LocalModels,
        packet: audio::Packet,
        name: &str,
        preview: &audio::Preview,
        stop: &AtomicBool,
    ) -> Result<Option<String>, String> {
        let (blocks, extra) = packet.audio.as_chunks::<{ 2 * CHUNK }>();
        if !extra.is_empty() || !(1..=4).contains(&blocks.len()) {
            return Err("Invalid TinyASR microphone packet".into());
        }
        for block in blocks {
            if stop.load(Ordering::Acquire) {
                return Ok(None);
            }
            let mut pcm = [0.0; CHUNK];
            for (dst, bytes) in pcm.iter_mut().zip(block.as_chunks::<2>().0) {
                *dst = f32::from(i16::from_le_bytes(*bytes)) / 32768.0;
            }

            // Guess from the first second, then check again once the audio
            // includes more than a possible wake name. Replay at most 2.4 s
            // when the guess changes. Discard all earlier text in that case.
            if self.prefix.len() < RECHECK {
                self.prefix.extend_from_slice(&pcm);
                if packet.end || matches!(self.prefix.len(), FIRST | RECHECK) {
                    // On longer requests classify the words after the name.
                    // TinyLID can strongly prefer another language for the name alone.
                    let speech = if self.prefix.len() == RECHECK { self.prefix.get(FIRST..).ok_or("Invalid TinyASR speech window")? } else { &self.prefix };
                    let (code, confidence) = models.detect_with_confidence(speech).map_err(|e| format!("TinyASR language detection: {e}"))?;
                    let lang = if confidence < 0.2
                        && let Some(previous) = &self.session
                    {
                        previous.lang()
                    } else {
                        language(&code, confidence, i18n::current())
                    };
                    if self.session.as_ref().is_none_or(|s| s.lang() != lang) {
                        preview.clear();
                        self.text = Transcript::default();
                        let mut session = Session::new(&models.asr, lang, Options { low_cpu: true, ..Default::default() })?;
                        session.set_context_phrases(&hotwords(lang, name), 0.0);
                        for chunk in self.prefix.as_chunks::<CHUNK>().0 {
                            if stop.load(Ordering::Acquire) {
                                return Ok(None);
                            }
                            self.text.update(session.push(chunk), preview)?;
                        }
                        self.session = Some(session);
                        continue;
                    }
                }
            }
            if let Some(session) = self.session.as_mut() {
                self.text.update(session.push(&pcm), preview)?;
            }
        }
        if packet.end && !stop.load(Ordering::Acquire) {
            let mut session = self.session.take().ok_or("TinyASR missing speech session")?;
            self.text.update(session.finish(), preview)?;
            self.prefix.clear();
            return Ok(self.text.finish(preview));
        }
        Ok(None)
    }
}

pub(super) fn listen(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    stop: &Arc<AtomicBool>,
    events: &SyncSender<Event>,
    name: &str,
    preview: &audio::Preview,
) -> Result<(), String> {
    if name.chars().take(33).count() > 32 {
        return Err("Invalid TinyASR wake name".into());
    }
    let models = load_verified(&local::cache()?).map_err(|e| format!("Reinstall TinyASR in Jarvis settings: {e}"))?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let failed = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(24);
    let _mic = audio::microphone(device, config, format, tx, &failed, stop)?;
    events.try_send(Event::Ready).map_err(|_| "Voice queue closed")?;
    let mut detector = audio::Detector::default();
    let mut turn = Turn::default();
    let mut last = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if failed.load(Ordering::Acquire) || last.elapsed() > Duration::from_secs(5) {
            return Err("Microphone stalled or TinyASR queue overflowed. Reconnect and repeat the command.".into());
        }
        let raw = match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(raw) => raw,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("Microphone disconnected".into()),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
        };
        last = Instant::now();
        preview.observe(&raw);
        let Some(packet) = detector.push(audio::convert(&raw, config.sample_rate.0, 16000)?)? else { continue };
        if let Some(text) = turn.push(&models, packet, name, preview, stop)?
            && !stop.load(Ordering::Acquire)
            && !failed.load(Ordering::Acquire)
        {
            events.try_send(Event::Transcript(text, last)).map_err(|_| "Jarvis event queue unavailable")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str) -> Word {
        Word { text: text.to_owned(), start: 0.0, end: 0.2, join: false }
    }

    #[test]
    fn only_a_complete_phrase_can_trigger_a_command() {
        let preview = audio::Preview::default();
        let mut text = Transcript::default();
        text.update(vec![Update::Partial { open: vec![word("Jarvis")], tail: vec![word("delete")] }], &preview).unwrap();
        assert!(matches!(preview.poll(), Some(Event::Partial(s)) if s == "Jarvis delete"));
        assert_eq!(text.finish(&preview), None);

        text.update(vec![Update::Commit(vec![word("Jarvis")]), Update::Eou { at: 1.0, p: 0.99 }], &preview).unwrap();
        text.update(vec![Update::Partial { open: vec![word("undo")], tail: vec![] }], &preview).unwrap();
        assert!(matches!(preview.poll(), Some(Event::Partial(s)) if s == "Jarvis undo"));
        text.update(vec![Update::Commit(vec![word("redo")])], &preview).unwrap();
        assert_eq!(text.finish(&preview).as_deref(), Some("Jarvis redo"));
        assert!(preview.poll().is_none());
        assert_eq!(text.finish(&preview), None);
    }

    #[test]
    fn replacement_overwrites_previous_commit_and_limits_apply_across_commits() {
        let preview = audio::Preview::default();
        let mut text = Transcript::default();
        let mut comma = word(",");
        comma.join = true;
        text.update(vec![Update::Commit(vec![word("delete")]), Update::Replace(vec![word("Алиса"), comma, word("стоп")])], &preview).unwrap();
        assert_eq!(text.finish(&preview).as_deref(), Some("Алиса, стоп"));
        text.update(vec![Update::Commit(vec![word(&"а".repeat(1024))])], &preview).unwrap();
        assert!(text.update(vec![Update::Commit(vec![word("x")])], &preview).is_err());
    }

    #[test]
    fn language_and_context_preserve_custom_wake_name() {
        assert_eq!(language("ru", 0.95, Language::En), "ru");
        assert_eq!(language("ru", 0.41, Language::Uk), "uk");
        assert_eq!(language("uk", 0.39, Language::Ru), "ru");
        assert_eq!(language("uk", 0.76, Language::Ru), "ru");
        assert_eq!(language("uk", 0.99, Language::Ru), "uk");
        assert_eq!(language("uk", 0.76, Language::Uk), "uk");
        assert!(hotwords("ru", "").contains(&"Джарвис"));
        assert!(hotwords("en", "").contains(&"Jarvis"));
        assert!(hotwords("ru", "Мой помощник").contains(&"Мой помощник"));
        assert!(!hotwords("ru", "Мой помощник").contains(&"Джарвис"));
    }

    fn stream_fixture(models: &LocalModels, path: &std::path::Path) -> Vec<String> {
        use std::io::Read;

        const LIMIT: usize = 25 * 32000;
        let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let mut pcm = Vec::new();
        file.take(LIMIT as u64 + 1).read_to_end(&mut pcm).unwrap();
        assert!(pcm.len().is_multiple_of(2) && (2..=LIMIT).contains(&pcm.len()));
        pcm.resize(pcm.len().next_multiple_of(CHUNK * 2) + 10 * CHUNK * 2, 0);
        let mut detector = audio::Detector::default();
        let mut turn = Turn::default();
        let preview = audio::Preview::default();
        let stop = AtomicBool::new(false);
        let mut results = Vec::new();
        let mut drafts = 0;
        for expected in 1..=2 {
            for raw in pcm.as_chunks::<{ 2 * CHUNK }>().0 {
                let Some(packet) = detector.push(raw.to_vec()).unwrap() else { continue };
                let end = packet.end;
                if let Some(text) = turn.push(models, packet, "", &preview, &stop).unwrap() {
                    assert!(end);
                    eprintln!("TinyASR: {text}");
                    results.push(text);
                }
                if let Some(Event::Partial(_)) = preview.poll() {
                    drafts += 1;
                }
            }
            assert!(turn.session.is_none());
            assert!(turn.prefix.is_empty());
            assert_eq!(results.len(), expected, "expected one final transcript per turn for {}", path.display());
        }
        assert!(drafts > 0, "missing streaming previews");
        assert!(results.iter().all(|text| !text.trim().is_empty()));
        results
    }

    #[test]
    #[ignore = "SMOTRI_TINYASR_MODELS cache root and SMOTRI_TINYASR_PCM (16 kHz mono i16 LE)"]
    fn offline_stream() {
        let models = load_verified(std::path::Path::new(&std::env::var_os("SMOTRI_TINYASR_MODELS").unwrap())).unwrap();
        stream_fixture(&models, std::path::Path::new(&std::env::var_os("SMOTRI_TINYASR_PCM").unwrap()));
    }

    #[test]
    #[ignore = "SMOTRI_TINYASR_MODELS cache root and SMOTRI_TINYASR_COMMANDS directory of 16 kHz mono i16 LE recordings"]
    fn offline_jarvis_commands() {
        use filmcraft_ui_egui::{FilmcraftApp, dock::PanelKind, jarvis};

        struct RecordedVoice(std::collections::VecDeque<Event>);
        impl jarvis::VoiceHost for RecordedVoice {
            fn has_key(&self) -> bool {
                false
            }
            fn save_key(&mut self, _: &str) -> Result<(), String> {
                Err("Offline test".into())
            }
            fn start(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn stop(&mut self) {
                self.0.clear();
            }
            fn poll(&mut self) -> Option<Event> {
                self.0.pop_front()
            }
        }

        let models = load_verified(std::path::Path::new(&std::env::var_os("SMOTRI_TINYASR_MODELS").unwrap())).unwrap();
        let dir = std::path::PathBuf::from(std::env::var_os("SMOTRI_TINYASR_COMMANDS").unwrap());
        for (file, spoken, id) in [
            ("effects.pcm", "Джарвис, открой окно эффектов", "window.panel.effects"),
            ("captions.pcm", "Джарвис, добавь субтитры", "transcript.createCaptions"),
            ("silence.pcm", "Джарвис, удали тишину", "jarvis.cleanupSilence"),
            ("stop.pcm", "Jarvis, stop playback", "jarvis.pause"),
        ] {
            let (wake, _) = spoken.split_once(',').unwrap();
            for text in stream_fixture(&models, &dir.join(file)) {
                let (name, _) = text.split_once(|c: char| !c.is_alphanumeric()).unwrap_or_default();
                assert_eq!(name.to_lowercase(), wake.to_lowercase(), "{file}: {text}");
                let intent = jarvis::preview_command(&text);
                assert_eq!(intent.as_ref().and_then(|i| i["id"].as_str()), Some(id), "{file}: {text} -> {intent:?}");

                if id == "window.panel.effects" {
                    let mut session = filmcraft_engine::Session::default();
                    session.execute("file.openDemoProject", serde_json::json!({})).unwrap();
                    let mut app = FilmcraftApp::new(session);
                    app.ui.dock.close(PanelKind::Effects);
                    assert!(!app.ui.dock.contains(PanelKind::Effects));
                    app.jarvis.host = Some(Box::new(RecordedVoice([Event::Ready, Event::Transcript(text.clone(), Instant::now())].into())));
                    app.jarvis.toggle(&app.session.prefs.jarvis);
                    jarvis::tick(&mut app, &egui::Context::default());
                    assert!(app.ui.dock.is_visible(PanelKind::Effects), "{file}: {text} -> {}", app.jarvis.feedback);
                    assert_eq!(app.ui.focused, PanelKind::Effects);
                }
            }
        }
    }
}
