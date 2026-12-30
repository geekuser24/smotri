//! Optional, bounded, offline analysis of the *composited* image. Store only
//! geometry in source time. Recutting or reordering a story can reuse it,
//! and playing a short never runs the detector again.
use super::{EngineError, ItemId, Proposal, Result, Tick, analysis::check, err, valid_camera};
use crate::media_pool::PoolProvider;
use filmcraft_export::Progress;
use serde::Serialize;
use std::{collections::BTreeSet, sync::atomic::Ordering};
mod border;
mod yunet;

type Rect = [u32; 4];

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Point {
    pub at_ms: i64,
    pub rect: Rect,
    /// Full precision UV crop. Integer percentages are for manual controls only.
    pub bounds: [f32; 4],
    /// Relative horizontal position inside the inset. A narrow portrait crop
    /// should contain the speaker even if they sit off centre.
    pub focus: u32,
}

#[derive(Clone, Default)]
pub(super) struct Track(Vec<Point>);

fn distance(a: Rect, b: Rect) -> u32 {
    a.into_iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap_or_default()
}

impl Track {
    pub fn section(&self, start: i64, end: i64) -> Vec<Point> {
        let mut keys: Vec<Point> = Vec::new();
        let in_range = self.0.iter().filter(|p| (start..end).contains(&p.at_ms));
        let mut prev: Option<Point> = None;
        let mut iter = in_range.copied().peekable();
        while let Some(mut point) = iter.next() {
            // Ignore an isolated jump to a different face between two
            // observations of the same inset. Don't chase seam noise either.
            if let Some(previous) = prev {
                let last = previous.rect;
                if distance(last, point.rect) > 3 && iter.peek().is_some_and(|p| distance(last, p.rect) <= 2) {
                    continue;
                }
                if distance(last, point.rect) <= 2 {
                    point.rect = last;
                    point.bounds = previous.bounds;
                }
            }
            if keys.last().is_some_and(|p| p.rect == point.rect && p.focus.abs_diff(point.focus) < 8) {
                continue;
            }
            prev = Some(point);
            keys.push(point);
        }
        keys
    }
}

fn detect(rgb: &[u8], width: usize, height: usize, at_ms: i64, prior: Option<Rect>) -> Result<Option<Point>> {
    if width < 16 || height < 16 {
        return Ok(None);
    }
    let faces = yunet::detect(rgb, width, height).map_err(err)?;
    let mut best = None;
    let mut high = 0.;
    for face in faces.into_iter().take(6) {
        let Some(([x, y, w, h], confidence)) = border::locate(rgb, width, height, face) else { continue };
        let pct = |v: f32, span: f32| ((100. * v / span).round().clamp(0., 100.)) as u32;
        let left = pct(x, width as f32);
        let top = pct(y, height as f32);
        let rect = [left, top, pct(x + w, width as f32).saturating_sub(left), pct(y + h, height as f32).saturating_sub(top)];
        if !valid_camera(rect) || w < 20. || h < 20. {
            continue;
        }
        let stable = prior.is_some_and(|r| distance(r, rect) <= 3);
        let score = confidence * 0.7 + face[4] * 0.3 + if stable { 0.15 } else { 0. };
        if score > high {
            high = score;
            // Stay one detector pixel inside the edge. Rounding to 1% at
            // 1080p can otherwise reveal a stripe of the game in the inset.
            let (fw, fh) = (width as f32, height as f32);
            let bounds = [(x + 1.) / fw, (y + 1.) / fh, (w - 2.) / fw, (h - 2.) / fh];
            let focus = pct(face[0] + face[2] * 0.5 - x - 1., w - 2.);
            let focus = if focus.abs_diff(50) <= 4 { 50 } else { focus };
            best = Some(Point { at_ms, rect, bounds, focus });
        }
    }
    Ok(best)
}

// One sample per part plus a shared budget for long or overlapping stories.
// Real proposal limits: 12 stories, at most six parts and 90 seconds each.
fn schedule(rows: &[Proposal]) -> BTreeSet<i64> {
    let total = rows.iter().flat_map(|p| &p.parts).fold(0i64, |sum, p| sum.saturating_add(p.end_ms.saturating_sub(p.start_ms).max(0)));
    let step = (total / 120).max(1250);
    let mut times = BTreeSet::new();
    for p in rows.iter().flat_map(|p| &p.parts) {
        let duration = p.end_ms.saturating_sub(p.start_ms);
        if p.start_ms < 0 || duration <= 0 {
            continue;
        }
        let n = (duration.saturating_add(step - 1) / step).clamp(1, 73);
        for i in 0..n {
            if times.len() >= 200 {
                return times;
            }
            times.insert(p.start_ms.saturating_add(duration.saturating_mul(2 * i + 1) / (2 * n)));
        }
    }
    times
}

