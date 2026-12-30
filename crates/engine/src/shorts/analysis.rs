//! All offsets are absolute sequence times, even for selected ranges. Sample only
//! that range. The editor thread just captures the inputs and submits a job.
use super::*;
use crate::media_pool::PoolProvider;
use filmcraft_export::Progress;
use filmcraft_project::{Sequence, transcript::Word};
use std::io::Read;

fn input_str<'a>(p: &'a Value, k: &str, default: &'a str, cap: usize) -> Result<&'a str> {
    match p.get(k) {
        None => Ok(default),
        Some(v) => v.as_str().filter(|s| s.len() <= cap && !s.chars().any(char::is_control)).map(str::trim).ok_or_else(|| err(format!("Invalid {k}"))),
    }
}
fn request(s: &Session, p: &Value, source: ItemId, q: &Sequence) -> Result<Request> {
    let scope = input_str(p, "scope", "sequence", 16)?;
    let speech = input_str(p, "speech", "auto", 12)?;
    let analyst = input_str(p, "analyst", "local", 16)?;
    let model = input_str(p, "model", "", 128)?;
    let srt = input_str(p, "srt", "", 4096)?;
    let limit = p.get("limit").map_or(Some(12), Value::as_u64).filter(|n| (1..=12).contains(n)).ok_or_else(|| err("Select 1–12 stories"))? as u32;
    if !matches!(analyst, "local" | "ollama" | "openai" | "gemini" | "grok")
        || !matches!(speech, "auto" | "fresh" | "visual")
        || !matches!(scope, "sequence" | "selection")
    {
        return Err(err("Invalid source, speech mode or analyst"));
    }
    if !srt.is_empty() && (speech != "auto" || !std::path::Path::new(srt).extension().is_some_and(|e| e.eq_ignore_ascii_case("srt"))) {
        return Err(err("Select a SubRip (.srt) file with automatic speech mode"));
    }
    let (a, b) = if scope == "selection" {
        if s.state.active_sequence != Some(source) || s.state.selection.is_empty() || s.state.selection.len() > 1000 {
            return Err(err("Select clips on the active timeline first"));
        }
        let (mut begin, mut end) = (Tick::MAX, Tick::ZERO);
        for id in &s.state.selection {
            let (_, c) = q.find_item(*id).ok_or_else(|| err("Selection changed. Reselect clips."))?;
            begin = begin.min(c.start);
            end = end.max(c.end());
        }
        (begin, end)
    } else {
        (Tick::ZERO, q.duration())
    };
    if a < Tick::ZERO || b <= a || b > q.duration() || b - a > Tick::from_units(7200, 1) || b - a < Tick::from_units(1, 1) {
        return Err(err("Select between one second and two hours on the timeline"));
    }
    if !q.video_tracks.iter().any(|t| t.enabled && t.items.iter().any(|c| c.enabled && c.start < b && c.end() > a)) {
        return Err(err("No visible video in this range"));
    }
    Ok(Request {
        region: Part { start_ms: a.to_units_floor(1000), end_ms: b.to_units_floor(1000), camera_rect: None },
        scope: scope.into(),
        track_camera: p.get("trackCamera").map_or(Some(true), Value::as_bool).ok_or_else(|| err("Invalid trackCamera flag"))?,
        speech: speech.into(),
        analyst: analyst.into(),
        model: model.into(),
        srt: srt.into(),
        limit,
    })
}

