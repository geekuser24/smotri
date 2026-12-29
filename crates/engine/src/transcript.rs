//! Text-based editing commands (`transcript.*`): the Text panel ▸ Transcript tab.
//!
//! Transcripts belong to media items (`Project::transcripts`, media time); the sequence transcript
//! is derived from them ([`filmcraft_edit::transcript::sequence_words`]). Words of the sequence
//! transcript are addressed by index (`from`, `to`, inclusive), as `transcript.inspect` lists them.
//!
//! Speech recognition goes through a [`Transcriber`]: [`Session::transcriber`] when a host or a
//! test installed one, else the Whisper model named by `model` from `<data dir>/models` (needs the
//! engine feature `whisper`; without it `transcript.generate` fails with a clear error, and agents
//! can still bring their own transcript with `transcript.set`).

use std::{borrow::Cow, collections::BTreeSet, sync::Arc};

use serde_json::{Value, json};

use filmcraft_edit as edit;
use filmcraft_edit::transcript::{self as tx, CaptionRules, SeqWord};
use filmcraft_project::{CaptionFormat, CaptionTrack, ItemId, ItemKind, TrackId, Transcript};
use filmcraft_speech::{Options, SAMPLE_RATE, SpeechError, Transcriber};
use filmcraft_time::{TICKS_PER_SECOND, Tick, TimeRange};

use crate::commands::{CommandSpec, always, bad, checked_u32_p, f64_p, has_seq, str_p, u64_p};
use crate::{EngineError, Result, Session};

type Run = fn(&mut Session, &Value) -> Result<Value>;
type Enabled = fn(&Session) -> std::result::Result<(), String>;

fn spec(id: &'static str, label: &'static str, menu: &'static [&'static str], params: &'static str, enabled: Enabled, run: Run, journal: bool) -> CommandSpec {
    CommandSpec { id, label, menu, shortcut: None, params, enabled, run, journal }
}

/// Where downloaded speech models live (`<data dir>/models`).
pub fn models_dir() -> Option<std::path::PathBuf> {
    crate::autosave::default_data_dir().map(|d| d.join("models"))
}

/// Whether this build can transcribe with Whisper (feature `whisper`).
pub fn speech_available() -> bool {
    filmcraft_speech::available()
}

/// The words of the active sequence's transcript.
pub fn sequence_words(s: &Session) -> Vec<SeqWord> {
    let Some(q) = s.active_sequence() else { return Vec::new() };
    // Subclip source_in is already in parent media time. Alias the transcript for this
    // lookup only, so trims, speed edits and speaker renames keep one source of truth.
    let mut transcripts = Cow::Borrowed(&s.project.transcripts);
    for clip in q.audio_tracks.iter().flat_map(|t| &t.items) {
        if !transcripts.contains_key(&clip.item)
            && let Some((parent, _, Some(_))) = s.project.resolve_media(clip.item)
            && let Some(tr) = s.project.transcripts.get(&parent)
        {
            transcripts.to_mut().insert(clip.item, tr.clone());
        }
    }
    tx::sequence_words(q, &transcripts)
}

fn has_transcript(s: &Session) -> std::result::Result<(), String> {
    has_seq(s)?;
    if sequence_words(s).is_empty() { Err("the sequence has no transcript (Transcribe first)".into()) } else { Ok(()) }
}

fn has_transcripts(s: &Session) -> std::result::Result<(), String> {
    if s.project.transcripts.is_empty() { Err("there are no transcripts".into()) } else { Ok(()) }
}

/// Why speech-to-text can't run in this build (no installed transcriber, built without `whisper`).
pub(crate) const NO_SPEECH: &str =
    "speech-to-text is not available in this build (built without the `whisper` feature); import a transcript with transcript.set instead";

/// `transcript.generate` can run: a host installed a transcriber or the build has speech-to-text
/// (#97: it reported enabled and then always failed).
pub(crate) fn can_transcribe(s: &Session) -> std::result::Result<(), String> {
    if s.speech_host.is_some() || s.transcriber.is_some() || speech_available() { Ok(()) } else { Err(NO_SPEECH.into()) }
}

