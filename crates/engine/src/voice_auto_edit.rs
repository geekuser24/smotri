//! Beat-driven video assembly. Analysis is background work; publishing is one undoable edit.
use crate::{
    EngineError, Result, Session,
    commands::{CommandSpec, has_seq},
};
use filmcraft_project::{ClipId, ItemId, Project, TrackItem, TrackKind};
use filmcraft_time::{TICKS_PER_SECOND, Tick, TimeRange};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, atomic::Ordering},
};
mod montage;
mod rhythm;
#[cfg(test)]
const SR: u32 = 48_000;

/// The booleans define a palette, not a stack to apply on every cut.
/// No frequency selection means automatic broadband onset detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Options {
    pub kicks: bool,
    pub hats: bool,
    pub peaks: bool,
    pub threshold_db: i32,
    pub gap_ms: u32,
    pub slow: bool,
    pub fast: bool,
    pub flash: bool,
    pub glow: bool,
    pub shake: bool,
    pub zoom: bool,
    pub pan: bool,
    pub dissolve: bool,
    pub whip: bool,
    pub push: bool,
    pub intensity: u32,
    pub seed: u32,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            kicks: false,
            hats: false,
            peaks: false,
            threshold_db: -42,
            gap_ms: 330,
            slow: true,
            fast: true,
            flash: true,
            glow: true,
            shake: true,
            zoom: true,
            pan: true,
            dissolve: true,
            whip: true,
            push: true,
            intensity: 100,
            seed: 0,
        }
    }
}
impl Options {
    pub fn parse(p: &Value) -> Result<Self> {
        if !p.as_object().is_some_and(|o| o.len() <= 17 && o.values().all(|v| v.is_boolean() || v.is_number())) {
            return Err(err("EDIT: invalid settings"));
        }
        let opt: Self = serde_json::from_value(p.clone()).map_err(|_| err("EDIT: invalid setting or value type"))?;
        if !(-60..=0).contains(&opt.threshold_db) || !(100..=2000).contains(&opt.gap_ms) || !(10..=150).contains(&opt.intensity) {
            return Err(err("EDIT: thresholdDb −60…0, gapMs 100…2000, intensity 10…150"));
        }
        Ok(opt)
    }
}