fn imported(path: &str, region: &Part) -> Result<Transcript> {
    const MAX: u64 = 3 * 1024 * 1024;
    let meta = std::fs::metadata(path).map_err(|e| err(format!("Cannot open SRT: {e}")))?;
    if !meta.is_file() || meta.len() > MAX {
        return Err(err("Choose an SRT file up to 3 MB"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes)).map_err(|e| err(format!("Cannot read SRT: {e}")))?;
    if bytes.len() as u64 > MAX || bytes.iter().filter(|b| **b == b'\n').count() > 150_000 {
        return Err(err("SRT is too large"));
    }
    let doc = filmcraft_captions::parse(&bytes, filmcraft_captions::Format::Srt).map_err(|e| err(format!("SRT: {e}")))?;
    let mut tr = Transcript::default();
    for c in doc.cues {
        if c.start.to_units_floor(1000) < region.end_ms && c.end.to_units_floor(1000) > region.start_ms {
            editorial::phrase(&mut tr, &c.text, c.start, c.end)?;
        }
    }
    let tr = editorial::clean(tr, region)?;
    if tr.words.is_empty() {
        return Err(err("No subtitles in this timeline range. Use sequence timecodes."));
    }
    Ok(tr)
}

fn existing(pr: &Project, q: &Sequence, r: &Part) -> Result<Option<(Transcript, &'static str)>> {
    let mut tr = Transcript::default();
    if !pr.transcripts.is_empty() {
        let mut transcripts = std::borrow::Cow::Borrowed(&pr.transcripts);
        for c in q.audio_tracks.iter().flat_map(|t| &t.items) {
            if !transcripts.contains_key(&c.item)
                && let Some((id, _, Some(_))) = pr.resolve_media(c.item)
                && let Some(t) = pr.transcripts.get(&id)
            {
                transcripts.to_mut().insert(c.item, t.clone());
            }
        }
        let mut seq = q.clone();
        seq.audio_tracks.retain(|t| t.enabled && !t.muted);
        for t in &mut seq.audio_tracks {
            t.items.retain(|c| c.end().to_units_floor(1000) > r.start_ms && c.start.to_units_floor(1000) < r.end_ms);
        }
        let count =
            seq.audio_tracks.iter().flat_map(|t| &t.items).filter_map(|c| transcripts.get(&c.item)).fold(0usize, |n, tr| n.saturating_add(tr.words.len()));
        if count <= 2_000_000 {
            for w in filmcraft_edit::transcript::sequence_words(&seq, &transcripts) {
                if tr.words.len() >= 100_000 {
                    return Err(err("Select fewer spoken phrases"));
                }
                tr.words.push(Word::new(w.text, w.start, w.end));
            }
            tr = editorial::clean(tr, r)?;
            if !tr.words.is_empty() {
                return Ok(Some((tr, "project")));
            }
        }
    }
    for track in q.caption_tracks.iter().filter(|t| t.enabled) {
        for c in &track.captions {
            if c.start.to_units_floor(1000) < r.end_ms && (c.start + c.duration).to_units_floor(1000) > r.start_ms {
                editorial::phrase(&mut tr, &c.text, c.start, c.start + c.duration)?;
            }
        }
        tr = editorial::clean(tr, r)?;
        if !tr.words.is_empty() {
            return Ok(Some((tr, "captions")));
        }
    }
    Ok(None)
}
pub(super) fn check(progress: &Progress) -> Result<()> {
    if progress.cancel.load(Ordering::Acquire) { Err(err("Cancelled")) } else { Ok(()) }
}

fn movement(provider: &PoolProvider, source: ItemId, r: &Part, progress: &Progress) -> Result<Vec<(i64, u8)>> {
    let q = provider.project.sequence(source).ok_or(EngineError::NoSequence)?;
    let scale = (96. / q.settings.width.max(q.settings.height).max(1) as f32).min(1.);
    let opts = filmcraft_render::RenderOptions { scale, effects: false, captions: false, ..Default::default() };
    let step = ((r.end_ms - r.start_ms + 479) / 480).max(500);
    let mut result = Vec::new();
    let mut prev: Vec<f32> = Vec::new();
    let mut at = r.start_ms;
    while at < r.end_ms {
        check(progress)?;
        let frame = filmcraft_render::render_sequence(&provider.project, source, Tick::from_units(at, 1000), opts, provider);
        let mut score = 0.;
        if prev.len() == frame.px.len() && !prev.is_empty() {
            for (p, n) in prev.iter().zip(&frame.px) {
                score += (p - n).abs().min(1.);
            }
            score = (score / prev.len() as f32 * 600.).clamp(0., 100.);
        }
        result.push((at, score.round() as u8));
        prev = frame.px;
        at += step;
        progress.done.store(63 + (at - r.start_ms).min(r.end_ms - r.start_ms) as u64 * 22 / (r.end_ms - r.start_ms) as u64, Ordering::Relaxed);
    }
    if !provider.offline_used().is_empty() {
        return Err(err("Restore offline media before analysis"));
    }
    Ok(result)
}

struct Input {
    source: ItemId,
    request: Request,
    provider: PoolProvider,
    transcriber: Option<Arc<dyn filmcraft_speech::Transcriber>>,
    options: filmcraft_speech::Options,
    origin: Arc<Mutex<String>>,
    transcript: Arc<Mutex<Option<Transcript>>>,
    progress: Arc<Progress>,
}
impl Input {
    fn gather(&self) -> Result<(Transcript, Vec<Cue>)> {
        let prog = &self.progress;
        let req = &self.request;
        let r = &req.region;
        let mut q = self.provider.project.sequence(self.source).ok_or(EngineError::NoSequence)?.clone();
        q.settings.sample_rate = 16000;
        let mut prior = None;
        if !req.srt.is_empty() {
            prior = Some((imported(&req.srt, r)?, "srt"));
        } else if req.speech == "auto" {
            prior = existing(&self.provider.project, &q, r)?;
        }
        let frames = ((r.end_ms - r.start_ms) * 16) as usize;
        let offset = r.start_ms * 16;
        let audio_present = q.audio_tracks.iter().any(|t| {
            t.enabled && !t.muted && t.items.iter().any(|c| c.enabled && c.start.to_units_floor(1000) < r.end_ms && c.end().to_units_floor(1000) > r.start_ms)
        });
        let recognize = prior.is_none() && req.speech != "visual" && audio_present;
        let mut audio = Vec::new();
        if recognize {
            audio.try_reserve_exact(frames).map_err(|_| err("Not enough memory for speech. Select a shorter range."))?;
        }
        let mut levels = Vec::new();
        if audio_present {
            *lock(&prog.status) = "Analyzing audio".into();
            let mut at = 0usize;
            while at < frames {
                check(prog)?;
                let n = (frames - at).min(16000);
                let buf = filmcraft_render::mixer::mix_graph(&self.provider.project, &q, offset + at as i64, n, &self.provider, None);
                let mono = crate::transcript::mono_audio(&buf, n)?;
                for window in mono.chunks(4000) {
                    levels.push((window.iter().map(|x| x.clamp(-2., 2.).powi(2)).sum::<f32>() / window.len().max(1) as f32).sqrt());
                }
                if recognize {
                    audio.extend(mono);
                }
                at += n;
                prog.done.store((at * 22 / frames) as u64, Ordering::Relaxed);
            }
            if !self.provider.offline_used().is_empty() {
                return Err(err("Restore offline media before analysis"));
            }
        }
        let (tr, kind) = if let Some(cached) = prior {
            cached
        } else if recognize && levels.iter().any(|x| *x > 0.00005) {
            let t = self.transcriber.as_ref().ok_or_else(|| err("Install a speech model in Settings, use SRT or select visual analysis"))?;
            let mut tr = t
                .transcribe(&audio, &self.options, &mut |f, status| {
                    prog.done.store(22 + if f.is_finite() { (f.clamp(0., 1.) * 40.) as u64 } else { 0 }, Ordering::Relaxed);
                    *lock(&prog.status) = status.chars().take(240).collect();
                    !prog.cancel.load(Ordering::Acquire)
                })
                .map_err(|e| err(format!("{e} · Use SRT or visual analysis to skip speech.")))?;
            if tr.words.len() > 100_000 {
                return Err(err("Too many words. Choose a shorter range."));
            }
            let start = Tick::from_units(r.start_ms, 1000);
            for w in &mut tr.words {
                w.start += start;
                w.end += start;
            }
            let tr = editorial::clean(tr, r)?;
            if tr.words.is_empty() { (tr, "visual") } else { (tr, "speech") }
        } else {
            (Transcript::default(), "visual")
        };
        drop(audio);
        *lock(&self.origin) = kind.into();
        *lock(&self.transcript) = Some(tr.clone());
        *lock(&prog.status) = "Analyzing picture and scene changes".into();
        let motion = movement(&self.provider, self.source, r, prog)?;
        Ok((tr.clone(), editorial::sheet(&tr, r, &motion, &levels)?))
    }
}

pub(super) fn analyze(s: &mut Session, p: &Value) -> Result<Value> {
    if s.shorts.as_ref().is_some_and(|r| s.jobs.iter().any(|j| j.id == r.job && !j.progress.finished.load(Ordering::Acquire))) {
        return Err(err("Analysis is already running"));
    }
    if !p.as_object().is_some_and(|o| {
        o.keys().all(|k| matches!(k.as_str(), "sequence" | "scope" | "speech" | "analyst" | "limit" | "duration" | "srt" | "model" | "trackCamera"))
    }) {
        return Err(err("Invalid vertical video parameters"));
    }
    let source = match p.get("sequence") {
        None | Some(Value::Null) => s.state.active_sequence.ok_or(EngineError::NoSequence)?,
        Some(v) => ItemId(v.as_u64().ok_or_else(|| err("Invalid sequence"))?),
    };
    let q = s.project.sequence(source).ok_or(EngineError::NoSequence)?;
    q.settings.validate().map_err(err)?;
    let req = request(s, p, source, q)?;
    let max = p.get("duration").map_or(Some(60), Value::as_u64).filter(|n| [30, 60, 90].contains(n)).ok_or_else(|| err("Choose 30, 60 or 90 seconds"))? as u32;
    let analyst = if req.analyst == "local" {
        None
    } else {
        Some(
            s.shorts_analyst
                .clone()
                .filter(|a| a.available(&req.analyst))
                .ok_or_else(|| err(format!("{} · Settings → Vertical Videos · API key", req.analyst)))?,
        )
    };
    let ma = &s.prefs.media_analysis;
    let ru = s.prefs.general.interface_language != "en";
    let options = filmcraft_speech::Options { language: (!ma.language_auto_detect).then(|| ma.default_language.clone()), diarize: false, ..Default::default() };
    let transcriber = if req.speech == "visual" || !req.srt.is_empty() {
        None
    } else if ma.provider == "auto" && matches!(req.analyst.as_str(), "local" | "ollama") && s.transcriber.is_none() {
        s.speech_host.as_ref().map(|h| h.recognizer("local", &ma.whisper_model))
    } else {
        s.batch_transcriber()
    };
    let provider_id =
        if s.speech_host.is_some() && s.transcriber.is_none() { transcriber.as_ref().map_or_else(String::new, |t| t.id()) } else { ma.provider.clone() };
    let recognition = (provider_id, ma.local_model().to_owned(), options.language.clone());
    let cached = s
        .shorts
        .as_ref()
        .filter(|r| {
            r.source == source
                && r.request.region == req.region
                && r.request.speech == req.speech
                && r.recognition == recognition
                && r.request.srt.is_empty()
                && req.srt.is_empty()
                && context_matches(&s.project, &r.snapshot, source)
        })
        .and_then(|r| Some((lock(&r.transcript).clone()?, lock(&r.cues).clone()?)));
    let job = crate::Job {
        id: s.jobs.iter().map(|j| j.id).max().unwrap_or(0).checked_add(1).ok_or_else(|| err("Too many jobs"))?,
        label: "Vertical Videos · Analysis".into(),
        progress: Default::default(),
        result: Default::default(),
    };
    let id = job.id;
    let review = Review {
        camera: Default::default(),
        request: req.clone(),
        recognition,
        max_seconds: max,
        job: id,
        source,
        snapshot: s.project.clone(),
        result: Default::default(),
        transcript: Default::default(),
        origin: Default::default(),
        cues: Default::default(),
    };
    let prog = job.progress.clone();
    let result = job.result.clone();
    let output = review.result.clone();
    let cues = review.cues.clone();
    let camera = review.camera.clone();
    let input = Input {
        source,
        request: req.clone(),
        provider: s.media.full_res_provider(s.project.clone(), s.services.clone()).recording(),
        transcriber,
        options,
        origin: review.origin.clone(),
        transcript: review.transcript.clone(),
        progress: prog.clone(),
    };
    let run = move || {
        let work = || -> Result<Analysis> {
            prog.total.store(100, Ordering::Relaxed);
            let (tr, sheet) = if let Some((tr, cues)) = cached {
                *lock(&input.origin) = "cache".into();
                *lock(&input.transcript) = Some(tr.clone());
                (tr, cues)
            } else {
                input.gather()?
            };
            *lock(&cues) = Some(sheet.clone());
            check(&prog)?;
            prog.done.store(86, Ordering::Relaxed);
            *lock(&prog.status) = format!("{} · {}", req.analyst, if ru { "Отбор сюжетов" } else { "Ranking stories" });
            let mut rows = if let Some(engine) = analyst {
                engine.plan(&req.analyst, &req.model, &sheet, max, req.limit, &prog.cancel).map_err(err)?
            } else {
                editorial::local(&sheet, max, req.limit, ru)?
            };
            check(&prog)?;
            if rows.len() > 20 {
                return Err(err("Too many proposals"));
            }
            let mut checked = Vec::new();
            for mut row in rows.drain(..) {
                if row.parts.is_empty() {
                    if !tr.words.is_empty() {
                        let mut one = vec![row];
                        if align_proposals(&mut one, &tr, max, req.region.end_ms).is_err() {
                            continue;
                        }
                        let Some(aligned) = one.pop() else { continue };
                        row = aligned;
                    }
                    row.parts.push(Part { start_ms: row.start_ms, end_ms: row.end_ms, camera_rect: None });
                }
                if row.start_ms >= req.region.start_ms && validate(std::slice::from_ref(&row), req.region.end_ms, max).is_ok() {
                    checked.push(row);
                }
            }
            if checked.is_empty() {
                return Err(err("No complete stories within the chosen range. Try another duration."));
            }
            let proposals = editorial::rank(checked, req.limit);
            if req.track_camera {
                *lock(&prog.status) = if ru { "Поиск веб-камеры на устройстве" } else { "Finding webcam locally" }.into();
                let track = camera::scan(&input.provider, source, &proposals, &prog)?;
                check(&prog)?;
                *lock(&camera) = track;
            }
            Ok(Analysis { transcript: tr, proposals })
        };
        match work() {
            Ok(a) => {
                *lock(&output) = Some(a);
                *lock(&result) =
                    Some(Ok(filmcraft_export::Report { path: String::new(), frames: 0, seconds: 0., bytes: 0, render_fps: 0., extra_files: vec![] }));
                prog.done.store(100, Ordering::Relaxed);
            }
            Err(e) => *lock(&result) = Some(Err(e.to_string())),
        }
        prog.finished.store(true, Ordering::Release);
    };
    let run = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), run);
    std::thread::Builder::new().name("Shorts analysis".into()).spawn(run).map_err(|e| err(e.to_string()))?;
    s.jobs.push(job);
    s.shorts = Some(review);
    Ok(json!({"job":id}))
}

