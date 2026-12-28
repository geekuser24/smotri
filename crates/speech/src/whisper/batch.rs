//! Timestamped file and timeline recognition, independent of voice commands.
use std::ops::Range;

use candle_core::Tensor;
use filmcraft_project::{Transcript, Word};

use super::{FRAMES_PER_TS, N_FRAMES, SAMPLES_PER_FRAME, Whisper, align, merr, tokenizer};
use crate::{Options, ProgressFn, SpeechError, Transcriber, sample_tick};

const WINDOW: usize = N_FRAMES * SAMPLES_PER_FRAME;
const SECOND: usize = crate::SAMPLE_RATE as usize;
const MAX_WORDS: usize = 1_000_000;
const CONTEXT_FRAMES: usize = 20;
const QUIET_DB: f32 = -75.0;

fn invalid(message: &str) -> SpeechError {
    SpeechError::Model(message.into())
}

/// Find the next useful range of 10 ms frames. Keep 200 ms of context, without
/// feeding several seconds of silence to language detection. Split at a long
/// quiet gap between takes or at a shorter pause near the window boundary.
fn speech_range(db: &[f32]) -> Option<Range<usize>> {
    let first = db.iter().position(|v| *v > QUIET_DB)?;
    let last = db.iter().rposition(|v| *v > QUIET_DB)?;
    let start = first.saturating_sub(CONTEXT_FRAMES);
    let mut end = last.saturating_add(1 + CONTEXT_FRAMES).min(db.len());
    // A very quiet recording may still contain speech. Only split on a gap
    // well below the local peak and at or below the estimated noise floor.
    let peak = db.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let split = crate::vad::threshold(db).min(peak - 24.0).clamp(QUIET_DB, -50.0);
    let mut quiet = 0;
    for (i, &level) in db.iter().enumerate().skip(first).take(last - first) {
        if level > split {
            quiet = 0;
            continue;
        }
        quiet += 1;
        if (quiet >= 90 || (db.len() == N_FRAMES && i >= 2500 && quiet >= 30)) && i + 1 - quiet > first {
            end = i + 1 - quiet + CONTEXT_FRAMES.min(quiet / 2);
            break;
        }
    }
    Some(start..end)
}

/// Align the mel grid to the sound onset after a gap. Repeating the same
/// recording at a non-10-ms offset should produce the same acoustic features.
fn leading_samples(chunk: &[f32], skip_frames: usize) -> usize {
    let skip = skip_frames.saturating_mul(SAMPLES_PER_FRAME);
    let first = skip.saturating_add(CONTEXT_FRAMES * SAMPLES_PER_FRAME);
    let threshold = 10.0_f32.powf(QUIET_DB / 20.0);
    let phase = chunk.get(first..).and_then(|tail| tail.iter().take(SAMPLES_PER_FRAME).position(|s| s.abs() > threshold));
    skip.saturating_add(phase.unwrap_or(0)).min(chunk.len())
}

/// Only commit words up to the last complete segment when the decoder
/// starts a new segment and leaves it unfinished at the window boundary.
fn complete_segment(tokens: &[u32], timestamp: u32, frames: usize) -> (usize, usize) {
    let pair = |pair: &[u32]| matches!(pair, [a, b] if *a >= timestamp && *b >= timestamp);
    if !matches!(tokens, [.., a, b] if *a < timestamp && *b >= timestamp)
        && let Some(i) = tokens.windows(2).rposition(pair)
        && let Some(last) = tokens.get(i)
    {
        let advance = (last.saturating_sub(timestamp) as usize).saturating_mul(FRAMES_PER_TS);
        if advance > 0 && advance < frames {
            return (i + 1, advance);
        }
    }
    (tokens.len(), frames)
}

impl Transcriber for Whisper {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript, SpeechError> {
        self.transcribe_preferred(audio, opts, &[], progress)
    }
}

