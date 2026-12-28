//! EDIT listens to the original 48 kHz stereo mix. Keep per-window features,
//! not the spectrogram. Fast cymbals would be lost in a downsampled mono mix.
use super::{MAX_SECONDS, Options, err};
use crate::Result;
use filmcraft_audio_dsp::fft::Fft;
use filmcraft_time::{FrameRate, Tick};

const SR: usize = 48_000;
const WINDOW: usize = 2048;
const HOP: usize = SR / 100; // 10 ms

#[derive(Default, Clone, Copy)]
struct Frame {
    low: f32,
    high: f32,
    full: f32,
    peak: f32,
    flux: f32,
}

fn features(samples: &[[f32; 2]]) -> Vec<Frame> {
    let fft = Fft::new(WINDOW);
    let hann = std::array::from_fn::<_, WINDOW, _>(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos());
    let mut re = [0.; WINDOW];
    let mut im = [0.; WINDOW];
    let mut prev = [0.; WINDOW / 2];
    let mut frames = Vec::with_capacity(samples.len() / HOP);
    for window in samples.windows(WINDOW).step_by(HOP) {
        let mut f = Frame::default();
        for (i, &[l, r]) in window.iter().enumerate() {
            re[i] = l * hann[i];
            im[i] = r * hann[i];
            f.peak = f.peak.max(l.abs()).max(r.abs());
        }
        // Pack L+iR into one transform. Summing powers at +k and -k
        // cancels the cross terms, preserving anti-phase and hard-panned hits.
        fft.forward(&mut re, &mut im);
        let power = |i: usize| re[i] * re[i] + im[i] * im[i];
        for k in 1..WINDOW / 2 {
            let p = power(k) + power(WINDOW - k);
            f.full += p;
            match k * SR / WINDOW {
                23..=190 => f.low += p,
                4000..=18000 => f.high += p,
                _ => {}
            }
            let magnitude = p.sqrt();
            f.flux += (magnitude - prev[k]).max(0.);
            prev[k] = magnitude;
        }
        f.low = f.low.sqrt();
        f.high = f.high.sqrt();
        f.full = f.full.sqrt();
        frames.push(f);
    }
    frames
}

// Local changes in each band, not simply bass or treble level. A sustained
// bass note under a hi-hat should not fire a kick. Combined choices are OR.
fn strength(a: Frame, b: Frame, opt: &Options) -> f32 {
    if !opt.kicks && !opt.hats && !opt.peaks {
        // Below the spectral leakage floor a stationary tone's changing
        // phase can look periodic after local normalisation.
        return if b.flux > 0.08 * b.full { b.flux } else { 0. };
    }
    let mut rise = 0.0f32;
    if opt.kicks {
        rise = rise.max(b.low - a.low);
    }
    if opt.hats {
        rise = rise.max(b.high - a.high);
    }
    if opt.peaks {
        rise = rise.max(b.full - a.full);
    }
    if rise > 0.10 * b.full { rise } else { 0. }
}

// Autocorrelation of the gate-passing attacks. Prefer a period near 120 BPM
// where multiples tie. No guessed BPM or synthetic cuts on a weak pulse.
fn period(attacks: &[f32]) -> Option<usize> {
    let max_lag = 120.min(attacks.len() / 2);
    let mean = attacks.iter().sum::<f32>() / attacks.len().max(1) as f32;
    let energy: f32 = attacks.iter().map(|x| (x - mean).powi(2)).sum();
    let mut best = 0.1 * energy;
    let mut period = None;
    for lag in 30..=max_lag {
        let corr: f32 = attacks.iter().zip(attacks.iter().skip(lag)).map(|(x, y)| (x - mean) * (y - mean)).sum();
        let weighted = corr * (-0.5 * (lag as f32 / 50.).log2().powi(2)).exp();
        if weighted > best {
            period = Some(lag);
            best = weighted;
        }
    }
    period
}