/// `transcript.downloadModel` can run: built with `speech-download` (#98).
fn can_download(_: &Session) -> std::result::Result<(), String> {
    if cfg!(feature = "speech-download") {
        Ok(())
    } else {
        Err("model downloads are not available in this build (built without the `speech-download` feature)".into())
    }
}

/// The media item behind a project item (subclips resolve to their parent).
fn media_item(s: &Session, item: ItemId) -> Option<ItemId> {
    s.project.resolve_media(item).map(|(root, _, _)| root)
}

// A malformed explicit target must never fall back to all media (or delete every transcript).
fn ids_p(p: &Value, cmd: &str) -> Result<Option<Vec<ItemId>>> {
    let invalid = || bad(cmd, "pass either an item id or an array of item ids");
    match (p.get("items"), p.get("item")) {
        (None, None) if p.is_object() => Ok(None),
        (None, Some(v)) => Ok(Some(vec![ItemId(v.as_u64().ok_or_else(invalid)?)])),
        (Some(Value::Array(ids)), None) if ids.len() <= 100_000 => {
            ids.iter().map(|id| id.as_u64().map(ItemId).ok_or_else(invalid)).collect::<Result<Vec<_>>>().map(Some)
        }
        _ => Err(invalid()),
    }
}

/// Items to transcribe: `items` / `item`, else the Project panel selection, else the media of the
/// active sequence's enabled audio clips. Subclips resolve to their media; duplicates are removed.
fn targets(s: &Session, p: &Value) -> Result<Vec<ItemId>> {
    let explicit = ids_p(p, "transcript.generate")?;
    if explicit.as_ref().is_some_and(Vec::is_empty) {
        return Err(bad("transcript.generate", "items must include at least one id"));
    }
    let mut raw = explicit.unwrap_or_else(|| s.state.project_selection.clone());
    if raw.is_empty()
        && let Some(q) = s.active_sequence()
    {
        raw = q.audio_tracks.iter().flat_map(|t| t.items.iter()).filter(|it| it.enabled).map(|it| it.item).collect();
    }
    let mut seen = BTreeSet::new();
    Ok(raw.into_iter().filter_map(|i| media_item(s, i)).filter(|i| seen.insert(*i)).collect())
}

pub(crate) const MAX_SAMPLES: i64 = SAMPLE_RATE as i64 * 60 * 60 * 2;

pub(crate) fn mono_audio(buf: &filmcraft_frame::AudioBuffer, frames: usize) -> Result<Vec<f32>> {
    if buf.sample_rate != SAMPLE_RATE || buf.channels.is_empty() || buf.channels.iter().any(|c| c.len() != frames) {
        return Err(EngineError::Other("Incomplete audio buffer for transcription".into()));
    }
    let audio = filmcraft_speech::downmix(&buf.channels);
    if !audio.iter().all(|v| v.is_finite()) {
        return Err(EngineError::Other("Non-finite audio samples".into()));
    }
    Ok(audio)
}

/// Mono 16 kHz audio of a media item (None: no audio).
fn item_audio(s: &Session, item: ItemId) -> Result<Option<Vec<f32>>> {
    let Some(ItemKind::Media(m)) = s.project.item(item).map(|i| &i.kind) else { return Ok(None) };
    let Some(src) = s.media.full_res_source(&s.project, item, s.services.as_ref()) else { return Ok(None) };
    if !src.info().has_audio() {
        return Ok(None);
    }
    if m.offline || s.media.offline_status(item).is_some() {
        return Err(EngineError::Other(format!("Restore offline media item {} before transcribing", item.0)));
    }
    let frames = m.duration().to_units_floor(i64::from(SAMPLE_RATE));
    if !(1..=MAX_SAMPLES).contains(&frames) {
        return Err(EngineError::Other(format!("Transcription requires between one sample and two hours of audio for item {}", item.0)));
    }
    // Downmix in bounded chunks instead of allocating an entire multichannel file.
    let mut audio = Vec::new();
    audio.try_reserve_exact(frames as usize).map_err(|e| EngineError::Other(format!("Cannot allocate transcription audio: {e}")))?;
    while audio.len() < frames as usize {
        let n = (frames as usize - audio.len()).min(SAMPLE_RATE as usize * 10);
        let buf = src.audio(audio.len() as i64, n, SAMPLE_RATE).map_err(|e| EngineError::Other(format!("Cannot read audio for item {}: {e}", item.0)))?;
        audio.extend(mono_audio(&buf, n)?);
    }
    Ok(Some(audio))
}