const MAX_SECONDS: i64 = 180;
fn err(s: impl Into<String>) -> EngineError {
    EngineError::Other(s.into())
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
pub struct Pending {
    job: u64,
    snapshot: Arc<Project>,
    sequence: ItemId,
    selection: Vec<ClipId>,
    videos: Vec<TrackItem>,
    options: Options,
    duration: Tick,
    output: Arc<Mutex<Option<Output>>>,
}
struct Output {
    cuts: Vec<(Tick, f32)>,
    bpm: Option<f64>,
    wav: PathBuf,
}
pub struct Selection {
    pub videos: Vec<TrackItem>,
    pub audio: Vec<ClipId>,
    pub begin: Tick,
    pub end: Tick,
}
pub fn selection(s: &Session, music: Option<&[ClipId]>) -> Result<Selection> {
    if s.state.selection.len() > 200 || s.project.next_id > Project::MAX_NEXT_ID {
        return Err(err("EDIT: select up to 100 video and 100 audio clips"));
    }
    let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
    let mut videos = Vec::new();
    let mut audio = Vec::new();
    let mut begin = None;
    let mut end = Tick::ZERO;
    for id in &s.state.selection {
        let (tid, c) = q.find_item(*id).ok_or_else(|| err("Jarvis Edit: выделение устарело"))?;
        let t = q.track(tid).ok_or(EngineError::NoSequence)?;
        if !c.enabled || (t.kind == TrackKind::Audio && (!t.enabled || t.muted || music.is_some_and(|ids| !ids.contains(id)))) {
            continue;
        }
        if c.start < Tick::ZERO
            || c.duration <= Tick::ZERO
            || c.start.0.checked_add(c.duration.0).is_none()
            || c.reverse
            || c.frame_hold.is_some()
            || !c.speed.is_finite()
            || c.speed <= 0.
            || c.effects.iter().any(|e| {
                e.effect == "time_remap" && (e.params.values().any(|p| !p.keyframes.is_empty()) || (e.f64_at("speed", c.source_in) - 100.).abs() > 0.001)
            })
        {
            return Err(err("Jarvis Edit: нужны клипы без реверса, стоп-кадра и Time Remapping"));
        }
        if t.kind == TrackKind::Video {
            videos.push(c.clone());
        } else if t.kind == TrackKind::Audio {
            audio.push(*id);
            begin = Some(begin.map_or(c.start, |b: Tick| b.min(c.start)));
            end = end.max(c.end());
        }
    }
    if music.is_some_and(|ids| ids.len() != audio.len() || ids.iter().any(|id| !audio.contains(id))) {
        return Err(err("EDIT: choose audio from the current selection"));
    }
    if videos.is_empty() {
        return Err(err("Jarvis Edit: выдели хотя бы один видеоклип и аудио с музыкой"));
    }
    if audio.is_empty() {
        return Err(err("Jarvis Edit: не хватает выделенного аудиоклипа с музыкой или ударами"));
    }
    if videos.len() > 100 || audio.len() > 100 {
        return Err(err("Jarvis Edit: максимум 100 видео и 100 аудиоклипов"));
    }
    videos.sort_by_key(|c| (c.start, c.id));
    let begin = begin.ok_or_else(|| err("Jarvis Edit: нет аудио"))?;
    if videos.iter().any(|c| c.duration < q.settings.frame_rate.tick_of(6)) {
        return Err(err("Jarvis Edit: видеоклипы должны быть не короче 6 кадров"));
    }
    Ok(Selection { videos, audio, begin, end })
}
fn start(s: &mut Session, p: &Value) -> Result<Value> {
    if !s.voice_auto_edits.is_empty() {
        return Err(err("Jarvis Edit: анализ уже выполняется"));
    }
    let (opt, music) = if let Some(list) = p.get("audioClips") {
        let ids = list.as_array().filter(|a| (1..=100).contains(&a.len())).ok_or_else(|| err("EDIT: select 1–100 audio clips"))?;
        let ids = ids.iter().map(|v| v.as_u64().map(ClipId).ok_or_else(|| err("EDIT: invalid audio clip"))).collect::<Result<Vec<_>>>()?;
        let Some(obj) = p.as_object().filter(|m| m.len() <= 18 && m.iter().all(|(k, v)| k == "audioClips" || v.is_boolean() || v.is_number())) else {
            return Err(err("EDIT: invalid settings"));
        };
        let values = obj.iter().filter(|(k, _)| k.as_str() != "audioClips").map(|(k, v)| (k.clone(), v.clone())).collect();
        (Options::parse(&Value::Object(values))?, Some(ids))
    } else {
        (Options::parse(p)?, None)
    };
    let Selection { videos, audio, begin, end } = selection(s, music.as_deref())?;
    if end - begin < Tick(TICKS_PER_SECOND * 2) || end - begin > Tick(TICKS_PER_SECOND * MAX_SECONDS) {
        return Err(err("Jarvis Edit: выбери от 2 секунд до 3 минут аудио"));
    }
    let sequence = s.state.active_sequence.ok_or(EngineError::NoSequence)?;
    let mut q = s.active_sequence().ok_or(EngineError::NoSequence)?.clone();
    for t in &mut q.audio_tracks {
        t.items.retain(|c| audio.contains(&c.id));
    }
    q.settings.sample_rate = 48000;
    let duration = q.settings.frame_rate.snap_nearest(end - begin);
    if duration < q.settings.frame_rate.tick_of(6) || duration <= Tick::ZERO || duration > Tick::from_units(MAX_SECONDS + 1, 1) {
        return Err(err("EDIT: invalid duration or frame rate"));
    }
    let snapshot = s.project.clone();
    let provider = s.media.full_res_provider(snapshot.clone(), s.services.clone()).recording();
    let id = s.jobs.iter().map(|j| j.id).max().unwrap_or(0).saturating_add(1);
    let job = crate::Job { id, label: "Jarvis: rhythmic edit".into(), progress: Default::default(), result: Default::default() };
    let progress = job.progress.clone();
    let result = job.result.clone();
    let output: Arc<Mutex<Option<Output>>> = Arc::default();
    let out = output.clone();
    let base = s
        .path
        .as_ref()
        .and_then(|p| std::path::Path::new(p).parent().map(|p| p.join("Jarvis Edits")))
        .or_else(|| crate::autosave::default_data_dir().map(|p| p.join("Jarvis Edits")))
        .ok_or_else(|| err("No output folder"))?;
    let run = move || {
        let work = || -> Result<Output> {
            let frames = usize::try_from(duration.to_units_floor(48000)).map_err(|_| err("EDIT: invalid audio length"))?;
            let mut stereo = Vec::with_capacity(frames * 2);
            progress.total.store(100, Ordering::Relaxed);
            *lock(&progress.status) = "Jarvis Edit: анализ выбранной музыки".into();
            let offset = begin.to_units_floor(48000);
            let mut at = 0;
            while at < frames {
                if progress.cancel.load(Ordering::Relaxed) {
                    return Err(err("Jarvis Edit отменён"));
                }
                let n = (frames - at).min(48000);
                let buf = filmcraft_render::mixer::mix_graph(&snapshot, &q, offset + at as i64, n, &provider, None);
                if buf.channels.len() > 2 {
                    return Err(err("Jarvis Edit: для этой версии нужен моно или стерео мастер-аудио"));
                }
                if buf.frames() != n || buf.channels.is_empty() {
                    return Err(err("Jarvis Edit: аудио не удалось прочитать"));
                }
                for i in 0..n {
                    let l = buf.channels.first().and_then(|c| c.get(i)).copied().unwrap_or(0.);
                    let r = buf.channels.get(1).and_then(|c| c.get(i)).copied().unwrap_or(l);
                    if !l.is_finite() || !r.is_finite() {
                        return Err(err("Jarvis Edit: некорректные аудиосэмплы"));
                    }
                    stereo.extend([l, r]);
                }
                at += n;
                progress.done.store((at * 35 / frames) as u64, Ordering::Relaxed);
            }
            if !provider.offline_used().is_empty() {
                return Err(err("Jarvis Edit: аудиофайл недоступен; переподключи медиа"));
            }
            *lock(&progress.status) = "Jarvis Edit: поиск ударов и темпа".into();
            progress.done.store(45, Ordering::Relaxed);
            let (cuts, bpm) = rhythm::analyze(&stereo, q.settings.frame_rate, duration, &opt)?;
            progress.done.store(90, Ordering::Relaxed);
            if progress.cancel.load(Ordering::Relaxed) {
                return Err(err("Jarvis Edit отменён"));
            }
            std::fs::create_dir_all(&base).map_err(|e| err(e.to_string()))?;
            let date: chrono::DateTime<chrono::Utc> = std::time::SystemTime::now().into();
            let wav = base.join(format!("Jarvis-Edit-{}-{id}.wav", date.format("%Y-%m-%d_%H-%M-%S%.3f")));
            use std::io::Write;
            let bytes = filmcraft_media::wav::write_wav16(&stereo, 2, 48000);
            let mut file = std::fs::File::create_new(&wav).map_err(|e| err(format!("EDIT: {e}")))?;
            if let Err(e) = file.write_all(&bytes).and_then(|_| file.flush()) {
                drop(file);
                let _ = std::fs::remove_file(&wav);
                return Err(err(format!("EDIT: {e}")));
            }
            Ok(Output { cuts, bpm, wav })
        };
        match work() {
            Ok(o) => {
                let path = o.wav.to_string_lossy().into_owned();
                *lock(&out) = Some(o);
                *lock(&result) = Some(Ok(filmcraft_export::Report { path, frames: 0, seconds: 0., bytes: 0, render_fps: 0., extra_files: vec![] }));
                progress.done.store(100, Ordering::Relaxed);
            }
            Err(e) => {
                *lock(&result) = Some(Err(e.to_string()));
            }
        }
        progress.finished.store(true, Ordering::Release);
    };
    let run = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), run);
    std::thread::Builder::new().name("Jarvis rhythmic edit".into()).spawn(run).map_err(|e| err(e.to_string()))?;
    s.voice_auto_edits.push(Pending {
        job: id,
        snapshot: s.project.clone(),
        sequence,
        selection: s.state.selection.clone(),
        videos,
        options: opt,
        duration,
        output,
    });
    s.jobs.push(job);
    s.toast("Jarvis Edit: анализирую удары; результат откроется отдельным эпизодом");
    Ok(json!({"job":id}))
}
/// Renderable, disposable sequence for the dialog. Reuse the actual
/// assembly code without allocating IDs in the user's project or running a job.
pub fn example(project: &Project, source: ItemId, videos: &[TrackItem], opt: &Options) -> Result<(Arc<Project>, ItemId, Tick)> {
    let settings = project.sequence(source).ok_or(EngineError::NoSequence)?.settings.clone();
    if project.next_id > Project::MAX_NEXT_ID || videos.is_empty() || videos.len() > 100 {
        return Err(err("EDIT: invalid preview sources"));
    }
    let rate = settings.frame_rate;
    let frames = videos.iter().take(2).map(|c| rate.frame_at(c.duration) / 3).min().unwrap_or(0).clamp(6, rate.frame_at(Tick::from_units(3, 4)).clamp(6, 120));
    let end = rate.tick_of(2 * frames);
    let mut pr = project.clone();
    let id = pr.new_sequence("EDIT", settings, 1, 0, None);
    montage::build(&mut pr, id, videos, &[(Tick::ZERO, 3.), (rate.tick_of(frames), 3.), (end, 0.)], opt)?;
    Ok((Arc::new(pr), id, end))
}
fn apply(s: &mut Session, p: &Pending, o: Output) -> Result<()> {
    if !Arc::ptr_eq(&s.project, &p.snapshot) || s.state.active_sequence != Some(p.sequence) || s.state.selection != p.selection {
        return Err(err("Jarvis Edit: проект или выделение изменились во время анализа; повтори команду"));
    }
    let mut count = 0;
    s.edit_group("Jarvis: rhythmic edit", |s| {
        let audio = crate::commands::import_streamed(s, &o.wav.to_string_lossy(), None)?;
        let id = s.edit("Build rhythmic sequence", |pr, st| {
            let settings = pr.sequence(p.sequence).ok_or(EngineError::NoSequence)?.settings.clone();
            let rate = settings.frame_rate;
            let date: chrono::DateTime<chrono::Utc> = std::time::SystemTime::now().into();
            let id = pr.new_sequence(&format!("Jarvis Edit {}", date.format("%d.%m %H:%M:%S UTC")), settings, 1, 1, None);
            count = montage::build(pr, id, &p.videos, &o.cuts, &p.options)?;
            let a = pr
                .make_track_item(audio, TrackKind::Audio, Tick::ZERO, TimeRange::new(Tick::ZERO, p.duration), rate)
                .ok_or_else(|| err("Cannot place music"))?;
            let q = pr.sequence_mut(id).ok_or(EngineError::NoSequence)?;
            q.audio_tracks.first_mut().ok_or_else(|| err("Audio track missing"))?.items.push(a);
            q.check().map_err(err)?;
            st.project_selection = vec![id];
            Ok(id)
        })?;
        s.execute("sequence.open", json!({"item":id}))?;
        s.execute("playhead.set", json!({"time":0}))?;
        Ok(())
    })?;
    s.toast(format!("Jarvis Edit: готово, {count} фрагментов{}. Отменить — Undo", o.bpm.map(|b| format!(", {b:.0} BPM")).unwrap_or_default()));
    Ok(())
}
pub(crate) fn poll(s: &mut Session) {
    let mut i = 0;
    while i < s.voice_auto_edits.len() {
        let p = &s.voice_auto_edits[i];
        if s.jobs.iter().find(|j| j.id == p.job).is_some_and(|j| !j.progress.finished.load(Ordering::Acquire)) {
            i += 1;
            continue;
        }
        let p = s.voice_auto_edits.remove(i);
        if s.jobs.iter().find(|j| j.id == p.job).is_some_and(|j| j.progress.cancel.load(Ordering::Relaxed)) {
            continue;
        }
        let output = lock(&p.output).take();
        let r = if let Some(o) = output {
            apply(s, &p, o)
        } else {
            Err(err(s
                .jobs
                .iter()
                .find(|j| j.id == p.job)
                .and_then(|j| lock(&j.result).clone())
                .and_then(|r| r.err())
                .unwrap_or_else(|| "Jarvis Edit: анализ завершился без результата".into())))
        };
        if let Err(e) = r {
            if let Some(j) = s.jobs.iter().find(|j| j.id == p.job) {
                *lock(&j.result) = Some(Err(e.to_string()));
            }
            s.error_toast("voice.autoEdit", e.to_string());
        }
    }
}
pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "voice.autoEdit",
        label: "Jarvis Auto Edit",
        menu: &[],
        shortcut: None,
        params: r#"{audioClips:[id]?,kicks:bool?,hats:bool?,peaks:bool?,thresholdDb:-60..0?,gapMs:100..2000?,slow:bool?,fast:bool?,flash:bool?,glow:bool?,shake:bool?,zoom:bool?,pan:bool?,dissolve:bool?,whip:bool?,push:bool?,intensity:10..150?,seed:u32?}"#,
        enabled: has_seq,
        run: start,
        journal: true,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_are_bounded_and_do_not_launch_invalid_jobs() {
        assert_eq!(Options::parse(&json!({})).unwrap(), Options::default());
        let opts = Options::parse(&json!({"kicks":true,"gapMs":150,"slow":false,"thresholdDb":-30})).unwrap();
        assert!(opts.kicks && opts.glow && !opts.slow);
        let mut s = Session::default();
        assert!(!s.is_enabled("voice.autoEdit"));
        s.execute("file.openDemoProject", json!({})).unwrap();
        let q = s.active_sequence().unwrap();
        s.state.selection = vec![q.video_tracks[0].items[0].id, q.audio_tracks[1].items[0].id];
        for p in [
            json!({"hats":1}),
            json!({"gapMs":0}),
            json!({"seed":-1}),
            json!({"intensity":151}),
            json!({"thresholdDb":1}),
            json!({"thresholdDb":-61}),
            json!({"file":"x"}),
            json!({"audioClips":[false]}),
            json!({"audioClips":[]}),
            json!({"audioClips":[999]}),
        ] {
            assert!(s.execute("voice.autoEdit", p).is_err());
            assert!(s.voice_auto_edits.is_empty());
        }
    }
    fn rhythm(samples: &[f32], rate: filmcraft_time::FrameRate, duration: Tick) -> Result<(Vec<(Tick, f32)>, Option<f64>)> {
        rhythm::analyze(&samples.iter().flat_map(|v| [*v, *v]).collect::<Vec<_>>(), rate, duration, &Options::default())
    }
    fn drums() -> Vec<f32> {
        let mut x = vec![0.; SR as usize * 12];
        for beat in 0..24 {
            let start = beat * SR as usize / 2;
            let gain = if beat % 4 == 0 { 0.8 } else { 0.12 };
            for i in 0..4800 {
                let t = i as f32 / SR as f32;
                x[start + i] += gain * (-t * 45.).exp() * (std::f32::consts::TAU * (65. * t + 0.3 * (1. - (-t * 50.).exp()))).sin();
            }
        }
        x
    }
    #[test]
    fn attacks_include_quiet_beats_and_reject_silence() {
        let rate = filmcraft_time::FrameRate::FPS_24;
        let (cuts, _) = rhythm(&drums(), rate, Tick(12 * TICKS_PER_SECOND)).unwrap();
        assert!(cuts.len() > 12, "{cuts:?}");
        let near = |time: f64| cuts.iter().any(|(t, _)| (t.0 as f64 / TICKS_PER_SECOND as f64 - time).abs() < 0.09);
        for t in [0.5, 1.0, 2.5, 4.5, 6.5] {
            assert!(near(t), "quiet attack {t}: {cuts:?}");
        }
        assert!(rhythm(&vec![0.; SR as usize * 4], rate, Tick(4 * TICKS_PER_SECOND)).is_err());
        assert!(rhythm(&[f32::NAN], rate, Tick(TICKS_PER_SECOND)).is_err());
    }
    #[test]
    fn montage_is_bounded_alternates_preserves_sources_and_undo() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        let q = s.active_sequence().unwrap();
        let ids = vec![q.video_tracks[0].items[0].id, q.video_tracks[0].items[1].id, q.audio_tracks[1].items[0].id];
        s.state.selection = ids.clone();
        let videos = selection(&s, None).unwrap().videos;
        let before = s.project.clone();
        let original = s.state.active_sequence.unwrap();
        let undo = s.history.undo.len();
        let duration = s.sequence_rate().snap_nearest(Tick(TICKS_PER_SECOND * 12));
        let dir = std::env::temp_dir().join(format!("filmcraft-beat-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("beats.wav");
        let mut audio = drums();
        audio.resize(duration.to_units_floor(i64::from(SR)) as usize, 0.);
        std::fs::write(&wav, filmcraft_media::wav::write_wav16(&audio, 1, SR)).unwrap();
        let p = Pending {
            job: 0,
            snapshot: before.clone(),
            sequence: original,
            selection: ids,
            videos: videos.clone(),
            options: Options::default(),
            duration,
            output: Default::default(),
        };
        let rate = s.sequence_rate();
        let (cuts, bpm) = rhythm(&audio, rate, duration).unwrap();
        let output = || Output { cuts: cuts.clone(), bpm, wav: wav.clone() };
        apply(&mut s, &p, output()).unwrap();
        let q = s.active_sequence().unwrap();
        q.check().unwrap();
        assert_ne!(s.state.active_sequence, Some(original));
        assert_eq!(s.project.sequence(original), before.sequence(original));
        assert_eq!(q.duration(), duration);
        let clips = &q.video_tracks[0].items;
        assert!(clips.len() > 12);
        for pair in clips.windows(2) {
            assert_ne!(pair[0].item, pair[1].item);
            assert_eq!(pair[0].end(), pair[1].start);
        }
        for c in clips {
            let source = videos.iter().find(|v| v.item == c.item).unwrap();
            assert!(c.source_in >= source.source_in);
            assert!(c.source_time_at(c.end()) <= source.source_time_at(source.end()));
        }
        assert!(s.render_program(0.1).unwrap().px.chunks(4).any(|p| p[0] > 0.02 || p[1] > 0.02 || p[2] > 0.02));
        assert_eq!(s.history.undo.len(), undo + 1);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.project, before);
        s.execute("sequence.open", json!({"item":original})).unwrap();
        s.state.selection.clear();
        assert!(apply(&mut s, &p, output()).is_err());
        assert_eq!(s.project, before);
        for args in [json!(null), json!({"clips":[]})] {
            assert!(start(&mut s, &args).is_err());
        }
        assert!(selection(&s, None).is_err());
        s.state.selection = vec![videos[0].id];
        assert!(selection(&s, None).err().unwrap().to_string().contains("аудио"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
