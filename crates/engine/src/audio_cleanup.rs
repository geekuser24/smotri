//! Reviewable, selection-bound audio cleanup. Analysis never edits the project.
use crate::{
    EngineError, Result, Session,
    commands::{CommandSpec, has_seq},
};
use filmcraft_project::{ClipId, ItemId, Project, TrackId};
use filmcraft_time::{Tick, TimeRange};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, atomic::Ordering},
};
use waveform::Waveform;
mod matching;
mod waveform;
pub(crate) use waveform::{MAX_QUIET_SPEECH_PROBABILITY, validate_probabilities};

fn err(s: impl Into<String>) -> EngineError {
    EngineError::Other(s.into())
}
fn lock<T>(v: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    v.lock().unwrap_or_else(|e| e.into_inner())
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Take {
    pub text: String,
    pub start: Tick,
    pub end: Tick,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Group {
    pub takes: Vec<Take>,
    pub resolved: bool,
    #[serde(default)]
    pub similarity_percent: f64,
}
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Analysis {
    pub ranges: Vec<TimeRange>,
    pub groups: Vec<Group>,
    pub threshold_db: f32,
    pub noise_db: f32,
    pub peak_db: f32,
    #[serde(default)]
    pub similarity_percent: f64,
    #[serde(skip)]
    pub candidates: Vec<Take>,
    #[serde(skip)]
    pub candidate_speakers: Vec<Option<u32>>,
}
pub struct Review {
    duplicates: bool,
    selection: Vec<ClipId>,
    snapshot: Arc<Project>,
    revision: u64,
    sequence: ItemId,
    tracks: Vec<TrackId>,
    excluded: HashSet<ClipId>,
    pub job: u64,
    result: Arc<Mutex<Option<Analysis>>>,
    pub analysis: Option<Analysis>,
    removed: Vec<TimeRange>,
}
impl Review {
    fn valid(&self, s: &Session) -> bool {
        self.revision == s.revision
            && Arc::ptr_eq(&self.snapshot, &s.project)
            && s.state.active_sequence == Some(self.sequence)
            && s.state.selection == self.selection
    }
    fn check(&self, s: &Session, p: &Value) -> Result<()> {
        if !self.valid(s) || p.get("job").is_some_and(|job| job.as_u64() != Some(self.job)) {
            return Err(err("Project, selection or analysis changed; analyze again"));
        }
        Ok(())
    }
    fn checked_analysis(&self, s: &Session, p: &Value) -> Result<&Analysis> {
        self.check(s, p)?;
        let a = self.analysis.as_ref().ok_or_else(|| err("Analysis is not complete"))?;
        if p.get("similarityPercent").is_some_and(|v| !self.duplicates || v.as_f64() != Some(a.similarity_percent)) {
            return Err(err("Take similarity changed; recalculate matches first"));
        }
        Ok(a)
    }
}
fn flag(p: &Value, key: &str, default: bool) -> Result<bool> {
    p.get(key).map_or(Ok(default), |v| v.as_bool().ok_or_else(|| err(format!("Invalid {key}"))))
}
fn number(p: &Value, key: &str, default: f64, min: f64, max: f64) -> Result<f64> {
    let v = match p.get(key) {
        None => default,
        Some(v) => v.as_f64().ok_or_else(|| err(format!("Invalid {key}")))?,
    };
    if !v.is_finite() || v < min || v > max {
        return Err(err(format!("{key} must be between {min} and {max}")));
    }
    Ok(v)
}
fn merged(mut ranges: Vec<TimeRange>) -> Vec<TimeRange> {
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<TimeRange> = Vec::new();
    for r in ranges {
        if let Some(last) = out.last_mut()
            && r.start <= last.end()
        {
            *last = TimeRange::from_bounds(last.start, last.end().max(r.end()));
        } else {
            out.push(r);
        }
    }
    out
}
fn start(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(err("Invalid audio cleanup parameters"));
    }
    if s.jobs.iter().any(|j| matches!(j.label.as_str(), "Find duplicate takes" | "Analyze silence") && !j.progress.finished.load(Ordering::Acquire)) {
        return Err(err("Wait for the previous analysis to stop"));
    }
    if s.audio_cleanup.as_ref().is_some_and(|r| s.jobs.iter().any(|j| j.id == r.job && !j.progress.finished.load(Ordering::Acquire))) {
        return Err(err("Analysis is already running"));
    }
    let similarity = number(p, "similarityPercent", matching::DEFAULT_SIMILARITY, 50., 100.)?;
    let threshold = number(p, "thresholdDb", -42., -80., -10.)? as f32;
    let minimum = number(p, "minimumMs", 400., 100., 10000.)? as usize;
    let padding = number(p, "paddingMs", 120., 40., 1000.)? as usize;
    let duplicates = flag(p, "duplicates", false)?;
    let protect = flag(p, "protectSpeech", false)? || duplicates;
    let auto = flag(p, "autoThreshold", true)?;
    let recognizer = if protect { Some(s.batch_transcriber().ok_or_else(|| err("Configure speech recognition in Settings before analysis"))?) } else { None };
    let prefs = &s.prefs.media_analysis;
    let language = prefs.default_language.trim();
    let options = filmcraft_speech::Options {
        language: (!prefs.language_auto_detect && !language.is_empty() && language != "auto").then(|| language.to_owned()),
        diarize: duplicates && prefs.speaker_labeling != "off",
        ..Default::default()
    };
    if s.state.selection.is_empty() {
        return Err(err("Select clips first"));
    }
    let ids: HashSet<_> = s.state.selection.iter().copied().collect();
    let sequence = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let mut q = s.active_sequence().ok_or(EngineError::NoSequence)?.clone();
    let links: HashSet<_> = q.all_tracks().flat_map(|t| &t.items).filter(|c| ids.contains(&c.id)).filter_map(|c| c.link).collect();
    let mut tracks = Vec::new();
    let mut spans = Vec::new();
    let selected = |c: &filmcraft_project::TrackItem| ids.contains(&c.id) || c.link.is_some_and(|l| links.contains(&l));
    let mut excluded = HashSet::new();
    let mut found = 0usize;
    for t in q.all_tracks_mut() {
        t.solo = false;
        let mut affected = false;
        let audio = t.kind == filmcraft_project::TrackKind::Audio;
        for c in t.items.iter().filter(|c| selected(c)) {
            found += usize::from(ids.contains(&c.id));
            affected = true;
            if t.locked || !c.enabled || c.reverse || !c.speed.is_finite() || c.speed <= 0. || c.frame_hold.is_some() {
                return Err(err("Select enabled, forward-playing clips on unlocked tracks"));
            }
            if c.start < Tick::ZERO || c.duration <= Tick::ZERO || c.start.0.checked_add(c.duration.0).is_none() {
                return Err(err("Invalid selected clip timing"));
            }
            if audio {
                if !t.enabled || t.muted {
                    return Err(err("Unmute and enable the selected audio tracks before analysis"));
                }
                spans.push(c.range());
            }
        }
        if affected {
            tracks.push(t.id);
            excluded.extend(t.items.iter().filter(|c| !selected(c)).map(|c| c.id));
        }
        if audio {
            t.items.retain(selected);
            filmcraft_edit::remove_orphan_transitions(t);
        }
    }
    if found != ids.len() {
        return Err(err("Selected clip missing"));
    }
    let spans = merged(spans);
    let first = spans.first().ok_or_else(|| err("Select an audio clip or its linked video"))?.start.to_units_floor(16000);
    let begin = Tick::from_units(first, 16000);
    let end = spans.last().ok_or_else(|| err("No clips"))?.end();
    let frames = (end - begin).to_units_floor(16000);
    if !(1..=16000 * 60 * 60 * 2).contains(&frames) {
        return Err(err("Select up to two hours of audio"));
    }
    q.settings.sample_rate = 16000;
    let snapshot = s.project.clone();
    let provider = s.media.full_res_provider(snapshot.clone(), s.services.clone()).recording();
    let id = s
        .jobs
        .iter()
        .map(|j| j.id)
        .chain(s.audio_cleanup.iter().map(|r| r.job))
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| err("No more job IDs available"))?;
    let job = crate::Job {
        id,
        label: if duplicates { "Find duplicate takes" } else { "Analyze silence" }.into(),
        progress: Default::default(),
        result: Default::default(),
    };
    let progress = job.progress.clone();
    let result = job.result.clone();
    let output: Arc<Mutex<Option<Analysis>>> = Arc::default();
    let out = output.clone();
    let work = move || {
        let run = || -> Result<Analysis> {
            let mut audio = Vec::new();
            if protect {
                audio.try_reserve_exact(frames as usize).map_err(|_| err("Not enough memory; analyze a shorter selection"))?;
            }
            let mut peaks = Vec::with_capacity((frames as usize).div_ceil(waveform::WINDOW));
            progress.total.store(100, Ordering::Relaxed);
            *lock(&progress.status) = "Rendering selected audio".into();
            let check_cancel = || if progress.cancel.load(Ordering::Relaxed) { Err(err("Cancelled")) } else { Ok(()) };
            // Each full chunk contains exactly 100 envelope windows. Local
            // silence analysis never needs to keep the full recording in RAM.
            for offset in (0..frames).step_by(16000) {
                check_cancel()?;
                let n = (frames - offset).min(16000);
                let buf = filmcraft_render::mixer::mix_graph(&snapshot, &q, first + offset, n as usize, &provider, None);
                waveform::append_peaks(&mut peaks, &buf.channels, n as usize)?;
                if protect {
                    audio.extend(filmcraft_speech::downmix(&buf.channels));
                }
                progress.done.store(((offset + n) * if protect { 60 } else { 95 } / frames) as u64, Ordering::Relaxed);
            }
            if !provider.offline_used().is_empty() || audio.iter().any(|v| !v.is_finite()) {
                return Err(err("Offline or invalid audio; nothing changed"));
            }
            check_cancel()?;
            let duration = Tick::from_units(frames, 16000);
            let (tr, speech) = if let Some(recognizer) = recognizer {
                let report = |base: u64, weight: f32, f: f32, status: &str| {
                    if f.is_finite() {
                        progress.done.fetch_max(base + (f.clamp(0., 1.) * weight) as u64, Ordering::Relaxed);
                    }
                    *lock(&progress.status) = status.chars().take(512).collect();
                    !progress.cancel.load(Ordering::Relaxed)
                };
                let tr = recognizer.transcribe(&audio, &options, &mut |f, status| report(60, 30., f, status)).map_err(|e| err(e.to_string()))?;
                check_cancel()?;
                waveform::validate_transcript(&tr, duration)?;
                let speech = recognizer.speech_probabilities(&audio, &mut |f, status| report(90, 5., f, status)).map_err(|e| err(e.to_string()))?;
                check_cancel()?;
                if let Some(probabilities) = &speech {
                    waveform::validate_probabilities(probabilities, peaks.len())?;
                }
                (Some(tr), speech)
            } else {
                (None, None)
            };
            drop(audio);
            check_cancel()?;
            progress.done.store(95, Ordering::Relaxed);
            *lock(&progress.status) = if duplicates { "Comparing takes" } else { "Finding silent intervals" }.into();
            let wave = Waveform { peaks: &peaks, speech: speech.as_deref(), begin, end: begin + duration, rate: q.settings.frame_rate, spans: &spans };
            let mut analysis = wave.levels(threshold, auto);
            if duplicates {
                analysis.similarity_percent = similarity;
                wave.find_takes(tr.as_ref().ok_or_else(|| err("No transcript"))?, &mut analysis, auto)?;
                analysis.groups = matching::group(&analysis.candidates, &analysis.candidate_speakers, similarity)?;
            } else {
                analysis.ranges = wave.silence(tr.as_ref(), analysis.threshold_db, minimum, padding);
            }
            check_cancel()?;
            Ok(analysis)
        };
        match run() {
            Ok(a) => {
                *lock(&out) = Some(a);
                *lock(&result) =
                    Some(Ok(filmcraft_export::Report { path: String::new(), frames: 0, seconds: 0., bytes: 0, render_fps: 0., extra_files: vec![] }));
            }
            Err(e) => {
                *lock(&result) = Some(Err(e.to_string()));
            }
        }
        progress.done.store(100, Ordering::Relaxed);
        progress.finished.store(true, Ordering::Release);
    };
    let guarded = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), work);
    std::thread::Builder::new().name("Audio cleanup".into()).spawn(guarded).map_err(|e| err(e.to_string()))?;
    s.audio_cleanup = Some(Review {
        duplicates,
        selection: s.state.selection.clone(),
        snapshot: s.project.clone(),
        revision: s.revision,
        sequence,
        tracks,
        excluded,
        job: id,
        result: output,
        analysis: None,
        removed: vec![],
    });
    s.jobs.push(job);
    Ok(json!({"job":id}))
}
/// Reuse safe waveform-bounded candidates; never send audio to the transcriber again.
fn regroup(s: &mut Session, p: &Value) -> Result<Value> {
    let minimum = number(p, "similarityPercent", matching::DEFAULT_SIMILARITY, 50., 100.)?;
    poll(s);
    s.audio_cleanup.as_ref().ok_or_else(|| err("Analyze selected clips first"))?.check(s, p)?;
    let r = s.audio_cleanup.as_mut().filter(|r| r.duplicates).ok_or_else(|| err("Analyze duplicate takes first"))?;
    if !r.removed.is_empty() {
        return Err(err("Takes have already been removed; analyze again before changing similarity"));
    }
    let a = r.analysis.as_mut().ok_or_else(|| err("Analysis is not complete"))?;
    let groups = matching::group(&a.candidates, &a.candidate_speakers, minimum)?;
    a.groups = groups;
    a.similarity_percent = minimum;
    Ok(json!({"groups":a.groups.len(), "similarityPercent":minimum}))
}