pub(super) fn recut(s: &mut Session, p: &Value) -> Result<Value> {
    let review = s.shorts.as_ref().ok_or_else(|| err("Analyze first"))?;
    if !context_matches(&s.project, &review.snapshot, review.source) {
        return Err(err("Source changed. Analyze again."));
    }
    let mut result = lock(&review.result);
    let a = result.as_mut().ok_or_else(|| err("Analyze first"))?;
    let index = p["index"].as_u64().filter(|n| *n < 20).ok_or_else(|| err("Invalid story index"))? as usize;
    let target = a.proposals.get_mut(index).ok_or_else(|| err("Invalid story index"))?;
    let raw = p["parts"].as_array().filter(|v| (1..=6).contains(&v.len())).ok_or_else(|| err("Choose 1–6 sections"))?;
    let mut next = target.clone();
    next.parts.clear();
    let r = &review.request.region;
    let fd = s.project.sequence(review.source).ok_or(EngineError::NoSequence)?.frame_rate().frame_duration();
    for piece in raw {
        let mut part = Part::deserialize(piece).map_err(|_| err("Invalid section"))?;
        if part.start_ms < r.start_ms || part.end_ms > r.end_ms || part.end_ms <= part.start_ms {
            return Err(err("Section outside the selected source"));
        }
        for w in &a.transcript.words {
            let from = w.start.to_units_floor(1000);
            let to = w.end.to_units_floor(1000);
            if from < part.start_ms && to > part.start_ms {
                part.start_ms = from;
            }
            if from < part.end_ms && to > part.end_ms {
                part.end_ms = to;
            }
        }
        if Tick::from_units(part.end_ms - part.start_ms, 1000) < fd {
            return Err(err("Section shorter than one frame"));
        }
        // Preserve the crop when rearranging unchanged sections.
        if piece.get("cameraRect").is_none() {
            part.camera_rect = target.parts.iter().find(|old| old.start_ms == part.start_ms && old.end_ms == part.end_ms).and_then(|old| old.camera_rect);
        }
        next.parts.push(part);
    }
    next.start_ms = next.parts.iter().map(|c| c.start_ms).min().ok_or_else(|| err("Empty story"))?;
    next.end_ms = next.parts.iter().map(|c| c.end_ms).max().ok_or_else(|| err("Empty story"))?;
    validate(std::slice::from_ref(&next), r.end_ms, review.max_seconds)?;
    *target = next;
    Ok(json!(target))
}