impl Whisper {
    /// Like [`Transcriber::transcribe`], with a small bias toward the preferred
    /// languages on close scores. An explicit language always takes priority.
    pub fn transcribe_preferred(&self, audio: &[f32], opts: &Options, preferred: &[&str], progress: ProgressFn) -> Result<Transcript, SpeechError> {
        if !progress(0.0, "Analysing audio") {
            return Err(SpeechError::Cancelled);
        }
        if i64::try_from(audio.len()).ok().and_then(|n| n.checked_mul(crate::TICKS_PER_SAMPLE)).is_none() {
            return Err(invalid("audio exceeds the supported time range"));
        }
        let language = opts.language.as_deref().filter(|l| !l.is_empty() && *l != "auto");
        if let Some(code) = language
            && self.tok.multilingual()
            && self.tok.language_token(code).is_none()
        {
            return Err(invalid("the model does not know this language code"));
        }
        let mut language = language.map(str::to_owned);
        let mut m = self.model.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let bins = m.cfg.num_mel_bins;
        if !(1..=128).contains(&bins) {
            return Err(invalid("invalid number of mel bands"));
        }
        let mut words = Vec::new();
        let mut offset = 0;
        let trace = std::env::var_os("FILMCRAFT_SPEECH_TRACE").is_some();
        let clock = std::time::Instant::now();
        while offset < audio.len() {
            let frac = offset as f32 / audio.len() as f32;
            let status = "Transcribing";
            let mut poll = || progress(frac * 0.95, status);
            if !poll() {
                return Err(SpeechError::Cancelled);
            }
            let limit = offset.saturating_add(WINDOW).min(audio.len());
            let chunk = audio.get(offset..limit).ok_or_else(|| invalid("invalid audio window"))?;
            // Leave ample headroom above full scale but never overflow power calculations.
            if chunk.iter().any(|v| !v.is_finite() || v.abs() > 1e12) {
                return Err(invalid("invalid audio samples"));
            }
            let Some(range) = speech_range(&crate::vad::frame_db(chunk)) else {
                offset = limit;
                continue;
            };
            if range.start > 0 {
                offset += leading_samples(chunk, range.start);
                continue;
            }
            let samples = (range.end * SAMPLES_PER_FRAME).min(chunk.len());
            let clip = chunk.get(..samples).ok_or_else(|| invalid("invalid speech interval"))?;
            let mut padded = clip.to_vec();
            padded.resize((samples + SECOND).clamp(8 * SECOND, WINDOW), 0.0);
            let (frames, mel) = crate::mel::log_mel(&padded, bins);
            let x = Tensor::from_vec(mel, (1, bins, frames), &m.device).map_err(merr)?;
            let xa = m.encoder.forward(&x).map_err(merr)?;
            if trace {
                eprintln!("encode {:.3}s", clock.elapsed().as_secs_f64());
            }
            if !poll() {
                return Err(SpeechError::Cancelled);
            }
            let mut prompt = vec![self.tok.sot];
            let mut candidate = None;
            if self.tok.multilingual() {
                let code = match language.as_deref() {
                    Some(code) => code,
                    None => candidate.insert(self.detect_language(&mut m, &xa, preferred)?.0),
                };
                let token = self.tok.language_token(code).ok_or_else(|| invalid("unknown language token"))?;
                prompt.extend([token, self.tok.transcribe]);
            }
            let mut scores = Vec::new();
            let (tokens, avg, silence) = self.decode_window(&mut m, &xa, &prompt, |token, lp| {
                if token < self.tok.eot {
                    scores.push(lp);
                }
                poll()
            })?;
            if trace {
                eprintln!("decode {} tokens {:.3}s", tokens.len(), clock.elapsed().as_secs_f64());
            }
            if !avg.is_finite() || !silence.is_finite() {
                return Err(invalid("invalid speech probabilities"));
            }
            if silence > 0.6 && avg < -1.0 {
                offset += samples;
                continue;
            }
            let (upto, advance) = complete_segment(&tokens, self.tok.timestamp_begin, range.end);
            let text: Vec<_> = tokens.into_iter().take(upto).filter(|t| *t < self.tok.eot).collect();
            let consumed = (advance * SAMPLES_PER_FRAME).min(samples);
            if consumed == 0 {
                return Err(invalid("speech decoder did not advance"));
            }
            if !text.is_empty() {
                prompt.push(self.tok.no_timestamps);
                let times = align::align(&mut m, &xa, &prompt, &text, self.tok.eot, &self.alignment_heads, advance).map_err(merr)?;
                let mut local = Vec::new();
                for (word, span) in tokenizer::group_words(&self.tok, &text) {
                    let bounds = times.get(span.clone()).ok_or_else(|| invalid("missing word alignment"))?;
                    let (Some((s, _)), Some((_, e))) = (bounds.first(), bounds.last()) else { return Err(invalid("empty word alignment")) };
                    let at = |f: usize| sample_tick((f.saturating_mul(SAMPLES_PER_FRAME).min(consumed)) as i64);
                    let mut w = Word::new(word, at(*s), at(*e));
                    if w.end <= w.start {
                        continue;
                    }
                    let lp = scores.get(span).ok_or_else(|| invalid("missing word confidence"))?;
                    w.confidence = (lp.iter().sum::<f32>() / lp.len().max(1) as f32).exp().min(1.0);
                    local.push(w);
                }
                if !local.is_empty() {
                    if words.len().saturating_add(local.len()) > MAX_WORDS {
                        return Err(invalid("too many words; transcribe a shorter selection"));
                    }
                    if let Some(code) = candidate {
                        language = Some(code);
                    }
                    crate::vad::tighten_words(clip, &mut local);
                    let shift = sample_tick(offset as i64);
                    for w in &mut local {
                        w.start += shift;
                        w.end += shift;
                    }
                    words.extend(local);
                }
            }
            if trace {
                eprintln!("align {:.3}s", clock.elapsed().as_secs_f64());
            }
            offset += consumed;
        }
        drop(m);
        let mut t = Transcript { language: language.unwrap_or_else(|| "en".into()), source: self.id(), speakers: Vec::new(), words };
        t.normalize();
        if opts.diarize && !t.words.is_empty() {
            if !progress(0.96, "Labelling speakers") {
                return Err(SpeechError::Cancelled);
            }
            let p = crate::diarize::Params { max_speakers: opts.max_speakers, ..Default::default() };
            crate::diarize::diarize_with_progress(
                audio,
                &mut t,
                &p,
                || {
                    if progress(0.96, "Labelling speakers") { Ok(()) } else { Err(SpeechError::Cancelled) }
                },
            )?;
        }
        if !progress(1.0, "Done") {
            return Err(SpeechError::Cancelled);
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_keeps_context_and_separates_takes_without_splitting_short_pauses() {
        let mut db = vec![-120.0; N_FRAMES];
        assert_eq!(speech_range(&[]), None);
        assert_eq!(speech_range(&db), None);
        db[225..450].fill(-20.0);
        db[310..330].fill(-120.0);
        assert_eq!(speech_range(&db), Some(205..470));
        db[575..650].fill(-20.0);
        db[450..575].fill(-60.0);
        assert_eq!(speech_range(&db), Some(205..470));
        let mut db = vec![-25.0; N_FRAMES];
        db[2700..2730].fill(-120.0);
        assert_eq!(speech_range(&db), Some(0..2715));
    }

    #[test]
    fn repeated_audio_keeps_its_sample_phase_after_an_uneven_gap() {
        let silence = 3 * SECOND + 53;
        let mut audio = vec![0.0; silence];
        audio.extend([0.75; 1024]);
        let range = speech_range(&crate::vad::frame_db(&audio)).unwrap();
        assert_eq!(leading_samples(&audio, range.start), silence - CONTEXT_FRAMES * SAMPLES_PER_FRAME);
    }

    #[test]
    fn incomplete_segment_is_revisited_at_its_timestamp() {
        let ts = 100;
        assert_eq!(complete_segment(&[ts, 1, 150, 150, 2], ts, 250), (3, 100));
        assert_eq!(complete_segment(&[ts, 1, 150, 150, 2, 200], ts, 250), (6, 250));
        assert_eq!(complete_segment(&[ts, ts], ts, 250), (2, 250));
        assert_eq!(complete_segment(&[u32::MAX, u32::MAX], ts, 250), (2, 250));
        assert_eq!(complete_segment(&[], ts, 250), (0, 250));
    }

    #[test]
    #[ignore = "requires installed Whisper base and a synthetic mono 16 kHz s16le Russian speech fixture"]
    fn offline_takes_have_distinct_absolute_times_and_cancel_mid_decode() {
        let root = std::env::var_os("FILMCRAFT_MODELS_DIR").unwrap();
        let model = Whisper::load_verified(std::path::Path::new(&root), "whisper-base").unwrap();
        let raw = std::fs::read(std::env::var_os("FILMCRAFT_SYNTHETIC_RU_PCM").unwrap()).unwrap();
        let (pairs, extra) = raw.as_chunks::<2>();
        assert!(extra.is_empty());
        let pcm: Vec<_> = pairs.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0).collect();
        let opts = Options { diarize: false, ..Default::default() };
        let mut count = 0;
        let cancelled = model.transcribe(&pcm, &opts, &mut |_, _| {
            count += 1;
            count < 6
        });
        assert_eq!(cancelled, Err(SpeechError::Cancelled));
        for sample in [f32::NAN, f32::INFINITY, f32::MAX] {
            assert!(model.transcribe(&[sample], &opts, &mut |_, _| true).is_err());
        }
        let manual = Options { language: Some("en".into()), ..opts.clone() };
        assert_eq!(model.transcribe(&[0.0; 4000], &manual, &mut |_, _| true).unwrap().language, "en");
        let bad = Options { language: Some("invalid".into()), ..opts.clone() };
        assert!(model.transcribe(&pcm, &bad, &mut |_, _| true).is_err());
        let mut audio = vec![0.0; 35 * SECOND];
        let first = audio.len();
        audio.extend_from_slice(&pcm);
        audio.resize(audio.len() + 2 * SECOND, 0.0);
        let second = audio.len();
        audio.extend_from_slice(&pcm);
        let mut prev = 0.0;
        let tr = model
            .transcribe_preferred(&audio, &opts, &["ru", "en"], &mut |f, _| {
                assert!(f >= prev && f <= 1.0);
                prev = f;
                true
            })
            .unwrap();
        assert_eq!(prev, 1.0);
        assert_eq!(tr.language, "ru");
        assert_eq!(tr.source, "whisper-base");
        tr.check().unwrap();
        for begin in [first, second] {
            let from = sample_tick(begin as i64);
            let to = sample_tick((begin + pcm.len()) as i64);
            assert!(tr.words.iter().filter(|w| w.start >= from && w.end <= to).count() >= 3);
        }
        assert!(tr.words.iter().all(|w| w.start < w.end && w.end <= sample_tick(audio.len() as i64) && (0.0..=1.0).contains(&w.confidence)));
        eprintln!("{} words across two takes: {}", tr.words.len(), tr.text());
    }
}