pub fn poll(s: &mut Session) {
    if let Some(r) = s.audio_cleanup.as_mut()
        && r.analysis.is_none()
    {
        r.analysis = lock(&r.result).take();
    }
}
pub fn inspect(s: &mut Session, _: &Value) -> Result<Value> {
    // Read the release flag before taking the result: a finished poll must
    // always observe its analysis or error, even if the worker just ended.
    let finished = s.audio_cleanup.as_ref().and_then(|r| s.jobs.iter().find(|j| j.id == r.job)).is_none_or(|j| j.progress.finished.load(Ordering::Acquire));
    poll(s);
    let Some(r) = s.audio_cleanup.as_ref() else { return Ok(Value::Null) };
    let job = s.jobs.iter().find(|j| j.id == r.job);
    let error = job.and_then(|j| lock(&j.result).as_ref().and_then(|v| v.as_ref().err().cloned()));
    let valid = r.valid(s);
    Ok(json!({
        "canRegroup":valid && r.duplicates && r.removed.is_empty() && r.analysis.is_some(),
        "candidateCount":r.analysis.as_ref().map_or(0, |a| a.candidates.len()),
        "duplicates":r.duplicates,"job":r.job,"analysis":r.analysis,"error":error,
        "finished":finished,
        "progress":job.map(|j|j.progress.done.load(Ordering::Relaxed)),
        "status":job.map(|j|lock(&j.progress.status).clone()).unwrap_or_default(),
        "valid":valid
    }))
}
fn mapped(t: Tick, removed: &[TimeRange]) -> Tick {
    t - removed.iter().filter(|r| r.end() <= t).map(|r| r.duration).fold(Tick::ZERO, |a, b| a + b)
}

