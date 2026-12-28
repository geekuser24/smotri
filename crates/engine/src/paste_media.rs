//! Paste media from the system clipboard (#611). The desktop app reads the clipboard: copied files
//! paste by path, and an image is first saved by [`save_pasted_image`] as `Pasted Image <n>.png`
//! where voice-over takes and narrations go (Scratch Disks ▸ Captured Audio and Video, else next
//! to the project).
//!
//! `edit.pasteMedia` imports the files and puts them on the Timeline at the playhead, end to end,
//! without overwriting anything: each clip goes on the first free track from the targeted one
//! outward (up for video, down for audio), and a track is added when every track is busy there.
//! With `insert` they are inserted on the targeted tracks instead, as Paste Insert does.

use filmcraft_project::{BinId, ClipId, ItemId, TrackId, TrackKind};
use filmcraft_time::Tick;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad, bool_p};
use crate::{EngineError, Result, Session};

/// A paste is one undo group, including the project snapshots for its intermediate steps.
pub const MAX_PASTE_FILES: usize = 256;
pub const MAX_PASTE_PATH_BYTES: usize = 32 * 1024;
pub const MAX_GIF_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_IMAGE_SIDE: usize = 32_768;

/// Check the canvas before allocating, encoding or fingerprinting a clipboard image.
pub fn clipboard_rgba_len(width: usize, height: usize) -> Option<usize> {
    if width == 0 || height == 0 || width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return None;
    }
    width.checked_mul(height)?.checked_mul(4).filter(|n| *n <= MAX_IMAGE_BYTES)
}

/// Write a pasted image (PNG bytes) to a new `Pasted Image <n>.png`; returns its path.
pub fn save_pasted_image(s: &mut Session, png: &[u8]) -> Result<String> {
    save_pasted_bytes(s, png, "png")
}

/// Retain the original GIF bytes, including animation and frame timing.
pub fn save_pasted_gif(s: &mut Session, bytes: &[u8]) -> Result<String> {
    // Reject invalid or oversized canvases and truncated payloads before creating any file.
    // The movie importer handles actual frame decoding, once.
    let Some(&[w0, w1, h0, h1]) = bytes.get(6..10) else {
        return Err(EngineError::Other("Missing clipboard GIF dimensions".into()));
    };
    let width = usize::from(u16::from_le_bytes([w0, w1]));
    let height = usize::from(u16::from_le_bytes([h0, h1]));
    if bytes.len() > MAX_GIF_BYTES
        || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"))
        || clipboard_rgba_len(width, height).is_none()
        || !bytes.ends_with(&[0, 0x3b])
        || !bytes.get(13..).is_some_and(|body| body.len() >= 16 && body.contains(&0x2c))
    {
        return Err(EngineError::Other("Invalid or oversized clipboard GIF".into()));
    }
    save_pasted_bytes(s, bytes, "gif")
}

fn save_pasted_bytes(s: &mut Session, bytes: &[u8], extension: &str) -> Result<String> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err(EngineError::Other("Invalid or oversized clipboard image".into()));
    }
    let dir = crate::voiceover::media_dir(s, &Value::Null, "Pasted Images");
    let names: std::collections::HashSet<&str> = s.project.items.values().map(|i| i.name.as_str()).collect();
    for k in 1..=99_999u32 {
        let file = format!("Pasted Image {k}.{extension}");
        if names.contains(file.as_str()) {
            continue;
        }
        let path = std::path::Path::new(&dir).join(file).to_string_lossy().into_owned();
        // Another editor may claim this name while we encode. Never overwrite an existing
        // image, directory or broken symlink, even when metadata could not be read.
        match s.services.write_file_new(&path, bytes) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(EngineError::Other(format!("{path}: {e}"))),
        }
    }
    Err(EngineError::Other(format!("{dir}: no free file name for Pasted Image <n>.{extension}")))
}

