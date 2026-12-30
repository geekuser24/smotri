//! Assemble editable shorts from a reviewed analysis. All layers reference the untouched
//! source sequence, with one continuous audio mix per selected section.
use super::*;
use filmcraft_geom::Vec2;
use filmcraft_project::{EffectInstance, SequenceSettings, TrackItem};
use filmcraft_time::FrameRate;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub format: String,
    /// Legacy single layout, used whenever layouts is empty.
    pub layout: String,
    pub layouts: Vec<String>,
    pub camera_percent: u32,
    pub auto_camera: bool,
    /// Left, top, width, height as percentages of the source frame.
    pub camera_rect: [u32; 4],
    pub game_x: u32,
    pub captions: bool,
    pub caption_preset: String,
    pub font: String,
    pub position: String,
    /// Signed offset from the caption anchor in output pixels. Positive moves down.
    pub caption_offset_y: i32,
    pub animation: String,
    pub color: [u8; 3],
    pub accent: [u8; 3],
    pub size: u32,
    pub outline: u32,
    pub words: u32,
    pub versions: u32,
    pub vary_color: bool,
    pub vary_captions: bool,
    pub vary_speed: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            format: "9:16".into(),
            layout: "auto".into(),
            layouts: Vec::new(),
            camera_percent: 30,
            auto_camera: true,
            camera_rect: [0, 0, 28, 28],
            game_x: 50,
            captions: true,
            caption_preset: "bold".into(),
            font: "Inter".into(),
            position: "bottom".into(),
            caption_offset_y: 0,
            animation: "none".into(),
            color: [255; 3],
            accent: [255, 226, 90],
            size: 52,
            outline: 4,
            words: 3,
            versions: 1,
            vary_color: true,
            vary_captions: true,
            vary_speed: false,
        }
    }
}

impl Options {
    fn frame_size(&self) -> Result<(u32, u32)> {
        match self.format.as_str() {
            "9:16" => Ok((1080, 1920)),
            "1:1" => Ok((1080, 1080)),
            "4:5" => Ok((1080, 1350)),
            "16:9" => Ok((1920, 1080)),
            _ => Err(err("Invalid frame format")),
        }
    }

    fn modes(&self) -> &[String] {
        if self.layouts.is_empty() { std::slice::from_ref(&self.layout) } else { &self.layouts }
    }

    /// Maximum absolute caption offset in pixels for the selected output format.
    pub fn caption_offset_limit(&self) -> i32 {
        self.frame_size().map_or(0, |(_, height)| height as i32)
    }

    pub fn validate(&self) -> Result<()> {
        let (_, height) = self.frame_size()?;
        if self.caption_offset_y.unsigned_abs() > height {
            return Err(err("Caption offset cannot exceed the frame height"));
        }
        if !(1..=5).contains(&self.versions) {
            return Err(err("Select 1–5 versions per layout"));
        }
        let mut seen = BTreeSet::new();
        if self.layouts.len() > 3
            || self
                .modes()
                .iter()
                .any(|m| !matches!(m.as_str(), "fill" | "background" | "split" | "auto" | "cameraTop" | "cameraBottom" | "pip" | "reaction") || !seen.insert(m))
        {
            return Err(err("Select up to three distinct layouts"));
        }
        if !valid_camera(self.camera_rect) {
            return Err(err("Keep a non-empty webcam rectangle inside the source frame"));
        }
        if !(15..=60).contains(&self.camera_percent) || self.game_x > 100 {
            return Err(err("Webcam share must be 15–60% and game centre 0–100%"));
        }
        if self.font.trim().is_empty()
            || self.font.len() > 128
            || self.font.chars().any(char::is_control)
            || !matches!(self.caption_preset.as_str(), "bold" | "minimal" | "boxed" | "accent")
            || !matches!(self.position.as_str(), "top" | "center" | "bottom")
            || !matches!(self.animation.as_str(), "none" | "pop" | "fade")
        {
            return Err(err("Invalid font, caption preset, position or animation"));
        }
        if !(1..=4).contains(&self.words) || !(16..=140).contains(&self.size) || self.outline > 16 {
            return Err(err("Choose 1–4 words, size 16–140 and outline 0–16"));
        }
        Ok(())
    }
}

fn fx(id: &str) -> Result<EffectInstance> {
    find_effect(id).map(|d| d.instance()).ok_or_else(|| err(format!("Effect unavailable: {id}")))
}

fn set(e: &mut EffectInstance, k: &str, v: ParamValue) -> Result<()> {
    let p = e.params.get_mut(k).ok_or_else(|| err(format!("Missing {k} on {}", e.effect)))?;
    p.value = v;
    p.keyframes.clear();
    Ok(())
}

#[derive(Clone, Copy)]
struct Panel {
    center: Vec2,
    width: f64,
    height: f64,
}

impl Panel {
    fn new(left: f64, top: f64, width: f64, height: f64) -> Self {
        Self { center: Vec2::new(left + width / 2., top + height / 2.), width, height }
    }
}

/// Motion anchors use storage pixels. Fit in square display pixels first, then convert
/// the chosen centre back to storage pixels. Crop is evaluated *before* Motion.
#[derive(Clone, Copy)]
struct Framing {
    source: Panel,
    camera: Panel,
    focus: f64,
    frame: Panel,
    par: f64,
    share: f64,
    game_x: f64,
}