/// A source may switch webcam size between scenes. Keep overrides on the
/// reviewed cut, separate from the template which travels across projects.
pub(super) fn frame(s: &mut Session, p: &Value) -> Result<Value> {
    let review = s.shorts.as_ref().ok_or_else(|| err("Analyze first"))?;
    if !context_matches(&s.project, &review.snapshot, review.source) {
        return Err(err("Source changed. Analyze again."));
    }
    let rect = match p.get("cameraRect") {
        Some(Value::Null) => None,
        Some(value) => Some(<[u32; 4]>::deserialize(value).ok().filter(|v| valid_camera(*v)).ok_or_else(|| err("Invalid webcam region"))?),
        None => return Err(err("Specify the webcam region or null")),
    };
    let index = p["index"].as_u64().filter(|n| *n < 20).ok_or_else(|| err("Invalid story index"))? as usize;
    let slot = p["part"].as_u64().filter(|n| *n < 6).ok_or_else(|| err("Invalid section"))? as usize;
    let mut result = lock(&review.result);
    let part = result.as_mut().and_then(|a| a.proposals.get_mut(index)).and_then(|story| story.parts.get_mut(slot)).ok_or_else(|| err("Section missing"))?;
    part.camera_rect = rect;
    Ok(json!(part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shorts::tests::fixture;
    fn finish(s: &mut Session) -> Value {
        let deadline = web_time::Instant::now() + std::time::Duration::from_secs(30);
        while !s.jobs.last().unwrap().progress.finished.load(Ordering::Acquire) && web_time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let status = s.execute("shorts.status", json!({})).unwrap();
        assert_eq!(status["finished"], true, "{status}");
        assert!(status["error"].is_null(), "{status}");
        status
    }
    #[test]
    fn selected_srt_absolute_time_reorder_and_per_cut_camera() {
        use std::io::Write;
        let mut s = fixture();
        let id = s.state.active_sequence.unwrap();
        let item = &s.project.sequence(id).unwrap().video_tracks[0].items[1];
        let (lo, hi) = (item.start.to_units_floor(1000), item.end().to_units_floor(1000));
        let clip = item.id;
        assert!(lo > 500 && hi - lo > 3200 && hi < 60_000);
        s.execute("timeline.select", json!({"clips":[clip],"linked":false})).unwrap();
        let stamp = |ms: i64| format!("00:00:{:02},{:03}", ms / 1000, ms % 1000);
        let path = std::env::temp_dir().join(format!(
            "smotri-cut-{}-{}.srt",
            std::process::id(),
            chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).timestamp_micros()
        ));
        let mut file = std::fs::File::create_new(&path).unwrap();
        writeln!(
            file,
            "1\n00:00:00,000 --> 00:00:00,500\nВне выделения.\n\n2\n{} --> {}\nВыйдет ли?\n\n3\n{} --> {}\nПолучилось!",
            stamp(lo + 50),
            stamp(lo + 950),
            stamp(hi - 960),
            stamp(hi - 60)
        )
        .unwrap();
        drop(file);
        let before = s.project.clone();
        s.execute("shorts.analyze", json!({"scope":"selection","limit":1,"srt":path})).unwrap();
        let status = finish(&mut s);
        std::fs::remove_file(path).unwrap();
        assert_eq!(status["transcriptSource"], "srt");
        assert_eq!(status["startMs"], lo);
        assert_eq!(status["endMs"], hi);
        assert_eq!(status["proposals"].as_array().unwrap().len(), 1);
        assert!(status["proposals"][0]["title"].as_str().unwrap().contains("Выйдет"));
        let early = json!({"startMs":lo+50,"endMs":lo+950});
        let late = json!({"startMs":hi-960,"endMs":hi-60});
        for parts in [
            json!([early, early]),
            json!([{"startMs":0,"endMs":hi}]),
            json!([{"startMs":-1,"endMs":i64::MAX}]),
            json!([{"startMs":lo,"endMs":hi,"cameraRect":[99,0,2,1]}]),
        ] {
            assert!(s.execute("shorts.recut", json!({"index":0,"parts":parts})).is_err());
        }
        assert_eq!(s.execute("shorts.status", json!({})).unwrap()["proposals"], status["proposals"]);
        s.execute("shorts.recut", json!({"index":0,"parts":[early,late]})).unwrap();
        for bad in [json!([99, 0, 2, 1]), json!([0, 0, 0, 0]), json!([]), json!([u32::MAX, 0, 1, 1]), json!("0")] {
            assert!(s.execute("shorts.frame", json!({"index":0,"part":1,"cameraRect":bad})).is_err());
        }
        s.execute("shorts.frame", json!({"index":0,"part":1,"cameraRect":[64,5,30,30]})).unwrap();
        let cut = s.execute("shorts.recut", json!({"index":0,"parts":[late,early]})).unwrap();
        assert_eq!(cut["parts"][0]["cameraRect"], json!([64, 5, 30, 30]));
        assert!(cut["parts"][1]["cameraRect"].is_null());
        assert!(Arc::ptr_eq(&before, &s.project));
        let result = s.execute("shorts.create", json!({"selected":[0],"options":{"layout":"cameraTop"}})).unwrap();
        let q = s.project.sequence(ItemId(result["sequences"][0].as_u64().unwrap())).unwrap();
        assert!(q.caption_tracks[0].captions[0].text.contains("Получилось"));
        let camera = &q.video_tracks[1].items;
        assert_ne!(camera[0].effects, camera[1].effects);
        q.check().unwrap();
        assert!(s.execute("shorts.status", json!({})).unwrap()["valid"] == true);
    }
    #[test]
    fn project_captions_used_without_a_recognizer_and_no_audio() {
        let mut s = fixture();
        let id = s.state.active_sequence.unwrap();
        let q = Arc::make_mut(&mut s.project).sequence_mut(id).unwrap();
        q.audio_tracks.clear();
        let mut track = CaptionTrack::new(filmcraft_project::TrackId(98765), "ru".into(), CaptionFormat::Subtitle);
        track.captions.push(Caption {
            id: filmcraft_project::ClipId(98766),
            text: "Длинный вопрос и ответ!".into(),
            start: Tick::from_units(100, 1000),
            duration: Tick::from_units(3200, 1000),
            speaker: None,
            cue_id: None,
            settings: String::new(),
        });
        q.caption_tracks = vec![track];
        s.execute("shorts.analyze", json!({"sequence":id,"limit":1})).unwrap();
        let state = finish(&mut s);
        assert_eq!(state["transcriptSource"], "captions");
        assert_eq!(state["proposals"].as_array().unwrap().len(), 1);
        s.execute("shorts.analyze", json!({"sequence":id,"speech":"visual","duration":30,"trackCamera":false})).unwrap();
        let state = finish(&mut s);
        assert_eq!(state["transcriptSource"], "visual");
        assert_eq!(state["trackCamera"], false);
        assert_eq!(state["cameraTracks"][0][0], json!([]));
        assert!(state["proposals"][0]["score"].is_number());
    }
    #[test]
    fn hostile_analysis_options_leave_the_source_and_review_intact() {
        let mut s = fixture();
        let was = s.project.clone();
        for args in [
            json!({"analyst":"https://invalid"}),
            json!({"scope":"selection"}),
            json!({"limit":0}),
            json!({"duration":1}),
            json!({"limit":13}),
            json!({"trackCamera":1}),
            json!({"speech":"bad"}),
            json!({"srt":"not-a-subtitle.txt"}),
            json!({"model":"z".repeat(129)}),
            json!({"analyst":"openai","endpoint":"https://invalid"}),
        ] {
            assert!(s.execute("shorts.analyze", args).is_err());
        }
        assert!(s.jobs.is_empty());
        assert_eq!(s.shorts.unwrap().job, 0);
        assert!(Arc::ptr_eq(&was, &s.project));
    }
}