fn speech_err(e: SpeechError) -> EngineError {
    EngineError::Other(e.to_string())
}

/// The transcriber to use: the installed one, else the named catalogue model.
pub(crate) fn transcriber(s: &Session, p: &Value) -> Result<Arc<dyn Transcriber>> {
    if p.get("model").is_none()
        && let Some(t) = s.batch_transcriber()
    {
        return Ok(t);
    }
    // An explicit catalogue model always requests local inference.
    let model = match p.get("model") {
        Some(v) => v.as_str().ok_or_else(|| bad("transcript.generate", "model must be a local model id"))?,
        None => s.prefs.media_analysis.local_model(),
    };
    if filmcraft_speech::models::find(model).is_none() {
        return Err(speech_err(SpeechError::UnknownModel(model.into())));
    }
    if let Some(host) = &s.speech_host {
        return Ok(host.recognizer("local", model));
    }
    if !filmcraft_speech::available() {
        return Err(EngineError::Other(NO_SPEECH.into()));
    }
    let dir = models_dir().ok_or_else(|| EngineError::Other("no data directory for speech models".into()))?;
    filmcraft_speech::load(&dir, model).map_err(speech_err)
}

/// Common options for media and rendered sequence transcription.
pub(crate) fn options(s: &Session, p: &Value, cmd: &str) -> Result<Options> {
    let ma = &s.prefs.media_analysis;
    let lang = match p.get("language") {
        Some(v) => v.as_str().ok_or_else(|| bad(cmd, "language must be a language code or auto"))?,
        None if ma.language_auto_detect => "auto",
        None => &ma.default_language,
    }
    .trim();
    if lang.len() > 32 || !lang.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        return Err(bad(cmd, "invalid language code"));
    }
    let diarize = match p.get("diarize") {
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "diarize must be true or false"))?,
        None => ma.speaker_labeling != "off",
    };
    Ok(Options {
        language: (!lang.is_empty() && !lang.eq_ignore_ascii_case("auto")).then(|| lang.to_ascii_lowercase()),
        diarize,
        max_speakers: checked_u32_p(p, "maxSpeakers", cmd)?.map(|n| n.clamp(1, 32) as usize).unwrap_or(Options::default().max_speakers),
    })
}

/// Validate before normalize(): it fills missing speaker labels up to the largest
/// supplied index. An unchecked u32::MAX would exhaust memory.
pub(crate) fn normalize(tr: &mut Transcript, duration: Tick, cmd: &str) -> Result<()> {
    if tr.words.len() > 250_000 || tr.speakers.len() > 1024 || tr.speakers.iter().any(|sp| sp.name.len() > 4096) {
        return Err(bad(cmd, "transcript exceeds word or speaker limits"));
    }
    for (i, w) in tr.words.iter().enumerate() {
        if w.text.len() > 4096 || w.speaker.is_some_and(|s| s >= 1024) || !w.confidence.is_finite() {
            return Err(bad(cmd, format!("invalid text, speaker or confidence at word {i}")));
        }
        if w.start < Tick::ZERO || w.end < w.start || w.end > duration {
            return Err(bad(cmd, format!("word {i} has invalid timestamps for this audio")));
        }
    }
    tr.normalize();
    tr.check().map_err(|e| bad(cmd, e))
}

