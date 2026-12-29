//! Batch recognition from the same verified cache as Jarvis. Installation is
//! explicit in Settings. No microphone, command vocabulary or API key here.
use filmcraft_project::Transcript;
use filmcraft_speech::{Options, ProgressFn, SpeechError, Transcriber};

pub(super) struct Local {
    id: String,
    #[cfg(feature = "whisper")]
    tiny: std::sync::OnceLock<std::sync::Arc<filmcraft_speech::tiny::LocalModels>>,
}

impl Local {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            #[cfg(feature = "whisper")]
            tiny: Default::default(),
        }
    }

    /// Keep a verified instance for this job only. Duplicates use both the
    /// transcript and speech detection and must see the same model files.
    #[cfg(feature = "whisper")]
    fn tiny(&self, progress: ProgressFn) -> Result<std::sync::Arc<filmcraft_speech::tiny::LocalModels>, SpeechError> {
        if let Some(model) = self.tiny.get() {
            return Ok(model.clone());
        }
        if !progress(0.0, "TinyASR: verifying local model") {
            return Err(SpeechError::Cancelled);
        }
        let root = filmcraft_engine::transcript::models_dir().ok_or_else(|| SpeechError::Io("No application data folder for TinyASR".into()))?;
        let model = filmcraft_speech::tiny::load_verified(&root)?;
        Ok(self.tiny.get_or_init(|| model).clone())
    }
}

impl Transcriber for Local {
    fn id(&self) -> String {
        self.id.clone()
    }

    #[cfg(feature = "whisper")]
    fn speech_probabilities(&self, audio: &[f32], progress: ProgressFn) -> Result<Option<Vec<f32>>, SpeechError> {
        if self.id != filmcraft_speech::models::TINYASR {
            return Ok(None);
        }
        self.tiny(progress)?.speech_probabilities(audio, progress)
    }

    #[cfg(feature = "whisper")]
    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        if self.id == filmcraft_speech::models::TINYASR {
            return self.tiny(progress)?.transcribe(audio, opts, progress);
        }
        if !progress(0.0, "Whisper: verifying local model") {
            return Err(SpeechError::Cancelled);
        }
        let dir = filmcraft_engine::transcript::models_dir().ok_or_else(|| SpeechError::Io("No application data folder for Whisper".into()))?;
        let info = filmcraft_speech::models::find(&self.id).ok_or_else(|| SpeechError::UnknownModel(self.id()))?;
        let model = filmcraft_speech::whisper::Whisper::load_verified(&dir, info.id)
            .map_err(|e| SpeechError::Io(format!("Install or repair {} in Settings. {e}", info.name)))?;
        model.transcribe_preferred(audio, opts, &["ru", "en"], progress)
    }

    #[cfg(not(feature = "whisper"))]
    fn transcribe(&self, _: &[f32], _: &Options, _: ProgressFn) -> Result<Transcript, SpeechError> {
        Err(SpeechError::Unavailable("built without local Whisper".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_does_not_fall_back_to_the_network() {
        for id in ["tinyasr", "whisper-tiny", "whisper-base", "whisper-small"] {
            let local = Local::new(id.into());
            assert_eq!(local.id(), id);
            let result = local.transcribe(&[0.0], &Options::default(), &mut |_, _| false);
            #[cfg(feature = "whisper")]
            assert_eq!(result, Err(SpeechError::Cancelled));
            #[cfg(not(feature = "whisper"))]
            assert!(matches!(result, Err(SpeechError::Unavailable(_))));
        }
    }
}
