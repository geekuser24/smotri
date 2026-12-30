//! Reviewed short-form suggestions. Analysis never edits a project; creation is one undo step.
use crate::{EngineError, Result, Session, commands::CommandSpec};
use filmcraft_project::{
    ItemId, ParamValue, Project, TrackKind, Transcript,
    caption::{Caption, CaptionAnchor, CaptionFormat, CaptionTrack},
    effect::find_effect,
};
use filmcraft_time::{TICKS_PER_SECOND, Tick, TimeRange};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
mod analysis;
mod assembly;
mod camera;
mod editorial;
mod templates;
use analysis::analyze;
use assembly::create;
pub use assembly::{Options, preview_captions};
pub use editorial::transcript_cues;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Part {
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_rect: Option<[u32; 4]>,
}

fn valid_camera([x, y, w, h]: [u32; 4]) -> bool {
    w > 0 && h > 0 && x.saturating_add(w) <= 100 && y.saturating_add(h) <= 100
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub motion: u8,
    pub volume: u8,
}

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Other(s.into())
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
    pub score: u8,
    pub reason: String,
    #[serde(default)]
    pub parts: Vec<Part>,
}
pub trait Analyst: Send + Sync {
    fn configured(&self) -> bool;
    fn available(&self, provider: &str) -> bool {
        provider == "openai" && self.configured()
    }
    fn plan(
        &self,
        provider: &str,
        _model: &str,
        input: &[Cue],
        max_seconds: u32,
        _limit: u32,
        cancel: &AtomicBool,
    ) -> std::result::Result<Vec<Proposal>, String> {
        if provider != "openai" {
            return Err("Unsupported analyst".into());
        }
        let words = input
            .iter()
            .filter(|c| !c.text.is_empty())
            .map(|c| filmcraft_project::transcript::Word::new(&c.text, Tick::from_units(c.start_ms, 1000), Tick::from_units(c.end_ms, 1000)))
            .collect();
        self.analyze(&Transcript { words, ..Default::default() }, max_seconds, cancel)
    }
    fn save_key(&self, key: &str) -> std::result::Result<(), String>;
    fn analyze(&self, tr: &Transcript, max_seconds: u32, cancel: &AtomicBool) -> std::result::Result<Vec<Proposal>, String>;
}
#[derive(Clone)]
pub struct Analysis {
    pub transcript: Transcript,
    pub proposals: Vec<Proposal>,
}
#[derive(Clone, Debug, Default)]
struct Request {
    region: Part,
    scope: String,
    track_camera: bool,
    speech: String,
    analyst: String,
    model: String,
    limit: u32,
    srt: String,
}
pub struct Review {
    request: Request,
    camera: Arc<Mutex<camera::Track>>,
    origin: Arc<Mutex<String>>,
    cues: Arc<Mutex<Option<Vec<Cue>>>>,
    pub max_seconds: u32,
    pub recognition: (String, String, Option<String>),
    pub job: u64,
    pub source: ItemId,
    pub snapshot: Arc<Project>,
    pub result: Arc<Mutex<Option<Analysis>>>,
    /// Retained even when editorial scoring fails; never repeat paid transcription on retry.
    pub transcript: Arc<Mutex<Option<Transcript>>>,
}
/// Only changes to the analyzed source or its dependencies invalidate the transcript.
/// Saving, creating shorts and undoing their creation must not trigger another paid transcription.
fn context_matches(left: &Arc<Project>, right: &Arc<Project>, source: ItemId) -> bool {
    if Arc::ptr_eq(left, right) {
        return true;
    }
    if left.settings != right.settings || left.luts != right.luts {
        return false;
    }
    let mut pending = vec![source];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > 10_000 {
            return false;
        }
        let (Some(a), Some(b)) = (left.item(id), right.item(id)) else {
            return false;
        };
        if left.transcripts.get(&id) != right.transcripts.get(&id) || a.kind != b.kind || left.source_graphics.get(&id) != right.source_graphics.get(&id) {
            return false;
        }
        match &a.kind {
            filmcraft_project::ItemKind::Sequence(q) => {
                for c in q.all_tracks().flat_map(|t| &t.items) {
                    if pending.len() > 100_000 {
                        return false;
                    }
                    pending.push(c.item);
                }
            }
            filmcraft_project::ItemKind::Subclip { parent, .. } => pending.push(*parent),
            _ => {}
        }
    }
    true
}
pub fn inspect(s: &mut Session, _: &Value) -> Result<Value> {
    if let Some(r) = s.shorts.as_mut()
        && context_matches(&s.project, &r.snapshot, r.source)
    {
        r.snapshot = s.project.clone();
    }
    let Some(r) = &s.shorts else { return Ok(Value::Null) };
    let j = s.jobs.iter().find(|j| j.id == r.job).ok_or_else(|| err("Shorts job missing"))?;
    let a = lock(&r.result);
    let failure = lock(&j.result).as_ref().and_then(|r| r.as_ref().err()).cloned();
    let camera = lock(&r.camera);
    let tracks = a
        .as_ref()
        .map(|a| a.proposals.iter().map(|p| p.parts.iter().map(|part| camera.section(part.start_ms, part.end_ms)).collect::<Vec<_>>()).collect::<Vec<_>>());
    Ok(
        json!({"cameraTracks":tracks, "trackCamera":r.request.track_camera,"job":r.job,"scope":r.request.scope,"analyst":r.request.analyst,"speech":r.request.speech,"model":r.request.model,
            "limit":r.request.limit,"startMs":r.request.region.start_ms,"endMs":r.request.region.end_ms,"transcriptSource":lock(&r.origin).clone(),"duration":r.max_seconds,"source":r.source,"finished":j.progress.finished.load(Ordering::Acquire),"progress":j.progress.done.load(Ordering::Relaxed),"status":lock(&j.progress.status).clone(),"error":failure,"valid":Arc::ptr_eq(&s.project,&r.snapshot),"proposals":a.as_ref().map(|a|&a.proposals)}),
    )
}
pub fn validate(proposals: &[Proposal], duration_ms: i64, max_seconds: u32) -> Result<()> {
    if proposals.is_empty() || proposals.len() > 20 {
        return Err(err("Model must return 1–20 fragments"));
    }
    for p in proposals {
        if p.parts.len() > 6
            || (!p.parts.is_empty()
                && (p.parts.iter().map(|r| r.start_ms).min() != Some(p.start_ms) || p.parts.iter().map(|r| r.end_ms).max() != Some(p.end_ms)))
        {
            return Err(err("Invalid story parts"));
        }
        let mut length = 0i64;
        for (i, part) in p.parts.iter().enumerate() {
            if part.camera_rect.is_some_and(|r| !valid_camera(r))
                || part.start_ms < 0
                || part.end_ms <= part.start_ms
                || part.end_ms > duration_ms
                || p.parts.iter().take(i).any(|a| a.start_ms < part.end_ms && a.end_ms > part.start_ms)
            {
                return Err(err("Story parts must be within the source and must not overlap"));
            }
            length = length.saturating_add(part.end_ms - part.start_ms);
        }
        if p.start_ms < 0
            || p.end_ms <= p.start_ms
            || p.end_ms > duration_ms
            || (if p.parts.is_empty() { p.end_ms.saturating_sub(p.start_ms) } else { length }) > i64::from(max_seconds) * 1000
            || p.score > 100
            || p.title.trim().is_empty()
            || p.title.len() > 256
            || p.reason.len() > 2000
        {
            return Err(err("Model returned invalid fragment bounds or score"));
        }
    }
    Ok(())
}

