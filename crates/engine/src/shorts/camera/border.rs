//! Look for the four seams of a picture-in-picture insert around a detected
//! face. Work at detector resolution, including when a side is flush with
//! the screen. A face on its own is not evidence of an inset.
use std::ops::Range;

const MAX_SIDE: usize = 512;
// At most nine positions per side (including the screen edge), 6,561
// rectangles per face even on dense textures or menus.
const CANDIDATES: usize = 8;

// Prefix sums along each possible horizontal/vertical seam make the score of
// an arbitrary side independent of its length. A seam at x lies between x-1
// and x, so the resulting rectangle has an exclusive right/bottom edge.
struct Seams {
    extent: usize,
    span: usize,
    sums: Vec<f32>,
}
impl Seams {
    fn new(rgb: &[u8], width: usize, height: usize, vertical: bool) -> Self {
        let (extent, span, stride, step) = if vertical { (width, height, 3, 3 * width) } else { (height, width, 3 * width, 3) };
        let mut sums = vec![0.; extent * (span + 1)];
        // locate checked the packed frame length and the 512-pixel bound.
        // Every offset is a whole pixel within width * height.
        let mut gradient = [0.; MAX_SIDE];
        for i in 0..span {
            for (p, g) in gradient.iter_mut().enumerate().take(extent).skip(1) {
                let b = i * step + p * stride;
                let a = b - stride;
                *g = (f32::from(rgb[a].abs_diff(rgb[b])) + f32::from(rgb[a + 1].abs_diff(rgb[b + 1])) + f32::from(rgb[a + 2].abs_diff(rgb[b + 2]))) / 3.;
            }
            for p in 1..extent {
                // Texture in a game or the speaker's surroundings should
                // contribute less than an isolated edge of equal strength.
                let near = (gradient[p.saturating_sub(3)] + gradient[(p + 3).min(extent - 1)]) * 0.5;
                let edge = ((gradient[p] - 2. - near * 0.8) / (15. + near * 0.8)).clamp(0., 1.);
                let offset = p * (span + 1) + i;
                sums[offset + 1] = sums[offset] + edge;
            }
        }
        Self { extent, span, sums }
    }

    fn mean(&self, p: usize, start: usize, end: usize) -> f32 {
        if start >= end || end > self.span || p >= self.extent {
            return 0.;
        }
        let base = p * (self.span + 1);
        (self.sums[base + end] - self.sums[base + start]) / (end - start) as f32
    }

    fn candidates(&self, range: Range<usize>, across: &Range<usize>, boundary: usize) -> Vec<usize> {
        let margin = across.len() / 3;
        let mut peaks = Vec::new();
        for p in range.clone() {
            if p == self.extent || p == 0 {
                continue;
            }
            let signal =
                self.mean(p, across.start, across.end) * 0.6 + self.mean(p, across.start.saturating_sub(margin), (across.end + margin).min(self.span)) * 0.4;
            if signal > 0.08 {
                peaks.push((p, signal));
            }
        }
        peaks.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let mut result = Vec::with_capacity(CANDIDATES + 1);
        for (p, _) in peaks {
            if result.iter().all(|&q| p.abs_diff(q) >= 2) {
                result.push(p);
                if result.len() == CANDIDATES {
                    break;
                }
            }
        }
        if range.contains(&boundary) {
            result.push(boundary);
        }
        result
    }

    fn score(&self, p: usize, start: usize, end: usize) -> Option<f32> {
        if p == 0 || p == self.extent {
            return None;
        }
        // Both candidate dimensions have already passed the 12 px minimum
        // and lie within the frame. Thus extra never exceeds length.
        let length = end - start;
        let inset = length / 12;
        let middle = self.mean(p, start + inset, end - inset);
        // Long HUD lines often pass straight through a candidate corner.
        // Penalize such continuations and reward edges reaching both ends.
        let extra = (length / 4).max(5);
        let before = if start >= 4 { self.mean(p, start.saturating_sub(extra), start) } else { 0. };
        let after = if end + 4 <= self.span { self.mean(p, end, (end + extra).min(self.span)) } else { 0. };
        let left = self.mean(p, start, start + extra);
        let right = self.mean(p, end - extra, end);
        Some((middle * 0.65 + left.min(right) * 0.35 - (before.max(after) - 0.25).max(0.) * 1.15).max(0.))
    }
}