pub(super) fn analyze(stereo: &[f32], rate: FrameRate, duration: Tick, opt: &Options) -> Result<(Vec<(Tick, f32)>, Option<f64>)> {
    let (samples, tail) = stereo.as_chunks::<2>();
    if !tail.is_empty()
        || samples.len() < WINDOW
        || samples.len() > (MAX_SECONDS as usize + 1) * SR
        || rate.num <= 0
        || rate.den <= 0
        || rate.frame_duration() <= Tick::ZERO
        || duration <= Tick::ZERO
        || duration > Tick::from_units(MAX_SECONDS, 1) + rate.frame_duration()
        || duration.to_units_floor(SR as i64) != samples.len() as i64
        || !(-60..=0).contains(&opt.threshold_db)
        || !(100..=2000).contains(&opt.gap_ms)
        || stereo.iter().any(|v| !v.is_finite() || v.abs() > 1024.)
    {
        return Err(err("EDIT: некорректный звук или параметры ритма"));
    }
    let frames = features(samples);
    let gate = 10f32.powf(opt.threshold_db as f32 / 20.);
    let mut attacks = vec![0.; frames.len()];
    for i in 2..frames.len() {
        let b = frames[i];
        if b.peak >= gate {
            attacks[i] = strength(frames[i - 2], b, opt).sqrt();
        }
    }
    let automatic = !opt.kicks && !opt.hats && !opt.peaks;
    let lag = period(&attacks);
    let bpm = lag.map(|p| 6000. / p as f64);
    let gap = Tick::from_units(i64::from(opt.gap_ms), 1000).max(rate.tick_of(6));
    let mut cuts = vec![(Tick::ZERO, 0.)];
    for i in 2..attacks.len().saturating_sub(1) {
        let peak = attacks[i];
        if peak <= 0. || peak < attacks[i - 1] || peak <= attacks[i + 1] {
            continue;
        }
        let local = &attacks[i.saturating_sub(25)..(i + 26).min(attacks.len())];
        let avg = local.iter().sum::<f32>() / local.len() as f32;
        if peak < 1.45 * avg {
            continue;
        }
        let score = peak / avg.max(0.001);
        let sample = i * HOP + WINDOW / 2;
        let t = rate.snap_nearest(Tick::from_units(sample as i64, SR as i64));
        if t < gap || duration - t < gap {
            continue;
        }
        if let Some(last) = cuts.last_mut() {
            let delta = t - last.0;
            if delta < gap {
                // In a tight pair keep the clearer accent, not necessarily
                // the one which happened to arrive a few frames earlier.
                if score > last.1 * 1.25 {
                    *last = (t, score);
                }
                continue;
            }
            if automatic
                && last.0 != Tick::ZERO
                && score < 3.5
                && delta < Tick::from_units(2, 1)
                && let Some(lag) = lag
            {
                let remainder = delta.to_units_floor(100).rem_euclid(lag as i64);
                if remainder.min(lag as i64 - remainder) > 10 {
                    continue;
                }
            }
        }
        cuts.push((t, score));
    }
    if cuts.len() < 2 || automatic && cuts.len() < 3 {
        return Err(err("EDIT: мало ударов. Понизь порог громкости, уменьши интервал или выбери другой ритм"));
    }
    if cuts.len() > 1200 {
        return Err(err("EDIT: больше 1200 фрагментов. Увеличь интервал между склейками"));
    }
    cuts.push((duration, 0.));
    Ok((cuts, bpm))
}

