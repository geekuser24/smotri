//! Assemble a new track from the editor's editable effects and transitions.
//! Every source range, including the handles read during a transition, stays
//! inside the selected trim. Effects are evaluated in source time.
use super::{Options, err};
use crate::Result;
use filmcraft_geom::Vec2;
use filmcraft_project::{
    ClipId, EffectInstance, Interpolation, ItemId, ParamValue, Project, TimeInterpolation, TrackItem, Transition, TransitionId, find_effect,
};
use filmcraft_time::{FrameRate, Tick};

const MAX_SHOTS: usize = 1200;

// A deterministic shuffle keeps the preview, replay and the final assembly in sync.
fn variation(seed: u32, index: usize) -> u32 {
    let a = seed.wrapping_add((index as u32).wrapping_mul(0x9e37_79b9));
    let b = (a ^ (a >> 16)).wrapping_mul(0x7feb_352d);
    let c = (b ^ (b >> 15)).wrapping_mul(0x846c_a68b);
    c ^ (c >> 16)
}

fn choices<T: Copy, const N: usize>(list: [(bool, T); N], seed: u32) -> Vec<T> {
    let mut enabled = list.into_iter().filter_map(|(on, x)| on.then_some(x)).collect::<Vec<_>>();
    if seed != 0 {
        for i in (1..enabled.len()).rev() {
            enabled.swap(i, variation(seed, i) as usize % (i + 1));
        }
    }
    enabled
}

#[derive(Clone, Copy)]
enum Accent {
    Slow,
    Fast,
    Shake,
    Flash,
    Glow,
    Zoom,
    Pan,
}

fn effect(name: &str) -> Result<EffectInstance> {
    find_effect(name).map(|d| d.instance()).ok_or_else(|| err(format!("EDIT: unavailable effect {name}")))
}

fn set(e: &mut EffectInstance, name: &str, value: ParamValue) -> Result<()> {
    e.param_mut(name).ok_or_else(|| err(format!("EDIT: missing control {name}")))?.value = value;
    Ok(())
}

fn animate(e: &mut EffectInstance, name: &str, span: (Tick, Tick), a: ParamValue, b: ParamValue) -> Result<()> {
    let p = e.param_mut(name).ok_or_else(|| err(format!("EDIT: missing control {name}")))?;
    p.put_keyframe(span.0, a);
    p.put_keyframe(span.1, b);
    if let Some(last) = p.keyframes.last_mut() {
        last.interp = Interpolation::EaseIn;
    }
    Ok(())
}

fn decorate(c: &mut TrackItem, accent: Accent, size: (u32, u32), intensity: f64, variation: u32) -> Result<()> {
    use ParamValue::Float;
    let at = c.effect_time_at(c.start);
    let span = |ms| (at, c.effect_time_at((c.start + Tick::from_units(ms, 1000)).min(c.end())));
    let e = match accent {
        Accent::Slow | Accent::Fast => return Ok(()),
        Accent::Shake => {
            // Use the ordinary Hit preset. EDIT Flash would fire flashes
            // independently of the user's Flash checkbox.
            let mut e = filmcraft_project::effect::shaker::instance(0, true, at, variation % 10_000).ok_or_else(|| err("Shaker unavailable"))?;
            set(&mut e, "strength", Float(55.0 * intensity))?;
            e
        }
        Accent::Glow => {
            let mut e = effect("wonder_glow")?;
            set(&mut e, "intensity", Float(0.))?;
            animate(&mut e, "intensity", span(280), Float(65.0 * intensity), Float(0.))?;
            e
        }
        Accent::Flash => {
            let mut e = effect("brightness_contrast")?;
            animate(&mut e, "brightness", span(125), Float(32.0 * intensity), Float(0.))?;
            e
        }
        Accent::Zoom | Accent::Pan => {
            // Transform precedes intrinsic Motion, so all its coordinates are
            // measured in source pixels even for a vertical clip on a wide canvas.
            let mut e = effect("transform")?;
            filmcraft_project::resolve_auto_points(&mut e, size, size);
            if matches!(accent, Accent::Zoom) {
                animate(&mut e, "scale_height", span(240), Float(100.0 + 13.0 * intensity), Float(100.))?;
            } else {
                let (x, y) = (f64::from(size.0) / 2., f64::from(size.1) / 2.);
                // Overscan by more than the maximum pan to keep both edges filled.
                let dx = x * 0.11 * intensity * if variation & 1 == 0 { 1. } else { -1. };
                set(&mut e, "scale_height", Float(100. + 14. * intensity))?;
                let point = |x| ParamValue::Vec2(Vec2::new(x, y));
                animate(&mut e, "position", (at, c.effect_time_at(c.end())), point(x - dx), point(x + dx))?;
            }
            e
        }
    };
    let slot = c.effects.iter().position(|f| f.def().is_some_and(|d| d.intrinsic)).unwrap_or(c.effects.len());
    c.effects.insert(slot, e);
    Ok(())
}