impl Framing {
    fn new(src: &SequenceSettings, o: &Options) -> Result<Self> {
        src.validate().map_err(err)?;
        let par = filmcraft_project::par_ratio(src.par);
        let (sw, sh) = (f64::from(src.width) * par, f64::from(src.height));
        let [x, y, w, h] = o.camera_rect.map(|v| f64::from(v) / 100.);
        let (fw, fh) = o.frame_size()?;
        Ok(Self {
            source: Panel::new(0., 0., sw, sh),
            camera: Panel::new(x * sw, y * sh, w * sw, h * sh),
            focus: 0.5,
            frame: Panel::new(0., 0., f64::from(fw), f64::from(fh)),
            par,
            share: f64::from(o.camera_percent) / 100.,
            game_x: f64::from(o.game_x) * sw / 100.,
        })
    }

    fn with_camera(mut self, [x, y, w, h]: [f64; 4]) -> Self {
        let src = self.source;
        self.camera = Panel::new(x * src.width, y * src.height, w * src.width, h * src.height);
        self
    }

    fn motion(&self, c: &mut TrackItem, from: Panel, to: Panel, scale: f64, focus: f64, crop: bool) -> Result<()> {
        if !scale.is_finite() || scale <= 0. || scale > 100. {
            return Err(err("Source region too small for Motion. Enlarge the webcam rectangle or choose a wider shot."));
        }
        let half = Vec2::new(to.width / (2. * scale), to.height / (2. * scale));
        let dx = (from.width / 2. - half.x).max(0.);
        let x = focus.clamp(from.center.x - dx, from.center.x + dx);
        let y = from.center.y;
        let m = c.effect_mut("motion").ok_or_else(|| err("Motion unavailable"))?;
        set(m, "nested_captions", ParamValue::Bool(false))?;
        set(m, "scale", ParamValue::Float(100. * scale))?;
        set(m, "anchor", ParamValue::Vec2(Vec2::new(x / self.par, y)))?;
        set(m, "position", ParamValue::Vec2(to.center))?;
        if crop {
            let mut effect = fx("crop")?;
            for (key, fraction) in [
                ("left", (x - half.x) / self.source.width),
                ("right", 1. - (x + half.x) / self.source.width),
                ("top", (y - half.y) / self.source.height),
                ("bottom", 1. - (y + half.y) / self.source.height),
            ] {
                set(&mut effect, key, ParamValue::Float(fraction.clamp(0., 1.) * 100.))?;
            }
            c.effects.push(effect);
        }
        Ok(())
    }

