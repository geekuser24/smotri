//! TinyASR v10. Store only the three pinned, compressed files. The recognizer
//! and language detector share one verified package across batch and live use.
use crate::{Options, ProgressFn, SAMPLE_RATE, SpeechError, Transcriber, diarize, models, sample_tick, seconds_tick};
use filmcraft_project::{Transcript, Word};
use sha2::Digest;
use std::{io::Read, path::Path, sync::Arc};
pub use tinyasr;

type Result<T> = std::result::Result<T, SpeechError>;
const SECOND: usize = SAMPLE_RATE as usize;
const MAX_AUDIO: usize = 7200 * SECOND;
const VAD_PACKET: usize = 512;
const WINDOW: usize = SECOND / 100;

fn error(msg: impl Into<String>) -> SpeechError {
    SpeechError::Model(format!("TinyASR: {}", msg.into()))
}

fn check(p: ProgressFn, percent: f32, stage: &str) -> Result<()> {
    if p(percent, stage) { Ok(()) } else { Err(SpeechError::Cancelled) }
}

fn artifact(dir: &Path, info: &models::ModelInfo, name: &str, unpacked: usize) -> Result<Vec<u8>> {
    let f = info.files.iter().find(|f| f.name == name).ok_or_else(|| error("unknown artifact"))?;
    let repair = || error(format!("Install or repair TinyASR in Settings ({name})"));
    let path = dir.join(f.name);
    if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == f.size) {
        return Err(repair());
    }
    let file = std::fs::File::open(path).map_err(|_| repair())?;
    if !file.metadata()?.is_file() {
        return Err(repair());
    }
    let mut compressed = Vec::new();
    file.take(f.size.saturating_add(1)).read_to_end(&mut compressed)?;
    // Verify the exact bytes that go to the decoder, even during a concurrent repair.
    if compressed.len() as u64 != f.size || format!("{:x}", sha2::Sha256::digest(&compressed)) != f.sha256 {
        return Err(repair());
    }
    let mut raw = Vec::new();
    raw.try_reserve_exact(unpacked).map_err(|_| error("not enough memory to load speech model"))?;
    flate2::read::GzDecoder::new(compressed.as_slice()).take((unpacked as u64).saturating_add(1)).read_to_end(&mut raw)?;
    if raw.len() != unpacked {
        return Err(repair());
    }
    Ok(raw)
}

pub struct LocalModels {
    pub asr: tinyasr::Models,
    lang: tinyasr::lid::Model,
    vad: tinyasr::Vad,
}

/// The same catalogue, with no network path, for the microphone and the editor.
pub fn load_verified(root: &Path) -> Result<Arc<LocalModels>> {
    let info = models::find(models::TINYASR).ok_or_else(|| error("missing catalogue entry"))?;
    let dir = models::model_dir(root, info);
    let vad = artifact(&dir, info, "silero_vad.onnx.gz", 2204103)?;
    let speech = artifact(&dir, info, "en-ru-uk.tzf.gz", 38257705)?;
    let mut asr = tinyasr::Models::load(tinyasr::Files { asr: &speech, vad: &vad }).map_err(error)?;
    drop(speech);
    let mut lang = tinyasr::lid::Model::from_bytes(&artifact(&dir, info, "tinylid.bin.gz", 4443098)?).map_err(error)?;
    let detector = tinyasr::Vad::from_onnx(&vad).map_err(error)?;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    asr.set_threads(threads);
    lang.set_threads(threads);
    Ok(Arc::new(LocalModels { asr, lang, vad: detector }))
}

fn language(code: &str) -> Result<&'static str> {
    match code.trim().to_ascii_lowercase().split(['-', '_']).next() {
        Some("ru") => Ok("ru"),
        Some("en") => Ok("en"),
        Some("uk") => Ok("uk"),
        _ => Err(error("Choose Russian, English or Ukrainian, or select Whisper for another language")),
    }
}

fn valid(audio: &[f32]) -> Result<()> {
    if audio.is_empty() || audio.len() > MAX_AUDIO || audio.iter().any(|x| !x.is_finite() || x.abs() > 64.) {
        return Err(error("invalid audio or selection exceeds two hours"));
    }
    Ok(())
}

impl LocalModels {
    /// Short microphone turns are already gated by the host. Do not lose brief
    /// words to a second minimum-speech threshold here.
    pub fn detect_with_confidence(&self, pcm: &[f32]) -> Result<(String, f32)> {
        valid(pcm)?;
        if pcm.len() < VAD_PACKET {
            return Err(error("too little audio to detect language"));
        }
        let pcm = pcm.get(..30 * SECOND).unwrap_or(pcm);
        self.lang.detect(pcm, &self.asr.langs()).filter(|(_, score)| score.is_finite()).ok_or_else(|| error("could not detect language"))
    }