fn paste_media(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.pasteMedia";
    let paths = p.get("paths").and_then(Value::as_array).ok_or_else(|| bad(cmd, "need `paths`"))?;
    if paths.is_empty() || paths.len() > MAX_PASTE_FILES {
        return Err(bad(cmd, format!("paste 1 to {MAX_PASTE_FILES} files at a time")));
    }
    for path in paths {
        if !path.as_str().is_some_and(|p| p.len() <= MAX_PASTE_PATH_BYTES && !p.trim().is_empty() && !p.contains('\0')) {
            return Err(bad(cmd, "invalid or oversized file path"));
        }
    }
    for flag in ["place", "insert"] {
        if p.get(flag).is_some_and(|v| !v.is_boolean() && !v.is_null()) {
            return Err(bad(cmd, format!("{flag} must be a boolean")));
        }
    }
    let bin = match p.get("bin") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let bin = BinId(value.as_u64().ok_or_else(|| bad(cmd, "invalid bin id"))?);
            s.project.root.find_bin(bin).ok_or_else(|| bad(cmd, "destination bin not found"))?;
            Some(bin)
        }
    };
    let place = bool_p(p, "place").unwrap_or(true);
    if place && s.active_sequence().is_none() {
        return Err(EngineError::NoSequence);
    }
    let insert = bool_p(p, "insert").unwrap_or(false);
    let clean = !s.is_dirty();
    let mut items = Vec::new();
    let result = s.edit_group(if insert { "Paste Insert" } else { "Paste" }, |s| {
        let mut import = json!({"paths": paths, "imageSequence": false});
        if let Some(b) = bin {
            import["bin"] = json!(b.0);
        }
        let imported = s.execute("file.import", import)?;
        if let Some(ids) = imported["items"].as_array() {
            items.extend(ids.iter().filter_map(Value::as_u64).map(ItemId));
        }
        // file.import allows partial success. Don't silently drop a missing file and shift
        // every later clip. Optional ingest/transcription warnings still allow a full paste.
        let documents = imported["documents"].as_array().map_or(0, Vec::len);
        if items.len().saturating_add(documents) < paths.len() {
            let message =
                imported["errors"].as_array().and_then(|errors| errors.first()).and_then(Value::as_str).unwrap_or("Some clipboard files could not be imported");
            return Err(EngineError::Other(message.to_owned()));
        }
        let clips = if place && !items.is_empty() { place_items(s, &items, insert)? } else { Vec::new() };
        Ok(json!({"items": items.iter().map(|i| i.0).collect::<Vec<_>>(), "clips": clips.iter().map(|c| c.0).collect::<Vec<_>>() }))
    });
    if result.is_err() {
        // edit_group restored the project and selection. Release the decoded images it
        // no longer references, and avoid prompting to save an unchanged clean project.
        for id in items {
            s.media.remove(id);
        }
        if clean {
            s.saved_revision = s.revision;
        }
    }
    result
}

fn place_items(s: &mut Session, items: &[ItemId], insert: bool) -> Result<Vec<ClipId>> {
    let mut at = s.playhead();
    let mut clips: Vec<ClipId> = Vec::new();
    for item in items {
        let pi = s.project.item(*item).ok_or_else(|| EngineError::Other("Imported item not found".into()))?;
        let (dur, video, audio) = (crate::commands::full_duration(s, pi), pi.has_video(), pi.has_audio());
        let end = at.0.checked_add(dur.0).map(Tick).filter(|end| *end > at).ok_or_else(|| EngineError::Other("Invalid clipboard placement range".into()))?;
        let mut params = json!({"item": item.0, "time": at.0, "insert": insert});
        if !insert {
            if video {
                params["track"] = json!(free_track(s, TrackKind::Video, at, end)?.0);
            }
            if audio {
                params["audioTrack"] = json!(free_track(s, TrackKind::Audio, at, end)?.0);
            }
        }
        let placed = s.execute("timeline.place", params)?;
        let ids: Vec<ClipId> = placed["clips"].as_array().map(|a| a.iter().filter_map(Value::as_u64).map(ClipId).collect()).unwrap_or_default();
        let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
        at = ids.iter().filter_map(|c| seq.find_item(*c)).map(|(_, it)| it.end()).max().ok_or_else(|| EngineError::Other("No clip was placed".into()))?;
        clips.extend(ids);
    }
    // the playhead goes to the end of what was pasted, as after Paste
    s.set_playhead(at);
    s.state.selection = clips.clone();
    Ok(clips)
}

/// The first unlocked track of `kind` from the targeted one outward with nothing in `start..end`.
/// When every track is busy there, a new one is added (on top for video, at the bottom for audio).
fn free_track(s: &mut Session, kind: TrackKind, start: Tick, end: Tick) -> Result<TrackId> {
    free_track_from(s, kind, start, end, None)
}

/// Find a free track at or above/below the requested drop destination.
pub(crate) fn free_track_from(s: &mut Session, kind: TrackKind, start: Tick, end: Tick, preferred: Option<TrackId>) -> Result<TrackId> {
    if start < Tick::ZERO || end <= start {
        return Err(EngineError::Other("Invalid placement range".into()));
    }
    let seq = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let tg = s.targeting();
    let (tracks, dest) = match kind {
        TrackKind::Video => (&seq.video_tracks, tg.video_dest),
        TrackKind::Audio => (&seq.audio_tracks, tg.audio_dest),
    };
    let from = preferred.or(dest).and_then(|d| tracks.iter().position(|t| t.id == d)).unwrap_or(0);
    let free = tracks.iter().skip(from).find(|t| !t.locked && !t.items.iter().any(|i| i.start < end && i.end() > start)).map(|t| t.id);
    if let Some(t) = free {
        return Ok(t);
    }
    let (params, key) = match kind {
        TrackKind::Video => (json!({"video": 1}), "video"),
        TrackKind::Audio => (json!({"video": 0, "audio": 1}), "audio"),
    };
    let added = s.execute("sequence.addTracks", params)?;
    added[key][0].as_u64().map(TrackId).ok_or_else(|| EngineError::Other("no track was added".into()))
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "edit.pasteMedia",
        label: "Paste Media",
        menu: &[],
        shortcut: None,
        params: r#"{"paths":[str],"insert":bool?,"place":bool=true,"bin":binId?}"#,
        enabled: always,
        run: paste_media,
        journal: true,
    }]
}