    fn place(&self, c: &mut TrackItem, mode: &str, layer: usize, o: &Options) -> Result<()> {
        let (w, h) = (self.frame.width, self.frame.height);
        let (sw, sh) = (self.source.width, self.source.height);
        let cam = self.camera;
        let cam_h = (h * self.share).round();
        let top = mode == "cameraTop";
        match mode {
            "cameraTop" | "cameraBottom" | "pip" | "reaction" if layer == 1 || mode == "reaction" => {
                let target = match mode {
                    "reaction" => self.frame,
                    "pip" => {
                        let scale = (w * self.share / cam.width).min(0.4 * h / cam.height);
                        Panel::new(w * 0.04, h * 0.04, cam.width * scale, cam.height * scale)
                    }
                    _ => Panel::new(0., if top { 0. } else { h - cam_h }, w, cam_h),
                };
                self.motion(c, cam, target, (target.width / cam.width).max(target.height / cam.height), cam.center.x + (self.focus - 0.5) * cam.width, true)?;
            }
            "cameraTop" | "cameraBottom" => {
                let game = Panel::new(0., if top { cam_h } else { 0. }, w, h - cam_h);
                self.motion(c, self.source, game, (w / sw).max(game.height / sh), self.game_x, true)?;
            }
            "background" => {
                let scale = if layer == 0 { (w / sw).max(h / sh) } else { (w / sw).min(h / sh) };
                self.motion(c, self.source, self.frame, scale, self.source.center.x, false)?;
                if layer == 0 {
                    let mut blur = fx("gaussian_blur")?;
                    set(&mut blur, "blurriness", ParamValue::Float(45.))?;
                    c.effects.push(blur);
                }
            }
            "split" => {
                let target = Panel::new(0., if layer == 0 { 0. } else { h / 2. }, w, h / 2.);
                let scale = (w / sw).max(target.height / sh) * if layer == 0 { 1. } else { 1.45 };
                self.motion(c, self.source, target, scale, self.game_x, true)?;
            }
            "fill" | "pip" => {
                self.motion(c, self.source, self.frame, (w / sw).max(h / sh), self.game_x, false)?;
                if mode == "fill" && o.game_x == 50 {
                    let mut reframe = fx("auto_reframe")?;
                    let aspect = match o.format.as_str() {
                        "9:16" => 1,
                        "1:1" => 2,
                        "4:5" => 3,
                        _ => 4,
                    };
                    set(&mut reframe, "aspect", ParamValue::Choice(aspect))?;
                    c.effects.push(reframe);
                }
            }
            _ => return Err(err("Unknown short layout")),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Cut {
    camera_rect: Option<[u32; 4]>,
    requested: TimeRange,
    source_in: Tick,
    output: TimeRange,
    speed_percent: i64,
}

impl Cut {
    fn source_at(self, local: Tick) -> Tick {
        self.source_in + local.mul_ratio(self.speed_percent, 100)
    }
    fn local_at(self, source: Tick) -> Tick {
        (source - self.source_in).mul_ratio(100, self.speed_percent).clamp(Tick::ZERO, self.output.duration)
    }
}

/// Expand the requested intervals to frame boundaries. When that rounding alone
/// crosses the duration cap, take the extra frames from the most padded cuts.
fn timeline(parts: &[Part], rate: FrameRate, source_end: Tick, max_seconds: u32, speed_percent: i64) -> Result<Vec<Cut>> {
    let mut cuts = Vec::new();
    let mut frames = 0i64;
    let limit = rate.frame_at(Tick::from_units(i64::from(max_seconds), 1));
    for part in parts {
        let requested = TimeRange::from_bounds(Tick::from_units(part.start_ms, 1000), Tick::from_units(part.end_ms, 1000));
        // Adjacent parts may share a source frame. Agree on a single boundary even
        // when they are played in reverse editorial order, so no audio gets repeated.
        let before = parts.iter().map(|p| p.end_ms).filter(|end| *end <= part.start_ms).max();
        let after = parts.iter().map(|p| p.start_ms).filter(|start| *start >= part.end_ms).min();
        let midpoint = |boundary: Tick, ms: i64| rate.snap_nearest((boundary + Tick::from_units(ms, 1000)).mul_ratio(1, 2));
        let low = before.map_or(Tick::ZERO, |ms| midpoint(requested.start, ms));
        let high = after.map_or(source_end, |ms| midpoint(requested.end(), ms).min(source_end));
        let mut source_in = rate.snap(requested.start).max(low);
        let source_out = rate.tick_of(rate.frame_at(requested.end() - Tick(1)).saturating_add(1)).min(high);
        let mut n = rate.frame_at(source_out).saturating_sub(rate.frame_at(source_in));
        if speed_percent > 100 {
            // Round *up* to cover the last syllable. Spend available handles on
            // either side of the phrase without crossing a neighbouring section.
            let needed = rate.frame_at((requested.duration - Tick(1)).mul_ratio(100, speed_percent)).saturating_add(1);
            n = needed.min(rate.frame_at((high - low).mul_ratio(100, speed_percent)));
            let span = rate.tick_of(n).mul_ratio(speed_percent, 100);
            source_in = source_in.max(requested.end() - span).min(high - span).max(low);
        }
        if n < 1 {
            return Err(err("A selected section is shorter than one usable frame"));
        }
        frames = frames.saturating_add(n);
        cuts.push(Cut { camera_rect: part.camera_rect, requested, source_in, output: TimeRange::new(Tick::ZERO, rate.tick_of(n)), speed_percent });
    }
    // A cut expands by less than two frames. Reject oversized requests before iterating.
    let excess = frames.saturating_sub(limit);
    if excess > i64::try_from(parts.len()).unwrap_or(0).saturating_mul(2) {
        return Err(err("Short exceeds the duration limit"));
    }
    for _ in 0..excess {
        let cut = cuts
            .iter_mut()
            .filter(|c| rate.frame_at(c.output.duration) > 1)
            .max_by_key(|c| c.output.duration - c.requested.duration.mul_ratio(100, speed_percent))
            .ok_or_else(|| err("Too many sections for the selected duration"))?;
        let source_out = cut.source_at(cut.output.duration);
        cut.output.duration = rate.tick_of(rate.frame_at(cut.output.duration).saturating_sub(1));
        cut.source_in = cut.source_in.max(cut.requested.start.min(source_out - cut.output.duration.mul_ratio(speed_percent, 100)));
    }
    let mut at = 0i64;
    for cut in &mut cuts {
        let n = rate.frame_at(cut.output.duration);
        let next = at.saturating_add(n);
        cut.output = TimeRange::from_bounds(rate.tick_of(at), rate.tick_of(next));
        at = next;
    }
    Ok(cuts)
}

fn caption_track(o: &Options, id: filmcraft_project::TrackId, version: u32) -> Result<CaptionTrack> {
    let (_, height) = o.frame_size()?;
    let mut track = CaptionTrack::new(id, "Word captions".into(), CaptionFormat::Subtitle);
    let st = &mut track.style;
    st.font = o.font.clone();
    let variation = if o.vary_captions { version as f32 * 2. } else { 0. };
    let size = o.size as f32 * if o.caption_preset == "minimal" { 0.7 } else { 1. };
    st.size = (size + variation).clamp(12., 140.);
    st.background = o.caption_preset == "boxed";
    st.outline = o.outline as f32;
    st.set_offset_y_pixels(o.caption_offset_y, height).map_err(err)?;
    st.anchor = match o.position.as_str() {
        "top" => CaptionAnchor::Top,
        "center" => CaptionAnchor::Middle,
        _ => CaptionAnchor::Bottom,
    };
    let [r, g, b] = o.color;
    st.color = [r, g, b, 255];
    Ok(track)
}

fn cue(o: &Options, id: filmcraft_project::ClipId, words: &[(&str, TimeRange)]) -> Option<Caption> {
    let start = words.first()?.1.start;
    let end = words.last()?.1.end();
    let text = words.iter().map(|(text, _)| *text).collect::<Vec<_>>().join(" ");
    let offsets: Vec<_> = words.iter().map(|(_, span)| TimeRange::new(span.start - start, span.duration)).collect();
    let timings = filmcraft_captions::burn::word_settings(o.accent, &offsets);
    let weight = match o.caption_preset.as_str() {
        "bold" => " smotri-weight:bold",
        "accent" => " smotri-weight:bold smotri-caps:all",
        _ => "",
    };
    Some(Caption {
        id,
        start,
        duration: end - start,
        text,
        speaker: None,
        cue_id: None,
        settings: format!("smotri-animation:{} {timings}{weight}", o.animation),
    })
}

/// Render the preview through the same caption builder and rasterizer as an export.
pub fn preview_captions(o: &Options, text: &str, w: usize, h: usize) -> Option<filmcraft_captions::burn::Overlay> {
    if !o.captions || text.len() > 1024 || w > 1920 || h > 1920 {
        return None;
    }
    o.validate().ok()?;
    let mut track = caption_track(o, filmcraft_project::TrackId(1), 0).ok()?;
    let words: Vec<_> = text
        .split_whitespace()
        .take(o.words as usize)
        .enumerate()
        .map(|(i, word)| (word, TimeRange::new(Tick::from_units(i as i64, 2), Tick::from_units(1, 2))))
        .collect();
    track.captions.push(cue(o, filmcraft_project::ClipId(2), &words)?);
    filmcraft_captions::burn::track_overlay(&track, Tick::from_units(1, 4), w, h)
}

fn append_captions(pr: &mut Project, track: &mut CaptionTrack, o: &Options, cut: Cut, transcript: &Transcript) -> Result<()> {
    let mut group = Vec::with_capacity(4);
    let mut previous_end = cut.output.start;
    let mut speaker = None;
    let flush = |pr: &mut Project, track: &mut CaptionTrack, group: &mut Vec<(&str, TimeRange)>| {
        if !group.is_empty() {
            if let Some(c) = cue(o, filmcraft_project::ClipId(pr.alloc_id()), group) {
                track.captions.push(c);
            }
            group.clear();
        }
    };
    for word in transcript.words.get(transcript.words_in(cut.requested)).unwrap_or_default() {
        let a = (cut.output.start + cut.local_at(word.start)).max(previous_end);
        let b = cut.output.start + cut.local_at(word.end);
        let text = word.text.trim();
        if b <= a || text.is_empty() {
            continue;
        }
        if text.len() > 1024 || track.captions.len() >= 4096 {
            return Err(err("Too much caption text for one short. Check the source transcript."));
        }
        if a - previous_end > Tick::from_units(400, 1000) || speaker != word.speaker {
            flush(pr, track, &mut group);
        }
        group.push((text, TimeRange::from_bounds(a, b)));
        previous_end = b;
        speaker = word.speaker;
        if group.len() >= o.words as usize || text.ends_with(['.', '!', '?', '…']) {
            flush(pr, track, &mut group);
        }
    }
    flush(pr, track, &mut group);
    Ok(())
}

fn auto_end(cut: Cut, at: Tick, points: &[Tick], rate: FrameRate) -> Tick {
    let duration = cut.output.duration;
    let second = Tick(TICKS_PER_SECOND);
    if duration - at <= Tick::from_units(10, 1) {
        return duration;
    }
    let target = at + Tick::from_units(8, 1);
    let a = points.partition_point(|p| *p < cut.source_at(target - Tick::from_units(2, 1)));
    let b = points.partition_point(|p| *p < cut.source_at(target)).saturating_add(1).min(points.len());
    // Switch at an edit or a break in speech. A long uninterrupted take can keep its framing.
    points
        .get(a..b)
        .unwrap_or_default()
        .iter()
        .map(|p| rate.snap_nearest(cut.local_at(*p)))
        .filter(|t| *t > at + Tick::from_units(5, 1) && *t < duration - second)
        .min_by_key(|t| (*t - target).abs())
        .unwrap_or(duration)
}

struct Builder<'a> {
    options: &'a Options,
    source: ItemId,
    settings: SequenceSettings,
    has_audio: bool,
    framing: Framing,
    track: camera::Track,
    natural_cuts: Vec<Tick>,
    transcript: &'a Transcript,
}

impl Builder<'_> {
    /// Only the webcam layer is animated. A new overlay position is a cut,
    /// so never sweep the crop through the intervening gameplay.
    fn animate_camera(&self, clip: &mut TrackItem, mode: &str, cut: Cut, track: &[camera::Point]) -> Result<()> {
        use filmcraft_project::{Interpolation, Keyframe};
        let mut sample = clip.clone();
        sample.effects.retain(|fx| fx.effect != "crop");
        let base_len = sample.effects.len();
        for (i, p) in track.iter().enumerate() {
            let time = if i == 0 { Tick::ZERO } else { self.settings.frame_rate.snap_nearest(cut.local_at(Tick::from_units(p.at_ms, 1000))) };
            if time >= clip.duration {
                break;
            }
            sample.effects.truncate(base_len);
            let mut framing = self.framing.with_camera(p.bounds.map(f64::from));
            framing.focus = f64::from(p.focus) / 100.;
            framing.place(&mut sample, mode, 1, self.options)?;
            for (id, keys) in [("motion", &["anchor", "position", "scale"][..]), ("crop", &["left", "right", "top", "bottom"][..])] {
                for &key in keys {
                    let v = sample.effect(id).and_then(|e| e.param(key)).ok_or_else(|| err("Missing camera parameter"))?.value.clone();
                    let param = clip.effect_mut(id).and_then(|e| e.params.get_mut(key)).ok_or_else(|| err("Cannot animate camera"))?;
                    if let Some(last) = param.keyframes.last_mut().filter(|k| k.time == time) {
                        last.value = v;
                    } else {
                        let mut k = Keyframe::new(time, v);
                        k.interp = Interpolation::Hold;
                        param.keyframes.push(k);
                    }
                }
            }
        }
        Ok(())
    }

    fn assemble(&self, pr: &mut Project, id: ItemId, cuts: &[Cut], layout: &str, version: u32) -> Result<()> {
        let o = self.options;
        let rate = self.settings.frame_rate;
        let mut video = [Vec::new(), Vec::new()];
        let mut audio = Vec::new();
        let mut captions = caption_track(o, filmcraft_project::TrackId(pr.alloc_id()), version)?;
        captions.language = self.transcript.language.chars().take(64).collect();
        let mut scene = version as usize;
        for &cut in cuts {
            let track = if o.auto_camera && cut.camera_rect.is_none() && matches!(layout, "cameraTop" | "cameraBottom" | "reaction" | "pip") {
                self.track.section(cut.requested.start.to_units_floor(1000), cut.requested.end().to_units_floor(1000))
            } else {
                Vec::new()
            };
            let rect = cut.camera_rect.map(|r| r.map(|v| f64::from(v) / 100.)).or_else(|| track.first().map(|p| p.bounds.map(f64::from)));
            let mut framing = rect.map_or(self.framing, |r| self.framing.with_camera(r));
            if let Some(point) = track.first() {
                framing.focus = f64::from(point.focus) / 100.;
            }
            let speed = cut.speed_percent as f64 / 100.;
            let mut at = Tick::ZERO;
            while at < cut.output.duration {
                let (mode, next) = if layout == "auto" {
                    let mode = ["fill", "background", "split"].get(scene % 3).copied().ok_or_else(|| err("No automatic layout"))?;
                    (mode, auto_end(cut, at, &self.natural_cuts, rate))
                } else {
                    (layout, cut.output.duration)
                };
                if next <= at || scene > 1024 {
                    return Err(err("Too many cuts or invalid frame rate"));
                }
                let range = TimeRange::from_bounds(cut.source_at(at), cut.source_at(next));
                let layers = if matches!(mode, "fill" | "reaction") { 1 } else { 2 };
                for (layer, items) in video.iter_mut().take(layers).enumerate() {
                    let mut clip = pr
                        .make_track_item(self.source, TrackKind::Video, cut.output.start + at, range, rate)
                        .ok_or_else(|| err("Cannot nest the source sequence"))?;
                    clip.duration = next - at;
                    clip.speed = speed;
                    // The reviewed mix and picture are from the complete sequence, including multicam edits.
                    clip.multicam = None;
                    framing.place(&mut clip, mode, layer, o)?;
                    if track.len() > 1 && (mode == "reaction" || layer == 1) {
                        self.animate_camera(&mut clip, mode, cut, &track)?;
                    }
                    if version > 0 && o.vary_color {
                        let mut color = fx("brightness_contrast")?;
                        set(&mut color, "brightness", ParamValue::Float(f64::from(version) * 2.))?;
                        clip.effects.push(color);
                    }
                    items.push(clip);
                }
                at = next;
                scene = scene.saturating_add(1);
            }
            if self.has_audio {
                let range = TimeRange::from_bounds(cut.source_in, cut.source_at(cut.output.duration));
                let mut clip =
                    pr.make_track_item(self.source, TrackKind::Audio, cut.output.start, range, rate).ok_or_else(|| err("Cannot create source audio"))?;
                clip.multicam = None;
                clip.speed = speed;
                clip.duration = cut.output.duration;
                audio.push(clip);
            }
            if o.captions {
                append_captions(pr, &mut captions, o, cut, self.transcript)?;
            }
        }
        let q = pr.sequence_mut(id).ok_or(EngineError::NoSequence)?;
        for (t, items) in q.video_tracks.iter_mut().zip(video) {
            t.items = items;
        }
        q.audio_tracks.first_mut().ok_or_else(|| err("Missing output audio track"))?.items = audio;
        if !captions.captions.is_empty() {
            q.caption_tracks.push(captions);
        }
        q.check().map_err(err)
    }
}

fn unique_name(pr: &Project, base: String) -> Result<String> {
    for number in 1..=10_000 {
        let name = if number == 1 { base.clone() } else { format!("{base} ({number})") };
        if !pr.items.values().any(|item| item.name == name) {
            return Ok(name);
        }
    }
    Err(err("Too many sequences with this name"))
}

pub(super) fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let review = s.shorts.as_ref().ok_or_else(|| err("Analyze first"))?;
    if !context_matches(&s.project, &review.snapshot, review.source) {
        return Err(err("Project changed. Analyze again."));
    }
    let result = review.result.clone();
    let result = lock(&result);
    let analysis = result.as_ref().ok_or_else(|| err("Analysis is not finished"))?;
    let source = review.source;
    let max_seconds = review.max_seconds;
    let original = s.project.sequence(source).ok_or(EngineError::NoSequence)?;
    let source_end = original.duration();
    validate(&analysis.proposals, source_end.to_units_floor(1000), max_seconds)?;
    let indices = p.get("selected").and_then(Value::as_array).ok_or_else(|| err("Select fragments"))?;
    if indices.is_empty() || indices.len() > 20 {
        return Err(err("Select 1–20 fragments"));
    }
    let mut selected = Vec::new();
    let mut seen = BTreeSet::new();
    for v in indices {
        let i = v.as_u64().filter(|n| *n < 20).ok_or_else(|| err("Invalid selection"))? as usize;
        if !seen.insert(i) {
            return Err(err("Duplicate selection"));
        }
        selected.push(analysis.proposals.get(i).ok_or_else(|| err("Invalid selection"))?);
    }
    let o: Options = match p.get("options") {
        Some(value) if value.get("layouts").and_then(Value::as_array).is_some_and(|v| v.len() > 3) => return Err(err("Select up to three layouts")),
        Some(value) => Options::deserialize(value).map_err(|e| err(e.to_string()))?,
        None => Options::default(),
    };
    o.validate()?;
    let count = selected.len().saturating_mul(o.modes().len()).saturating_mul(o.versions as usize);
    if count > 40 {
        return Err(err("Limit: 40 sequences per batch, including layouts and versions"));
    }
    // Bounded above by 40 sequences, each with <=4097 cues, <=1025 two-layer
    // scenes, one sound clip per section, sequence and track IDs, plus the bin.
    if s.project.next_id.checked_add(400_000).is_none() || s.project.next_id <= s.project.max_id() {
        return Err(err("Invalid project ID counter. Save a copy and repair the project before creating shorts."));
    }
    let transcript = &analysis.transcript;
    if transcript.words.len() > 100_000 || transcript.words.windows(2).any(|w| w[0].start > w[1].start || w[0].end > w[1].end) {
        return Err(err("Transcript too long or out of order. Correct the word timings before creating shorts."));
    }
    let mut natural_cuts = Vec::new();
    if o.modes().iter().any(|m| m == "auto") {
        natural_cuts = original.edit_points();
        natural_cuts.extend(transcript.words.windows(2).filter(|w| w[1].start - w[0].end >= Tick(TICKS_PER_SECOND / 4)).map(|w| w[0].end));
        natural_cuts.sort_unstable();
        natural_cuts.dedup();
    }
    let framing = Framing::new(&original.settings, &o)?;
    let mut settings = original.settings.clone();
    (settings.width, settings.height) = o.frame_size()?;
    settings.par = (1, 1);
    let has_audio = original.audio_tracks.iter().any(|t| !t.items.is_empty());
    let builder = Builder { track: lock(&review.camera).clone(), options: &o, source, settings, has_audio, framing, natural_cuts, transcript };
    let ru = s.prefs.general.interface_language != "en";
    let ids = s.edit("Create vertical videos", |pr, _| {
        let existing = pr.root.children.iter().find_map(|e| match e {
            filmcraft_project::BinEntry::Bin(b) if b.name == "Shorts" => Some(b.id),
            _ => None,
        });
        let bin = existing.unwrap_or_else(|| pr.add_bin("Shorts", None));
        let mut ids = Vec::with_capacity(count);
        for (index, proposal) in selected.iter().enumerate() {
            let single = Part { start_ms: proposal.start_ms, end_ms: proposal.end_ms, camera_rect: None };
            let parts = if proposal.parts.is_empty() { std::slice::from_ref(&single) } else { proposal.parts.as_slice() };
            let metadata = serde_json::to_string(parts).map_err(|e| err(e.to_string()))?;
            for layout in o.modes() {
                let suffix = if o.modes().len() > 1 {
                    format!(
                        " · {}",
                        match (ru, layout.as_str()) {
                            (true, "cameraTop") => "Камера сверху",
                            (true, "cameraBottom") => "Камера снизу",
                            (true, "pip") => "В углу",
                            (true, "background") => "Размытие",
                            (true, "reaction") => "Реакция",
                            (true, "split") => "Два плана",
                            (true, "fill") => "Заполнение",
                            (true, "auto") => "Автомикс",
                            (_, name) => name,
                        }
                    )
                } else {
                    String::new()
                };
                for version in 0..o.versions {
                    let speed = 100 + if o.vary_speed { i64::from(version) } else { 0 };
                    let cuts = timeline(parts, builder.settings.frame_rate, source_end, max_seconds, speed)?;
                    let variant = if o.versions > 1 { format!(" v{}", version + 1) } else { String::new() };
                    let name = unique_name(pr, format!("Short {:02} — {}{suffix}{variant}", index + 1, proposal.title))?;
                    let id = pr.new_sequence(&name, builder.settings.clone(), 2, 1, Some(bin));
                    builder.assemble(pr, id, &cuts, layout, version)?;
                    let item = pr.item_mut(id).ok_or(EngineError::NoSequence)?;
                    item.metadata.insert("SmotriShort".into(), "1".into());
                    item.metadata.insert("ShortSource".into(), source.0.to_string());
                    item.metadata.insert("ShortStartMs".into(), proposal.start_ms.to_string());
                    item.metadata.insert("ShortEndMs".into(), proposal.end_ms.to_string());
                    item.metadata.insert("ShortParts".into(), metadata.clone());
                    item.metadata.insert("ShortLayout".into(), layout.clone());
                    item.metadata.insert(
                        "Description".into(),
                        format!(
                            "Short from sequence {}. Editorial score {}/100 (not a virality guarantee). {}. Variant {}. Layout {}.",
                            source.0,
                            proposal.score,
                            proposal.reason,
                            version + 1,
                            layout
                        ),
                    );
                    ids.push(id);
                }
            }
        }
        Ok(ids)
    })?;
    if let Some(review) = s.shorts.as_mut() {
        review.snapshot = s.project.clone();
    }
    Ok(json!({"sequences":ids}))
}

