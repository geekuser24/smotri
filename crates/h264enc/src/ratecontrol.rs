//! Frame-level rate control: constant QP, constant quality (CRF-like), 1-pass ABR with VBV, and 2-pass VBR.

use crate::nal::SliceType;

pub fn qp2qscale(qp: f64) -> f64 {
    0.85 * 2f64.powf((qp - 12.0) / 6.0)
}
pub fn qscale2qp(q: f64) -> f64 {
    12.0 + 6.0 * (q / 0.85).log2()
}

const QCOMP: f64 = 0.6;

fn type_idx(t: SliceType) -> usize {
    match t {
        SliceType::I => 0,
        SliceType::P => 1,
        SliceType::B => 2,
    }
}

/// Relative qscale factor per frame type (I frames finer, B frames coarser).
fn type_factor(t: SliceType) -> f64 {
    match t {
        SliceType::I => 1.0 / 1.4,
        SliceType::P => 1.0,
        SliceType::B => 1.3,
    }
}

/// Statistics of one frame from the first pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStat {
    pub slice_type: SliceType,
    pub qscale: f64,
    pub bits: u64,
    pub cplx: f64,
}

/// First-pass statistics, serialisable as text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PassStats {
    pub frames: Vec<FrameStat>,
    pub fps: f64,
}

impl PassStats {
    pub fn to_text(&self) -> String {
        let mut s = format!("h264enc-pass1 fps={}\n", self.fps);
        for f in &self.frames {
            let t = match f.slice_type {
                SliceType::I => 'I',
                SliceType::P => 'P',
                SliceType::B => 'B',
            };
            s.push_str(&format!("{t} {} {} {}\n", f.qscale, f.bits, f.cplx));
        }
        s
    }
    pub fn from_text(text: &str) -> Option<PassStats> {
        let mut lines = text.lines();
        let head = lines.next()?;
        let fps = head.strip_prefix("h264enc-pass1 fps=")?.trim().parse().ok()?;
        let mut frames = Vec::new();
        for l in lines {
            let mut it = l.split_whitespace();
            let t = match it.next()? {
                "I" => SliceType::I,
                "P" => SliceType::P,
                "B" => SliceType::B,
                _ => return None,
            };
            frames.push(FrameStat { slice_type: t, qscale: it.next()?.parse().ok()?, bits: it.next()?.parse().ok()?, cplx: it.next()?.parse().ok()? });
        }
        Some(PassStats { frames, fps })
    }
}

#[derive(Clone, Debug)]
pub enum RcKind {
    Qp(u8),
    Crf(f32),
    Abr { kbps: u32 },
    TwoPass { kbps: u32, plan: Vec<f64>, planned_bits: Vec<f64>, planned_total: f64, remaining_bits: Vec<f64> },
}

pub struct RateControl {
    kind: RcKind,
    fps: f64,
    /// bits ≈ coef * cplx / qscale per frame type.
    coef: [f64; 3],
    coef_n: [u32; 3],
    total_bits: f64,
    frames: u64,
    sum_s: f64,
    // VBV
    vbv_max_bits_per_frame: f64,
    vbv_size: f64,
    vbv_fill: f64,
    pub pass1: Vec<FrameStat>,
    model_done: f64,
    inflight: std::collections::VecDeque<f64>,
    last_q: f64,
    /// Virtual history for 1-pass ABR: (frame count, complexity of one virtual frame), fixed at the first frame.
    prior: Option<(f64, f64)>,
    /// Sum and count of the rate-model terms (`coef · cplx^QCOMP / type_factor`) of the coded P and B frames.
    inter_s: f64,
    inter_n: u64,
}

impl RateControl {
    pub fn new(kind: RcKind, fps: f64, vbv_maxrate_kbps: Option<u32>, vbv_buf_kbits: Option<u32>) -> Self {
        let max = vbv_maxrate_kbps.map_or(0.0, |k| k as f64 * 1000.0 / fps);
        let size = vbv_buf_kbits.map_or(0.0, |k| k as f64 * 1000.0);
        RateControl {
            kind,
            fps,
            coef: [1.6, 1.4, 1.2],
            coef_n: [0; 3],
            total_bits: 0.0,
            frames: 0,
            sum_s: 0.0,
            vbv_max_bits_per_frame: max,
            vbv_size: size,
            vbv_fill: size * 0.9,
            pass1: Vec::new(),
            model_done: 0.0,
            inflight: std::collections::VecDeque::new(),
            last_q: 0.0,
            prior: None,
            inter_s: 0.0,
            inter_n: 0,
        }
    }