fn generate(s: &mut Session, p: &Value) -> Result<Value> {
    let items = targets(s, p)?;
    if items.is_empty() {
        return Err(bad("transcript.generate", "nothing to transcribe (pass `items`, select clips, or open a sequence with audio)"));
    }
    let opts = options(s, p, "transcript.generate")?;
    let t = transcriber(s, p)?;
    let mut done: Vec<(ItemId, Transcript)> = Vec::new();
    let mut skipped = Vec::new();
    for item in items {
        let Some(audio) = item_audio(s, item)? else {
            skipped.push(item.0);
            continue;
        };
        let mut tr = t.transcribe(&audio, &opts, &mut |_, _| true).map_err(speech_err)?;
        normalize(&mut tr, Tick::from_units(audio.len() as i64, i64::from(SAMPLE_RATE)), "transcript.generate")?;
        if tr.words.is_empty() && s.project.transcripts.get(&item).is_some_and(|t| !t.words.is_empty()) {
            return Err(EngineError::Other(format!("No speech detected for item {}. Existing transcript preserved", item.0)));
        }
        done.push((item, tr));
    }
    if done.is_empty() {
        return Err(EngineError::Other("none of the clips has audio to transcribe".into()));
    }
    let report: Vec<Value> = done
        .iter()
        .map(|(i, t)| json!({"item": i.0, "words": t.words.len(), "speakers": t.speakers.len(), "language": t.language, "source": t.source}))
        .collect();
    s.edit("Transcribe", move |pr, _| {
        for (i, t) in done {
            pr.transcripts.insert(i, Arc::new(t));
        }
        Ok(())
    })?;
    Ok(json!({"items": report, "skipped": skipped}))
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let item = p.get("item").and_then(Value::as_u64).map(ItemId).ok_or_else(|| bad("transcript.set", "`item` is required"))?;
    let item = media_item(s, item).ok_or_else(|| bad("transcript.set", "no such media item"))?;
    let v = p.get("transcript").cloned().ok_or_else(|| bad("transcript.set", "`transcript` is required"))?;
    let mut t: Transcript = serde_json::from_value(v).map_err(|e| bad("transcript.set", e.to_string()))?;
    if t.source.is_empty() {
        t.source = "imported".into();
    }
    let duration = s.project.item(item).ok_or_else(|| bad("transcript.set", "no such media item"))?.duration();
    normalize(&mut t, duration, "transcript.set")?;
    let n = t.words.len();
    s.edit("Set Transcript", move |pr, _| {
        pr.transcripts.insert(item, Arc::new(t));
        Ok(())
    })?;
    Ok(json!({"item": item.0, "words": n}))
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let items: BTreeSet<ItemId> = match ids_p(p, "transcript.delete")? {
        Some(v) => v.into_iter().filter_map(|i| media_item(s, i)).collect(),
        None => s.project.transcripts.keys().copied().collect(),
    };
    let n = items.iter().filter(|i| s.project.transcripts.contains_key(i)).count();
    if n == 0 {
        return Err(EngineError::Other("no transcript to delete".into()));
    }
    s.edit("Delete Transcript", move |pr, _| {
        for i in items {
            pr.transcripts.remove(&i);
        }
        Ok(())
    })?;
    Ok(json!({"deleted": n}))
}

fn word_json(i: usize, w: &SeqWord) -> Value {
    json!({"i": i, "text": w.text, "start": w.start.0, "end": w.end.0, "speaker": w.speaker, "clip": w.clip.0, "item": w.item.0, "confidence": w.confidence})
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let words = sequence_words(s);
    let gap = Tick::from_seconds_f64(f64_p(p, "paragraphGapSeconds").unwrap_or(1.5));
    let paras: Vec<Value> = tx::paragraphs(&words, gap)
        .into_iter()
        .map(|r| {
            let text = words[r.clone()].iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            json!({"from": r.start, "to": r.end - 1, "speaker": words[r.start].speaker, "start": words[r.start].start.0, "end": words[r.end - 1].end.0, "text": text})
        })
        .collect();
    let speakers: Vec<String> = {
        let mut v: Vec<String> = Vec::new();
        for w in &words {
            if let Some(n) = &w.speaker
                && !v.contains(n)
            {
                v.push(n.clone());
            }
        }
        v
    };
    let current = tx::word_at(&words, s.playhead());
    Ok(json!({
        "words": words.iter().enumerate().map(|(i, w)| word_json(i, w)).collect::<Vec<_>>(),
        "paragraphs": paras,
        "speakers": speakers,
        "current": current,
        "items": s.project.transcripts.iter().map(|(i, t)| json!({"item": i.0, "words": t.words.len(), "language": t.language, "source": t.source, "speakers": t.speakers.iter().map(|k| &k.name).collect::<Vec<_>>()})).collect::<Vec<_>>(),
    }))
}