#[cfg(test)]
mod tests {
    use super::super::tests::fixture;
    use super::*;
    use filmcraft_project::transcript::Word;

    #[test]
    fn caption_offset_is_exact_in_output_pixels_and_scales_in_the_preview() {
        let render = |o: &Options, scale: usize| {
            let (w, h) = o.frame_size().unwrap();
            preview_captions(o, "Hello", w as usize / scale, h as usize / scale).unwrap().y
        };
        for (format, position, shift) in [("9:16", "bottom", -1), ("4:5", "top", 1), ("1:1", "center", -1), ("16:9", "bottom", 1)] {
            let mut o: Options = serde_json::from_value(json!({"format":format,"position":position})).unwrap();
            assert_eq!(o.caption_offset_y, 0);
            let (base, half) = (render(&o, 1), render(&o, 2));
            o.caption_offset_y = shift;
            assert_eq!(render(&o, 1) - base, shift);
            o.caption_offset_y = 32 * shift;
            assert_eq!(render(&o, 2) - half, 16 * shift);
        }
    }

    #[test]
    fn reordered_cuts_remap_picture_audio_and_cues_in_one_undo() {
        let mut s = fixture();
        {
            let mut result = lock(&s.shorts.as_ref().unwrap().result);
            let a = result.as_mut().unwrap();
            let p = &mut a.proposals[0];
            p.end_ms = 6000;
            p.parts = vec![Part { start_ms: 5000, end_ms: 6000, camera_rect: None }, Part { start_ms: 1000, end_ms: 2000, camera_rect: None }];
            a.transcript.words.push(Word::new("Сначала", Tick::from_units(5100, 1000), Tick::from_units(5900, 1000)));
        }
        let before = s.project.clone();
        let args = json!({"selected":[0],"options":{"layouts":["cameraTop","cameraBottom","pip"],"versions":2,"captionOffsetY":-135}});
        let made = s.execute("shorts.create", args.clone()).unwrap();
        let ids = made["sequences"].as_array().unwrap();
        assert_eq!(ids.len(), 6);
        for id in ids {
            let id = ItemId(id.as_u64().unwrap());
            let item = s.project.item(id).unwrap();
            let parts: Value = serde_json::from_str(&item.metadata["ShortParts"]).unwrap();
            assert_eq!(parts[0]["startMs"], 5000);
            let q = s.project.sequence(id).unwrap();
            q.check().unwrap();
            let rate = q.settings.frame_rate;
            let source = s.shorts.as_ref().unwrap().source;
            assert_eq!(q.audio_tracks.len(), 1);
            for t in q.all_tracks() {
                assert_eq!(t.items.len(), 2);
                assert!(t.items.iter().all(|c| c.item == source && c.speed == 1.0));
                assert_eq!(t.items[0].source_in, rate.snap(Tick::from_units(5000, 1000)));
                assert_eq!(t.items[1].source_in, rate.snap(Tick::from_units(1000, 1000)));
                assert_eq!(t.items[0].end(), t.items[1].start);
                assert_eq!(t.items[1].end(), q.duration());
            }
            let track = &q.caption_tracks[0];
            assert_eq!(track.style.offset_y_pixels(q.settings.height), -135);
            let saved = serde_json::to_value(track).unwrap();
            assert_eq!(&serde_json::from_value::<CaptionTrack>(saved).unwrap(), track);
            let cues = &track.captions;
            assert_eq!(cues.len(), 2);
            assert_eq!(cues[0].text, "Сначала");
            assert_eq!(cues[1].text, "Привет");
            assert!(cues[0].end() <= q.audio_tracks[0].items[1].start);
            assert!(cues[1].start >= q.audio_tracks[0].items[1].start);
        }
        let first = s.project.clone();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(s.project, first);
        s.execute("shorts.create", args).unwrap();
        let names: BTreeSet<_> = s.project.items.values().filter(|v| v.metadata.contains_key("SmotriShort")).map(|v| &v.name).collect();
        assert_eq!(names.len(), 12);
    }