#[cfg(test)]
mod tests {
    use super::*;
    const RATE: FrameRate = FrameRate::FPS_30;
    fn drum_mix() -> Vec<f32> {
        let mut samples = vec![0.; 8 * SR * 2];
        for hit in 1..16 {
            let low = hit % 2 == 0;
            let freq = if low { 72. } else { 9000. };
            let gain = if low { 0.8 } else { 0.08 };
            for i in 0..SR / 12 {
                let t = i as f32 / SR as f32;
                let x = gain * (-t * 44.).exp() * (std::f32::consts::TAU * freq * t).sin();
                let at = hit * SR + 2 * i;
                samples[at] = if low { x } else { 0. };
                samples[at + 1] = -x;
            }
        }
        samples
    }
    #[test]
    fn separate_antiphase_kicks_and_right_channel_hats() {
        let audio = drum_mix();
        let end = RATE.tick_of(240);
        for (kicks, hats, peaks, db, expected) in [
            (true, false, false, -42, 7),
            (false, true, false, -42, 8),
            (true, true, false, -42, 15),
            (false, false, true, -42, 15),
            (false, false, true, -12, 7),
            (false, false, false, -42, 15),
        ] {
            let opt = Options { kicks, hats, peaks, threshold_db: db, gap_ms: 300, ..Options::default() };
            let (cuts, _) = analyze(&audio, RATE, end, &opt).unwrap();
            assert_eq!(cuts.len(), expected + 2, "{kicks} {hats} {peaks} {db}: {cuts:?}");
            assert_eq!(cuts[0].0, Tick::ZERO);
            assert_eq!(cuts.last().unwrap().0, end);
            for (index, (t, _)) in cuts[1..cuts.len() - 1].iter().enumerate() {
                let frame = match expected {
                    7 => (index + 1) * 30,
                    8 => index * 30 + 15,
                    _ => (index + 1) * 15,
                };
                assert!((*t - RATE.tick_of(frame as i64)).abs() <= RATE.frame_duration());
            }
        }
    }
    #[test]
    fn automatic_mode_follows_quiet_hits_but_ignores_a_stationary_tone() {
        let mut audio = vec![0.; SR * 8];
        let end = RATE.tick_of(120);
        for (i, sample) in audio.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let time = i as f32 / SR as f32;
            sample[0] = 0.6 * (std::f32::consts::TAU * 72. * time).sin();
        }
        let opt = Options::default();
        assert!(analyze(&audio, RATE, end, &opt).is_err());
        audio.fill(0.);
        for beat in 0..8 {
            let gain = if beat % 4 == 0 { 0.8 } else { 0.12 };
            for i in 0..SR / 10 {
                let t = i as f32 / SR as f32;
                audio[beat * SR + 2 * i] = gain * (-t * 45.).exp() * (std::f32::consts::TAU * (65. * t + 0.3 * (1. - (-t * 50.).exp()))).sin();
            }
        }
        let (cuts, bpm) = analyze(&audio, RATE, end, &opt).unwrap();
        assert!(bpm.is_some_and(|b| (b - 120.).abs() < 5.), "{bpm:?}");
        for hit in 1..8 {
            assert!(cuts.iter().any(|(t, _)| (*t - RATE.tick_of(hit * 15)).abs() <= RATE.frame_duration()), "{cuts:?}");
        }
    }

    #[test]
    fn frame_grid_gap_and_hostile_inputs() {
        let rate = FrameRate::FPS_29_97;
        let end = rate.tick_of(240);
        let mut audio = drum_mix();
        audio.resize(end.to_units_floor(SR as i64) as usize * 2, 0.);
        let opt = Options { kicks: true, hats: true, gap_ms: 760, ..Options::default() };
        let (cuts, _) = analyze(&audio, rate, end, &opt).unwrap();
        assert!(cuts.windows(2).all(|p| p[1].0 - p[0].0 >= Tick::from_units(760, 1000)));
        assert!(cuts.iter().all(|(t, _)| rate.snap(*t) == *t));
        assert!(analyze(&audio, rate, end, &Options { gap_ms: 0, ..opt }).is_err());
        assert!(analyze(&audio, FrameRate { num: 0, den: 0 }, end, &opt).is_err());
        assert!(analyze(&audio[1..], rate, end, &opt).is_err());
        for v in [f32::INFINITY, f32::NAN, f32::MAX] {
            audio[300] = v;
            assert!(analyze(&audio, rate, end, &opt).is_err());
        }
        audio.fill(0.);
        assert!(analyze(&audio, rate, end, &opt).is_err());
    }
}