fn retime(c: &mut TrackItem, source: &TrackItem, accent: Option<Accent>, amount: f64, media_frame: Tick) {
    let ratio = match accent {
        Some(Accent::Slow) => 1. - 0.4 * amount,
        Some(Accent::Fast) => 1. + 0.6 * amount,
        _ => return,
    };
    c.speed = source.speed * ratio;
    // Keep an on-beat cut even when the take is too short to accelerate.
    if !c.speed.is_finite() || c.source_out() > source.source_out() || c.source_out() <= c.source_in {
        c.speed = source.speed;
    } else if c.speed < 1. && c.time_interpolation == TimeInterpolation::FrameSampling && c.source_out() + media_frame <= source.source_out() {
        c.time_interpolation = TimeInterpolation::FrameBlending;
    }
}

struct Handles {
    first: Tick,
    last: Tick,
}

/// Try the requested length, then shorten to fit both the outgoing and
/// incoming source handles. A plain cut is safer than exposing trimmed frames.
fn join(clips: [&TrackItem; 2], limits: [&Handles; 2], rate: FrameRate, name: &str, id: TransitionId, random: u32, amount: f64) -> Result<Option<Transition>> {
    let [a, b] = clips;
    let [left, right] = limits;
    let cut = rate.frame_at(b.start);
    let ms = match name {
        "cross_dissolve" => 135,
        "whip" => 90,
        _ => 115,
    };
    let half = rate.frame_at(Tick::from_units(ms, 1000)).clamp(1, 24).min((cut - rate.frame_at(a.start)) / 2).min((rate.frame_at(b.end()) - cut) / 2);
    for frames in (1..=half).rev() {
        let start = rate.tick_of(cut - frames);
        let end = rate.tick_of(cut + frames);
        if a.source_time_at(end) > left.last || b.source_time_at(start) < right.first {
            continue;
        }
        let mut e = effect(name)?;
        if name != "cross_dissolve" {
            set(&mut e, "direction", ParamValue::Choice(if random & 1 == 0 { 3 } else { 1 }))?;
            let blur = if name == "whip" { "blur" } else { "motion_blur" };
            set(&mut e, blur, ParamValue::Float(60. * amount))?;
        }
        return Ok(Some(Transition {
            id,
            effect: e,
            start,
            duration: end - start,
            from: Some(a.id),
            to: Some(b.id),
            align: Default::default(),
            reverse: false,
        }));
    }
    Ok(None)
}

