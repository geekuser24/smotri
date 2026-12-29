//! Clip/timeline transcription. Bind one model to the whole job. Never switch
//! providers after a failure or upload on an explicit local request.
mod cloud;
mod local;

use filmcraft_project::Transcript;
use filmcraft_speech::{Options, ProgressFn, SpeechError, Transcriber};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const RATE: usize = filmcraft_speech::SAMPLE_RATE as usize;
const MAX_AUDIO: usize = RATE * 7200;
type Result<T> = std::result::Result<T, SpeechError>;
fn fail(message: impl Into<String>) -> SpeechError {
    SpeechError::Io(message.into())
}
fn check(progress: ProgressFn, fraction: f32, stage: &str) -> Result<()> {
    if progress(fraction, stage) { Ok(()) } else { Err(SpeechError::Cancelled) }
}

#[derive(Default)]
pub struct Host {
    cache: Shared,
}
type Shared = Arc<Mutex<VecDeque<Entry>>>;
struct Entry {
    hash: [u8; 32],
    options: Options,
    transcript: Arc<Transcript>,
}
struct Recognizer {
    inner: Arc<dyn Transcriber>,
    cache: Shared,
}
struct Missing;
impl Transcriber for Missing {
    fn id(&self) -> String {
        "unknown".into()
    }
    fn transcribe(&self, _: &[f32], _: &Options, _: ProgressFn) -> Result<Transcript> {
        Err(fail("Choose a supported transcription service in Settings"))
    }
}
impl filmcraft_engine::SpeechHost for Host {
    fn recognizer(&self, provider: &str, local_model: &str) -> Arc<dyn Transcriber> {
        let inner: Arc<dyn Transcriber> = match provider {
            "auto" if crate::credentials::load(false).is_none() => Arc::new(local::Local::new(local_model.into())),
            "tinyasr" => Arc::new(local::Local::new(filmcraft_speech::models::TINYASR.into())),
            "local" => Arc::new(local::Local::new(local_model.into())),
            "auto" | "eleven" => Arc::new(cloud::Service::Eleven),
            "whisper" => Arc::new(cloud::Service::OpenAi),
            _ => Arc::new(Missing),
        };
        Arc::new(Recognizer { inner, cache: self.cache.clone() })
    }
}

impl Transcriber for Recognizer {
    fn id(&self) -> String {
        self.inner.id()
    }
    fn speech_probabilities(&self, audio: &[f32], progress: ProgressFn) -> Result<Option<Vec<f32>>> {
        self.inner.speech_probabilities(audio, progress)
    }
    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript> {
        if audio.is_empty() || audio.len() > MAX_AUDIO {
            return Err(fail("Select audio up to two hours long"));
        }
        check(progress, 0.0, "Checking audio")?;
        // Hash exactly what is being recognized, including edits and mix changes.
        // Never keep samples, file paths or credentials in the session cache.
        let mut digest = Sha256::new();
        digest.update(self.id().as_bytes());
        let mut audible = false;
        let mut buf = Vec::with_capacity(64 * 1024);
        for (i, chunk) in audio.chunks(16_384).enumerate() {
            if i % 16 == 0 {
                check(progress, 0.03 * (i * 16_384) as f32 / audio.len() as f32, "Checking audio")?;
            }
            buf.clear();
            for x in chunk {
                if !x.is_finite() {
                    return Err(fail("Invalid audio sample"));
                }
                audible |= x.abs() >= 1.0 / 32768.;
                buf.extend_from_slice(&x.to_le_bytes());
            }
            digest.update(&buf);
        }
        if !audible {
            return Err(fail("No audible speech. Check the selected audio and track mute settings."));
        }
        let hash: [u8; 32] = digest.finalize().into();
        // A labelled result also contains all the timings needed for speech
        // protection. Reuse it for a plain transcript, never the other way
        // around. Strip speaker identity from the copy, not the cached entry.
        let hit = {
            let cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            cache
                .iter()
                .rev()
                .find(|e| e.hash == hash && e.options == *opts)
                .or_else(|| cache.iter().rev().find(|e| e.hash == hash && !opts.diarize && e.options.diarize && e.options.language == opts.language))
                .map(|e| (e.transcript.clone(), e.options.diarize))
        };
        if let Some((tr, labeled)) = hit {
            check(progress, 1.0, "Using cached transcription")?;
            let mut plain = (*tr).clone();
            if labeled && !opts.diarize {
                plain.speakers.clear();
                for word in &mut plain.words {
                    word.speaker = None;
                }
            }
            return Ok(plain);
        }
        let tr = self.inner.transcribe(audio, opts, &mut |f, t| progress(0.03 + 0.96 * f.clamp(0., 1.), t))?;
        check(progress, 1.0, "Transcription complete")?;
        if tr.words.is_empty() {
            return Err(fail("No words recognized. Check the language or choose another speech model."));
        }
        tr.check().map_err(fail)?;
        if tr.words.len() <= 50_000 && tr.words.iter().map(|w| w.text.len()).sum::<usize>() <= 4 * 1024 * 1024 {
            let mut cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if cache.len() >= 3 {
                cache.pop_front();
            }
            cache.push_back(Entry { hash, options: opts.clone(), transcript: Arc::new(tr.clone()) });
        }
        Ok(tr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_engine::SpeechHost;
    use filmcraft_speech::{FixedTranscriber, sample_tick};
    #[test]
    fn exact_audio_reuses_words_only_for_matching_options_and_model() {
        let model = Recognizer {
            inner: Arc::new(FixedTranscriber {
                id: "stub".into(),
                transcript: Transcript { words: vec![filmcraft_project::Word::new("one", sample_tick(0), sample_tick(8))], ..Default::default() },
            }),
            cache: Shared::default(),
        };
        let mut audio = [0.1; 128];
        let mut opts = Options::default();
        let reused = |a: &[f32], o: &Options| {
            let mut hit = false;
            model
                .transcribe(a, o, &mut |_, s| {
                    hit |= s == "Using cached transcription";
                    true
                })
                .unwrap();
            hit
        };
        assert!(!reused(&audio, &opts));
        assert!(reused(&audio, &opts));
        audio[8] = 0.2;
        assert!(!reused(&audio, &opts));
        opts.language = Some("ru".into());
        assert!(!reused(&audio, &opts));
        opts.diarize = false;
        assert!(reused(&audio, &opts));
        opts.language = Some("en".to_owned());
        assert!(!reused(&audio, &opts));
        opts.diarize = true;
        assert!(!reused(&audio, &opts));
        assert_eq!(model.cache.lock().unwrap().len(), 3);
        assert!(matches!(model.transcribe(&audio, &opts, &mut |_, _| false), Err(SpeechError::Cancelled)));
        assert!(model.transcribe(&[0.; 128], &opts, &mut |_, _| true).is_err());
        assert!(model.transcribe(&[f32::NAN], &opts, &mut |_, _| true).is_err());
        assert!(model.transcribe(&[], &opts, &mut |_, _| true).is_err());
    }
    #[test]
    fn explicit_choices_do_not_fall_back_to_another_service() {
        let host = Host::default();
        for (choice, id) in
            [("tinyasr", "tinyasr"), ("local", "whisper-small"), ("eleven", "elevenlabs-scribe-v2"), ("whisper", "openai-whisper-1"), ("live", "unknown")]
        {
            assert_eq!(host.recognizer(choice, "whisper-small").id(), id);
        }
    }
}
