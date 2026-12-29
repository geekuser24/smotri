//! Background rendered-audio transcription and conservative, waveform-checked pause removal.
use crate::{
    EngineError, Result, Session,
    commands::{CommandSpec, has_seq},
};
use filmcraft_project::{ItemId, Project, Sequence, Transcript};
use filmcraft_speech::SAMPLE_RATE;
use filmcraft_time::{FrameRate, Tick, TimeRange};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
};
const RATE: i64 = SAMPLE_RATE as i64;
const WINDOW: usize = SAMPLE_RATE as usize / 100; // 10 ms
const CANCELLED: &str = "Cancelled; project unchanged";
fn err(s: impl Into<String>) -> EngineError {
    EngineError::Other(s.into())
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
pub struct Pending {
    job: u64,
    snapshot: Arc<Project>,
    revision: u64,
    sequence: ItemId,
    start: Tick,
    remove: bool,
    show_transcript: bool,
    result: Arc<Mutex<Option<Output>>>,
}
struct Output {
    transcript: Transcript,
    ranges: Vec<TimeRange>,
    wav: PathBuf,
    json: PathBuf,
}
fn transcribe(s: &mut Session, p: &Value) -> Result<Value> {
    start(s, p, false)
}
fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    start(s, p, true)
}

struct Plan {
    mix: Sequence,
    all_layers: Option<Sequence>,
    begin: Tick,
    frames: usize,
    voice_only: bool,
}

fn plan(s: &Session, p: &Value, remove: bool) -> Result<Plan> {
    if !p.is_object() {
        return Err(err("Expected transcription parameters"));
    }
    let mut q = s.active_sequence().ok_or(EngineError::NoSequence)?.clone();
    q.settings.sample_rate = SAMPLE_RATE;
    if remove && q.all_tracks().any(|t| t.locked) {
        return Err(err("Unlock all tracks before removing pauses, so audio and video stay synchronized"));
    }
    if remove && q.audio_tracks.iter().flat_map(|t| &t.items).any(|c| c.reverse || !c.speed.is_finite() || c.speed <= 0.) {
        return Err(err("Pause removal currently requires forward audio clips"));
    }
    let clip = match p.get("scope") {
        None => p.get("target").is_some(),
        Some(v) if v == "clip" => true,
        Some(v) if v == "timeline" && p.get("target").is_none() => false,
        _ => return Err(err("Use scope timeline or clip, with a target only for clip")),
    };
    let voice_only = match p.get("mode") {
        None => false,
        Some(v) if v == "all" => false,
        Some(v) if v == "voice" => true,
        _ => return Err(err("mode must be all or voice")),
    };
    let track = match p.get("track") {
        None => None,
        Some(_) if clip => return Err(err("Use target.track to select a clip")),
        Some(Value::String(v)) if v.eq_ignore_ascii_case("mix") => None,
        Some(_) if remove => return Err(err("Select a clip or the full mix for pause removal")),
        Some(_) => Some(crate::commands::track_p(s, p, "track", "voice.transcribe")?.ok_or_else(|| err("Expected an audio track"))?),
    };
    if track.is_some_and(|id| !q.audio_tracks.iter().any(|t| t.id == id)) {
        return Err(err("Select an audio track to transcribe"));
    }
    let all_layers = (remove && !voice_only && clip).then(|| q.clone());
    let (begin, end) = if clip {
        let ids = crate::voice_edit::targets(s, p, false)?;
        let (_, c) = ids.first().and_then(|id| q.find_item(*id)).ok_or_else(|| err("Select a clip to transcribe"))?;
        let range = (c.start, c.end());
        let link = c.link;
        let id = c.id;
        // A linked A/V selection represents one clip. An overlapping re-use of the same
        // media is an independent edit and must never be included in this upload.
        if ids.iter().skip(1).any(|id| q.find_item(*id).is_none_or(|(_, it)| link.is_none() || it.link != link || it.range() != c.range())) {
            return Err(err("Select one clip or one linked video and audio pair"));
        }
        for t in &mut q.audio_tracks {
            t.items.retain(|c| (c.id == id || (link.is_some() && c.link == link)) && c.start < range.1 && c.end() > range.0);
        }
        range
    } else {
        (Tick::ZERO, q.duration())
    };
    if clip || track.is_some() {
        for t in &mut q.audio_tracks {
            t.solo = false;
            if track.is_some_and(|id| id != t.id) {
                t.items.clear();
            }
        }
    }
    // The mixer quantises both clip bounds separately. Flooring a duration instead
    // loses the last sample for some non-zero starts (e.g. at 29.97 fps).
    let frames = end.to_units_floor(RATE).saturating_sub(begin.to_units_floor(RATE));
    if begin < Tick::ZERO || !(1..=crate::transcript::MAX_SAMPLES).contains(&frames) {
        return Err(err("Analysis requires audio between one sample and two hours"));
    }
    if !q.audio_tracks.iter().any(|t| t.enabled && !t.muted && t.items.iter().any(|c| c.enabled)) {
        return Err(err("Select a clip with linked audio or enable and unmute its audio track"));
    }
    Ok(Plan { mix: q, all_layers, begin, frames: frames as usize, voice_only })
}