    /// Plan a second pass from first-pass statistics.
    pub fn plan_two_pass(stats: &PassStats, kbps: u32) -> Result<RcKind, crate::Error> {
        let n = stats.frames.len();
        if n == 0 || !stats.fps.is_finite() || stats.fps <= 0.0 {
            return Err(crate::Error::InvalidConfig("second pass requires first-pass frames and a positive frame rate".into()));
        }
        let target = kbps as f64 * 1000.0 * n as f64 / stats.fps;
        if !target.is_finite() || target <= 0.0 {
            return Err(crate::Error::InvalidConfig("invalid second-pass bit budget".into()));
        }
        // Reuse the three output buffers for the invariant terms of the search.
        // Keep the frame type separate: folding it into the power changes rounding.
        let reserve = |size| {
            let mut buf = Vec::new();
            buf.try_reserve_exact(size).map_err(|_| crate::Error::InvalidConfig("second-pass plan is too large to allocate".into()))?;
            Ok::<Vec<f64>, crate::Error>(buf)
        };
        let mut plan = reserve(n)?;
        let mut planned_bits = reserve(n)?;
        let mut remaining_bits = reserve(n.saturating_add(1))?;
        for frame in &stats.frames {
            let weight = frame.bits as f64 * frame.qscale;
            if frame.qscale <= 0.0 || !weight.is_finite() || !frame.cplx.is_finite() || frame.cplx < 0.0 {
                return Err(crate::Error::InvalidConfig("invalid first-pass frame statistics".into()));
            }
            plan.push(weight.max(1.0).powf(1.0 - QCOMP));
            planned_bits.push(weight);
            remaining_bits.push(type_factor(frame.slice_type));
        }
        let (qmin, qmax) = (qp2qscale(0.0), qp2qscale(51.0));
        let qscale = |rf: f64, power: f64, factor: f64| (rf * power * factor).clamp(qmin, qmax);
        // bisection on log(rf)
        let (mut lo, mut hi) = (-30.0f64, 30.0f64);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if mid == lo || mid == hi {
                break;
            }
            let rf = mid.exp();
            let bits: f64 = plan.iter().zip(&remaining_bits).zip(&planned_bits).map(|((&power, &factor), &weight)| weight / qscale(rf, power, factor)).sum();
            if bits > target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let rf = (0.5 * (lo + hi)).exp();
        for ((q, bits), &factor) in plan.iter_mut().zip(&mut planned_bits).zip(&remaining_bits) {
            *q = qscale(rf, *q, factor);
            *bits /= *q;
        }
        let planned_total: f64 = planned_bits.iter().sum();
        if !planned_total.is_finite() {
            return Err(crate::Error::InvalidConfig("first-pass statistics exceed the supported bit range".into()));
        }
        // `remaining_bits[i]` is the inclusive suffix for frame `i`; retain an
        // empty suffix so callers can index it without a special case.
        let mut suffix = 0.0;
        for (remaining, &bits) in remaining_bits.iter_mut().zip(&planned_bits).rev() {
            suffix += bits;
            *remaining = suffix;
        }
        remaining_bits.push(0.0);
        Ok(RcKind::TwoPass { kbps, plan, planned_bits, planned_total, remaining_bits })
    }