    fn recording_language(&self, audio: &[f32], progress: ProgressFn) -> Result<String> {
        // Skip silence even if the first spoken phrase is minutes into a recording.
        // Never feed an entire multi-hour sequence to the language classifier.
        let mut state = tinyasr::VadState::new();
        let mut voice = Vec::with_capacity(12 * SECOND);
        for (i, buf) in audio.as_chunks::<VAD_PACKET>().0.iter().enumerate() {
            if i % 128 == 0 {
                check(progress, 0.02, "TinyASR: detecting language")?;
            }
            if self.vad.chunk(&mut state, buf) > 0.35 {
                voice.extend_from_slice(buf);
                if voice.len() >= 12 * SECOND {
                    break;
                }
            }
        }
        let input = if voice.len() < SECOND / 4 { audio } else { &voice };
        let (lang, confidence) = self.detect_with_confidence(input)?;
        // For short Slavic utterances a leading proper name can dominate language
        // detection. Switch only if two overlapping, speech-only suffixes agree.
        if (SECOND / 2..3 * SECOND).contains(&input.len()) && matches!(lang.as_str(), "ru" | "uk") && confidence < 0.95 {
            let other = if lang == "ru" { "uk" } else { "ru" };
            for divisor in [3, 4] {
                check(progress, 0.03, "TinyASR: checking language")?;
                let tail = input.get(input.len() / divisor..).ok_or_else(|| error("invalid language window"))?;
                let (code, score) = self.detect_with_confidence(tail)?;
                if code != other || score < 0.55 {
                    return Ok(lang);
                }
            }
            return Ok(other.into());
        }
        Ok(lang)
    }
}

/// Keep 16 kHz sample precision at the API boundary. Only final padding (up to
/// one 40 ms frame) may extend past the actual end of the submitted audio.
fn append(words: &mut Vec<Word>, piece: Vec<tinyasr::Word>, samples: usize) -> Result<()> {
    let end = sample_tick(i64::try_from(samples).map_err(|_| error("invalid duration"))?);
    let limit = (samples.saturating_add(640)) as f64 / SECOND as f64;
    for w in piece {
        let text = w.text.trim();
        if text.is_empty() {
            continue;
        }
        if text.len() > 4096
            || words.len() >= 100_000
            || !w.start.is_finite()
            || !w.end.is_finite()
            || w.start < 0.
            || w.end <= w.start
            || f64::from(w.end) > limit
        {
            return Err(error("invalid or excessive word timestamps; try a shorter selection"));
        }
        let a = seconds_tick(f64::from(w.start));
        let b = seconds_tick(f64::from(w.end)).min(end);
        if a >= b || words.last().is_some_and(|prev| prev.end > a) {
            return Err(error("overlapping or invalid word timestamps"));
        }
        if w.join
            && let Some(prev) = words.last_mut()
        {
            if prev.text.len().saturating_add(text.len()) > 4096 {
                return Err(error("word too long"));
            }
            prev.text.push_str(text);
            prev.end = b;
        } else {
            words.push(Word::new(text, a, b));
        }
    }
    Ok(())
}