fn start(s: &mut Session, p: &Value, remove: bool) -> Result<Value> {
    if !s.voice_transcripts.is_empty() {
        return Err(err("A Jarvis audio analysis is already running"));
    }
    let seq = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let cmd = if remove { "voice.removePauses" } else { "voice.transcribe" };
    let show_transcript = match p.get("showTranscript") {
        None => false,
        Some(Value::Bool(v)) if !remove => *v,
        Some(_) => return Err(err("showTranscript is a boolean option for voice.transcribe")),
    };
    let opts = crate::transcript::options(s, p, cmd)?;
    let Plan { mix: q, all_layers, begin, frames, voice_only } = plan(s, p, remove)?;
    let recognizer = crate::transcript::transcriber(s, p)?;
    let snapshot = s.project.clone();
    let provider = s.media.full_res_provider(snapshot.clone(), s.services.clone()).recording();
    let id = s.jobs.iter().map(|j| j.id).max().unwrap_or(0).checked_add(1).ok_or_else(|| err("No job ids available"))?;
    let job = crate::Job {
        id,
        label: format!("Jarvis: {} ({})", if remove { "remove pauses" } else { "transcription" }, recognizer.id()),
        progress: Default::default(),
        result: Default::default(),
    };
    let prog = job.progress.clone();
    let res = job.result.clone();
    let output: Arc<Mutex<Option<Output>>> = Arc::default();
    let out = output.clone();
    let base = s
        .path
        .as_ref()
        .and_then(|p| std::path::Path::new(p).parent().map(|p| p.join("Transcripts")))
        .or_else(|| crate::autosave::default_data_dir().map(|p| p.join("Transcripts")))
        .ok_or_else(|| err("No transcript output directory"))?;
    let run = move || {
        let work = || -> Result<Output> {
            let check_cancel = || if prog.cancel.load(Ordering::Acquire) { Err(err(CANCELLED)) } else { Ok(()) };
            check_cancel()?;
            let mut audio = Vec::new();
            audio.try_reserve_exact(frames).map_err(|e| err(format!("Cannot allocate transcription audio: {e}")))?;
            let mut audible = Vec::new();
            if remove {
                audible.reserve(frames.div_ceil(WINDOW));
            }
            prog.total.store(100, Ordering::Relaxed);
            *lock(&prog.status) = "Rendering timeline audio".into();
            let offset = begin.to_units_floor(RATE);
            while audio.len() < frames {
                check_cancel()?;
                let n = (frames - audio.len()).min(SAMPLE_RATE as usize);
                let at = offset.saturating_add(audio.len() as i64);
                let render = |mix| filmcraft_render::mixer::mix_graph(&snapshot, mix, at, n, &provider, None);
                let buf = render(&q);
                audio.extend(crate::transcript::mono_audio(&buf, n)?);
                if remove {
                    let layers = all_layers.as_ref().map(render);
                    append_audibility(&mut audible, layers.as_ref().unwrap_or(&buf), n)?;
                }
                prog.done.store(audio.len() as u64 * 30 / frames as u64, Ordering::Relaxed);
            }
            check_cancel()?;
            if !provider.offline_used().is_empty() {
                return Err(err("Some audio is offline; restore the media before transcription"));
            }
            if !audio.iter().any(|v| v.abs() > 0.00001) {
                return Err(err("The rendered audio is silent. Check the selected clips, mute and solo settings"));
            }
            let mut tr = recognizer
                .transcribe(&audio, &opts, &mut |f, status| {
                    if f.is_finite() {
                        prog.done.store(30 + (f.clamp(0., 1.) * 60.) as u64, Ordering::Relaxed);
                    }
                    *lock(&prog.status) = status.into();
                    !prog.cancel.load(Ordering::Acquire)
                })
                .map_err(|e| err(e.to_string()))?;
            check_cancel()?;
            crate::transcript::normalize(&mut tr, Tick::from_units(frames as i64, RATE), cmd)?;
            if !has_speech(&tr) {
                return Err(err("No timed speech recognized; project unchanged"));
            }
            if tr.source.trim().is_empty() {
                tr.source = recognizer.id();
            }
            let ranges = if remove {
                let speech = recognizer
                    .speech_probabilities(&audio, &mut |fraction, status| {
                        if fraction.is_finite() {
                            prog.done.store(90 + (fraction.clamp(0., 1.) * 5.) as u64, Ordering::Relaxed);
                        }
                        *lock(&prog.status) = status.into();
                        !prog.cancel.load(Ordering::Acquire)
                    })
                    .map_err(|e| err(e.to_string()))?;
                if let Some(scores) = &speech {
                    crate::audio_cleanup::validate_probabilities(scores, audible.len())?;
                }
                pause_ranges(&audible, &tr, begin, q.settings.frame_rate, voice_only, &audio_spans(&q), speech.as_deref())
            } else {
                Vec::new()
            };
            check_cancel()?;
            std::fs::create_dir_all(&base).map_err(|e| err(e.to_string()))?;
            let now: chrono::DateTime<chrono::Utc> = std::time::SystemTime::now().into();
            let stem = format!("Transcript-{}-{id}", now.format("%Y-%m-%d_%H-%M-%S%.3f"));
            let wav = base.join(format!("{stem}.wav"));
            let path = base.join(format!("{stem}.json"));
            let words: Vec<_> = tr
                .words
                .iter()
                .map(|w| json!({"text":w.text,"startMs":(begin+w.start).to_units_floor(1000),"endMs":(begin+w.end).to_units_floor(1000)}))
                .collect();
            let data = json!({"schema":1,"createdAt":now.to_rfc3339(),"model":tr.source,"sequence":seq,"timelineStartMs":begin.to_units_floor(1000),"words":words,"transcript":tr,"audio":wav.file_name().map(|n|n.to_string_lossy()),"proposedRemovalRangesMs":ranges.iter().map(|r|json!([r.start.to_units_floor(1000),r.end().to_units_floor(1000)])).collect::<Vec<_>>()});
            *lock(&prog.status) = "Saving transcript and audio".into();
            check_cancel()?;
            write_pair(&wav, &path, &audio, &data, check_cancel)?;
            Ok(Output { transcript: tr, ranges, wav, json: path })
        };
        match work() {
            Ok(output) => {
                let path = output.json.to_string_lossy().into_owned();
                let extra_files = vec![output.wav.to_string_lossy().into_owned()];
                *lock(&out) = Some(output);
                prog.done.store(100, Ordering::Relaxed);
                *lock(&prog.status) = "Analysis complete; applying results".into();
                *lock(&res) = Some(Ok(filmcraft_export::Report { path, frames: 0, seconds: 0., bytes: 0, render_fps: 0., extra_files }));
            }
            Err(e) => {
                *lock(&res) = Some(Err(e.to_string()));
                *lock(&prog.status) = e.to_string();
            }
        }
        prog.finished.store(true, Ordering::Release);
    };
    let run = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), run);
    // Spawn before registering so a spawn failure leaves no stuck job.
    std::thread::Builder::new().name("Jarvis batch transcription".into()).spawn(run).map_err(|e| err(e.to_string()))?;
    s.voice_transcripts.push(Pending {
        job: id,
        snapshot: s.project.clone(),
        revision: s.revision,
        sequence: seq,
        start: begin,
        remove,
        show_transcript,
        result: output,
    });
    s.jobs.push(job);
    Ok(json!({"job":id}))
}
fn has_speech(tr: &Transcript) -> bool {
    tr.words.iter().any(|w| w.end > w.start && w.text.chars().any(char::is_alphanumeric))
}
/// Claim both names without truncating existing exports. Clean up only the files
/// created by this job if cancellation or a failed write interrupts the pair.
fn write_pair(wav: &std::path::Path, json: &std::path::Path, audio: &[f32], data: &Value, check_cancel: impl Fn() -> Result<()>) -> Result<()> {
    let mut sound = std::fs::File::create_new(wav).map_err(|e| err(format!("Cannot create {}: {e}", wav.display())))?;
    let mut created_json = false;
    let result = (|| {
        let mut text = std::fs::File::create_new(json).map_err(|e| err(format!("Cannot create {}: {e}", json.display())))?;
        created_json = true;
        let bytes = filmcraft_media::wav::write_wav16(audio, 1, SAMPLE_RATE);
        for chunk in bytes.chunks(1024 * 1024) {
            check_cancel()?;
            sound.write_all(chunk).map_err(|e| err(format!("Cannot save {}: {e}", wav.display())))?;
        }
        let mut out = std::io::BufWriter::new(&mut text);
        serde_json::to_writer_pretty(&mut out, data).map_err(|e| err(format!("Cannot save {}: {e}", json.display())))?;
        out.flush().map_err(|e| err(format!("Cannot save {}: {e}", json.display())))?;
        check_cancel()
    })();
    drop(sound);
    if result.is_err() {
        for path in [Some(wav), created_json.then_some(json)].into_iter().flatten() {
            if let Err(e) = std::fs::remove_file(path) {
                log::warn!("Failed to remove incomplete transcript output {}: {e}", path.display());
            }
        }
    }
    result
}

