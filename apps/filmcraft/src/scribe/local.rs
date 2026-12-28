//! Batch recognition from the same verified cache as Jarvis. Installation is
//! explicit in Settings. No microphone, command vocabulary or API key here.
use filmcraft_project::Transcript;
use filmcraft_speech::{Options, ProgressFn, SpeechError, Transcriber};

pub(super) struct Local(pub String);

impl Transcriber for Local {
    fn id(&self) -> String {
        self.0.clone()
    }

    #[cfg(feature = "whisper")]
    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        if !progress(0.0, "Whisper: verifying local model") {
            return Err(SpeechError::Cancelled);
        }
        let dir = filmcraft_engine::transcript::models_dir().ok_or_else(|| SpeechError::Io("No application data folder for Whisper".into()))?;
        let info = filmcraft_speech::models::find(&self.0).ok_or_else(|| SpeechError::UnknownModel(self.id()))?;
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
        for id in ["whisper-tiny", "whisper-base", "whisper-small"] {
            let local = Local(id.into());
            assert_eq!(local.id(), id);
            let result = local.transcribe(&[0.0], &Options::default(), &mut |_, _| false);
            #[cfg(feature = "whisper")]
            assert_eq!(result, Err(SpeechError::Cancelled));
            #[cfg(not(feature = "whisper"))]
            assert!(matches!(result, Err(SpeechError::Unavailable(_))));
        }
    }
}