impl Transcriber for LocalModels {
    fn id(&self) -> String {
        models::TINYASR.into()
    }
    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript> {
        check(progress, 0., "TinyASR")?;
        valid(audio)?;
        let lang = match opts.language.as_deref().filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto")) {
            Some(code) => language(code)?.to_owned(),
            None => self.recording_language(audio, progress)?,
        };
        let mut stream = tinyasr::Transcription::new(&self.asr, &lang, tinyasr::DEFAULT_BEAM).map_err(error)?;
        let mut words = Vec::new();
        for (i, chunk) in audio.chunks(SECOND).enumerate() {
            let pct = 0.04 + 0.9 * (i * SECOND) as f32 / audio.len() as f32;
            check(progress, pct, "TinyASR: transcribing")?;
            stream.push(chunk);
            for piece in stream.by_ref() {
                check(progress, pct, "TinyASR: transcribing")?;
                append(&mut words, piece, audio.len())?;
            }
        }
        stream.finish();
        for piece in stream {
            check(progress, 0.94, "TinyASR: transcribing")?;
            append(&mut words, piece, audio.len())?;
        }
        if words.is_empty() {
            return Err(error("no speech recognized; check language and track selection"));
        }
        let mut tr = Transcript { language: lang, words, source: self.id(), speakers: Vec::new() };
        tr.check().map_err(error)?;
        if opts.diarize {
            let params = diarize::Params { max_speakers: opts.max_speakers.clamp(1, 32), ..Default::default() };
            diarize::diarize_with_progress(audio, &mut tr, &params, || check(progress, 0.96, "Labelling speakers"))?;
        }
        check(progress, 1., "Done")?;
        Ok(tr)
    }

    fn speech_probabilities(&self, audio: &[f32], progress: ProgressFn) -> Result<Option<Vec<f32>>> {
        valid(audio)?;
        let mut state = tinyasr::VadState::new();
        let mut result = vec![0.0f32; audio.len().div_ceil(WINDOW)];
        for (i, block) in audio.chunks(VAD_PACKET).enumerate() {
            let start = i * VAD_PACKET;
            if i % 64 == 0 {
                check(progress, start as f32 / audio.len() as f32, "TinyASR: checking speech")?;
            }
            let mut padded = [0.; VAD_PACKET];
            padded.get_mut(..block.len()).ok_or_else(|| error("invalid speech window"))?.copy_from_slice(block);
            let p = self.vad.chunk(&mut state, &padded);
            if !(0.0..=1.0).contains(&p) {
                return Err(error("invalid speech probability"));
            }
            // A 10 ms window may cross two 32 ms inference frames. Protect
            // speech heard on either side of that boundary.
            let stop = (start + block.len()).div_ceil(WINDOW);
            for slot in result.get_mut(start / WINDOW..stop).ok_or_else(|| error("invalid speech window"))? {
                *slot = slot.max(p)
            }
        }
        check(progress, 1., "Done")?;
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn token(text: &str, start: f32, end: f32, join: bool) -> tinyasr::Word {
        tinyasr::Word { text: text.into(), start, end, join }
    }

    #[test]
    fn word_bounds_are_monotonic_and_inside_the_recording() {
        let mut words = vec![];
        append(&mut words, vec![token("При", 0.125, 0.25, false), token("вет", 0.25, 0.5, true), token("мир", 0.75, 1.02, false)], SECOND).unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Привет");
        assert_eq!(words[0].start, sample_tick(2000));
        assert_eq!(words[0].end, sample_tick(8000));
        assert_eq!(words[1].end, sample_tick(16000));
        for (start, end) in [(0.99, 1.1), (1.2, 1.19), (1., 1.), (-0.2, 0.2), (f32::NAN, 1.2), (1., f32::INFINITY), (1.1, 2.1)] {
            assert!(append(&mut words, vec![token("no", start, end, false)], SECOND * 2).is_err());
        }
        assert_eq!(words.len(), 2);
    }

    #[test]
    fn locales_and_bad_audio() {
        assert_eq!(language("RU-ru").unwrap(), "ru");
        assert_eq!(language("uk_UA").unwrap(), "uk");
        assert_eq!(language("en").unwrap(), "en");
        assert!(language("de").is_err());
        for v in [&[][..], &[f32::NAN], &[f32::INFINITY], &[-1000.]] {
            assert!(valid(v).is_err());
        }
    }

    #[test]
    fn missing_truncated_and_mutated_models_fail_before_decode() {
        let temp = tempfile::tempdir().unwrap();
        let info = models::find(models::TINYASR).unwrap();
        let dir = models::model_dir(temp.path(), info);
        std::fs::create_dir(&dir).unwrap();
        let name = "silero_vad.onnx.gz";
        let size = info.files.iter().find(|f| f.name == name).unwrap().size as usize;
        assert!(load_verified(temp.path()).is_err());
        for n in [0, 1, size / 2, size - 1, size, size + 1] {
            std::fs::write(dir.join(name), vec![0xff; n]).unwrap();
            assert!(std::panic::catch_unwind(|| load_verified(temp.path())).unwrap().is_err());
        }
    }

    #[test]
    #[ignore = "SMOTRI_TINYASR_MODELS cache and SMOTRI_TINYASR_PCM, 16 kHz mono i16 LE Russian command"]
    fn offline_tinyasr_timed_words() {
        let root = std::env::var_os("SMOTRI_TINYASR_MODELS").unwrap();
        let model = load_verified(Path::new(&root)).unwrap();
        let raw = std::fs::read(std::env::var_os("SMOTRI_TINYASR_PCM").unwrap()).unwrap();
        let mut samples = raw.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.).collect::<Vec<_>>();
        samples.resize(samples.len().next_multiple_of(VAD_PACKET) + 7, 0.);
        let prob = model.speech_probabilities(&samples, &mut |_, _| true).unwrap().unwrap();
        assert_eq!(prob.len(), samples.len().div_ceil(WINDOW));
        assert!(prob.iter().any(|&v| v > 0.5));
        assert!(matches!(model.speech_probabilities(&samples, &mut |_, _| false), Err(SpeechError::Cancelled)));
        assert!(matches!(model.transcribe(&samples, &Options::default(), &mut |f, _| f < 0.03), Err(SpeechError::Cancelled)));
        for language in [None, Some("ru".into())] {
            let tr = model.transcribe(&samples, &Options { language, ..Default::default() }, &mut |_, _| true).unwrap();
            let text = tr.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            eprintln!("{} · {text}", tr.language);
            assert!(text.to_lowercase().contains("тишину"));
            assert_eq!(tr.language, "ru");
            tr.check().unwrap();
            assert!(tr.words.last().unwrap().end <= sample_tick(samples.len() as i64));
        }
        assert!(model.transcribe(&vec![0.; SECOND], &Options::default(), &mut |_, _| true).is_err());
    }
}