    #[test]
    fn default_variations_preserve_the_mixed_samples_and_speed_is_opt_in() {
        let mut s = fixture();
        let source = s.shorts.as_ref().unwrap().source;
        let made =
            s.execute("shorts.create", json!({"selected":[0],"options":{"versions":2,"layout":"cameraTop","size":68,"color":[6,90,120],"outline":6}})).unwrap();
        let provider = s.media.provider(s.project.clone(), s.services.clone());
        let original = s.project.sequence(source).unwrap();
        for id in made["sequences"].as_array().unwrap() {
            let q = s.project.sequence(ItemId(id.as_u64().unwrap())).unwrap();
            let clip = &q.audio_tracks[0].items[0];
            let start = clip.source_in.to_units_floor(i64::from(q.settings.sample_rate));
            let raw = filmcraft_render::mixer::mix_graph(&s.project, original, start, 2048, &provider, None);
            let short = filmcraft_render::mixer::mix_graph(&s.project, q, 0, 2048, &provider, None);
            assert!(raw.channels.iter().flatten().any(|v| v.abs() > 0.0001));
            assert!(raw.channels.iter().flatten().zip(short.channels.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.000001));
            let track = &q.caption_tracks[0];
            assert_eq!(track.style.color, [6, 90, 120, 255]);
            assert_eq!(track.style.outline, 6.);
            assert_eq!(track.captions[0].text, "Привет монтаж!");
        }
        let made = s.execute("shorts.create", json!({"selected":[0],"options":{"versions":2,"layout":"cameraTop","words":1,"varySpeed":true}})).unwrap();
        let q = s.project.sequence(ItemId(made["sequences"][1].as_u64().unwrap())).unwrap();
        assert!(q.all_tracks().flat_map(|t| &t.items).all(|c| c.speed == 1.01));
        let words = &q.caption_tracks[0].captions;
        assert_eq!(words.len(), 2);
        assert_eq!(words[1].start, (Tick::from_units(2, 1) - q.audio_tracks[0].items[0].source_in).mul_ratio(100, 101));
    }

