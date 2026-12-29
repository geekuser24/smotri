//! Compact 10 ms envelopes. Times for the transcript and envelope are relative
//! to the same rendered sample; every returned cut is in sequence time.
use super::{Analysis, Result, Take, err};
use filmcraft_project::Transcript;
use filmcraft_time::{FrameRate, Tick, TimeRange};

pub(super) const WINDOW: usize = 160;
const MAX_TAKES: usize = 2000;
// Uncertain windows are protected too. Only low speech probability permits
// a quiet window, and the loudest channel must still pass the level test.
pub(crate) const MAX_QUIET_SPEECH_PROBABILITY: f32 = 0.15;

// Inspect from the transcript outwards. A trailing syllable is fine, but
// do not extend a cut over a new voice after a 50 ms break in speech.
fn crosses_speech<'a>(probabilities: impl Iterator<Item = &'a f32>) -> bool {
    let mut quiet = 0usize;
    for &p in probabilities {
        if p < MAX_QUIET_SPEECH_PROBABILITY {
            quiet = quiet.saturating_add(1);
        } else if quiet >= 5 {
            return true;
        } else {
            quiet = 0;
        }
    }
    false
}

pub(crate) fn validate_probabilities(values: &[f32], windows: usize) -> Result<()> {
    if values.len() != windows || values.iter().any(|v| !(0.0..=1.0).contains(v)) {
        return Err(err("Invalid speech detector output; nothing changed"));
    }
    Ok(())
}

pub(super) fn append_peaks(peaks: &mut Vec<f32>, channels: &[Vec<f32>], n: usize) -> Result<()> {
    if channels.is_empty() || channels.iter().any(|c| c.len() != n) {
        return Err(err("Incomplete audio render"));
    }
    let base = peaks.len();
    let end = base.checked_add(n.div_ceil(WINDOW)).ok_or_else(|| err("Audio is too long"))?;
    peaks.resize(end, 0.);
    for channel in channels {
        // Measure the loudest channel, even if opposite polarities cancel in mono.
        for (peak, samples) in peaks[base..].iter_mut().zip(channel.chunks(WINDOW)) {
            for &v in samples {
                if !v.is_finite() {
                    return Err(err("Invalid audio samples; nothing changed"));
                }
                *peak = peak.max(v.abs());
            }
        }
    }
    Ok(())
}

pub(super) fn validate_transcript(tr: &Transcript, duration: Tick) -> Result<()> {
    let mut size = 0usize;
    let mut previous_end = Tick::ZERO;
    if tr.words.len() > 50_000 {
        return Err(err("Too many words; analyze a shorter selection"));
    }
    for w in &tr.words {
        size = size.saturating_add(w.text.len());
        if w.text.len() > 4096 || size > 4 * 1024 * 1024 || w.start < previous_end || w.end < w.start || w.end > duration {
            return Err(err("Invalid transcription timing or size; nothing changed"));
        }
        previous_end = w.end;
    }
    if !tr.words.iter().any(|w| w.end > w.start && w.text.chars().any(char::is_alphanumeric)) {
        return Err(err("No speech recognized; nothing changed"));
    }
    Ok(())
}

fn db(v: f32) -> f32 {
    20. * v.max(0.000001).log10()
}

fn ms(n: i64) -> Tick {
    Tick::from_units(n, 1000)
}

pub(super) struct Waveform<'a> {
    pub peaks: &'a [f32],
    pub speech: Option<&'a [f32]>,
    pub begin: Tick,
    pub end: Tick,
    pub rate: FrameRate,
    pub spans: &'a [TimeRange],
}