    /// Choose the frame QP (fractional) for frame `index` (display order) of `t` with lookahead complexity `cplx`.
    pub fn frame_qp(&mut self, t: SliceType, cplx: f64, index_in_coding_order: usize) -> f64 {
        let ti = type_idx(t);
        let cplx = cplx.max(1.0);
        let qp = match &self.kind {
            RcKind::Qp(q) => {
                let q = *q as f64;
                return if t == SliceType::B { (q + 2.0).min(51.0) } else { q };
            }
            RcKind::Crf(c) => {
                let c = *c as f64;
                return (c + match t {
                    SliceType::I => -2.0,
                    SliceType::P => 0.0,
                    SliceType::B => 1.5,
                })
                .clamp(0.0, 51.0);
            }
            RcKind::Abr { kbps } => {
                let bpf = *kbps as f64 * 1000.0 / self.fps;
                // rate factor so that past frames at this rf would have hit the target
                let s_here = self.coef[ti] * cplx.powf(QCOMP) / type_factor(t);
                // Virtual history of one second of inter frames so the first I frame gets a realistic share of the
                // budget instead of a single frame's worth. A virtual frame costs what the P and B frames coded so far
                // cost on average; before the first of them, a P frame of 40% of the first frame's complexity under
                // the current model. Re-estimated every frame: the initial guess of `coef` can be several times off,
                // and a history frozen at that guess starves the opening second of bits.
                let fps = self.fps;
                let (pn0, c0) = *self.prior.get_or_insert_with(|| (fps.max(1.0), if t == SliceType::I { 0.4 * cplx } else { cplx }));
                let per_frame = if self.inter_n > 0 { self.inter_s / self.inter_n as f64 } else { self.coef[1] * c0.powf(QCOMP) };
                let fade = (1.0 - self.frames as f64 / pn0).max(0.0);
                let (pn, ps) = (pn0 * fade, pn0 * fade * per_frame);
                let s = self.sum_s + s_here + ps;
                let wanted = bpf * (self.frames as f64 + 1.0 + pn);
                let mut rf = s / wanted;
                let abr_buffer = bpf * self.fps.max(1.0);
                let overflow = (1.0 + (self.total_bits - bpf * self.frames as f64) / abr_buffer).clamp(0.5, 2.0);
                rf *= overflow;
                let q = rf * cplx.powf(1.0 - QCOMP) * type_factor(t);
                qscale2qp(q)
            }
            RcKind::TwoPass { kbps, plan, planned_bits, planned_total, remaining_bits } => {
                // Closed-loop second pass: `m` measures how far real frame sizes deviate from the first-pass model
                // (bits ∝ 1/qscale) at the qscales actually used; the remaining plan is rescaled so its predicted
                // size fits the remaining budget.
                let i = index_in_coding_order.min(plan.len().saturating_sub(1));
                let bpf = *kbps as f64 * 1000.0 / self.fps;
                let target_total = *planned_total;
                let smooth = 0.5 * bpf * self.fps.max(1.0);
                let m = ((self.total_bits + smooth) / (self.model_done + smooth)).clamp(0.3, 3.0);
                let inflight: f64 = self.inflight.iter().sum();
                let remaining_plan = remaining_bits[i];
                let remaining_budget = (target_total - self.total_bits - m * inflight).max(0.05 * remaining_plan.max(1.0));
                let f = if remaining_budget > 0.0 { (m * remaining_plan / remaining_budget).clamp(0.25, 4.0) } else { 1.0 };
                let q = plan[i] * f;
                self.inflight.push_back(planned_bits[i] * plan[i] / q);
                qscale2qp(q)
            }
        };
        let mut qp = qp.clamp(1.0, 51.0);
        // VBV: make sure the predicted frame size fits in the buffer.
        if self.vbv_size > 0.0 {
            let fill = self.vbv_fill;
            for _ in 0..60 {
                let pred = self.coef[ti] * cplx / qp2qscale(qp);
                if pred <= fill * 0.8 || qp >= 51.0 {
                    break;
                }
                qp += 0.5;
            }
        }
        self.last_q = qp;
        qp
    }

    /// Update after coding a frame with actual `bits`.
    pub fn update(&mut self, t: SliceType, qp: f64, cplx: f64, bits: u64) {
        let ti = type_idx(t);
        let cplx = cplx.max(1.0);
        let q = qp2qscale(qp);
        let c = bits as f64 * q / cplx;
        let n = self.coef_n[ti];
        let w = if n == 0 { 1.0 } else { 0.35f64.max(1.0 / (n + 1) as f64) };
        self.coef[ti] = self.coef[ti] * (1.0 - w) + c * w;
        self.coef_n[ti] += 1;
        // If a type has never been observed, keep it proportional to observed ones.
        for k in 0..3 {
            if self.coef_n[k] == 0 {
                self.coef[k] = self.coef[ti] * [1.2, 1.0, 0.85][k] / [1.2, 1.0, 0.85][ti];
            }
        }
        let s_frame = self.coef[ti] * cplx.powf(QCOMP) / type_factor(t);
        self.sum_s += s_frame;
        if t != SliceType::I {
            self.inter_s += s_frame;
            self.inter_n += 1;
        }
        self.total_bits += bits as f64;
        if let Some(p) = self.inflight.pop_front() {
            self.model_done += p;
        }
        self.frames += 1;
        if self.vbv_size > 0.0 {
            self.vbv_fill = (self.vbv_fill - bits as f64 + self.vbv_max_bits_per_frame).min(self.vbv_size);
            if self.vbv_fill < 0.0 {
                self.vbv_fill = 0.0;
            }
        }
    }