    #[test]
    fn adjacent_sections_share_one_boundary_even_when_reordered() {
        let parts = [Part { start_ms: 2000, end_ms: 3000, camera_rect: None }, Part { start_ms: 1000, end_ms: 2000, camera_rect: None }];
        for rate in FrameRate::COMMON {
            for speed in [100, 101] {
                let cuts = timeline(&parts, rate, Tick::from_units(10, 1), 30, speed).unwrap();
                assert!(cuts[1].source_at(cuts[1].output.duration) <= cuts[0].source_in);
                assert_eq!(cuts[1].output.start, cuts[0].output.end());
            }
            let isolated = timeline(&parts[..1], rate, Tick::from_units(10, 1), 30, 101).unwrap()[0];
            assert!(isolated.source_in <= isolated.requested.start);
            assert!(isolated.source_at(isolated.output.duration) >= isolated.requested.end());
        }
    }

    #[test]
    fn rounding_several_parts_never_exceeds_the_time_budget() {
        let parts = [
            Part { start_ms: 20003, end_ms: 30003, camera_rect: None },
            Part { start_ms: 1001, end_ms: 11001, camera_rect: None },
            Part { start_ms: 50004, end_ms: 60004, camera_rect: None },
        ];
        for rate in FrameRate::COMMON {
            let cuts = timeline(&parts, rate, Tick::from_units(61, 1), 30, 100).unwrap();
            assert_eq!(cuts.len(), 3);
            assert_eq!(cuts.last().unwrap().output.end(), rate.snap(Tick::from_units(30, 1)));
            assert!(cuts.windows(2).all(|pair| pair[0].output.end() == pair[1].output.start));
            for cut in cuts {
                assert!(cut.output.duration > Tick::ZERO);
                assert_eq!(rate.snap(cut.output.start), cut.output.start);
                assert!((cut.source_at(cut.output.duration) - cut.requested.end()).abs() <= rate.frame_duration());
            }
        }
    }