fn search(s: &mut Session, p: &Value) -> Result<Value> {
    let q = str_p(p, "query").ok_or_else(|| bad("transcript.search", "`query` is required"))?;
    let words = sequence_words(s);
    let hits: Vec<Value> = tx::search(&words, q)
        .into_iter()
        .map(|r| json!({"from": r.start, "to": r.end - 1, "start": words[r.start].start.0, "end": words[r.end - 1].end.0}))
        .collect();
    Ok(json!({"matches": hits}))
}

/// Timeline range of the words `from..=to` (frame-snapped outward).
fn range_p(s: &Session, p: &Value, cmd: &str) -> Result<TimeRange> {
    let words = sequence_words(s);
    let from = checked_u32_p(p, "from", cmd)?.ok_or_else(|| bad(cmd, "`from` (word index) is required"))? as usize;
    let to = checked_u32_p(p, "to", cmd)?.map(|n| n as usize).unwrap_or(from);
    tx::word_range(&words, from, to, s.sequence_rate()).ok_or_else(|| bad(cmd, format!("word index out of range (the transcript has {} words)", words.len())))
}

fn range_json(r: TimeRange) -> Value {
    json!({"start": r.start.0, "end": r.end().0})
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let r = range_p(s, p, "transcript.select")?;
    let fd = s.sequence_rate().frame_duration();
    s.edit_sequence("Mark Transcript Selection", |q, _, _| {
        q.mark_in = Some(r.start);
        q.mark_out = Some(r.end() - fd);
        Ok(())
    })?;
    s.set_playhead(r.start);
    Ok(range_json(r))
}

fn extract_or_lift(s: &mut Session, p: &Value, extract: bool) -> Result<Value> {
    let cmd = if extract { "transcript.extract" } else { "transcript.lift" };
    let r = range_p(s, p, cmd)?;
    let tg = s.targeting().targeted;
    s.edit_sequence(if extract { "Extract Text" } else { "Lift Text" }, |q, ctx, _| {
        if extract {
            edit::extract(q, &tg, r, ctx);
        } else {
            edit::lift(q, &tg, r, ctx);
        }
        q.mark_in = None;
        q.mark_out = None;
        Ok(())
    })?;
    s.set_playhead(r.start);
    Ok(range_json(r))
}

fn rename_speaker(s: &mut Session, p: &Value) -> Result<Value> {
    let name = str_p(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad("transcript.renameSpeaker", "`name` is required"))?.to_string();
    let item = u64_p(p, "item").map(ItemId).and_then(|i| media_item(s, i));
    // `speaker`: the current name (every transcript), or an index (needs `item`)
    let (old_name, index) = match p.get("speaker") {
        Some(Value::String(n)) => (Some(n.clone()), None),
        Some(v) if v.is_u64() => (None, v.as_u64().map(|n| n as usize)),
        _ => return Err(bad("transcript.renameSpeaker", "`speaker` (name, or index with `item`) is required")),
    };
    if index.is_some() && item.is_none() {
        return Err(bad("transcript.renameSpeaker", "a speaker index needs `item`"));
    }
    let mut n = 0;
    let mut next = s.project.transcripts.clone();
    for (i, t) in next.iter_mut() {
        if item.is_some_and(|x| x != *i) {
            continue;
        }
        let tt = Arc::make_mut(t);
        for (k, sp) in tt.speakers.iter_mut().enumerate() {
            if old_name.as_ref().is_some_and(|o| *o == sp.name) || index == Some(k) {
                sp.name = name.clone();
                n += 1;
            }
        }
    }
    if n == 0 {
        return Err(EngineError::Other("no such speaker".into()));
    }
    s.edit("Rename Speaker", move |pr, _| {
        pr.transcripts = next;
        Ok(())
    })?;
    Ok(json!({"renamed": n}))
}

fn remove_ranges(s: &mut Session, label: &str, ranges: Vec<TimeRange>) -> Result<Value> {
    let n = ranges.len();
    if n == 0 {
        return Ok(json!({"removed": 0, "ticks": 0}));
    }
    let total = s.edit_sequence(label, |q, ctx, _| Ok(tx::ripple_delete_ranges(q, ranges, ctx)))?;
    Ok(json!({"removed": n, "ticks": total.0, "seconds": total.0 as f64 / TICKS_PER_SECOND as f64}))
}