impl Waveform<'_> {
    fn snap(&self, t: Tick, up: bool) -> Tick {
        let floor = self.rate.snap(t);
        if up && floor < t { self.rate.tick_of(self.rate.frame_at(t).saturating_add(1)) } else { floor }
    }

    fn time(&self, i: usize) -> Tick {
        (self.begin + Tick::from_units(i as i64, 100)).min(self.end)
    }

    fn window(&self, t: Tick, up: bool) -> usize {
        let n = (t - self.begin).to_units_floor(100).max(0) as usize;
        n.saturating_add(usize::from(up && self.time(n) < t)).min(self.peaks.len())
    }

    pub fn levels(&self, threshold: f32, auto: bool) -> Analysis {
        // Exclude the empty timeline between selected clips from both percentiles.
        // Partial windows at clip edges may intersect two spans; count them once.
        let mut selected = Vec::with_capacity(self.peaks.len());
        let mut prev = 0;
        for span in self.spans {
            let from = self.window(span.start, false).max(prev);
            let to = self.window(span.end(), true);
            if let Some(levels) = self.peaks.get(from..to) {
                selected.extend_from_slice(levels);
            }
            prev = to;
        }
        let mut percentile = |k| {
            if selected.is_empty() {
                return -120.;
            }
            let at = selected.len() * k / 100;
            db(*selected.select_nth_unstable_by(at, f32::total_cmp).1)
        };
        let noise = percentile(10usize);
        let high = percentile(95);
        // Keep a large headroom below typical speech, including very quiet
        // recordings. No artificial -65 dB floor over a near-silent background.
        let threshold = if auto { (noise + 6.).min(high - 18.).clamp(-80., -30.) } else { threshold };
        Analysis { threshold_db: threshold, noise_db: noise, peak_db: high, ..Default::default() }
    }

    fn quiet(&self, index: usize, threshold: f32) -> bool {
        self.peaks.get(index).is_some_and(|p| db(*p) <= threshold)
            && self.speech.is_none_or(|speech| speech.get(index).is_some_and(|p| *p < MAX_QUIET_SPEECH_PROBABILITY))
    }

    pub fn silence(&self, tr: Option<&Transcript>, threshold: f32, minimum: usize, padding: usize) -> Vec<TimeRange> {
        let mut keep: Vec<bool> = (0..self.peaks.len()).map(|i| !self.quiet(i, threshold)).collect();
        if let Some(tr) = tr {
            for w in &tr.words {
                let from = self.window(self.begin + w.start - ms(150), false);
                let to = self.window(self.begin + w.end + ms(200), true);
                if let Some(values) = keep.get_mut(from..to) {
                    values.fill(true);
                }
            }
        }
        let mut ranges = Vec::new();
        let pad = ms(padding as i64);
        // Apply padding *within* every selected span; a long empty gap must
        // never turn a short selected clip into one unpadded removal.
        for span in self.spans {
            let mut i = self.window(span.start, false);
            let last = self.window(span.end(), true);
            // Without a single audible or transcribed event we cannot tell
            // silence from a bad track route or a threshold above all speech.
            if !keep.get(i..last).is_some_and(|v| v.contains(&true)) {
                continue;
            }
            // Both indices are bounded by self.peaks.len() == keep.len().
            while i < last {
                if keep[i] {
                    i += 1;
                    continue;
                }
                let first = i;
                while i < last && !keep[i] {
                    i += 1;
                }
                let a = self.snap(self.time(first).max(span.start) + pad, true);
                let b = self.snap(self.time(i).min(span.end()) - pad, false);
                if b > a && b - a >= ms(minimum as i64) {
                    ranges.push(TimeRange::from_bounds(a, b));
                }
            }
        }
        ranges
    }

    // Test a quiet neighborhood of the *actual* frame-aligned edit. Testing
    // before snapping can move a cut onto a syllable by almost a full frame.
    fn edge(&self, t: Tick, before: bool, bound: Tick, threshold: f32) -> Option<Tick> {
        let mut last = None;
        for step in 0..=25 {
            let offset = ms(100 + step * 10);
            let at = self.snap(if before { t - offset } else { t + offset }, !before);
            if (before && at < bound) || (!before && at > bound) {
                break;
            }
            if last == Some(at) {
                continue;
            }
            last = Some(at);
            let guard = if self.speech.is_some() { ms(40) } else { ms(15) };
            let from = self.window(at - guard, false);
            let to = self.window(at + guard, true);
            if from < to && (from..to).all(|i| self.quiet(i, threshold)) {
                if let Some(speech) = self.speech {
                    let inner = self.window(t, !before);
                    let crosses = if before { crosses_speech(speech.get(to..inner)?.iter().rev()) } else { crosses_speech(speech.get(inner..from)?.iter()) };
                    if crosses {
                        return None;
                    }
                }
                return Some(at);
            }
        }
        None
    }

    pub fn find_takes(&self, tr: &Transcript, analysis: &mut Analysis, auto: bool) -> Result<()> {
        // Only duplicate review can use a noisy pause. Preserve manual thresholds
        // and silence removal. Require at least 6 dB of separation from typical
        // speech and limit the allowance to 6 dB above the measured floor.
        if auto && self.speech.is_some() {
            let pause = (analysis.noise_db + 6.).min(analysis.peak_db - 6.).min(-15.);
            analysis.threshold_db = analysis.threshold_db.max(pause);
        }
        let threshold = analysis.threshold_db;
        // validate_transcript ensures ordered, non-overlapping words. Dividing
        // a pause at its midpoint both protects neighboring speech and makes
        // candidates from different review groups disjoint.
        let mut first = 0;
        let mut left = self.begin;
        for (i, w) in tr.words.iter().enumerate() {
            let next = tr.words.get(i + 1);
            // Whisper can leave a half-second gap between adjacent words
            // while some syllables are still audible. Only break the take
            // when the waveform also confirms a substantial quiet run.
            if let Some(n) = next {
                if n.start - w.end <= ms(450) {
                    continue;
                }
                let from = self.window(self.begin + w.end, true);
                let to = self.window(self.begin + n.start, false);
                let mut run = 0usize;
                if !(from..to).any(|i| {
                    run = if self.quiet(i, threshold) { run.saturating_add(1) } else { 0 };
                    run >= 22
                }) {
                    continue;
                }
            }
            let right = next.map_or(self.end, |n| self.begin + w.end + (n.start - w.end).mul_ratio(1, 2));
            let words = tr.words.get(first..=i).ok_or_else(|| err("Invalid word range"))?;
            let previous = left;
            left = right;
            first = i + 1;
            let Some(word) = words.first() else { continue };
            if !(3..=100).contains(&words.len()) || words.iter().any(|w| w.speaker != word.speaker) {
                continue;
            }
            let start = self.begin + word.start;
            let finish = self.begin + w.end;
            let Some(span) = self.spans.get(self.spans.partition_point(|r| r.end() <= start)) else { continue };
            if start < span.start || finish > span.end() {
                continue;
            }
            let body = self.window(start, false)..self.window(finish, true);
            let Some(samples) = self.peaks.get(body.clone()) else { continue };
            if let Some(speech) = self.speech {
                // A spurious transcript over background noise must not become
                // a take. Require several audible windows with positive speech.
                let Some(values) = speech.get(body) else { continue };
                if samples.iter().zip(values).filter(|(p, v)| **v >= 0.5 && db(**p) > threshold).take(5).count() < 5 {
                    continue;
                }
            } else if !samples.iter().any(|p| db(*p) > threshold) {
                continue;
            }
            let Some(a) = self.edge(start, true, previous.max(span.start), threshold) else { continue };
            let Some(b) = self.edge(finish, false, right.min(span.end()), threshold) else { continue };
            if analysis.candidates.len() >= MAX_TAKES {
                return Err(err("Too many takes; analyze a shorter selection"));
            }
            analysis.candidates.push(Take { text: words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), start: a, end: b });
            analysis.candidate_speakers.push(word.speaker);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_project::Word;

    /// External mono 16 kHz s16le fixture: say -v Milena -r 162
    /// "Сегодня мы покажем, как быстро сделать красивое видео."
    /// Pad each side with one second of silence, then repeat the padded phrase twice.
    #[cfg(feature = "whisper")]
    #[test]
    #[ignore = "requires SMOTRI_TINYASR_MODELS and SMOTRI_TINYASR_TAKES"]
    fn tinyasr_russian_takes_silence_and_shorts() {
        use serde_json::json;
        use std::{env, path::Path, sync::Arc, time::Duration};

        let root = env::var_os("SMOTRI_TINYASR_MODELS").unwrap();
        let model = filmcraft_speech::load(Path::new(&root), filmcraft_speech::models::TINYASR).unwrap();
        let input = std::fs::read(env::var_os("SMOTRI_TINYASR_TAKES").unwrap()).unwrap();
        assert!((16000..=16000 * 2 * 60).contains(&input.len()) && input.len().is_multiple_of(4));
        let mut audio: Vec<_> = input.as_chunks::<2>().0.iter().map(|p| f32::from(i16::from_le_bytes(*p)) / 32768.).collect();
        let center = filmcraft_speech::sample_tick((audio.len() / 2) as i64);
        let opts = filmcraft_speech::Options { language: Some("ru".into()), diarize: false, ..Default::default() };
        let tr = model.transcribe(&audio, &opts, &mut |_, _| true).unwrap();
        validate_transcript(&tr, center + center).unwrap();
        assert_eq!(tr.source, filmcraft_speech::models::TINYASR);
        assert!(tr.text().to_lowercase().contains("видео"), "{tr:?}");
        let cues = crate::shorts::transcript_cues(&tr).unwrap();
        eprintln!("TinyASR cues: {cues:?}");
        assert!(cues.iter().any(|c| ms(c.end_ms) < center) && cues.iter().any(|c| ms(c.start_ms) > center));
        assert!(cues.iter().all(|c| c.start_ms < c.end_ms && !c.text.is_empty()));

        // Exercise the real render, background job, review and preview paths.
        // Leave the selected clip and its source untouched in both passes.
        for noisy in [false, true] {
            if noisy {
                // Deterministic uniform white noise at +12 dB recording SNR.
                let rms = (audio.iter().map(|x| x * x).sum::<f32>() / audio.len() as f32).sqrt();
                let amplitude = rms * 3f32.sqrt() / 10f32.powf(12. / 20.);
                let mut seed = 1234567u32;
                for x in &mut audio {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    *x += amplitude * (2. * seed as f32 / u32::MAX as f32 - 1.);
                }
            }
            let mut s = crate::Session::default();
            s.execute("file.newSequence", json!({"audio":1,"video":1})).unwrap();
            let wav = filmcraft_media::wav::write_wav16(&audio, 1, 16000);
            let item = crate::commands::import_bytes(&mut s, "/tinyasr-fixture.wav", wav.into(), None).unwrap();
            let placed = s.execute("timeline.place", json!({"item":item.0,"audioTrack":"A1","seconds":0})).unwrap();
            s.execute("timeline.select", json!({"clips":placed["clips"]})).unwrap();
            s.transcriber = Some(model.clone());
            s.prefs.media_analysis.default_language = "ru".into();
            s.prefs.media_analysis.language_auto_detect = false;
            s.prefs.media_analysis.speaker_labeling = "off".into();
            let before = s.project.clone();
            for duplicates in [false, true] {
                let job = s.execute("audioCleanup.analyze", json!({"protectSpeech":true, "duplicates":duplicates})).unwrap()["job"].clone();
                let deadline = web_time::Instant::now() + Duration::from_secs(120);
                let result = loop {
                    let result = super::super::inspect(&mut s, &json!({})).unwrap();
                    if result["finished"] == true {
                        break result;
                    }
                    assert!(web_time::Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(10));
                };
                eprintln!("TinyASR noisy={noisy} duplicates={duplicates} {result}");
                assert!(result["error"].is_null(), "{result}");
                let a: Analysis = serde_json::from_value(result["analysis"].clone()).unwrap();
                if duplicates {
                    assert_eq!(a.groups.len(), 1);
                    let takes = &a.groups[0].takes;
                    assert_eq!(takes.len(), 2);
                    assert!(takes[0].end < center && takes[1].start > center);
                    let preview = s.execute("audioCleanup.preview", json!({"job":job,"group":0,"take":0})).unwrap();
                    assert_eq!(preview["start"], json!(takes[0].start));
                    assert_eq!(preview["end"], json!(takes[0].end));
                } else {
                    assert!(a.ranges.iter().all(|r| tr.words.iter().all(|w| !r.overlaps(&w.range()))));
                    assert_eq!(a.ranges.iter().any(|r| r.contains(center)), !noisy);
                }
                assert!(Arc::ptr_eq(&before, &s.project));
            }
        }
    }

    #[test]
    fn detector_output_must_match_every_rendered_window() {
        assert!(validate_probabilities(&[0., 1.], 2).is_ok());
        assert!(validate_probabilities(&[0.], 2).is_err());
        assert!(validate_probabilities(&[0., 0.], 1).is_err());
        for probability in [f32::NAN, f32::INFINITY, -0.01, 1.01] {
            assert!(validate_probabilities(&[probability], 1).is_err());
        }
    }

    #[test]
    fn speech_protection_vetoes_untranscribed_voice_but_never_relaxes_silence_threshold() {
        let tr = Transcript { words: vec![Word::new("начало", ms(0), ms(300))], ..Default::default() };
        let mut peaks = vec![0.; 400];
        peaks[..30].fill(0.35);
        peaks[300..].fill(0.08);
        let mut probabilities = vec![0.; peaks.len()];
        probabilities[150..190].fill(0.15);
        let wave = Waveform {
            peaks: &peaks,
            speech: Some(&probabilities),
            begin: Tick::ZERO,
            end: ms(4000),
            rate: FrameRate::new(100, 1),
            spans: &[TimeRange::new(Tick::ZERO, ms(4000))],
        };
        let cuts = wave.silence(Some(&tr), -42., 100, 100);
        assert_eq!(cuts, [TimeRange::from_bounds(ms(600), ms(1400)), TimeRange::from_bounds(ms(2000), ms(2900))]);
    }

    #[test]
    fn noisy_take_edges_require_a_pause_level_contrast_and_detected_speech() {
        let mut tr = Transcript::default();
        // -22 dBFS background peaks, too loud for the ordinary automatic threshold.
        let mut peaks = vec![0.08; 600];
        let mut speech = vec![0.03; peaks.len()];
        for offset in [50, 300] {
            for (i, text) in ["наш", "новый", "дубль"].iter().enumerate() {
                let at = offset + i * 30;
                tr.words.push(Word::new(*text, ms(at as i64 * 10), ms((at as i64 + 20) * 10)));
                peaks[at..at + 20].fill(0.35);
                speech[at..at + 20].fill(0.9);
            }
        }
        let begin = ms(7000);
        let run = |peaks: &[f32], speech: Option<&[f32]>, auto| {
            let wave = Waveform { peaks, speech, begin, end: begin + ms(6000), rate: FrameRate::new(25, 1), spans: &[TimeRange::new(begin, ms(6000))] };
            let mut analysis = wave.levels(-42., auto);
            wave.find_takes(&tr, &mut analysis, auto).unwrap();
            analysis.candidates
        };
        assert!(run(&peaks, None, true).is_empty());
        assert!(run(&peaks, Some(&speech), false).is_empty());
        assert!(run(&peaks, Some(&[0.; 600]), true).is_empty());
        assert!(run(&[0.35; 600], Some(&speech), true).is_empty());
        let takes = run(&peaks, Some(&speech), true);
        assert_eq!(takes.len(), 2);
        assert_eq!(takes[0].start, begin + ms(400));
        assert_eq!(takes[0].end, begin + ms(1400));
        assert_eq!(super::super::matching::group(&takes, &[], 100.).unwrap().len(), 1);
        // Keep a high-energy event even when the mono detector misses it.
        peaks[10..49].fill(0.32);
        assert_eq!(run(&peaks, Some(&speech), true).len(), 1);
        peaks[10..49].fill(0.08);
        // The first edge must not skip over a separate, quiet utterance.
        speech[38..43].fill(0.8);
        assert_eq!(run(&peaks, Some(&speech), true).len(), 1);
        speech[38..43].fill(0.03);
        // Quiet peaks alone cannot authorize an edit in continuous speech.
        peaks[130..180].fill(0.);
        assert_eq!(run(&peaks, Some(&speech), true).len(), 2);
        speech[130..300].fill(0.95);
        assert_eq!(run(&peaks, Some(&speech), true).len(), 1);
    }
}