    #[test]
    fn camera_crop_renders_inside_each_panel_and_silent_sources_stay_silent() {
        let mut s = fixture();
        let source = s.shorts.as_ref().unwrap().source;
        let p = Arc::make_mut(&mut s.project);
        // Top of the test bars is green at 50% x, red at 71% x.
        let bars = p.items.values().find(|i| i.name == "Bars and Tone").unwrap().id;
        let q = p.sequence_mut(source).unwrap();
        q.audio_tracks.clear();
        q.video_tracks.truncate(1);
        let t = &mut q.video_tracks[0];
        t.transitions.clear();
        t.items.truncate(1);
        t.items[0].item = bars;
        let review = s.shorts.as_mut().unwrap();
        review.snapshot = s.project.clone();
        lock(&review.result).as_mut().unwrap().transcript.words.clear();
        for (layout, x, y) in [("cameraTop", 50, 15), ("cameraBottom", 50, 85), ("reaction", 50, 50), ("pip", 19, 12)] {
            let made = s.execute("shorts.create", json!({"selected":[0],"options":{"layout":layout,"cameraRect":[61,5,20,20]}})).unwrap();
            let id = ItemId(made["sequences"][0].as_u64().unwrap());
            let q = s.project.sequence(id).unwrap();
            assert!(q.caption_tracks.is_empty());
            assert!(q.audio_tracks.iter().all(|t| t.items.is_empty()));
            s.execute("sequence.open", json!({"item":id})).unwrap();
            let frame = s.render_program_at(0.125, Tick::from_units(200, 1000)).unwrap();
            let px = |x: usize, y: usize| frame.get(frame.w * x / 100, frame.h * y / 100);
            let cam = px(x, y);
            assert!(cam[0] > 0.25 && cam[1] < 0.05 && cam[2] < 0.05, "{layout} camera {cam:?}");
            if layout != "reaction" {
                let game = px(
                    50,
                    match layout {
                        "cameraTop" => 65,
                        "cameraBottom" => 35,
                        _ => 50,
                    },
                );
                assert!(game[1] > 0.25 && game[0] < 0.05 && game[2] < 0.05, "{layout} game {game:?}");
            }
            if layout == "cameraTop" {
                assert!(px(50, 27)[0] > 0.25 && px(50, 33)[1] > 0.25);
            }
        }
        let made = s
            .execute("shorts.create", json!({"selected":[0],"options":{"layout":"cameraTop","cameraRect":[61,5,20,20],"cameraPercent":45,"gameX":39}}))
            .unwrap();
        s.execute("sequence.open", json!({"item":made["sequences"][0]})).unwrap();
        let frame = s.render_program_at(0.125, Tick::from_units(200, 1000)).unwrap();
        let webcam = frame.get(frame.w / 2, frame.h * 40 / 100);
        let game = frame.get(frame.w / 2, frame.h * 55 / 100);
        assert!(webcam[0] > 0.25 && webcam[1] < 0.05);
        assert!(game[0] < 0.05 && game[1] > 0.25 && game[2] > 0.25, "moved game centre should be cyan: {game:?}");
    }