    pub fn record_pass1(&mut self, t: SliceType, qp: f64, cplx: f64, bits: u64) {
        self.pass1.push(FrameStat { slice_type: t, qscale: qp2qscale(qp), bits, cplx });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_pass_rejects_empty_or_invalid_statistics_before_coding() {
        use crate::{Encoder, EncoderConfig, Error, Pass, YuvFrame};

        let frame = FrameStat { slice_type: SliceType::I, qscale: 1.0, bits: 100, cplx: 2.0 };
        for rate in [crate::RateControl::Cbr { kbps: 100 }, crate::RateControl::Vbr { target_kbps: 100, max_kbps: 200 }] {
            for stats in [
                PassStats { frames: vec![], fps: 24.0 },
                PassStats { frames: vec![frame], fps: 0.0 },
                PassStats { frames: vec![frame], fps: f64::NAN },
                PassStats { frames: vec![frame], fps: f64::INFINITY },
                PassStats { frames: vec![FrameStat { qscale: f64::MAX, ..frame }], fps: 24.0 },
                PassStats { frames: vec![FrameStat { qscale: -1.0, ..frame }], fps: 24.0 },
                PassStats { frames: vec![FrameStat { cplx: f64::NAN, ..frame }], fps: 24.0 },
            ] {
                let mut cfg = EncoderConfig::new(16, 16, 24, 1);
                cfg.rate = rate;
                cfg.pass = Pass::Second(stats);
                let result = Encoder::new(cfg).and_then(|mut enc| {
                    // An empty plan used to panic while choosing the very first QP.
                    enc.try_encode(&YuvFrame { y: &[16; 256], u: &[128; 64], v: &[128; 64], y_stride: 16, uv_stride: 8 }, 0)
                });
                assert!(matches!(result, Err(Error::InvalidConfig(_))));
            }
        }
    }

    #[test]
    fn two_pass_matches_full_bisection_exactly() {
        let frames: Vec<_> = (0..256)
            .map(|i| FrameStat {
                slice_type: [SliceType::I, SliceType::P, SliceType::B][i % 3],
                qscale: qp2qscale((i % 52) as f64),
                bits: if i == 0 { 0 } else { (i * 13_991 % 100_000) as u64 },
                cplx: i as f64,
            })
            .collect();
        let single = FrameStat { slice_type: SliceType::B, qscale: 1.0, bits: u64::MAX, cplx: 1.0 };
        for frames in [frames, vec![single], vec![FrameStat { bits: 0, ..single }]] {
            let stats = PassStats { frames, fps: 30_000.0 / 1001.0 };
            for kbps in [1, 200, 1_000, 10_000, u32::MAX] {
                // Reference the original calculation, including both QP clamps and the order of summation.
                let target = kbps as f64 * 1000.0 * stats.frames.len() as f64 / stats.fps;
                let q = |rf: f64, f: &FrameStat| {
                    let c = (f.bits as f64 * f.qscale).max(1.0);
                    (rf * c.powf(1.0 - QCOMP) * type_factor(f.slice_type)).clamp(qp2qscale(0.0), qp2qscale(51.0))
                };
                let (mut lo, mut hi) = (-30.0f64, 30.0f64);
                for _ in 0..100 {
                    let mid = 0.5 * (lo + hi);
                    let bits: f64 = stats.frames.iter().map(|f| f.bits as f64 * f.qscale / q(mid.exp(), f)).sum();
                    if bits > target {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let rf = (0.5 * (lo + hi)).exp();
                let RcKind::TwoPass { plan, planned_bits, planned_total, remaining_bits, .. } = RateControl::plan_two_pass(&stats, kbps).unwrap() else {
                    panic!("expected second-pass plan");
                };
                assert_eq!(plan, stats.frames.iter().map(|f| q(rf, f)).collect::<Vec<_>>());
                assert_eq!(planned_bits, stats.frames.iter().map(|f| f.bits as f64 * f.qscale / q(rf, f)).collect::<Vec<_>>());
                assert_eq!(planned_total, planned_bits.iter().sum::<f64>());
                assert_eq!(remaining_bits.len(), planned_bits.len() + 1);
                assert_eq!(remaining_bits[planned_bits.len()], 0.0);
                for i in 0..planned_bits.len() {
                    assert_eq!(remaining_bits[i], remaining_bits[i + 1] + planned_bits[i]);
                }
                let mut rc = RateControl::new(RateControl::plan_two_pass(&stats, kbps).unwrap(), stats.fps, None, None);
                assert!(rc.frame_qp(SliceType::I, 2.0, 0).is_finite());
            }
        }
    }

    #[test]
    fn two_pass_plan_caches_total_and_inclusive_suffixes() {
        let stats = PassStats {
            fps: 24.0,
            frames: vec![
                FrameStat { slice_type: SliceType::I, qscale: 1.0, bits: 2_000, cplx: 20.0 },
                FrameStat { slice_type: SliceType::P, qscale: 1.5, bits: 1_000, cplx: 10.0 },
                FrameStat { slice_type: SliceType::B, qscale: 2.0, bits: 500, cplx: 5.0 },
            ],
        };

        let Ok(RcKind::TwoPass { planned_bits, planned_total, remaining_bits, .. }) = RateControl::plan_two_pass(&stats, 1_000) else {
            panic!("two-pass planning must return a two-pass rate-control plan");
        };

        assert_eq!(remaining_bits.len(), planned_bits.len() + 1);
        assert!((planned_total - planned_bits.iter().sum::<f64>()).abs() < f64::EPSILON);
        for i in 0..planned_bits.len() {
            assert!((remaining_bits[i] - planned_bits[i..].iter().sum::<f64>()).abs() < f64::EPSILON);
        }
        assert_eq!(remaining_bits[planned_bits.len()], 0.0);
    }
}