/// All render chunks start on a 10 ms boundary. Keep one flag per window instead
/// of storing another two hours of f32 audio. A peak on either channel counts.
fn append_audibility(out: &mut Vec<bool>, buf: &filmcraft_frame::AudioBuffer, n: usize) -> Result<()> {
    if buf.sample_rate != SAMPLE_RATE || buf.channels.is_empty() || buf.channels.iter().any(|c| c.len() != n || !c.iter().all(|v| v.is_finite())) {
        return Err(err("Incomplete or non-finite audio for pause detection"));
    }
    let base = out.len();
    out.resize(base.saturating_add(n.div_ceil(WINDOW)), false);
    for channel in &buf.channels {
        for (on, chunk) in out.iter_mut().skip(base).zip(channel.chunks(WINDOW)) {
            *on |= chunk.iter().any(|v| v.abs() > 0.008);
        }
    }
    Ok(())
}

fn audio_spans(q: &Sequence) -> Vec<TimeRange> {
    let spans = q
        .audio_tracks
        .iter()
        .filter(|t| t.enabled && !t.muted)
        .flat_map(|t| &t.items)
        .filter(|c| c.enabled && !c.essential.as_ref().is_some_and(|e| e.mute))
        .map(|c| c.range())
        .collect();
    filmcraft_edit::transcript::merge_ranges(spans)
}