fn range_index(value: &Value, count: usize) -> Result<usize> {
    value.as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < count).ok_or_else(|| err("Invalid silence range index"))
}

/// Exclusions address the original review order, before merging or rippling.
/// Validate the entire list before producing any edit.
fn silence_cuts(ranges: &[TimeRange], exclude: Option<&Value>) -> Result<Vec<TimeRange>> {
    let Some(exclude) = exclude else { return Ok(ranges.to_vec()) };
    let indices = exclude.as_array().ok_or_else(|| err("exclude must be an array of silence range indices"))?;
    if indices.len() > ranges.len() {
        return Err(err("Too many excluded silence ranges"));
    }
    let mut skipped = HashSet::new();
    for index in indices {
        if !skipped.insert(range_index(index, ranges.len())?) {
            return Err(err("Duplicate silence range index in exclude"));
        }
    }
    Ok(ranges.iter().enumerate().filter_map(|(i, r)| (!skipped.contains(&i)).then_some(*r)).collect())
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    poll(s);
    let review = s.audio_cleanup.as_ref().ok_or_else(|| err("Analyze selected clips first"))?;
    let analysis = review.checked_analysis(s, p)?;
    if !p.is_object()
        || p.get("range").is_some()
        || review.duplicates != p.get("group").is_some()
        || review.duplicates && p.get("exclude").is_some()
        || !review.duplicates && (p.get("keep").is_some() || p.get("take").is_some())
    {
        return Err(err("Choose a duplicate group and take, or apply the current silence analysis"));
    }
    let group = if let Some(g) = p.get("group") { Some(g.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| err("Invalid group"))?) } else { None };
    let original = if let Some(g) = group {
        let group = analysis.groups.get(g).filter(|g| !g.resolved).ok_or_else(|| err("Group already resolved or missing"))?;
        let keep = p
            .get("keep")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .filter(|i| *i < group.takes.len())
            .ok_or_else(|| err("Choose a take to keep"))?;
        group.takes.iter().enumerate().filter(|(i, _)| *i != keep).map(|(_, t)| TimeRange::from_bounds(t.start, t.end)).collect()
    } else {
        silence_cuts(&analysis.ranges, p.get("exclude"))?
    };
    if original.is_empty() || original.iter().any(|r| r.is_empty() || r.start < Tick::ZERO || review.removed.iter().any(|old| r.overlaps(old))) {
        return Err(err("No valid cuts left to apply"));
    }
    let original = merged(original);
    let ranges: Vec<_> = original.iter().map(|r| TimeRange::from_bounds(mapped(r.start, &review.removed), mapped(r.end(), &review.removed))).collect();
    let tracks = review.tracks.clone();
    let excluded = review.excluded.clone();
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
    // extract can split two boundaries and allocate a link and clip ID for each.
    let max_ids = (ranges.len() as u64).saturating_mul(tracks.len() as u64).saturating_mul(4);
    if s.project.next_id.checked_add(max_ids).is_none() {
        return Err(err("Not enough project IDs to split the selected clips"));
    }
    let overlaps = |span: TimeRange| ranges.get(ranges.partition_point(|r| r.end() <= span.start)).is_some_and(|r| span.overlaps(r));
    let mut ripple_by_link = HashMap::new();
    for t in seq.all_tracks() {
        let affected = tracks.contains(&t.id);
        if affected && t.locked {
            return Err(err("Unlock the selected tracks"));
        }
        if affected && t.transitions.iter().any(|tr| overlaps(tr.range())) {
            return Err(err("A cut overlaps a transition; narrow the selection"));
        }
        for c in &t.items {
            if affected && excluded.contains(&c.id) && overlaps(c.range()) {
                return Err(err("A cut overlaps an unselected clip; select it too or narrow the selection"));
            }
            // Ripple on one selected track must never silently desync a later
            // unselected video from its audio on an unaffected track.
            if let Some(link) = c.link
                && (!affected || excluded.contains(&c.id))
            {
                let shift = if affected { ranges.partition_point(|r| r.end() <= c.start) } else { 0 };
                if ripple_by_link.insert(link, shift).is_some_and(|other| other != shift) {
                    return Err(err("Ripple would desynchronize linked clips; include their tracks in the selection"));
                }
            }
        }
    }
    s.edit_sequence("Audio cleanup", |q, ctx, _| {
        let saved: Vec<_> = q.all_tracks().map(|t| (t.id, t.sync_lock)).collect();
        let captions: Vec<_> = q.caption_tracks.iter().map(|t| t.sync_lock).collect();
        for t in q.all_tracks_mut() {
            t.sync_lock = false;
        }
        for t in &mut q.caption_tracks {
            t.sync_lock = false;
        }
        for r in ranges.iter().rev() {
            filmcraft_edit::extract(q, &tracks, *r, ctx);
        }
        for t in q.all_tracks_mut() {
            t.sync_lock = saved.iter().find(|(id, _)| *id == t.id).is_some_and(|(_, v)| *v);
        }
        for (t, v) in q.caption_tracks.iter_mut().zip(captions) {
            t.sync_lock = v;
        }
        // 5 ms edge fades prevent clicks without modifying existing volume automation.
        let mut deleted = Tick::ZERO;
        let mut joins = HashSet::new();
        for r in &ranges {
            joins.insert(r.start - deleted);
            deleted += r.duration;
        }
        for t in &mut q.audio_tracks {
            if !tracks.contains(&t.id) {
                continue;
            }
            for c in &mut t.items {
                if excluded.contains(&c.id) {
                    continue;
                }
                let fi = joins.contains(&c.start);
                let fo = joins.contains(&c.end());
                if !fi && !fo {
                    continue;
                }
                filmcraft_project::cleanup_fades::add(c, fi, fo);
            }
        }
        Ok(())
    })?;
    if let Some(r) = s.audio_cleanup.as_mut() {
        r.snapshot = s.project.clone();
        r.revision = s.revision;
        r.selection = s.state.selection.clone();
        r.removed.extend(original);
        r.removed = merged(std::mem::take(&mut r.removed));
        if let Some(a) = r.analysis.as_mut() {
            if let Some(g) = group {
                if let Some(g) = a.groups.get_mut(g) {
                    g.resolved = true;
                }
            } else {
                a.ranges.clear();
            }
        }
    }
    Ok(json!({"removed":ranges.len()}))
}
fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    poll(s);
    let r = s.audio_cleanup.as_ref().ok_or_else(|| err("Analyze first"))?;
    let analysis = r.checked_analysis(s, p)?;
    if p.get("exclude").is_some() || r.duplicates && p.get("range").is_some() {
        return Err(err("Choose a silence range or a duplicate take to preview"));
    }
    if !r.duplicates {
        if ["group", "take", "keep"].into_iter().any(|key| p.get(key).is_some()) {
            return Err(err("Choose a silence range to preview"));
        }
        let index = range_index(p.get("range").ok_or_else(|| err("Choose a silence range to preview"))?, analysis.ranges.len())?;
        let range = analysis.ranges.get(index).ok_or_else(|| err("Silence range missing"))?;
        return Ok(json!({"start":range.start, "end":range.end()}));
    }
    let g = p.get("group").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| err("Invalid group"))?;
    let t = p.get("take").and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok()).ok_or_else(|| err("Invalid take"))?;
    let take = analysis.groups.get(g).filter(|g| !g.resolved).and_then(|g| g.takes.get(t)).ok_or_else(|| err("Take missing"))?;
    Ok(json!({"start":mapped(take.start,&r.removed),"end":mapped(take.end,&r.removed)}))
}
fn cancel(s: &mut Session, _: &Value) -> Result<Value> {
    if let Some(r) = s.audio_cleanup.take()
        && let Some(j) = s.jobs.iter().find(|j| j.id == r.job)
    {
        j.progress.cancel.store(true, Ordering::Relaxed);
    }
    Ok(Value::Null)
}
pub fn commands() -> Vec<CommandSpec> {
    [
    ("audioCleanup.analyze","Analyze selected audio",start as fn(&mut Session,&Value)->Result<Value>),
    ("audioCleanup.inspect","Inspect audio cleanup",inspect), ("audioCleanup.apply","Apply audio cleanup",apply),
    ("audioCleanup.regroup","Regroup duplicate takes",regroup),("audioCleanup.preview","Preview silence or take",preview),("audioCleanup.cancel","Cancel audio cleanup",cancel),
].into_iter().map(|(id,label,run)|CommandSpec{id,label,menu:&[],shortcut:None,params:r#"{"job":integer?,"similarityPercent":number?,"thresholdDb":number?,"minimumMs":number?,"paddingMs":number?,"autoThreshold":bool?,"protectSpeech":bool?,"duplicates":bool?,"group":integer?,"keep":integer?,"take":integer?,"range":integer?,"exclude":[integer]?}"#,enabled:has_seq,run,journal:false}).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_project::{Transcript, Word};
    use filmcraft_time::{FrameRate, TICKS_PER_SECOND};
    fn ms(n: i64) -> Tick {
        Tick::from_units(n, 1000)
    }
    fn analyze(
        audio: &[f32],
        tr: Option<&Transcript>,
        begin: Tick,
        frame: Tick,
        spans: &[TimeRange],
        threshold: f32,
        auto: bool,
        minimum: usize,
        padding: usize,
    ) -> Analysis {
        let mut peaks = vec![];
        waveform::append_peaks(&mut peaks, &[audio.to_vec()], audio.len()).unwrap();
        let wave = Waveform {
            peaks: &peaks,
            speech: None,
            begin,
            end: begin + Tick::from_units(audio.len() as i64, 16000),
            rate: FrameRate::new(TICKS_PER_SECOND, frame.0),
            spans,
        };
        let mut a = wave.levels(threshold, auto);
        a.ranges = wave.silence(tr, a.threshold_db, minimum, padding);
        a
    }
    fn find_takes(tr: &Transcript, audio: &[f32], begin: Tick, frame: Tick, spans: &[TimeRange], threshold: f32) -> Vec<Take> {
        let mut peaks = vec![];
        waveform::append_peaks(&mut peaks, &[audio.to_vec()], audio.len()).unwrap();
        let wave = Waveform {
            peaks: &peaks,
            speech: None,
            begin,
            end: begin + Tick::from_units(audio.len() as i64, 16000),
            rate: FrameRate::new(TICKS_PER_SECOND, frame.0),
            spans,
        };
        let mut a = wave.levels(threshold, false);
        wave.find_takes(tr, &mut a, false).unwrap();
        a.candidates
    }
    #[test]
    fn silence_respects_quiet_voice_padding_and_selected_spans() {
        let mut audio = vec![0f32; 16000 * 4];
        audio[0..8000].fill(0.05);
        audio[32000..40000].fill(0.003);
        let spans = vec![TimeRange::from_bounds(ms(0), ms(3000))];
        let a = analyze(&audio, None, Tick::ZERO, ms(10), &spans, -60., false, 200, 120);
        assert!(!a.ranges.is_empty());
        assert!(a.ranges.iter().all(|r| r.start >= ms(620) && r.end() <= ms(3000)));
        assert!(!a.ranges.iter().any(|r| r.start < ms(2500) && r.end() > ms(2000)));
        let tr = Transcript { words: vec![Word::new("quiet", ms(1000), ms(1300))], ..Default::default() };
        let a = analyze(&audio, Some(&tr), Tick::ZERO, ms(10), &spans, -30., false, 200, 120);
        assert!(!a.ranges.iter().any(|r| r.start < ms(1500) && r.end() > ms(850)));
    }
    #[test]
    fn inter_clip_gaps_do_not_set_noise_or_consume_padding() {
        let mut audio = vec![0f32; 16000 * 8];
        audio[..16000].fill(0.001);
        audio[7 * 16000..].fill(0.001);
        audio[..3200].fill(0.1);
        audio[8 * 16000 - 3200..].fill(0.1);
        let spans = [TimeRange::new(ms(10000), ms(1000)), TimeRange::new(ms(17000), ms(1000))];
        let a = analyze(&audio, None, ms(10000), ms(40), &spans, -42., true, 200, 120);
        assert!((a.noise_db + 60.).abs() < 0.01);
        assert!((a.threshold_db + 54.).abs() < 0.01);
        assert_eq!(a.ranges, [TimeRange::from_bounds(ms(10320), ms(10880)), TimeRange::from_bounds(ms(17120), ms(17680))]);
    }

    #[test]
    fn exact_frame_alignment_at_nonzero_offset_and_fractional_rate() {
        let mut peaks = vec![0.; 300];
        peaks[..50].fill(0.1);
        peaks[240..].fill(0.1);
        let begin = ms(5_619_374);
        let rate = FrameRate::new(37_516, 1000);
        let wave = Waveform { peaks: &peaks, speech: None, begin, end: begin + ms(3000), rate, spans: &[TimeRange::new(begin, ms(3000))] };
        let cuts = wave.silence(None, -42., 400, 120);
        assert_eq!(cuts.len(), 1);
        for at in [cuts[0].start, cuts[0].end()] {
            assert_eq!(rate.snap(at), at);
        }
        assert!(cuts[0].start >= begin + ms(620));
        assert!(cuts[0].end() <= begin + ms(2280));
    }
    #[test]
    fn stereo_peak_partial_windows_and_invalid_channels() {
        let mut peaks = vec![];
        waveform::append_peaks(&mut peaks, &[vec![0.02; 161], vec![-0.02; 161]], 161).unwrap();
        assert_eq!(peaks, [0.02, 0.02]);
        for channels in [vec![], vec![vec![0.]; 2], vec![vec![f32::NAN; 161]], vec![vec![f32::INFINITY; 161]]] {
            assert!(waveform::append_peaks(&mut peaks, &channels, 161).is_err());
        }
        let spans = [TimeRange::new(Tick::ZERO, ms(1000))];
        assert!(analyze(&[0.02; 16000], None, Tick::ZERO, ms(10), &spans, -10., false, 100, 40).ranges.is_empty());
    }

    #[test]
    fn empty_or_malformed_speech_is_never_an_edit_plan() {
        for words in [
            vec![],
            vec![Word::new("...", ms(100), ms(300))],
            vec![Word::new("test", ms(500), ms(500))],
            vec![Word::new("test", ms(-1), ms(30))],
            vec![Word::new("test", ms(20), ms(1001))],
            vec![Word::new("first", ms(20), ms(500)), Word::new("next", ms(400), ms(600))],
        ] {
            let tr = Transcript { words, ..Default::default() };
            assert!(waveform::validate_transcript(&tr, ms(1000)).is_err());
        }
    }

    #[test]
    fn snapped_edits_are_quiet_and_do_not_overlap_the_next_take() {
        let mut tr = Transcript::default();
        let mut audio = vec![0.; 16000 * 4];
        for offset in [530, 1830] {
            for (i, text) in ["наш", "новый", "дубль"].iter().enumerate() {
                let a = offset + i as i64 * 300;
                tr.words.push(Word::new(*text, ms(a), ms(a + 200)));
                audio[(a * 16) as usize..((a + 200) * 16) as usize].fill(0.15);
            }
        }
        // The nominal 430 ms quiet point snaps to 400 ms, on a transient.
        audio[395 * 16..405 * 16].fill(0.15);
        let spans = [TimeRange::new(ms(6000), ms(4000))];
        let takes = find_takes(&tr, &audio, ms(6000), ms(40), &spans, -42.);
        assert_eq!(takes.len(), 2);
        assert_eq!(takes[0].start, ms(6360));
        assert!(takes[0].end <= takes[1].start);
        assert!(find_takes(&tr, &vec![0.; audio.len()], ms(6000), ms(40), &spans, -42.).is_empty());
        // A speaker change inside a phrase makes that take unsafe.
        tr.words[1].speaker = Some(1);
        assert_eq!(find_takes(&tr, &audio, ms(6000), ms(40), &spans, -42.).len(), 1);
    }
    #[test]
    fn duplicates_are_ordered_and_waveform_bounded() {
        let mut tr = Transcript::default();
        let mut audio = vec![0f32; 16000 * 6];
        for offset in [500, 3000] {
            for (i, text) in ["это", "наш", "новый", "дубль."].iter().enumerate() {
                let a = offset + i as i64 * 300;
                tr.words.push(Word::new(*text, ms(a), ms(a + 250)));
                audio[(a * 16) as usize..((a + 250) * 16) as usize].fill(0.2);
            }
        }
        let spans = [TimeRange::from_bounds(ms(0), ms(6000))];
        let takes = find_takes(&tr, &audio, Tick::ZERO, ms(40), &spans, -42.);
        let g = matching::group(&takes, &[], 80.).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].takes.len(), 2);
        assert!(g[0].takes[0].start <= ms(400));
        assert!(g[0].takes[0].end >= ms(1750));
        assert!(find_takes(&tr, &vec![0.2; audio.len()], Tick::ZERO, ms(40), &spans, -42.).is_empty());
    }
    #[test]
    fn word_timestamps_alone_cannot_split_a_spoken_phrase() {
        let mut tr = Transcript::default();
        let mut audio = vec![0f32; 16000 * 8];
        for offset in [500, 4500] {
            for (i, text) in ["выдели", "второй", "клип"].iter().enumerate() {
                let a = offset + i as i64 * 720;
                tr.words.push(Word::new(*text, ms(a), ms(a + 200)));
                let tail = if i < 2 { 560 } else { 200 };
                audio[(a * 16) as usize..((a + tail) * 16) as usize].fill(0.2);
            }
        }
        let takes = find_takes(&tr, &audio, Tick::ZERO, ms(40), &[TimeRange::from_bounds(ms(0), ms(8000))], -42.);
        assert_eq!(takes.len(), 2);
        assert_eq!(matching::group(&takes, &[], 100.).unwrap().len(), 1);
    }
    #[test]
    fn sentence_punctuation_does_not_split_a_continuous_take() {
        let mut tr = Transcript::default();
        let mut audio = vec![0f32; 16000 * 6];
        for (offset, words) in [(500, ["Это.", "Наш,", "новый", "дубль!"]), (3000, ["это", "наш", "новый", "дубль"])] {
            for (i, text) in words.iter().enumerate() {
                let a = offset + i as i64 * 300;
                tr.words.push(Word::new(*text, ms(a), ms(a + 250)));
                audio[(a * 16) as usize..((a + 250) * 16) as usize].fill(0.2);
            }
        }
        let takes = find_takes(&tr, &audio, Tick::ZERO, ms(40), &[TimeRange::from_bounds(ms(0), ms(6000))], -42.);
        let groups = matching::group(&takes, &[], 100.).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].takes.len(), 2);
        assert_eq!(groups[0].similarity_percent, 100.);
    }
    fn review(s: &mut Session, analysis: Analysis) {
        let q = s.active_sequence().unwrap();
        let c = q.video_tracks[0].items[0].id;
        let ids = crate::commands::with_links(s, &[c]);
        let tracks: Vec<_> = q.all_tracks().filter(|t| t.items.iter().any(|c| ids.contains(&c.id))).map(|t| t.id).collect();
        let excluded = q.all_tracks().filter(|t| tracks.contains(&t.id)).flat_map(|t| &t.items).filter(|c| !ids.contains(&c.id)).map(|c| c.id).collect();
        s.audio_cleanup = Some(Review {
            duplicates: !analysis.groups.is_empty(),
            selection: s.state.selection.clone(),
            snapshot: s.project.clone(),
            revision: s.revision,
            sequence: s.state.active_sequence.unwrap(),
            tracks,
            excluded,
            job: 0,
            result: Arc::default(),
            analysis: Some(analysis),
            removed: vec![],
        });
    }
    #[test]
    fn selected_cleanup_preserves_other_tracks_and_undo() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let before = s.project.clone();
        let unrelated = s.active_sequence().unwrap().audio_tracks[1].clone();
        review(&mut s, Analysis { ranges: vec![TimeRange::from_bounds(ms(1200), ms(2000))], ..Default::default() });
        s.execute("audioCleanup.apply", json!({})).unwrap();
        assert_eq!(s.active_sequence().unwrap().audio_tracks[1], unrelated);
        assert_ne!(s.project, before);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        assert!(s.execute("audioCleanup.apply", json!({})).is_err());
    }

    #[test]
    fn preview_and_exclude_silences_use_review_indices_and_undo_as_one_edit() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let before = s.project.clone();
        let ranges = vec![
            TimeRange::new(ms(200), ms(400)), // overlaps the opening transition
            TimeRange::new(ms(1200), ms(500)),
            TimeRange::new(ms(2200), ms(400)),
            TimeRange::new(ms(3000), ms(600)),
        ];
        review(&mut s, Analysis { ranges: ranges.clone(), ..Default::default() });
        for (i, r) in ranges.iter().enumerate() {
            let bounds = s.execute("audioCleanup.preview", json!({"job":0,"range":i})).unwrap();
            assert_eq!(bounds, json!({"start":r.start,"end":r.end()}));
        }
        assert!(s.execute("audioCleanup.apply", json!({"job":0,"exclude":[]})).is_err());
        assert!(Arc::ptr_eq(&before, &s.project));
        let applied = s.execute("audioCleanup.apply", json!({"job":0,"exclude":[2,0]})).unwrap();
        assert_eq!(applied["removed"], 2);
        let q = s.active_sequence().unwrap();
        // The middle pause remains intact on both linked clips after the first ripple.
        for t in [&q.video_tracks[0], &q.audio_tracks[0]] {
            let clips = &t.items;
            assert_eq!(clips[0].end(), ms(1200));
            assert_eq!(clips[1].start, ms(1200));
            assert_eq!(clips[1].source_in, clips[0].source_in + ms(1700));
            assert_eq!(clips[1].duration, ms(1300));
            assert_eq!(clips[2].start, ms(2500));
            assert_eq!(clips[2].source_in, clips[0].source_in + ms(3600));
        }
        assert_eq!(q.video_tracks[0].items[1].link, q.audio_tracks[0].items[1].link);
        assert_eq!(inspect(&mut s, &Value::Null).unwrap()["analysis"]["ranges"], json!([]));
        assert!(s.execute("audioCleanup.preview", json!({"job":0,"range":2})).is_err());
        assert!(s.execute("audioCleanup.apply", json!({"job":0})).is_err());
        s.execute("edit.undo", json!({})).unwrap();
        assert!(Arc::ptr_eq(&before, &s.project));
        assert_eq!(inspect(&mut s, &Value::Null).unwrap()["valid"], false);
    }

    #[test]
    fn invalid_or_empty_silence_selection_cannot_delete_anything() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let before = s.project.clone();
        let ranges = vec![TimeRange::new(ms(1200), ms(500)), TimeRange::new(ms(2200), ms(400))];
        review(&mut s, Analysis { ranges: ranges.clone(), ..Default::default() });
        for value in [Value::Null, json!("1"), json!(false), json!(-1), json!(1.5), json!(2), json!(u64::MAX), json!([1])] {
            assert!(s.execute("audioCleanup.preview", json!({"job":0,"range":value})).is_err());
            assert!(s.execute("audioCleanup.apply", json!({"job":0,"exclude":[0,value]})).is_err());
        }
        for invalid in [
            json!({"exclude":null}),
            json!({"exclude":0}),
            json!({"exclude":"1"}),
            json!({"exclude":[0,0]}),
            json!({"exclude":[0,1]}),
            json!({"exclude":[0,1,1]}),
            json!({"range":0}),
            json!({"job":1,"exclude":[0]}),
        ] {
            assert!(s.execute("audioCleanup.apply", invalid).is_err());
        }
        for invalid in [json!({}), json!({"job":1,"range":0}), json!({"group":0,"take":0,"range":0}), json!({"range":0,"exclude":[1]})] {
            assert!(s.execute("audioCleanup.preview", invalid).is_err());
        }
        assert!(Arc::ptr_eq(&before, &s.project));
        assert_eq!(inspect(&mut s, &Value::Null).unwrap()["analysis"]["ranges"], json!(ranges));
        assert_eq!(s.execute("audioCleanup.apply", json!({"job":0,"exclude":[]})).unwrap()["removed"], 2);
    }

    #[test]
    fn guard_review_job_revision_and_empty_apply() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let before = s.project.clone();
        let cuts = Analysis { ranges: vec![TimeRange::from_bounds(ms(1200), ms(2000))], ..Default::default() };
        review(&mut s, cuts.clone());
        for p in [json!({"job":1}), json!({"job":"0"}), json!({"keep":0}), json!([])] {
            assert!(s.execute("audioCleanup.apply", p).is_err());
        }
        s.edit("intervening edit", |p, _| {
            p.name = "changed".into();
            Ok(())
        })
        .unwrap();
        s.undo().unwrap();
        assert!(Arc::ptr_eq(&before, &s.project));
        assert_eq!(inspect(&mut s, &Value::Null).unwrap()["valid"], false);
        assert!(s.execute("audioCleanup.apply", json!({"job":0})).is_err());
        review(&mut s, cuts);
        s.execute("audioCleanup.apply", json!({"job":0})).unwrap();
        let q = s.active_sequence().unwrap();
        let v = &q.video_tracks[0].items;
        let a = &q.audio_tracks[0].items;
        assert_eq!(a[1].link, v[1].link);
        assert_ne!(a[1].link, a[0].link);
        assert_eq!(a[1].start, v[1].start);
        assert_eq!(a[1].source_in, a[0].source_in + ms(2000));
        assert_eq!(v[1].source_in, v[0].source_in + ms(2000));
        let after = s.project.clone();
        assert!(s.execute("audioCleanup.apply", json!({})).is_err());
        assert!(Arc::ptr_eq(&after, &s.project));
    }

    #[test]
    fn refuse_cutting_unselected_clips_or_desynchronizing_later_links() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let before = s.project.clone();
        let transition = TimeRange::new(ms(100), ms(500));
        review(&mut s, Analysis { ranges: vec![transition], ..Default::default() });
        let why = s.execute("audioCleanup.apply", json!({})).unwrap_err();
        assert!(why.to_string().contains("transition"));
        let range = TimeRange::new(ms(1200), ms(500));
        review(&mut s, Analysis { ranges: vec![range], ..Default::default() });
        let audio = s.active_sequence().unwrap().audio_tracks[0].id;
        let first = s.active_sequence().unwrap().audio_tracks[0].items[0].id;
        s.audio_cleanup.as_mut().unwrap().excluded.insert(first);
        assert!(s.execute("audioCleanup.apply", json!({})).is_err());
        review(&mut s, Analysis { ranges: vec![range], ..Default::default() });
        s.audio_cleanup.as_mut().unwrap().tracks.retain(|t| *t != audio);
        assert!(s.execute("audioCleanup.apply", json!({})).is_err());
        assert!(Arc::ptr_eq(&before, &s.project));
    }
    #[test]
    fn duplicate_pages_remap_and_each_decision_is_undoable() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let take = |a, b| Take { text: "same take words".into(), start: ms(a), end: ms(b) };
        review(
            &mut s,
            Analysis {
                groups: vec![
                    Group { takes: vec![take(1100, 1500), take(1550, 1950)], resolved: false, similarity_percent: 100. },
                    Group { takes: vec![take(2000, 2400), take(3000, 3400)], resolved: false, similarity_percent: 100. },
                ],
                ..Default::default()
            },
        );
        s.execute("audioCleanup.apply", json!({"group":0,"keep":0})).unwrap();
        let first = s.project.clone();
        let v = s.execute("audioCleanup.preview", json!({"group":1,"take":0})).unwrap();
        assert_eq!(v["start"], json!(ms(1600)));
        assert!(s.execute("audioCleanup.apply", json!({"group":0,"keep":1})).is_err());
        s.execute("audioCleanup.apply", json!({"group":1,"keep":1})).unwrap();
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, first);
    }
    #[test]
    fn threshold_regroups_cached_takes_without_transcription_or_project_edits() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        s.transcriber = None;
        let takes = vec![
            Take { text: "сегодня мы покажем новый редактор".into(), start: ms(1100), end: ms(1500) },
            Take { text: "сегодня мы покажем крутой редактор".into(), start: ms(2000), end: ms(2400) },
        ];
        review(&mut s, Analysis { candidates: takes, similarity_percent: 100., ..Default::default() });
        s.audio_cleanup.as_mut().unwrap().duplicates = true;
        let before = s.project.clone();
        let jobs = s.jobs.len();
        for value in [json!(-1), json!(101), json!("80"), Value::Null, json!([])] {
            assert!(s.execute("audioCleanup.regroup", json!({"similarityPercent":value})).is_err());
        }
        assert_eq!(s.execute("audioCleanup.regroup", json!({"similarityPercent":80})).unwrap()["groups"], 1);
        assert_eq!(s.execute("audioCleanup.regroup", json!({"similarityPercent":81})).unwrap()["groups"], 0);
        assert_eq!(s.execute("audioCleanup.regroup", json!({"similarityPercent":80})).unwrap()["groups"], 1);
        assert_eq!(s.jobs.len(), jobs);
        assert!(Arc::ptr_eq(&s.project, &before));
        assert!(s.execute("audioCleanup.preview", json!({"job":0,"similarityPercent":81,"group":0,"take":1})).is_err());
        assert!(s.execute("audioCleanup.regroup", json!({"job":1,"similarityPercent":81})).is_err());
        assert!(s.execute("audioCleanup.apply", json!({"job":0,"similarityPercent":81,"group":0,"keep":1})).is_err());
        assert!(s.execute("audioCleanup.apply", json!({"job":0,"group":0,"keep":1,"exclude":[]})).is_err());
        assert!(s.execute("audioCleanup.preview", json!({"job":0,"group":0,"take":1,"range":0})).is_err());
        assert!(s.execute("audioCleanup.apply", json!({})).is_err());
        assert!(Arc::ptr_eq(&s.project, &before));
        let p = s.execute("audioCleanup.preview", json!({"job":0,"similarityPercent":80,"group":0,"take":1})).unwrap();
        assert_eq!(p["start"], json!(ms(2000)));
        s.execute("audioCleanup.apply", json!({"group":0,"keep":1})).unwrap();
        let after = s.project.clone();
        assert!(!Arc::ptr_eq(&after, &before));
        assert!(s.execute("audioCleanup.regroup", json!({"similarityPercent":90})).is_err());
        assert_eq!(s.project, after);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        assert!(s.execute("audioCleanup.regroup", json!({"similarityPercent":80})).is_err());
    }
    #[test]
    fn recognized_takes_use_settings_and_nonzero_sequence_time() {
        struct Recognizer(Transcript);
        impl filmcraft_speech::Transcriber for Recognizer {
            fn id(&self) -> String {
                "fixture".into()
            }
            fn transcribe(
                &self,
                _: &[f32],
                opts: &filmcraft_speech::Options,
                _: filmcraft_speech::ProgressFn,
            ) -> std::result::Result<Transcript, filmcraft_speech::SpeechError> {
                if opts.language.as_deref() != Some("ru") || opts.diarize {
                    return Err(filmcraft_speech::SpeechError::Model("wrong transcription settings".into()));
                }
                Ok(self.0.clone())
            }
        }
        let mut s = Session::default();
        s.execute("file.newSequence", json!({"audio":1,"video":1})).unwrap();
        let mut audio = vec![0f32; 16000 * 6];
        let mut tr = Transcript::default();
        for offset in [500, 3000] {
            for (i, text) in ["наш", "новый", "дубль"].iter().enumerate() {
                let a = offset + i as i64 * 300;
                tr.words.push(Word::new(*text, ms(a), ms(a + 200)));
                audio[(a * 16) as usize..((a + 200) * 16) as usize].fill(0.15);
            }
        }
        let bytes: Arc<[u8]> = filmcraft_media::wav::write_wav16(&audio, 1, 16000).into();
        let item = crate::commands::import_bytes(&mut s, "/cleanup-fixture.wav", bytes, None).unwrap();
        let placed = s.execute("timeline.place", json!({"item":item.0,"audioTrack":"A1","seconds":9})).unwrap();
        s.execute("timeline.select", json!({"clips":placed["clips"]})).unwrap();
        s.prefs.media_analysis.default_language = "ru".into();
        s.prefs.media_analysis.language_auto_detect = false;
        s.prefs.media_analysis.speaker_labeling = "off".into();
        let before = s.project.clone();
        let start = s.active_sequence().unwrap().audio_tracks[0].items[0].start;
        for transcript in [Transcript::default(), tr] {
            let empty = transcript.words.is_empty();
            s.transcriber = Some(Arc::new(Recognizer(transcript)));
            let job = s.execute("audioCleanup.analyze", json!({"protectSpeech":true,"duplicates":!empty})).unwrap()["job"].clone();
            let until = web_time::Instant::now() + std::time::Duration::from_secs(30);
            let v = loop {
                let v = inspect(&mut s, &Value::Null).unwrap();
                if v["finished"] == true {
                    break v;
                }
                assert!(web_time::Instant::now() < until);
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            assert!(Arc::ptr_eq(&before, &s.project));
            if empty {
                assert!(v["error"].as_str().unwrap().contains("No speech"));
                assert!(s.execute("audioCleanup.apply", json!({"job":job})).is_err());
                continue;
            }
            assert!(v["error"].is_null(), "{v}");
            assert_eq!(v["candidateCount"], 2);
            let preview = s.execute("audioCleanup.preview", json!({"job":job,"group":0,"take":0,"similarityPercent":80})).unwrap();
            let at = Tick(preview["start"].as_i64().unwrap());
            assert!(at >= start + ms(300) && at <= start + ms(400));
            s.execute("audioCleanup.apply", json!({"job":job,"group":0,"keep":1,"similarityPercent":80})).unwrap();
            let clips = &s.active_sequence().unwrap().audio_tracks[0].items;
            assert_eq!(clips.len(), 2);
            assert_eq!(clips[0].end(), at);
            assert_eq!(clips[1].source_in, Tick(preview["end"].as_i64().unwrap()) - start);
            s.undo().unwrap();
            assert!(Arc::ptr_eq(&before, &s.project));
        }
    }

    #[test]
    fn local_analysis_needs_no_transcriber_and_includes_linked_audio() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let clip = s.active_sequence().unwrap().video_tracks[0].items[0].id;
        s.state.selection = vec![clip];
        s.state.linked_selection = false;
        s.transcriber = None;
        let before = s.project.clone();
        s.execute("audioCleanup.analyze", json!({})).unwrap();
        let until = web_time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let v = inspect(&mut s, &json!({})).unwrap();
            if v["finished"] == true {
                assert!(v["error"].is_null(), "{v}");
                assert!(v["analysis"].is_object());
                break;
            }
            assert!(web_time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(s.project, before);
        assert_eq!(s.audio_cleanup.as_ref().unwrap().tracks.len(), 2);
    }
    #[test]
    fn hostile_params_and_stale_analysis_never_edit() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let before = s.project.clone();
        for p in [
            json!({"duplicates":1}),
            json!({"autoThreshold":"true"}),
            json!({"protectSpeech":null}),
            json!({"thresholdDb":100}),
            json!({"minimumMs":-1}),
            json!({"paddingMs":"bad"}),
            json!({"similarityPercent":49}),
            json!({"similarityPercent":101}),
            json!({"similarityPercent":"80"}),
            json!({"similarityPercent":null}),
        ] {
            assert!(s.execute("audioCleanup.analyze", p).is_err());
        }
        review(&mut s, Analysis::default());
        for p in [json!({"group":-1}), json!({"group":999999,"keep":0})] {
            assert!(s.execute("audioCleanup.apply", p).is_err());
        }
        assert_eq!(s.project, before);
    }
}