fn extent(near: f32, far: f32, limit: usize, reach: f32) -> (Range<usize>, Range<usize>) {
    // Round outwards to keep even fractional face boxes completely inside.
    let lo = (near - reach).max(0.) as usize;
    let hi = (far + reach).min(limit as f32) as usize;
    (lo..near.floor() as usize + 1, far.ceil() as usize..hi + 1)
}

/// Packed RGB and [left, top, width, height, probability] in source pixels.
/// Returns the supported inset and a geometric confidence independent of the
/// detector score so the tracker can compare alternative faces.
pub(super) fn locate(rgb: &[u8], width: usize, height: usize, face: [f32; 5]) -> Option<([f32; 4], f32)> {
    let [x, y, w, h, prob] = face;
    if !(16..=MAX_SIDE).contains(&width)
        || !(16..=MAX_SIDE).contains(&height)
        || rgb.len() != width * height * 3
        || !face.iter().all(|n| n.is_finite())
        || !(0.0..=1.0).contains(&prob)
        || w < 5.
        || h < 5.
        || x < 0.
        || y < 0.
        || x + w > width as f32
        || y + h > height as f32
    {
        return None;
    }
    let max_w = width as f32 * 0.8;
    let max_h = height as f32 * 0.8;
    if w >= max_w || h >= max_h {
        return None;
    }
    let xs = x.floor() as usize..(x + w).ceil() as usize;
    let ys = y.floor() as usize..(y + h).ceil() as usize;
    let (left, right) = extent(x, x + w, width, (h * 5.).min(max_w));
    let (top, bottom) = extent(y, y + h, height, (h * 2.9).min(max_h));
    let xscores = Seams::new(rgb, width, height, true);
    let yscores = Seams::new(rgb, width, height, false);
    let ls = xscores.candidates(left, &ys, 0);
    let rs = xscores.candidates(right, &ys, width);
    let ts = yscores.candidates(top, &xs, 0);
    let bs = yscores.candidates(bottom, &xs, height);
    let mut best = None;
    let mut highest = 0.;
    for &l in &ls {
        for &r in &rs {
            let rw = r.saturating_sub(l) as f32;
            if rw < 12. || rw > max_w || rw < w * 1.12 {
                continue;
            }
            let cx = (x + w * 0.5 - l as f32) / rw;
            for &t in &ts {
                for &b in &bs {
                    let rh = b.saturating_sub(t) as f32;
                    if rh < 12.
                        || rh > max_h
                        || !(1.18..=5.8).contains(&(rh / h))
                        || !(0.58..=2.35).contains(&(rw / rh))
                        || rw * rh > (width * height) as f32 * 0.38
                    {
                        continue;
                    }
                    let cy = (y + h * 0.5 - t as f32) / rh;
                    if !(0.18..=0.82).contains(&cx) || !(0.14..=0.83).contains(&cy) {
                        continue;
                    }
                    let scores = [xscores.score(l, t, b), xscores.score(r, t, b), yscores.score(t, l, r), yscores.score(b, l, r)];
                    let mut weakest = 1f32;
                    let mut total = 0.;
                    let mut count = 0.;
                    for value in scores.into_iter().flatten() {
                        weakest = weakest.min(value);
                        total += value;
                        count += 1.;
                    }
                    if count < 2. || weakest < 0.08 {
                        continue;
                    }
                    let strength = (total / count) * 0.72 + weakest * 0.28;
                    if strength < 0.36 {
                        continue;
                    }
                    // Use the common square, 4:3 and 16:9 shapes and the
                    // face position as tie-breakers after seam evidence.
                    let aspect = rw / rh;
                    let ratio = (aspect - 1.).abs().min((aspect - 4. / 3.).abs()).min((aspect - 16. / 9.).abs());
                    let prior = (1. - (cx - 0.5).abs() - (cy - 0.45).abs() - ratio * 0.5).clamp(0., 1.);
                    let score = strength * 0.78 + prior * 0.12 + count * 0.025;
                    if score >= 0.59 && score > highest {
                        highest = score;
                        best = Some(([l as f32, t as f32, rw, rh], score.clamp(0., 1.)));
                    }
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 160;
    const HEIGHT: usize = 90;

    fn frame(rect: [usize; 4], hud: bool) -> Vec<u8> {
        let [l, t, w, h] = rect;
        let mut pixels = Vec::new();
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let rgb = if (l..l + w).contains(&x) && (t..t + h).contains(&y) {
                    [39, 62, 70] // Deliberately subtle, without an added outline.
                } else if hud && (x % 32 == 1 || y % 24 == 2) {
                    [255; 3]
                } else {
                    [28, 35, 57]
                };
                pixels.extend_from_slice(&rgb);
            }
        }
        pixels
    }

    #[test]
    fn flush_edges_and_interior_cameras() {
        for (x, y) in [(0, 0), (0, 63), (112, 0), (112, 63), (50, 40), (0, 25), (29, 63)] {
            let rect = [x, y, 48, 27];
            let face = [x as f32 + 18.5, y as f32 + 5.2, 10.3, 13.4, 0.93];
            let (detected, score) = locate(&frame(rect, false), WIDTH, HEIGHT, face).unwrap();
            assert_eq!(detected, rect.map(|v| v as f32));
            assert!((0.59..=1.).contains(&score));
        }
    }

    #[test]
    fn small_webcam_and_continuous_hud_lines() {
        let face = [99., 49., 7., 8., 0.9];
        let rect = [94, 46, 19, 14];
        assert_eq!(locate(&frame(rect, true), WIDTH, HEIGHT, face).unwrap().0, rect.map(|v| v as f32));
        assert!(locate(&frame([0; 4], true), WIDTH, HEIGHT, face).is_none());
    }

    #[test]
    fn avoid_inventing_a_camera_from_a_face() {
        let face = [72., 28., 14., 19., 0.95];
        for rect in [[0; 4], [0, 0, 45, 33], [0, 0, WIDTH, 50], [6, 2, 145, 86]] {
            assert!(locate(&frame(rect, false), WIDTH, HEIGHT, face).is_none(), "{rect:?}");
        }
    }

    #[test]
    fn rejects_a_rectangle_cutting_off_the_detected_face() {
        let pixels = frame([31, 29, 48, 27], false);
        for face in [[30.9, 33., 24., 16., 0.9], [56., 33., 23.1, 16., 0.9]] {
            assert!(locate(&pixels, WIDTH, HEIGHT, face).is_none());
        }
    }

    #[test]
    fn malformed_detections_and_frames_do_not_panic() {
        let pixels = frame([0, 0, 48, 27], false);
        let face = [17., 6., 11., 13., 0.97];
        for i in 0..5 {
            for n in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1., f32::MAX] {
                let mut invalid = face;
                invalid[i] = n;
                assert!(locate(&pixels, WIDTH, HEIGHT, invalid).is_none());
            }
        }
        for (w, h) in [(0, 0), (usize::MAX, HEIGHT), (WIDTH, usize::MAX), (513, 90), (1, 1)] {
            assert!(locate(&pixels, w, h, face).is_none());
        }
        for n in [0, 1, WIDTH * HEIGHT, pixels.len() - 1] {
            assert!(locate(&pixels[..n], WIDTH, HEIGHT, face).is_none());
        }
    }
}