/// Protect 100 ms before / 160 ms after speech. All-layer mode removes only sustained quiet
/// windows; voice-only mode uses waveform energy to extend speech edges by at most 150 ms.
/// Existing timeline gaps are not recorded silence. Never ripple through one.
fn pause_ranges(
    audible: &[bool],
    tr: &Transcript,
    start: Tick,
    rate: FrameRate,
    voice_only: bool,
    spans: &[TimeRange],
    speech: Option<&[f32]>,
) -> Vec<TimeRange> {
    if tr.words.is_empty() || spans.is_empty() {
        return Vec::new();
    }
    let mut protected = vec![false; audible.len()];
    for w in &tr.words {
        let a = w.start.to_units_floor(100).saturating_sub(10).max(0) as usize;
        let b = (-(-w.end).to_units_floor(100)).saturating_add(16).max(0) as usize;
        let end = b.min(protected.len());
        if let Some(slice) = protected.get_mut(a..end) {
            slice.fill(true);
        }
    }
    // Protect quiet syllables even if the recognizer omitted them. The third-party
    // detector may veto a cut, but cannot create new deletion ranges by itself.
    if let Some(scores) = speech {
        for (keep, score) in protected.iter_mut().zip(scores) {
            *keep |= *score >= crate::audio_cleanup::MAX_QUIET_SPEECH_PROBABILITY;
        }
    }
    let initial = voice_only.then(|| protected.clone());
    for (i, (keep, on)) in protected.iter_mut().zip(audible).enumerate() {
        if *on
            && initial
                .as_ref()
                .is_none_or(|speech| speech.get(i.saturating_sub(15)..i.saturating_add(16).min(speech.len())).is_some_and(|near| near.contains(&true)))
        {
            *keep = true;
        }
    }
    let mut ranges = Vec::new();
    for span in spans {
        // Only whole 10 ms windows inside the rendered clip qualify.
        let first = (-(start - span.start).to_units_floor(100)).max(0) as usize;
        let last = ((span.end() - start).to_units_floor(100).max(0) as usize).min(protected.len());
        let mut i = first;
        while i < last {
            if protected[i] {
                i += 1;
                continue;
            }
            let a = i;
            while i < last && !protected[i] {
                i += 1;
            }
            if i - a < 40 {
                continue;
            }
            // Leave another 40 ms on each edge. Tick::from_units widens the
            // conversion; sample_count * TICKS_PER_SECOND overflows after ~38 min.
            let from = start + Tick::from_units((a as i64).saturating_add(4), 100);
            let to = start + Tick::from_units((i as i64).saturating_sub(4), 100);
            let from = if rate.snap(from) == from { from } else { rate.tick_of(rate.frame_at(from).saturating_add(1)) };
            let to = rate.snap(to);
            if to > from {
                ranges.push(TimeRange::from_bounds(from, to));
            }
        }
    }
    ranges
}
pub(crate) fn poll(s: &mut Session) {
    let mut i = 0;
    while i < s.voice_transcripts.len() {
        let pending = &s.voice_transcripts[i];
        let job = s.jobs.iter().find(|j| j.id == pending.job);
        if job.is_some_and(|j| !j.progress.finished.load(Ordering::Acquire)) {
            i += 1;
            continue;
        }
        let pending = s.voice_transcripts.remove(i);
        let output = lock(&pending.result).take();
        let Some(job) = job else { continue };
        if job.progress.cancel.load(Ordering::Acquire) {
            *lock(&job.result) = Some(Err(CANCELLED.into()));
            *lock(&job.progress.status) = CANCELLED.into();
            continue;
        }
        let Some(output) = output else {
            if let Some(Err(e)) = s.jobs.iter().find(|j| j.id == pending.job).and_then(|j| lock(&j.result).clone()) {
                s.error_toast("voice.transcribe", e);
            }
            continue;
        };
        if let Err(e) = apply_output(s, &pending, output) {
            if let Some(j) = s.jobs.iter().find(|j| j.id == pending.job) {
                *lock(&j.result) = Some(Err(e.to_string()));
                *lock(&j.progress.status) = e.to_string();
            }
            s.error_toast("voice.transcribe", e.to_string());
        } else if let Some(j) = s.jobs.iter().find(|j| j.id == pending.job) {
            *lock(&j.progress.status) = "Transcription complete".into();
        }
    }
}
fn apply_output(s: &mut Session, p: &Pending, o: Output) -> Result<()> {
    if s.jobs.iter().any(|j| j.id == p.job && j.progress.cancel.load(Ordering::Acquire)) {
        return Err(err(CANCELLED));
    }
    if p.revision != s.revision || !Arc::ptr_eq(&p.snapshot, &s.project) || s.state.active_sequence != Some(p.sequence) {
        return Err(err(format!("Project changed during analysis; no edits applied. Transcript saved: {}", o.json.display())));
    }
    if !has_speech(&o.transcript) {
        return Err(err("No timed speech recognized; project unchanged"));
    }
    let n = o.ranges.len();
    let sequence = s.edit_group(if p.remove { "Jarvis: transcription and pause removal" } else { "Jarvis: transcription" }, |s| {
        let item = crate::commands::import_streamed(s, &o.wav.to_string_lossy(), None)?;
        let sequence = s.edit("Save transcript", |pr, state| {
            pr.transcripts.insert(item, Arc::new(o.transcript.clone()));
            let settings = pr.sequence(p.sequence).ok_or(EngineError::NoSequence)?.settings.clone();
            let duration = pr.item(item).and_then(|i| i.as_media()).ok_or_else(|| err("Imported transcript audio is missing"))?.duration();
            let name = o.wav.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Transcript".into());
            let sequence = pr.new_sequence(&name, settings.clone(), 0, 1, None);
            let mut clip = pr
                .make_track_item(item, filmcraft_project::TrackKind::Audio, Tick::ZERO, TimeRange::new(Tick::ZERO, duration), settings.frame_rate)
                .ok_or_else(|| err("Cannot create transcript audio clip"))?;
            // Audio-only transcript clips need the complete last sample, including
            // a last word shorter than the frame-rounded clip boundary.
            clip.duration = duration;
            let track = pr.sequence_mut(sequence).and_then(|q| q.audio_tracks.first_mut()).ok_or_else(|| err("Transcript track missing"))?;
            track.items.push(clip);
            state.project_selection = vec![sequence];
            Ok(sequence)
        })?;
        if p.remove && !o.ranges.is_empty() {
            s.edit_sequence("Remove pauses", |q, ctx, _| {
                if q.all_tracks().any(|t| t.locked) {
                    return Err(err("A track is locked"));
                }
                let mut joins = Vec::new();
                let mut removed = Tick::ZERO;
                for r in &o.ranges {
                    joins.push(r.start - removed);
                    removed += r.duration;
                }
                filmcraft_edit::transcript::ripple_delete_ranges(q, o.ranges.clone(), ctx);
                // Independent gain envelopes avoid overwriting the user's Volume automation.
                for t in &mut q.audio_tracks {
                    for c in &mut t.items {
                        let fade_in = joins.binary_search(&c.start).is_ok();
                        let fade_out = joins.binary_search(&c.end()).is_ok();
                        filmcraft_project::cleanup_fades::add(c, fade_in, fade_out);
                    }
                }
                Ok(())
            })?;
        }
        Ok(sequence)
    })?;
    if p.show_transcript {
        s.state.active_sequence = Some(sequence);
        if !s.state.open_sequences.contains(&sequence) {
            s.state.open_sequences.push(sequence);
        }
        s.state.selection.clear();
        s.state.caption_selection.clear();
        s.events.push(crate::Event::OpenSequence(sequence));
    }
    let pauses = if p.remove { format!(", {n} pauses removed") } else { String::new() };
    s.toast(format!(
        "{}: {} words{pauses}. {} (timeline start {} ms)",
        o.transcript.source,
        o.transcript.words.len(),
        o.json.display(),
        p.start.to_units_floor(1000)
    ));
    Ok(())
}
pub fn commands() -> Vec<CommandSpec> {
    [
        ("voice.transcribe", "Transcribe with Jarvis", transcribe as fn(&mut Session, &Value) -> Result<Value>),
        ("voice.removePauses", "Remove Pauses with Jarvis", remove as fn(&mut Session, &Value) -> Result<Value>),
    ]
    .into_iter()
    .map(|(id, label, run)| CommandSpec {
        id,
        label,
        menu: &[],
        shortcut: None,
        params: if id == "voice.transcribe" {
            r#"{"scope":"timeline|clip","mode":"all|voice","target":object?,"track":"mix|A1|id"?,"language":"auto|en"?,"diarize":bool?,"maxSpeakers":n?,"model":"whisper-base"?,"showTranscript":bool?}"#
        } else {
            r#"{"scope":"timeline|clip","mode":"all|voice","target":object?,"language":"auto|en"?,"diarize":bool?,"maxSpeakers":n?,"model":"whisper-base"?}"#
        },
        enabled: has_seq,
        run,
        journal: true,
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use filmcraft_project::Word;
    use filmcraft_time::TICKS_PER_SECOND;

    fn wait(s: &mut Session) {
        let until = web_time::Instant::now() + std::time::Duration::from_secs(60);
        while !s.voice_transcripts.is_empty() && web_time::Instant::now() < until {
            poll(s);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.voice_transcripts.is_empty());
    }

    #[test]
    fn clip_and_track_scope_exclude_overlap_and_preserve_fractional_start() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let seq = s.state.active_sequence.unwrap();
        let q = Arc::make_mut(&mut s.project).sequence_mut(seq).unwrap();
        let rate = FrameRate::FPS_29_97;
        let start = rate.tick_of(1);
        let mut audio = q.audio_tracks[0].items[1].clone();
        audio.start = start;
        audio.duration = rate.tick_of(1);
        let mut video = q.video_tracks[0].items[1].clone();
        video.start = start;
        video.duration = audio.duration;
        let mut copy = audio.clone();
        copy.id = filmcraft_project::ClipId(99999);
        copy.link = None;
        copy.source_in = Tick::ZERO;
        q.audio_tracks[0].items = vec![audio.clone()];
        q.audio_tracks[1].items = vec![copy];
        q.audio_tracks[1].solo = true;
        q.video_tracks[0].items = vec![video.clone()];
        s.state.selection = vec![video.id, audio.id];
        let clip = plan(&s, &json!({"scope":"clip"}), false).unwrap();
        assert_eq!(clip.begin, start);
        assert_eq!(clip.frames, 534);
        assert_eq!(clip.mix.audio_tracks.iter().flat_map(|t| &t.items).count(), 1);
        assert_eq!(clip.mix.audio_tracks[0].items[0].source_in, audio.source_in);
        let track = plan(&s, &json!({"track":"A1"}), false).unwrap();
        assert_eq!(track.begin, Tick::ZERO);
        assert!(track.mix.audio_tracks[1].items.is_empty());
        assert!(!track.mix.audio_tracks[1].solo);
        assert!(s.active_sequence().unwrap().audio_tracks[1].solo);
        for invalid in [json!({"scope":false}), json!({"mode":null}), json!({"scope":"clip","track":"A1"}), json!({"track":"V1"}), json!({"track":0})] {
            assert!(plan(&s, &invalid, false).is_err());
        }
    }

    #[test]
    fn long_pause_offsets_do_not_overflow_or_erase_empty_timeline() {
        let begin = Tick::from_units(7, 1);
        let hour = Tick::from_units(3600, 1);
        let tr = Transcript { words: vec![Word::new("word", hour, hour + Tick::from_units(500, 1000))], ..Default::default() };
        let spans = [TimeRange::new(begin, Tick::from_units(2, 1)), TimeRange::new(begin + hour, Tick::from_units(4, 1))];
        let audible = vec![false; 360_400];
        let ranges = pause_ranges(&audible, &tr, begin, FrameRate::FPS_25, false, &spans, None);
        assert_eq!(ranges.len(), 2);
        assert!(ranges[0].end() <= spans[0].end());
        assert!(ranges[1].start >= begin + hour + Tick::from_units(660, 1000));
        assert_eq!(ranges[1].end(), spans[1].end() - Tick::from_units(40, 1000));
        assert!(pause_ranges(&audible, &Transcript::default(), begin, FrameRate::FPS_25, true, &spans, None).is_empty());
    }

    #[test]
    fn windowed_peak_checks_both_channels_and_rejects_bad_renders() {
        let mut buf = filmcraft_frame::AudioBuffer::silence(SAMPLE_RATE, 2, WINDOW * 2);
        buf.channels[1][WINDOW] = -0.05;
        let mut audible = Vec::new();
        append_audibility(&mut audible, &buf, WINDOW * 2).unwrap();
        assert_eq!(audible, [false, true]);
        buf.channels[1][1] = f32::NAN;
        assert!(append_audibility(&mut audible, &buf, WINDOW * 2).is_err());
        buf.channels[1].clear();
        assert!(crate::transcript::mono_audio(&buf, WINDOW * 2).is_err());
    }

    #[test]
    fn cancelled_write_and_name_collision_preserve_previous_exports() {
        let dir = std::env::temp_dir().join(format!("filmcraft-transcript-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("transcript.wav");
        let path = dir.join("transcript.json");
        assert!(write_pair(&wav, &path, &[1.], &json!({}), || Err(err(CANCELLED))).is_err());
        assert!(!wav.exists() && !path.exists());
        std::fs::write(&path, "keep").unwrap();
        assert!(write_pair(&wav, &path, &[1.], &json!({}), || Ok(())).is_err());
        assert!(!wav.exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep");
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn batch_job_imports_transcript_and_undo_restores_project() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let dir = std::env::temp_dir().join(format!("filmcraft-voice-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        s.path = Some(dir.join("test.fcproj").to_string_lossy().into_owned());
        s.transcriber = Some(Arc::new(filmcraft_speech::FixedTranscriber {
            id: "fixed-test".into(),
            transcript: Transcript {
                words: vec![filmcraft_project::transcript::Word::new("hello", Tick(TICKS_PER_SECOND), Tick(TICKS_PER_SECOND * 2))],
                ..Default::default()
            },
        }));
        let before = s.project.clone();
        let source = s.state.active_sequence.unwrap();
        let undo = s.history.undo.len();
        s.execute("voice.transcribe", json!({"scope":"timeline"})).unwrap();
        wait(&mut s);
        assert!(lock(&s.jobs.last().unwrap().result).as_ref().unwrap().is_ok(), "{:?}", s.jobs.last().unwrap().to_json());
        assert!(!s.project.transcripts.is_empty());
        assert_eq!(s.state.active_sequence, Some(source));
        assert_eq!(s.history.undo.len(), undo + 1);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        let clip = s.active_sequence().unwrap().audio_tracks[0].items[1].clone();
        s.state.selection = vec![clip.id];
        s.execute("voice.transcribe", json!({"scope":"clip","language":"ru","diarize":false,"showTranscript":true})).unwrap();
        wait(&mut s);
        let job = s.jobs.last().unwrap();
        let report = lock(&job.result).clone().unwrap().unwrap();
        let data: Value = serde_json::from_slice(&std::fs::read(&report.path).unwrap()).unwrap();
        assert_eq!(data["timelineStartMs"], clip.start.to_units_floor(1000));
        assert_eq!(data["words"][0]["startMs"], clip.start.to_units_floor(1000) + 1000);
        assert_eq!(data["transcript"]["words"][0]["start"], TICKS_PER_SECOND);
        assert_eq!(data["model"], "fixed-test");
        let shown = s.state.active_sequence.unwrap();
        assert_ne!(shown, source);
        assert!(s.state.open_sequences.contains(&shown));
        assert!(s.events.iter().any(|e| matches!(e,crate::Event::OpenSequence(id) if *id==shown)));
        assert_eq!(s.execute("transcript.inspect", json!({})).unwrap()["words"][0]["text"], "hello");
        assert_eq!(s.project.sequence(source), before.sequence(source));
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn ripple_application_is_atomic_and_stale_results_are_rejected() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let dir = std::env::temp_dir().join(format!("filmcraft-voice-ripple-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("transcript.wav");
        std::fs::write(&wav, filmcraft_media::wav::write_wav16(&vec![0.; 16000 * 3], 1, 16000)).unwrap();
        let original = s.project.clone();
        let before_duration = s.active_sequence().unwrap().duration();
        let p = Pending {
            job: 0,
            snapshot: original.clone(),
            revision: s.revision,
            sequence: s.state.active_sequence.unwrap(),
            start: Tick::ZERO,
            remove: true,
            show_transcript: false,
            result: Default::default(),
        };
        let output = || Output {
            transcript: Transcript { words: vec![Word::new("speech", Tick::ZERO, Tick::from_units(300, 1000))], ..Default::default() },
            ranges: vec![TimeRange::from_bounds(Tick(TICKS_PER_SECOND), Tick(TICKS_PER_SECOND * 2))],
            wav: wav.clone(),
            json: dir.join("transcript.json"),
        };
        let mut empty = output();
        empty.transcript.words.clear();
        assert!(apply_output(&mut s, &p, empty).is_err());
        assert_eq!(s.project, original);
        let job = crate::Job { id: 0, label: "cancel".into(), progress: Default::default(), result: Default::default() };
        job.progress.cancel.store(true, Ordering::Release);
        s.jobs.push(job);
        assert!(apply_output(&mut s, &p, output()).is_err());
        s.jobs.pop();
        assert_eq!(s.project, original);
        apply_output(&mut s, &p, output()).unwrap();
        assert_eq!(s.active_sequence().unwrap().duration(), before_duration - Tick(TICKS_PER_SECOND));
        s.active_sequence().unwrap().check().unwrap();
        assert!(s.active_sequence().unwrap().audio_tracks.iter().flat_map(|t| &t.items).any(|c| c.effects.iter().any(|e| e.effect == "volume_a")));
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, original);
        assert!(apply_output(&mut s, &p, output()).is_err());
        s.project = Arc::new((*s.project).clone());
        let before = s.project.clone();
        assert!(apply_output(&mut s, &p, output()).is_err());
        assert_eq!(s.project, before);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn waveform_preserves_sound_and_speech_padding() {
        let mut audio = vec![false; 400];
        let mut tr = Transcript::default();
        for (a, b) in [(0.3, 0.8), (2.7, 3.2)] {
            tr.words.push(filmcraft_project::transcript::Word::new("word", filmcraft_speech::seconds_tick(a), filmcraft_speech::seconds_tick(b)));
        }
        let spans = [TimeRange::new(Tick::ZERO, Tick::from_units(4, 1))];
        let ranges = pause_ranges(&audio, &tr, Tick::ZERO, FrameRate::FPS_25, false, &spans, None);
        assert!(!ranges.is_empty());
        for r in &ranges {
            for w in &tr.words {
                assert!(r.end() <= w.start - Tick(TICKS_PER_SECOND / 10) || r.start >= w.end + Tick(TICKS_PER_SECOND * 16 / 100));
            }
        }
        let mut scores = vec![0.; audio.len()];
        scores[170..200].fill(0.9);
        let voice = TimeRange::from_bounds(Tick::from_units(17, 10), Tick::from_units(2, 1));
        for mode in [false, true] {
            let protected = pause_ranges(&audio, &tr, Tick::ZERO, FrameRate::FPS_25, mode, &spans, Some(&scores));
            assert!(!protected.is_empty());
            assert!(protected.iter().all(|r| !r.overlaps(&voice)));
        }
        audio.fill(true);
        assert!(pause_ranges(&audio, &tr, Tick::ZERO, FrameRate::FPS_25, false, &spans, None).is_empty());
        assert!(!pause_ranges(&audio, &tr, Tick::ZERO, FrameRate::FPS_25, true, &spans, None).is_empty());
    }
}