/// Model times are editorial estimates, not sample-accurate cut points. Keep complete
/// overlapping words, trim boundary silence and fit the result to the duration budget.
/// One unusable suggestion must not discard the remaining valid suggestions.
fn align_proposals(proposals: &mut Vec<Proposal>, tr: &Transcript, max_seconds: u32, duration_ms: i64) -> Result<()> {
    if proposals.len() > 20 || tr.words.len() > 100_000 {
        return Err(err("Analysis is too large"));
    }
    let max_ms = i64::from(max_seconds) * 1000;
    let mut words: Vec<_> = tr
        .words
        .iter()
        .filter_map(|w| {
            let a = w.start.to_units_floor(1000);
            let b = w.end.to_units_floor(1000);
            (a >= 0 && b > a && b <= duration_ms && !w.text.trim().is_empty()).then_some((a, b))
        })
        .collect();
    words.sort_unstable();
    let mut seen = std::collections::BTreeSet::new();
    proposals.retain_mut(|p| {
        // Permit small rounding overshoots only. Never turn arbitrary/out-of-source
        // model timestamps into plausible-looking clips somewhere else in the video.
        if p.start_ms < 0
            || p.end_ms <= p.start_ms
            || p.start_ms >= duration_ms
            || p.end_ms > duration_ms.saturating_add(2000)
            || p.end_ms.saturating_sub(p.start_ms) > max_ms.saturating_add(2000)
        {
            return false;
        }
        let Some(&(a, first_end)) = words.iter().find(|&&(a, b)| b > p.start_ms && a < p.end_ms) else {
            return false;
        };
        let Some(b) = words
            .iter()
            .filter(|&&(start, end)| start >= a && start < p.end_ms && end >= first_end && end <= a.saturating_add(max_ms))
            .map(|&(_, end)| end)
            .max()
        else {
            return false;
        };
        p.start_ms = a;
        p.end_ms = b;
        validate(std::slice::from_ref(p), duration_ms, max_seconds).is_ok() && seen.insert((a, b))
    });
    if proposals.is_empty() {
        return Err(err("No complete spoken fragments fit the selected duration. Try another duration or sequence."));
    }
    Ok(())
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = p.get("sequences").and_then(Value::as_array).ok_or_else(|| err("Select sequences"))?;
    let folder = p.get("folder").and_then(Value::as_str).filter(|v| !v.is_empty()).ok_or_else(|| err("Choose an export folder"))?;
    if !std::path::Path::new(folder).is_dir() {
        return Err(err("Export folder does not exist"));
    }
    if ids.is_empty() || ids.len() > 40 {
        return Err(err("Select 1–40 sequences"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut inputs = Vec::new();
    for v in ids {
        let id = v.as_u64().map(ItemId).ok_or_else(|| err("Invalid sequence"))?;
        if !seen.insert(id) {
            return Err(err("Duplicate sequence"));
        }
        let q = s.project.sequence(id).ok_or(EngineError::NoSequence)?;
        let item = s.project.item(id).ok_or(EngineError::NoSequence)?;
        if !item.metadata.contains_key("SmotriShort") {
            return Err(err("Select sequences created by Vertical Videos"));
        }
        let name = item.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).take(100).collect::<String>();
        let base = std::path::Path::new(folder).join(format!("{name}-{}", id.0));
        let mut path = base.with_extension("mp4");
        let mut n = 1;
        while path.exists() || s.export_queue.items.iter().any(|i| std::path::Path::new(&i.settings.path) == path) {
            if n > 1000 {
                return Err(err("Too many existing exports with this name"));
            }
            path = std::path::PathBuf::from(format!("{}-{n}.mp4", base.display()));
            n += 1;
        }
        inputs.push(json!({"sequences":[id],"path":path,"format":"h264","burnCaptions":true,"hardwareEncoding":"auto","settings":{"frameSize":[q.settings.width,q.settings.height],"metadata":{"title":item.name,"description":item.metadata.get("Description").cloned().unwrap_or_default()}}}));
    }
    let mut added = Vec::new();
    for input in inputs {
        added.push(s.execute("export.queue.add", input)?);
    }
    if p.get("start").and_then(Value::as_bool).unwrap_or(true) {
        s.execute("export.queue.start", json!({}))?;
    }
    Ok(json!({"queued":added}))
}

pub fn commands() -> Vec<CommandSpec> {
    [
        ("shorts.analyze", "Analyze vertical videos", analyze as fn(&mut Session, &Value) -> Result<Value>),
        ("shorts.recut", "Adjust short story", analysis::recut),
        ("shorts.frame","Adjust short webcam",analysis::frame),
        ("shorts.templates", "Vertical video templates", templates::list),
        ("shorts.saveTemplate", "Save vertical video template", templates::save),
        ("shorts.deleteTemplate", "Delete vertical video template", templates::delete),
        ("shorts.status", "Vertical videos analysis status", inspect),
        ("shorts.create", "Create vertical video sequences", create),
        ("shorts.export", "Export vertical videos", export),
    ]
    .into_iter()
    .map(|(id, label, run)| CommandSpec {
        id,
        label,
        menu: &[],
        shortcut: None,
        params: match id {
            "shorts.analyze"=>"{sequence:id?,scope:sequence|selection?,duration:30|60|90?,limit:1..12?,trackCamera:bool?,analyst:local|ollama|openai|gemini|grok?,model:string?,speech:auto|visual|fresh?,srt:path?}",
            "shorts.frame"=>"{index:u32,part:u32,cameraRect:[x,y,w,h]|null}",
            "shorts.recut"=>"{index:u32,parts:[{startMs:i64,endMs:i64}]}",
            "shorts.create"=>"{selected:[index],options:object?}",
            "shorts.saveTemplate"=>"{name:string,options:object}",
            "shorts.deleteTemplate"=>"{name:string}",
            "shorts.export"=>"{sequences:[id],folder:path,start:bool?}",
            _=>"{}",
        },
        enabled: crate::commands::always,
        run,
        journal: id == "shorts.create",
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_project::transcript::Word;
    pub(super) fn fixture() -> Session {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let source = s.state.active_sequence.unwrap();
        let transcript = Transcript {
            words: vec![
                Word::new("Привет", Tick(TICKS_PER_SECOND), Tick(2 * TICKS_PER_SECOND)),
                Word::new("монтаж!", Tick(2 * TICKS_PER_SECOND), Tick(3 * TICKS_PER_SECOND)),
            ],
            ..Default::default()
        };
        s.shorts = Some(Review {
            camera: Default::default(),
            request: Request { region: Part { start_ms: 0, end_ms: 30000, camera_rect: None }, ..Default::default() },
            origin: Default::default(),
            cues: Default::default(),
            recognition: ("auto".into(), "whisper-base".into(), None),
            max_seconds: 30,
            job: 0,
            source,
            snapshot: s.project.clone(),
            transcript: Arc::new(Mutex::new(Some(transcript.clone()))),
            result: Arc::new(Mutex::new(Some(Analysis {
                transcript,
                proposals: vec![Proposal {
                    parts: vec![], start_ms: 1000, end_ms: 3000, title: "Тест".into(), score: 72, reason: "Законченная мысль".into()
                }],
            }))),
        });
        s
    }
    #[test]
    fn create_is_atomic_undoable_and_preserves_source() {
        let mut s = fixture();
        let before = s.project.clone();
        let source = s.state.active_sequence.unwrap();
        let undo = s.history.undo.len();
        let ids = s.execute("shorts.create", json!({"selected":[0],"options":{"versions":3,"animation":"pop"}})).unwrap();
        assert_eq!(ids["sequences"].as_array().unwrap().len(), 3);
        for id in ids["sequences"].as_array().unwrap() {
            let q = s.project.sequence(ItemId(id.as_u64().unwrap())).unwrap();
            q.check().unwrap();
            assert_eq!((q.settings.width, q.settings.height), (1080, 1920));
            assert!(q.duration() <= Tick(30 * TICKS_PER_SECOND));
            assert_eq!(q.caption_tracks[0].captions.len(), 1);
            assert_eq!(q.audio_tracks[0].items[0].duration, q.duration());
            for c in &q.caption_tracks[0].captions {
                assert!(c.start >= Tick::ZERO && c.start + c.duration <= q.duration());
            }
        }
        assert_eq!(s.project.sequence(source), before.sequence(source));
        assert_eq!(s.history.undo.len(), undo + 1);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        assert!(s.execute("shorts.create", json!({"selected":[0]})).is_ok(), "Undo should preserve the source analysis");
    }
    #[test]
    fn hostile_parameters_never_edit_or_panic() {
        let mut s = fixture();
        let before = s.project.clone();
        for args in [
            json!({}),
            json!({"selected":[]}),
            json!({"selected":[-1]}),
            json!({"selected":[0,0]}),
            json!({"selected":[99]}),
            json!({"selected":[0],"options":{"versions":0}}),
            json!({"selected":[0],"options":{"versions":4294967295u32}}),
            json!({"selected":[0],"options":{"format":"bad"}}),
            json!({"selected":[0],"options":{"captionPreset":"bad"}}),
            json!({"selected":[0],"options":{"font":""}}),
        ] {
            assert!(s.execute("shorts.create", args).is_err());
            assert_eq!(s.project, before);
        }
        for args in [json!({"duration":-1}), json!({"duration":"30"}), json!({"duration":4000}), json!({"sequence":"x"})] {
            assert!(s.execute("shorts.analyze", args).is_err());
            assert_eq!(s.project, before);
        }
    }
    #[test]
    fn stale_review_is_rejected() {
        let mut s = fixture();
        s.execute("sequence.addMarker", json!({})).ok();
        let source = s.state.active_sequence.unwrap();
        Arc::make_mut(&mut s.project).sequence_mut(source).unwrap().master_volume_db = -9.;
        let before = s.project.clone();
        assert!(s.execute("shorts.create", json!({"selected":[0]})).is_err());
        assert_eq!(s.project, before);
    }
    #[test]
    fn model_times_are_validated_against_words() {
        let s = fixture();
        let a = lock(&s.shorts.as_ref().unwrap().result).clone().unwrap();
        let mut p = a.proposals.clone();
        p[0].start_ms = 1100;
        p[0].end_ms = 2900;
        align_proposals(&mut p, &a.transcript, 30, 10000).unwrap();
        assert_eq!((p[0].start_ms, p[0].end_ms), (1000, 3000));
        for (start, end) in [(-1, 3000), (0, i64::MAX), (3000, 2000), (1000, 31000)] {
            p = a.proposals.clone();
            p[0].start_ms = start;
            p[0].end_ms = end;
            assert!(align_proposals(&mut p, &a.transcript, 30, 10000).is_err());
        }
        p = a.proposals.clone();
        p[0].score = 101;
        assert!(validate(&p, 10000, 30).is_err());
    }
    #[test]
    fn rounded_limit_and_silent_boundaries_keep_complete_words() {
        let tr = Transcript {
            words: (0..61).map(|i| Word::new("word", Tick::from_units(i * 1000 + 100, 1000), Tick::from_units(i * 1000 + 900, 1000))).collect(),
            ..Default::default()
        };
        let proposal = |start_ms, end_ms| Proposal { parts: vec![], start_ms, end_ms, title: "Test".into(), score: 70, reason: "Phrase".into() };
        // The model used a 60s window; snapping outward would make it 60.8s.
        let mut p = vec![proposal(500, 60500), proposal(-1, 2000), proposal(500, i64::MAX)];
        align_proposals(&mut p, &tr, 60, 61000).unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].start_ms, p[0].end_ms), (100, 59900));
        validate(&p, 61000, 60).unwrap();
        // Silence longer than the previous 500ms tolerance is harmless.
        let tr = Transcript { words: vec![Word::new("Phrase", Tick::from_units(2200, 1000), Tick::from_units(4500, 1000))], ..Default::default() };
        let mut p = vec![proposal(0, 6000)];
        align_proposals(&mut p, &tr, 30, 7000).unwrap();
        assert_eq!((p[0].start_ms, p[0].end_ms), (2200, 4500));
        let mut p = vec![proposal(5000, 6000)];
        assert!(align_proposals(&mut p, &tr, 30, 7000).is_err());
    }
    #[test]
    fn aligned_suggestions_create_captioned_sequences_within_limit() {
        let mut s = fixture();
        {
            let mut result = lock(&s.shorts.as_ref().unwrap().result);
            let a = result.as_mut().unwrap();
            a.proposals[0].start_ms = 0;
            a.proposals[0].end_ms = 4000;
            align_proposals(&mut a.proposals, &a.transcript, 30, 10000).unwrap();
        }
        let made = s.execute("shorts.create", json!({"selected":[0]})).unwrap();
        let q = s.project.sequence(ItemId(made["sequences"][0].as_u64().unwrap())).unwrap();
        assert!(q.duration() >= Tick(2 * TICKS_PER_SECOND));
        assert!(q.duration() <= Tick(2 * TICKS_PER_SECOND) + Tick(q.settings.frame_rate.frame_duration().0 * 2));
        assert_eq!(q.caption_tracks[0].captions.len(), 1);
        q.check().unwrap();
    }
    #[test]
    fn every_layout_renders_all_frame_formats() {
        let mut s = fixture();
        for format in ["9:16", "1:1", "4:5", "16:9"] {
            for layout in ["fill", "background", "split", "auto"] {
                let v = s.execute("shorts.create", json!({"selected":[0],"options":{"format":format,"layout":layout}})).unwrap();
                let id = v["sequences"][0].as_u64().unwrap();
                s.execute("sequence.open", json!({"item":id})).unwrap();
                s.execute("playhead.set", json!({"seconds":0.4})).unwrap();
                let image = s.render_program(0.1).unwrap();
                assert!(image.px.iter().all(|x| x.is_finite()));
                assert!(image.px.chunks(4).any(|p| p[0] > 0.02 || p[1] > 0.02 || p[2] > 0.02));
                if std::env::var_os("SMOTRI_SHORTS_ARTIFACTS").is_some() && format == "9:16" {
                    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("shorts-{layout}.png"));
                    image::save_buffer(path, &image.to_rgba8(), image.w as u32, image.h as u32, image::ColorType::Rgba8).unwrap();
                }
            }
        }
        if std::env::var_os("SMOTRI_SHORTS_ARTIFACTS").is_some() {
            s.execute("file.saveAs", json!({"path":std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/shorts-verification.fcproj")}))
                .unwrap();
        }
    }
    #[test]
    fn batch_export_uses_individual_size_metadata_and_unique_paths() {
        let mut s = fixture();
        let v = s.execute("shorts.create", json!({"selected":[0],"options":{"versions":2}})).unwrap();
        let folder = std::env::temp_dir().join(format!("smotri-shorts-export-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for _ in 0..2 {
            s.execute("shorts.export", json!({"sequences":v["sequences"],"folder":folder,"start":false})).unwrap();
        }
        let q = &s.export_queue.items;
        assert_eq!(q.len(), 4);
        let paths: std::collections::BTreeSet<_> = q.iter().map(|i| &i.settings.path).collect();
        assert_eq!(paths.len(), 4);
        for i in q {
            assert_eq!(i.settings.frame_size, Some((1080, 1920)));
            assert!(i.settings.burn_captions);
            assert!(!i.settings.metadata.title.is_empty());
            assert!(i.settings.metadata.description.contains("Variant"));
        }
        std::fs::remove_dir(folder).unwrap();
    }
    struct FixedAnalyst;
    impl Analyst for FixedAnalyst {
        fn configured(&self) -> bool {
            true
        }
        fn save_key(&self, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn analyze(&self, _: &Transcript, _: u32, _: &AtomicBool) -> std::result::Result<Vec<Proposal>, String> {
            Ok(vec![Proposal { parts: vec![], start_ms: 100, end_ms: 600, title: "Test".into(), score: 50, reason: "Complete phrase".into() }])
        }
    }
    struct FailingAnalyst;
    impl Analyst for FailingAnalyst {
        fn configured(&self) -> bool {
            true
        }
        fn save_key(&self, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn analyze(&self, _: &Transcript, _: u32, _: &AtomicBool) -> std::result::Result<Vec<Proposal>, String> {
            Err("Temporary scoring failure".into())
        }
    }
    #[test]
    fn scoring_failure_keeps_transcription_for_retry() {
        let mut s = fixture();
        s.shorts = None;
        s.shorts_analyst = Some(Arc::new(FailingAnalyst));
        s.transcriber = Some(Arc::new(filmcraft_speech::FixedTranscriber {
            id: "fixed".into(),
            transcript: Transcript { words: vec![Word::new("Hello", Tick::from_units(100, 1000), Tick::from_units(600, 1000))], ..Default::default() },
        }));
        let source = s.state.active_sequence.unwrap();
        let q = Arc::make_mut(&mut s.project).sequence_mut(source).unwrap();
        for t in q.all_tracks_mut() {
            t.items.truncate(1);
            for c in &mut t.items {
                c.start = Tick::ZERO;
                c.duration = Tick(TICKS_PER_SECOND);
            }
        }
        q.markers.clear();
        for attempt in 0..2 {
            s.execute("shorts.analyze", json!({"duration":30,"analyst":"openai"})).unwrap();
            let deadline = web_time::Instant::now() + std::time::Duration::from_secs(30);
            while !s.jobs.last().unwrap().progress.finished.load(Ordering::Acquire) && web_time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let state = s.execute("shorts.status", json!({})).unwrap();
            assert_eq!(state["finished"], true);
            if attempt == 0 {
                assert!(state["error"].as_str().unwrap().contains("Temporary scoring failure"));
                assert!(s.execute("shorts.create", json!({"selected":[0]})).is_err());
                s.shorts_analyst = Some(Arc::new(FixedAnalyst));
                // Retrying transcription would yield no words and fail.
                s.transcriber = Some(Arc::new(filmcraft_speech::FixedTranscriber { id: "empty".into(), transcript: Transcript::default() }));
            } else {
                assert!(state["error"].is_null(), "{state}");
                assert_eq!(state["proposals"].as_array().unwrap().len(), 1);
            }
        }
    }
    #[test]
    fn analysis_background_is_read_only_and_reuses_transcript() {
        let mut s = fixture();
        s.shorts = None;
        s.shorts_analyst = Some(Arc::new(FixedAnalyst));
        s.transcriber = Some(Arc::new(filmcraft_speech::FixedTranscriber {
            id: "fixed".into(),
            transcript: Transcript { words: vec![Word::new("Hello", Tick(TICKS_PER_SECOND / 10), Tick(TICKS_PER_SECOND * 6 / 10))], ..Default::default() },
        }));
        let source = s.state.active_sequence.unwrap();
        let pr = Arc::make_mut(&mut s.project);
        let q = pr.sequence_mut(source).unwrap();
        for t in q.all_tracks_mut() {
            t.items.truncate(1);
            for c in &mut t.items {
                c.start = Tick::ZERO;
                c.duration = Tick(TICKS_PER_SECOND);
            }
        }
        q.markers.clear();
        let before = s.project.clone();
        for duration in [30, 60] {
            s.execute("shorts.analyze", json!({"duration":duration,"analyst":"openai"})).unwrap();
            let deadline = web_time::Instant::now() + std::time::Duration::from_secs(30);
            while !s.jobs.last().unwrap().progress.finished.load(Ordering::Acquire) && web_time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let state = s.execute("shorts.status", json!({})).unwrap();
            assert_eq!(state["finished"], true);
            assert!(state["error"].is_null(), "{state}");
            assert_eq!(state["proposals"].as_array().unwrap().len(), 1);
            assert!(Arc::ptr_eq(&s.project, &before));
        }
    }
}