fn seconds(p: &Value, key: &str, default: Tick, cmd: &str) -> Result<Tick> {
    let Some(value) = p.get(key) else { return Ok(default) };
    value
        .as_f64()
        .filter(|v| (0.0..=Tick::MAX.seconds()).contains(v))
        .map(Tick::from_seconds_f64)
        .ok_or_else(|| bad(cmd, format!("{key} must be a non-negative duration")))
}

fn remove_pauses(s: &mut Session, p: &Value) -> Result<Value> {
    let words = sequence_words(s);
    let min = seconds(p, "minSeconds", Tick(TICKS_PER_SECOND), "transcript.removePauses")?;
    let keep = seconds(p, "keepSeconds", Tick::from_units(150, 1000), "transcript.removePauses")?;
    let ranges = tx::find_pauses(&words, min, keep, s.sequence_rate());
    remove_ranges(s, "Remove Pauses", ranges)
}

fn remove_fillers(s: &mut Session, p: &Value) -> Result<Value> {
    let words = sequence_words(s);
    let fillers: Vec<String> = match p.get("fillers").and_then(Value::as_array) {
        Some(a) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        None => tx::DEFAULT_FILLERS.iter().map(|f| f.to_string()).collect(),
    };
    let hits = tx::find_fillers(&words, &fillers);
    let ranges = tx::filler_ranges(&words, &hits, s.sequence_rate());
    remove_ranges(s, "Remove Filler Words", ranges)
}

fn create_captions(s: &mut Session, p: &Value) -> Result<Value> {
    let words = sequence_words(s);
    let d = CaptionRules::default();
    let cmd = "transcript.createCaptions";
    let rules = CaptionRules {
        max_chars: checked_u32_p(p, "maxChars", cmd)?.map(|n| n as usize).unwrap_or(d.max_chars),
        lines: checked_u32_p(p, "lines", cmd)?.map(|n| n as usize).unwrap_or(d.lines),
        min_duration: seconds(p, "minSeconds", d.min_duration, cmd)?,
        max_duration: seconds(p, "maxSeconds", d.max_duration, cmd)?,
        gap_frames: checked_u32_p(p, "gapFrames", cmd)?.map(i64::from).unwrap_or(d.gap_frames),
        break_pause: d.break_pause,
    };
    if !(1..=16_384).contains(&rules.max_chars)
        || !(1..=128).contains(&rules.lines)
        || s.sequence_rate().frame_duration().0.checked_mul(rules.gap_frames).is_none()
    {
        return Err(bad(cmd, "invalid caption line count, line length or frame gap"));
    }
    let blocks = tx::caption_blocks(&words, &rules, s.sequence_rate());
    let format = str_p(p, "format").and_then(CaptionFormat::from_name).unwrap_or_default();
    let name = str_p(p, "name").unwrap_or("Transcript").to_string();
    let n = blocks.len();
    if n == 0 {
        return Err(bad(cmd, "the sequence has no transcript (Transcribe first)"));
    }
    let tid = s.edit_sequence("Create Captions", |q, ctx, st| {
        let tid = TrackId(ctx.alloc());
        let mut t = CaptionTrack::new(tid, name, format);
        t.captions = tx::blocks_to_captions(&blocks, ctx);
        q.caption_tracks.insert(0, t);
        st.caption_selection.clear();
        Ok(tid)
    })?;
    Ok(json!({"track": tid.0, "captions": n}))
}

fn models(s: &mut Session, _: &Value) -> Result<Value> {
    let dir = models_dir();
    Ok(json!({
        "available": filmcraft_speech::available(),
        "canTranscribe": can_transcribe(s).is_ok(),
        "provider": s.prefs.media_analysis.provider,
        "localModel": s.prefs.media_analysis.local_model(),
        "default": s.prefs.media_analysis.local_model(),
        "dir": dir.as_ref().map(|d| d.to_string_lossy().to_string()),
        "models": filmcraft_speech::models::catalogue().iter().map(|m| json!({
            "id": m.id, "name": m.name, "multilingual": m.multilingual, "description": m.description,
            "license": m.license, "source": m.source, "size": m.size(),
            "installed": dir.as_ref().is_some_and(|d| filmcraft_speech::models::installed(d, m)),
        })).collect::<Vec<_>>(),
    }))
}