    #[test]
    fn rejects_bad_geometry_and_excessive_batches_without_editing() {
        let mut s = fixture();
        let before = s.project.clone();
        for options in [
            json!({"cameraRect":[0,0,0,20]}),
            json!({"cameraRect":[4294967295u32,0,100,20]}),
            json!({"cameraRect":[0,90,40,15]}),
            json!({"cameraPercent":61}),
            json!({"gameX":101}),
            json!({"layouts":["pip","pip"]}),
            json!({"layouts":["pip","fill","split","auto"]}),
            json!({"layouts":["bogus"]}),
            json!({"words":0}),
            json!({"size":141}),
            json!({"outline":17}),
            json!({"captionOffsetY":i32::MIN}),
            json!({"captionOffsetY":1921}),
            json!({"format":"1:1","captionOffsetY":1081}),
            json!({"captionOffsetY":-4.5}),
            json!({"accent":[300,0,0]}),
        ] {
            assert!(s.execute("shorts.create", json!({"selected":[0],"options":options})).is_err());
            assert_eq!(before, s.project);
        }
        let r = &s.shorts.as_ref().unwrap().result;
        {
            let mut result = lock(r);
            let a = result.as_mut().unwrap();
            a.proposals = vec![a.proposals[0].clone(); 3];
        }
        assert!(s.execute("shorts.create", json!({"selected":[0,1,2],"options":{"layouts":["pip","reaction","cameraBottom"],"versions":5}})).is_err());
        assert_eq!(before, s.project);
    }
}
