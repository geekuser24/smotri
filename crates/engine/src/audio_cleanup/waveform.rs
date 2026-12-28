//! Compact 10 ms envelopes. Times for the transcript and envelope are relative
//! to the same rendered sample; every returned cut is in sequence time.
use super::{Analysis, Result, Take, err};
use filmcraft_project::Transcript;
use filmcraft_time::{FrameRate, Tick, TimeRange};

pub(super) const WINDOW: usize = 160;
const MAX_TAKES: usize = 2000;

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

    pub fn silence(&self, tr: Option<&Transcript>, threshold: f32, minimum: usize, padding: usize) -> Vec<TimeRange> {
        let mut keep: Vec<bool> = self.peaks.iter().map(|p| db(*p) > threshold).collect();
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
            let from = self.window(at - ms(15), false);
            let to = self.window(at + ms(15), true);
            if from < to && self.peaks.get(from..to)?.iter().all(|p| db(*p) <= threshold) {
                return Some(at);
            }
        }
        None
    }

    pub fn find_takes(&self, tr: &Transcript, analysis: &mut Analysis) -> Result<()> {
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
                let Some(gap) = self.peaks.get(from..to) else { continue };
                let mut run = 0usize;
                if !gap.iter().any(|v| {
                    run = if db(*v) <= analysis.threshold_db { run + 1 } else { 0 };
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
            let threshold = analysis.threshold_db;
            let samples = self.peaks.get(self.window(start, false)..self.window(finish, true));
            if !samples.is_some_and(|v| v.iter().any(|p| db(*p) > threshold)) {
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