/// Use actual sequence frame starts. Seeking in continuous milliseconds and
/// flooring the result can switch a frame early on mixed-fps timelines.
fn first_new_frame(
    rate: filmcraft_time::FrameRate,
    old_ms: i64,
    new_ms: i64,
    extra: &mut u32,
    mut is_new: impl FnMut(Tick) -> Result<Option<bool>>,
) -> Result<i64> {
    let frame = |ms| rate.frame_at(Tick::from_units(ms, 1000));
    let (mut lo, mut hi) = (frame(old_ms), frame(new_ms));
    for _ in 0..12 {
        if *extra == 0 || hi.saturating_sub(lo) <= 1 {
            break;
        }
        *extra -= 1;
        let mid = lo.midpoint(hi);
        match is_new(rate.tick_of(mid))? {
            Some(true) => hi = mid,
            Some(false) => lo = mid,
            None => break,
        }
    }
    Ok(rate.tick_of(hi).to_units_floor(1000).max(old_ms.saturating_add(1)).min(new_ms))
}

pub(super) fn scan(provider: &PoolProvider, source: ItemId, rows: &[Proposal], progress: &Progress) -> Result<Track> {
    let q = provider.project.sequence(source).ok_or(EngineError::NoSequence)?;
    let scale = (448. / q.settings.width.max(q.settings.height).max(1) as f32).min(1.);
    let opts = filmcraft_render::RenderOptions { scale, ..Default::default() };
    let read = |at, ms, prior| {
        check(progress)?;
        let frame = filmcraft_render::render_sequence(&provider.project, source, at, opts, provider);
        if frame.w > 512 || frame.h > 512 || frame.px.len() != frame.w * frame.h * 4 {
            return Err(err("Invalid camera analysis frame"));
        }
        let mut rgba = vec![0; frame.px.len()];
        filmcraft_frame::linear_premul_to_srgb8(&frame.px, &mut rgba);
        let mut rgb = Vec::with_capacity(frame.w * frame.h * 3);
        for &[r, g, b, _] in rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[r, g, b]);
        }
        detect(&rgb, frame.w, frame.h, ms, prior)
    };
    let times = schedule(rows);
    let total = times.len().max(1) as u64;
    let mut hits: Vec<Point> = Vec::new();
    let mut extra = 64;
    for (i, ms) in times.into_iter().enumerate() {
        progress.done.store(87 + i as u64 * 12 / total, Ordering::Relaxed);
        let previous = hits.last().copied().filter(|p| ms.saturating_sub(p.at_ms) <= 12000);
        let at = q.frame_rate().snap(Tick::from_units(ms, 1000));
        let Some(point) = read(at, ms, previous.map(|p| p.rect))? else {
            continue;
        };
        // Refine a switch only within an analysed section. In particular,
        // never decode the minutes between two unrelated ranked moments.
        if let Some(old) = previous.filter(|p| distance(p.rect, point.rect) > 3)
            && rows.iter().flat_map(|p| &p.parts).any(|p| p.start_ms <= old.at_ms && p.end_ms > ms)
        {
            let switch = first_new_frame(q.frame_rate(), old.at_ms, ms, &mut extra, |at| {
                Ok(read(at, at.to_units_floor(1000), Some(old.rect))?.map(|probe| distance(probe.rect, old.rect) > distance(probe.rect, point.rect)))
            })?;
            if switch < ms {
                hits.push(Point { at_ms: switch, ..point });
            }
        }
        hits.push(point);
    }
    if !provider.offline_used().is_empty() {
        return Err(err("Restore offline media before analysis"));
    }
    Ok(Track(hits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shorts::Part;
    fn point(t: i64, x: u32) -> Point {
        Point { at_ms: t, rect: [x, 3, 25, 30], bounds: [x as f32 / 100., 0.03, 0.25, 0.30], focus: 50 }
    }
    #[test]
    fn webcam_cut_uses_the_first_visible_sequence_frame() {
        let rate = filmcraft_time::FrameRate::new(24000, 1001);
        let mut budget = 64;
        let switch = first_new_frame(rate, 3400, 4600, &mut budget, |t| Ok(Some(t >= Tick::from_units(4, 1)))).unwrap();
        assert_eq!(switch, 4004);
        assert!(budget > 50);
        assert_eq!(rate.snap_nearest(Tick::from_units(switch, 1000)), rate.tick_of(96));
    }

    #[test]
    fn ignores_jitter_and_stray_faces_but_keeps_switches() {
        let track = Track(vec![point(10, 1), point(20, 2), point(30, 71), point(40, 1), point(50, 72), point(60, 73)]);
        let keys = track.section(10, 70);
        assert_eq!(keys.iter().map(|p| p.at_ms).collect::<Vec<_>>(), [10, 50]);
        assert!(track.section(61, 99).is_empty());
        assert_eq!(track.section(60, 70)[0].rect[0], 73);
    }
    #[test]
    fn only_camera_moves_and_custom_crop_takes_priority() {
        use crate::shorts::{lock, tests::fixture};
        use filmcraft_project::Interpolation;
        use serde_json::json;
        for layout in ["cameraTop", "cameraBottom", "pip", "reaction"] {
            let mut s = fixture();
            let original = s.project.clone();
            let r = s.shorts.as_ref().unwrap();
            let manual = [30, 5, 28, 30];
            lock(&r.result).as_mut().unwrap().proposals[0].parts = vec![Part { start_ms: 1000, end_ms: 3000, camera_rect: None }];
            *lock(&r.camera) = Track(vec![point(1200, 1), point(2000, 71)]);
            let opts = json!({"selected":[0],"options":{"layout":layout}});
            let layer = usize::from(layout != "reaction");
            let run = |s: &mut crate::Session, params| {
                let result = s.execute("shorts.create", params).unwrap();
                let q = s.project.sequence(ItemId(result["sequences"][0].as_u64().unwrap())).unwrap();
                q.check().unwrap();
                assert_eq!(q.audio_tracks[0].items.len(), 1);
                assert_eq!(q.video_tracks[layer].items.len(), 1);
                assert_eq!(q.audio_tracks[0].items[0].duration, q.duration());
                if layer == 1 {
                    assert!(q.video_tracks[0].items[0].effect("motion").unwrap().param("anchor").unwrap().keyframes.is_empty());
                }
                let cam = &q.video_tracks[layer].items[0];
                let param = cam.effect("motion").unwrap().param("anchor").unwrap().clone();
                assert_eq!(cam.effect("crop").unwrap().param("left").unwrap().keyframes.len(), param.keyframes.len());
                s.execute("edit.undo", json!({})).unwrap();
                assert_eq!(original, s.project);
                param
            };
            let animated = run(&mut s, opts.clone());
            assert_eq!(animated.keyframes.len(), 2);
            assert_eq!(animated.keyframes[0].time, Tick::ZERO);
            let switch = animated.keyframes[1].time;
            assert!((switch - Tick::from_units(1000, 1000)).abs() <= Tick::from_units(75, 1000));
            assert_eq!(animated.keyframes[0].interp, Interpolation::Hold);
            assert_ne!(animated.value_at(switch - Tick(1)), animated.value_at(switch));
            let mut disabled = opts.clone();
            disabled["options"]["autoCamera"] = json!(false);
            assert!(run(&mut s, disabled).keyframes.is_empty());
            s.execute("shorts.frame", json!({"index":0,"part":0,"cameraRect":manual})).unwrap();
            assert!(run(&mut s, opts.clone()).keyframes.is_empty());
            s.execute("shorts.frame", json!({"index":0,"part":0,"cameraRect":null})).unwrap();
            assert_eq!(run(&mut s, opts), animated);
        }
    }

    #[test]
    fn budget_and_part_boundaries() {
        let mut rows = Vec::new();
        for story in 0..12 {
            let start_ms = story * 200000;
            let parts = (0..6).map(|i| Part { start_ms: start_ms + i * 15000, end_ms: start_ms + (i + 1) * 15000, camera_rect: None }).collect();
            rows.push(Proposal { start_ms, end_ms: start_ms + 90000, score: 72, title: "A".into(), reason: "".into(), parts });
        }
        let times = schedule(&rows);
        assert!(times.len() <= 200);
        assert!(rows.iter().flat_map(|p| &p.parts).all(|p| times.range(p.start_ms..p.end_ms).next().is_some()));
        assert!(times.iter().all(|t| t % 200000 < 90000));
    }
}