/// Download a catalogue model into `<data dir>/models` (feature `speech-download`). Hosts show
/// the size, source and licence (`transcript.models`) and ask before running this.
fn download_model(s: &mut Session, p: &Value) -> Result<Value> {
    let id = match p.get("model") {
        Some(v) => v.as_str().ok_or_else(|| bad("transcript.downloadModel", "model must be a local model id"))?,
        None if p.is_object() => s.prefs.media_analysis.local_model(),
        None => return Err(bad("transcript.downloadModel", "expected parameters")),
    };
    let m = filmcraft_speech::models::find(id).ok_or_else(|| speech_err(SpeechError::UnknownModel(id.into())))?;
    let dir = models_dir().ok_or_else(|| EngineError::Other("no data directory for speech models".into()))?;
    #[cfg(feature = "speech-download")]
    {
        filmcraft_speech::models::download(&dir, m, &mut |_, _, _| true).map_err(speech_err)?;
        Ok(json!({"model": m.id, "dir": filmcraft_speech::models::model_dir(&dir, m).to_string_lossy()}))
    }
    #[cfg(not(feature = "speech-download"))]
    {
        let _ = (m, dir);
        Err(EngineError::Other("model downloads are not available in this build (built without the `speech-download` feature)".into()))
    }
}

pub fn commands() -> Vec<CommandSpec> {
    vec![
        spec(
            "transcript.generate",
            "Transcribe…",
            &["Sequence", "Transcript"],
            r#"{"items":[id]?,"model":"whisper-base"?,"language":"en|auto"?,"diarize":bool?,"maxSpeakers":n?}"#,
            can_transcribe,
            generate,
            true,
        ),
        spec(
            "transcript.set",
            "Import Transcript",
            &[],
            r#"{"item":id,"transcript":{"language":str,"speakers":[{"name":str}],"words":[{"text":str,"start":tick,"end":tick,"speaker":n?}]}}"#,
            always,
            set,
            true,
        ),
        spec("transcript.delete", "Delete Transcript", &["Sequence", "Transcript"], r#"{"items":[id]?}"#, has_transcripts, delete, true),
        spec("transcript.inspect", "Inspect Transcript", &[], r#"{"paragraphGapSeconds":f?}"#, always, inspect, false),
        spec("transcript.search", "Search Transcript", &[], r#"{"query":str}"#, always, search, false),
        spec("transcript.models", "List Speech Models", &[], "{}", always, models, false),
        spec("transcript.downloadModel", "Download Speech Model", &[], r#"{"model":"whisper-base"?}"#, can_download, download_model, true),
        spec("transcript.select", "Mark Selected Text", &[], r#"{"from":word,"to":word?}"#, has_transcript, select, true),
        spec("transcript.extract", "Extract Selected Text", &[], r#"{"from":word,"to":word?}"#, has_transcript, |s, p| extract_or_lift(s, p, true), true),
        spec("transcript.lift", "Lift Selected Text", &[], r#"{"from":word,"to":word?}"#, has_transcript, |s, p| extract_or_lift(s, p, false), true),
        spec(
            "transcript.renameSpeaker",
            "Rename Speaker…",
            &[],
            r#"{"speaker":"Speaker 1"|index,"name":str,"item":id?}"#,
            has_transcripts,
            rename_speaker,
            true,
        ),
        spec(
            "transcript.removePauses",
            "Remove Pauses",
            &["Sequence", "Transcript"],
            r#"{"minSeconds":f?,"keepSeconds":f?}"#,
            has_transcript,
            remove_pauses,
            true,
        ),
        spec("transcript.removeFillers", "Remove Filler Words", &["Sequence", "Transcript"], r#"{"fillers":[str]?}"#, has_transcript, remove_fillers, true),
        spec(
            "transcript.createCaptions",
            "Create Captions from Transcript…",
            &["Sequence", "Transcript"],
            r#"{"maxChars":n?,"lines":1|2?,"minSeconds":f?,"maxSeconds":f?,"gapFrames":n?,"format":str?,"name":str?}"#,
            has_transcript,
            create_captions,
            true,
        ),
    ]
}