// A source may include many keyframes, masks or text runs. Bound duplication of
// this payload independently of the clip-count limit without allocating JSON.
#[derive(Default)]
struct Size(usize);
impl std::io::Write for Size {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(data.len());
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn build(pr: &mut Project, id: ItemId, videos: &[TrackItem], cuts: &[(Tick, f32)], opt: &Options) -> Result<usize> {
    let seq = pr.sequence(id).ok_or_else(|| err("EDIT: missing target sequence"))?;
    seq.settings.validate().map_err(err)?;
    let rate = seq.frame_rate();
    let dest = seq.video_tracks.first().ok_or_else(|| err("EDIT: missing V1"))?;
    if !dest.items.is_empty() || !dest.transitions.is_empty() || dest.locked {
        return Err(err("EDIT: target track must be empty and unlocked"));
    }
    if videos.is_empty()
        || videos.len() > 100
        || !(10..=150).contains(&opt.intensity)
        || !(2..=MAX_SHOTS + 1).contains(&cuts.len())
        || cuts.first().is_none_or(|x| x.0 != Tick::ZERO)
        || cuts.last().is_none_or(|x| x.0 > Tick::from_units(super::MAX_SECONDS, 1) + rate.tick_of(1))
        || cuts.windows(2).any(|p| p[0].0 >= p[1].0)
        || cuts.iter().any(|(t, v)| !v.is_finite() || *t != rate.snap(*t))
        || pr.next_id > Project::MAX_NEXT_ID.saturating_sub(2 * MAX_SHOTS as u64)
    {
        return Err(err("EDIT: invalid cut list or settings"));
    }
    let mut sizes = Vec::with_capacity(videos.len());
    for src in videos {
        if src.item == id
            || src.duration < rate.tick_of(1)
            || src.duration > Tick::MAX
            || src.source_in < Tick::ZERO
            || !src.speed.is_finite()
            || src.speed <= 0.
            || src.reverse
            || src.frame_hold.is_some()
            || src.source_out() <= src.source_in
            || src.source_out() > Tick::MAX
        {
            return Err(err("EDIT: invalid video trim or speed"));
        }
        let mut size = Size::default();
        serde_json::to_writer(&mut size, src).map_err(|e| err(e.to_string()))?;
        sizes.push(size.0);
    }
    let accents = choices(
        [
            (opt.shake, Accent::Shake),
            (opt.slow, Accent::Slow),
            (opt.flash, Accent::Flash),
            (opt.pan, Accent::Pan),
            (opt.fast, Accent::Fast),
            (opt.glow, Accent::Glow),
            (opt.zoom, Accent::Zoom),
        ],
        opt.seed,
    );
    let transitions = choices([(opt.dissolve, "cross_dissolve"), (opt.whip, "whip"), (opt.push, "push")], opt.seed);
    let amount = f64::from(opt.intensity) / 100.;
    let mut track = dest.clone();
    let mut previous_handles = None;
    let mut bytes = 0usize;
    let mut next = pr.next_id;
    let mut source_index = 0usize;
    let mut which_join = 0;
    let mut next_join = 1;
    let mut uses = vec![0usize; videos.len()];
    let mut previous = None;
    for (beat, window) in cuts.windows(2).enumerate() {
        let (mut at, strength) = window[0];
        let end = window[1].0;
        while at < end {
            let index = track.items.len();
            if index >= MAX_SHOTS {
                return Err(err("EDIT: too many fragments"));
            }
            // Use every selected trim once per round, preferring a different
            // original when multiple equally used takes are available.
            let i = (0..videos.len())
                .map(|d| (source_index + d) % videos.len())
                .min_by_key(|i| (uses[*i], Some(videos[*i].item) == previous))
                .ok_or_else(|| err("EDIT: missing video"))?;
            uses[i] += 1;
            let source = &videos[i];
            bytes = bytes.saturating_add(sizes[i]);
            if bytes > 64 * 1024 * 1024 {
                return Err(err("EDIT: selected clips are too complex, reduce cut count"));
            }
            source_index = (i + 1) % videos.len();
            previous = Some(source.item);
            let mut c = source.clone();
            c.id = ClipId(next);
            next += 1;
            c.start = at;
            c.duration = rate.snap(at + source.duration).min(end) - at;
            if c.duration <= Tick::ZERO {
                return Err(err("EDIT: source is shorter than one frame"));
            }
            c.link = None;
            c.group = None;
            c.markers.clear();
            // If a beat spans several short takes, only its first shot gets
            // the accent. Avoid a second synthetic beat on a filler cut.
            let hit = at == window[0].0;
            let accent = if hit && !accents.is_empty() { Some(accents[beat % accents.len()]) } else { None };
            let media = pr.resolve_media(source.item);
            let media_rate = media.map_or_else(|| pr.sequence(source.item).map_or(rate, |q| q.frame_rate()), |(_, m, _)| m.info.frame_rate());
            let frame = media_rate.tick_of(1);
            if !media.is_some_and(|(_, m, _)| m.info.kind == filmcraft_media::MediaKind::Still) {
                retime(&mut c, source, accent, amount, frame);
            }
            // Reserve a source sample for the next-frame blend when possible.
            let spare = source.source_out() - c.source_out();
            let reserve = if c.time_interpolation != TimeInterpolation::FrameSampling && c.speed != 1. && spare >= frame { frame } else { Tick::ZERO };
            let room = spare - reserve;
            if room < Tick::ZERO {
                return Err(err("EDIT: insufficient source frames"));
            }
            let random = variation(opt.seed, index);
            let offset = room.mul_ratio(i64::from(1 + random % 3), 4);
            c.source_in += media_rate.snap(offset);
            if c.source_out() > source.source_out() || c.source_out() <= c.source_in {
                return Err(err("EDIT: source range exceeded"));
            }
            if let Some(accent) = accent {
                let size = pr.source_size(source.item).ok_or_else(|| err("EDIT: missing video dimensions"))?;
                let weight = if strength >= 2. || beat == 0 { 1. } else { 0.72 };
                decorate(&mut c, accent, size, amount * weight, random)?;
            }
            let limits = Handles { first: source.source_in, last: source.source_out() - reserve };
            if hit
                && !transitions.is_empty()
                && index >= next_join
                && let (Some(a), Some(left)) = (track.items.last(), previous_handles.as_ref())
                && let Some(tr) = join([a, &c], [left, &limits], rate, transitions[which_join % transitions.len()], TransitionId(next), random, amount)?
            {
                next += 1;
                track.transitions.push(tr);
                which_join += 1;
                next_join = index + 2;
            }
            previous_handles = Some(limits);
            at = c.end();
            track.items.push(c);
        }
    }
    track.check().map_err(err)?;
    let count = track.items.len();
    let target = pr.sequence_mut(id).and_then(|q| q.video_tracks.first_mut()).ok_or_else(|| err("EDIT: missing output track"))?;
    *target = track;
    pr.next_id = next;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;
    use std::sync::Arc;

    fn fixture() -> (Session, ItemId, Vec<TrackItem>, FrameRate) {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let q = s.active_sequence().unwrap();
        let videos = q.video_tracks[0].items[..2].to_vec();
        let settings = q.settings.clone();
        let rate = settings.frame_rate;
        let id = Arc::make_mut(&mut s.project).new_sequence("EDIT test", settings, 1, 1, None);
        (s, id, videos, rate)
    }

    fn plain() -> Options {
        Options {
            slow: false,
            fast: false,
            shake: false,
            flash: false,
            glow: false,
            zoom: false,
            pan: false,
            whip: false,
            dissolve: false,
            push: false,
            ..Options::default()
        }
    }

    #[test]
    fn each_selected_trim_is_used_before_repeating_a_source() {
        let (mut s, id, mut src, rate) = fixture();
        let other = src[1].item;
        let mut trim = src[0].clone();
        trim.source_in += rate.tick_of(2);
        trim.duration -= rate.tick_of(2);
        src.insert(1, trim);
        let cuts: Vec<_> = (0..=6).map(|i| (rate.tick_of(i * 12), 3.)).collect();
        let pr = Arc::make_mut(&mut s.project);
        assert_eq!(build(pr, id, &src, &cuts, &plain()).unwrap(), 6);
        for round in pr.sequence(id).unwrap().video_tracks[0].items.as_chunks::<3>().0 {
            assert_eq!(round.iter().filter(|c| c.item == other).count(), 1);
        }
    }

    #[test]
    fn enabled_controls_are_editable_and_disabled_controls_leave_no_trace() {
        let (s, id, src, rate) = fixture();
        let cuts: Vec<_> = (0..=14).map(|i| (rate.tick_of(i * 12), 3.)).collect();
        let assemble = |opt: &Options| {
            let mut pr = (*s.project).clone();
            assert_eq!(build(&mut pr, id, &src, &cuts, opt).unwrap(), 14);
            let q = pr.sequence(id).unwrap();
            q.check().unwrap();
            q.video_tracks[0].clone()
        };
        let empty = assemble(&plain());
        assert!(empty.transitions.is_empty());
        for (c, v) in empty.items.iter().zip(src.iter().cycle()) {
            assert_eq!(c.effects, v.effects);
            assert_eq!(c.speed, v.speed);
        }
        let all = assemble(&Options::default());
        let clips = &all.items;
        assert!(clips.iter().any(|c| c.speed < 1.));
        assert!(clips.iter().any(|c| c.speed > 1.));
        assert!(clips.iter().any(|c| c.effect("shaker").is_some()));
        assert!(clips.iter().any(|c| c.effect("wonder_glow").is_some()));
        assert!(clips.iter().any(|c| c.effect("brightness_contrast").is_some()));
        for param in ["position", "scale_height"] {
            assert!(clips.iter().any(|c| c.effect("transform").and_then(|e| e.param(param)).is_some_and(|p| p.is_animated())));
        }
        for tr in &all.transitions {
            let a = all.item(tr.from.unwrap()).unwrap();
            let b = all.item(tr.to.unwrap()).unwrap();
            let original = |c: &TrackItem| src.iter().find(|v| v.item == c.item).unwrap();
            assert!(a.source_time_at(tr.end()) <= original(a).source_out());
            assert!(b.source_time_at(tr.start) >= original(b).source_in);
        }
        let only_shake = assemble(&Options { shake: true, ..plain() });
        for c in &only_shake.items {
            assert_eq!(c.effect("shaker").unwrap().f64_at("flash", c.source_in), 0.);
            assert!(c.effect("brightness_contrast").is_none());
        }
        let shuffled = Options { seed: u32::MAX, ..Options::default() };
        let variant = assemble(&shuffled);
        assert_eq!(variant, assemble(&shuffled));
        assert_ne!(variant, all);
    }

    #[test]
    fn each_transition_renders_at_the_join_and_never_uses_missing_handles() {
        for name in ["cross_dissolve", "push", "whip"] {
            let (mut s, id, src, rate) = fixture();
            let cuts = [(Tick::ZERO, 0.), (rate.tick_of(12), 2.), (rate.tick_of(24), 0.)];
            let opt = Options { dissolve: name == "cross_dissolve", push: name == "push", whip: name == "whip", ..plain() };
            build(Arc::make_mut(&mut s.project), id, &src, &cuts, &opt).unwrap();
            s.execute("sequence.open", json!({"item":id})).unwrap();
            let tr = &s.active_sequence().unwrap().video_tracks[0].transitions;
            assert_eq!(tr.len(), 1);
            assert_eq!(tr[0].effect.effect, name);
            let center = s.render_program_at(0.0625, cuts[1].0).unwrap();
            Arc::make_mut(&mut s.project).sequence_mut(id).unwrap().video_tracks[0].transitions.clear();
            let raw = s.render_program_at(0.0625, cuts[1].0).unwrap();
            assert!(center.px.iter().zip(raw.px.iter()).any(|(a, b)| (a - b).abs() > 0.01), "{name}");
            let pr = Arc::make_mut(&mut s.project);
            pr.sequence_mut(id).unwrap().video_tracks[0].items.clear();
            let mut short = src;
            for c in &mut short {
                c.duration = rate.tick_of(12);
            }
            build(pr, id, &short, &cuts, &opt).unwrap();
            assert!(pr.sequence(id).unwrap().video_tracks[0].transitions.is_empty());
        }
    }

    #[test]
    fn bad_inputs_cannot_publish_half_a_sequence() {
        let (mut s, id, mut src, rate) = fixture();
        let initial = s.project.clone();
        let first = (Tick::ZERO, 0.);
        let end = (rate.tick_of(12), 0.);
        let pr = Arc::make_mut(&mut s.project);
        for bad in [vec![], vec![first, first], vec![end, first], vec![first, (Tick(i64::MAX), 0.)], vec![first, (end.0, f32::NAN)], vec![first; MAX_SHOTS + 2]]
        {
            assert!(build(pr, id, &src, &bad, &plain()).is_err());
        }
        assert!(build(pr, id, &[], &[first, end], &plain()).is_err());
        assert!(build(pr, id, &src, &[first, end], &Options { intensity: u32::MAX, ..plain() }).is_err());
        src[0].speed = f64::INFINITY;
        assert!(build(pr, id, &src, &[first, end], &plain()).is_err());
        assert_eq!(*pr, *initial);
    }
}
