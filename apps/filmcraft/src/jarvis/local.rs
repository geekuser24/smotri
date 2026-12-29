//! Jarvis' offline microphone backend. Keep the network confined to explicit
//! installation; reuse the editor's verified model cache for recognition.
#[cfg(feature = "whisper")]
use filmcraft_speech::{models, whisper::Whisper};

#[cfg(feature = "whisper")]
const MODEL: &str = "whisper-base";
#[cfg(not(feature = "whisper"))]
const UNAVAILABLE: &str = "This build does not include local voice control";

#[cfg(feature = "whisper")]
pub(super) fn cache() -> Result<std::path::PathBuf, String> {
    filmcraft_engine::transcript::models_dir().ok_or_else(|| "No application data folder for speech models".to_string())
}

/// Fast UI hint only. The worker verifies every byte before inference.
pub(super) fn installed(id: &str) -> bool {
    #[cfg(not(feature = "whisper"))]
    {
        let _ = id;
        false
    }

    #[cfg(feature = "whisper")]
    {
        let (Ok(root), Some(model)) = (cache(), models::find(id)) else { return false };
        let dir = models::model_dir(&root, model);
        model.files.iter().all(|f| dir.join(f.name).metadata().is_ok_and(|meta| meta.is_file() && meta.len() == f.size))
    }
}

#[cfg(feature = "whisper")]
pub(super) fn install(id: &str, progress: impl Fn(u8)) -> Result<(), String> {
    let model = models::find(id).ok_or("Model is missing from the speech catalogue")?;
    let mut percent = 0;
    progress(percent);
    models::download(&cache()?, model, &mut |done, total, _| {
        // Reserve 100% until verification and atomic replacement have succeeded.
        let next = (done.saturating_mul(100) / total.max(1)).min(99) as u8;
        if next > percent {
            percent = next;
            progress(percent);
        }
        true
    })
    .map_err(|e| format!("Could not install {id}: {e}"))?;
    progress(100);
    Ok(())
}

#[cfg(not(feature = "whisper"))]
pub(super) fn install(_: &str, _: impl Fn(u8)) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}

pub(super) struct Recognizer {
    #[cfg(feature = "whisper")]
    model: Whisper,
}

impl Recognizer {
    pub(super) fn load() -> Result<Self, String> {
        #[cfg(not(feature = "whisper"))]
        {
            Err(UNAVAILABLE.into())
        }

        #[cfg(feature = "whisper")]
        {
            let model = Whisper::load_verified(&cache()?, MODEL).map_err(|e| format!("Reinstall Whisper base in Jarvis settings: {e}"))?;
            Ok(Self { model })
        }
    }

    #[cfg(feature = "whisper")]
    pub(super) fn transcribe(&mut self, pcm: &[i16], wake_name: &str) -> Result<String, String> {
        let samples = utterance(pcm)?;
        self.model.transcribe_phrase(&samples, &["ru", "en"], wake_name).map_err(|e| format!("Local speech recognition failed: {e}"))
    }

    #[cfg(not(feature = "whisper"))]
    pub(super) fn transcribe(&mut self, _: &[i16], _: &str) -> Result<String, String> {
        Err(UNAVAILABLE.into())
    }
}

#[cfg(feature = "whisper")]
fn utterance(pcm: &[i16]) -> Result<Vec<f32>, String> {
    if pcm.len() > 30 * filmcraft_speech::SAMPLE_RATE as usize {
        return Err("Whisper commands must fit in 30 seconds".into());
    }
    Ok(pcm.iter().map(|&v| f32::from(v) / 32768.0).collect())
}

#[cfg(all(test, not(feature = "whisper")))]
#[test]
fn unavailable_build_cannot_install_or_start() {
    assert!(!installed("whisper-base"));
    let started = std::cell::Cell::new(false);
    assert_eq!(install("whisper-base", |_| started.set(true)), Err(UNAVAILABLE.to_string()));
    assert!(!started.get());
    assert!(Recognizer::load().is_err());
}

#[cfg(all(test, feature = "whisper"))]
mod tests {
    use super::*;

    #[test]
    fn bounded_signed_samples() {
        assert!(utterance(&[]).unwrap().is_empty());
        assert_eq!(utterance(&[i16::MIN, 0, i16::MAX]).unwrap(), [-1.0, 0.0, 32767.0 / 32768.0]);
        assert!(utterance(&vec![0; 30 * 16000 + 1]).is_err());
    }

    #[test]
    #[ignore = "requires installed Whisper base and FILMCRAFT_JARVIS_PCM (mono 16 kHz signed 16-bit LE)"]
    fn offline_phrase() {
        let path = std::env::var_os("FILMCRAFT_JARVIS_PCM").unwrap();
        let data = std::fs::read(path).unwrap();
        let (pairs, extra) = data.as_chunks::<2>();
        assert!(extra.is_empty());
        let pcm: Vec<_> = pairs.iter().copied().map(i16::from_le_bytes).collect();
        let mut recognizer = Recognizer::load().unwrap();
        assert_eq!(recognizer.transcribe(&[0; 16_000], "Алиса").unwrap(), "");
        let start = std::time::Instant::now();
        let text = recognizer.transcribe(&pcm, "").unwrap();
        eprintln!("Whisper base in {:.2}s: {text}", start.elapsed().as_secs_f32());
        assert!(!text.is_empty());
    }
}
