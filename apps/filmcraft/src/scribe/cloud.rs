//! Bounded mono WAV uploads. The OpenAI word timestamp endpoint accepts up
//! to 25 MB. Ten minutes at 16 kHz PCM16 is 19.2 MB. No source path is sent.
use super::{RATE, Result, check, fail};
use filmcraft_project::{Transcript, Word};
use filmcraft_speech::{Options, ProgressFn, Transcriber, sample_tick, seconds_tick};
use filmcraft_time::Tick;
use serde_json::Value;
use std::{sync::Arc, time::Duration};

const MAX_CHUNK: usize = RATE * 600;
const OVERLAP: usize = RATE;
const BOUNDARY: &str = "SmotriWordTimes1648WavUpload";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Service {
    Eleven,
    OpenAi,
}

#[derive(Debug)]
struct Part {
    from: usize,
    to: usize,
    keep_from: usize,
    keep_to: usize,
}

/// Seek a real pause in the last twenty seconds of a part. Continuous
/// speech gets a second of context on both sides of the quietest boundary.
fn split(audio: &[f32], limit: usize) -> Result<Vec<Part>> {
    if limit < 5 * RATE || audio.len() > super::MAX_AUDIO {
        return Err(fail("Invalid audio partition"));
    }
    let mut parts = Vec::new();
    let mut from = 0;
    let mut keep_from = 0;
    while audio.len().saturating_sub(from) > limit {
        let end = from + limit - OVERLAP;
        let start = (from + limit / 2).max(end.saturating_sub(20 * RATE));
        let region = audio.get(start..end).ok_or_else(|| fail("Invalid part boundary"))?;
        let win = RATE / 50;
        let mut quiet_start = None;
        let mut best = None;
        let mut low = (f64::MAX, start);
        for (i, chunk) in region.chunks_exact(win).enumerate() {
            let energy = chunk.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / win as f64;
            let pos = start + win * i;
            if energy <= low.0 {
                low = (energy, pos + win / 2);
            }
            if energy < 1.0e-5 {
                let a = *quiet_start.get_or_insert(pos);
                let len = pos + win - a;
                if len >= RATE / 3 && best.is_none_or(|(prev, _)| len >= prev) {
                    best = Some((len, a + len / 2));
                }
            } else {
                quiet_start = None;
            }
        }
        let (cut, pad) = best.map_or((low.1, OVERLAP), |(_, cut)| (cut, 0));
        if cut <= keep_from || cut <= from + pad || cut + pad > audio.len() {
            return Err(fail("Cannot split recording safely"));
        }
        parts.push(Part { from, to: cut + pad, keep_from, keep_to: cut });
        keep_from = cut;
        from = cut - pad;
    }
    parts.push(Part { from, to: audio.len(), keep_from, keep_to: audio.len() });
    Ok(parts)
}

impl Service {
    fn payload(self, audio: &[f32], opts: &Options, labels: bool) -> Result<Vec<u8>> {
        if audio.is_empty() || audio.len() > MAX_CHUNK {
            return Err(fail("Invalid upload length"));
        }
        let mut body = Vec::with_capacity(audio.len() * 2 + 2048);
        let mut field =
            |k: &str, v: &str| body.extend_from_slice(format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
        match self {
            Self::Eleven => {
                field("model_id", "scribe_v2");
                field("timestamps_granularity", "word");
                field("tag_audio_events", "false");
                field("diarize", if labels { "true" } else { "false" });
            }
            Self::OpenAi => {
                field("model", "whisper-1");
                field("response_format", "verbose_json");
                field("timestamp_granularities[]", "word");
                field("temperature", "0");
            }
        }
        if let Some(language) = opts.language.as_deref() {
            if !(2..=3).contains(&language.len()) || !language.bytes().all(|c| c.is_ascii_alphabetic()) {
                return Err(fail("Use an ISO language code or automatic detection"));
            }
            field(if self == Self::Eleven { "language_code" } else { "language" }, language);
        }
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(&filmcraft_media::wav::write_wav16(audio, 1, RATE as u32));
        body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
        Ok(body)
    }

    fn send(self, agent: &ureq::Agent, key: &str, body: Vec<u8>) -> Result<Value> {
        let req = match self {
            Self::Eleven => agent.post("https://api.elevenlabs.io/v1/speech-to-text").header("xi-api-key", key),
            Self::OpenAi => agent.post("https://api.openai.com/v1/audio/transcriptions").header("Authorization", &format!("Bearer {key}")),
        };
        let mut r = req.header("Content-Type", &format!("multipart/form-data; boundary={BOUNDARY}")).send(&body).map_err(|e| {
            let why = match e {
                ureq::Error::StatusCode(401 | 403) => "check API key and transcription permissions".into(),
                ureq::Error::StatusCode(402 | 429) => "check credits or rate limit".into(),
                ureq::Error::StatusCode(code) => format!("service returned HTTP {code}"),
                ureq::Error::Timeout(_) => "timed out".into(),
                _ => "could not connect to transcription service".into(),
            };
            fail(format!("{}: {why}", self.id()))
        })?;
        if !r.status().is_success() {
            return Err(fail(format!("{}: unexpected redirect", self.id())));
        }
        let data = r.body_mut().with_config().limit(16 * 1024 * 1024).read_to_vec().map_err(|_| fail("Unreadable or oversized speech response"))?;
        serde_json::from_slice(&data).map_err(|_| fail("Invalid transcription response"))
    }

    fn append(self, tr: &mut Transcript, part: &Part, v: &Value, labels: bool, max_speakers: usize) -> Result<()> {
        let words = v.get("words").and_then(Value::as_array).filter(|w| w.len() <= 50000).ok_or_else(|| fail("Missing or excessive word timestamps"))?;
        let duration = part.to.saturating_sub(part.from) as f64 / RATE as f64;
        let time = |value: &Value| {
            value
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.0 && *n <= duration + 0.25)
                .map(|n| seconds_tick(n.min(duration)))
                .ok_or_else(|| fail("A word timestamp lies outside this recording"))
        };
        let offset = sample_tick(part.from as i64);
        let mut last = Tick::ZERO;
        if words.is_empty() && v["text"].as_str().is_some_and(|s| !s.trim().is_empty()) {
            return Err(fail("The transcript has text without word timestamps"));
        }
        if tr.language.is_empty() && !words.is_empty() {
            let l = if self == Self::Eleven { &v["language_code"] } else { &v["language"] };
            tr.language = language_code(l.as_str().unwrap_or("auto")).to_owned();
        }
        let mut speakers = Vec::new();
        for w in words {
            if self == Self::Eleven {
                match w["type"].as_str() {
                    Some("word") => {}
                    Some("spacing" | "audio_event") => continue,
                    _ => return Err(fail("Invalid Scribe word type")),
                }
            }
            let key = if self == Self::Eleven { "text" } else { "word" };
            let txt = w[key].as_str().map(str::trim).filter(|s| s.len() <= 4096).ok_or_else(|| fail("Missing or oversized word"))?;
            let a = time(&w["start"])?;
            let b = time(&w["end"])?;
            if b < a || a < last {
                return Err(fail("Word timestamps are out of order"));
            }
            last = a;
            if txt.is_empty() {
                continue;
            }
            let mut word = Word::new(txt, a + offset, b + offset);
            let center = word.start + Tick((word.end - word.start).0 / 2);
            if center < sample_tick(part.keep_from as i64) || center >= sample_tick(part.keep_to as i64) {
                continue;
            }
            if labels && let Some(s) = w["speaker_id"].as_str().filter(|s| s.len() <= 100) {
                let speaker = if let Some(i) = speakers.iter().position(|v| *v == s) {
                    i
                } else if speakers.len() < max_speakers.clamp(1, 32) {
                    speakers.push(s);
                    speakers.len() - 1
                } else {
                    return Err(fail("More speakers than the configured maximum"));
                };
                word.speaker = Some(speaker as u32);
            }
            if let Some(log) = w["logprob"].as_f64().filter(|n| n.is_finite() && *n <= 0.) {
                word.confidence = log.exp() as f32;
            }
            if a < sample_tick(part.keep_from.saturating_sub(part.from) as i64) + sample_tick(OVERLAP as i64)
                && part.from < part.keep_from
                && let Some(prev) = tr.words.last_mut()
                && prev.start < sample_tick(part.keep_from as i64)
                && prev.end > word.start
                && prev.normalized() == word.normalized()
            {
                prev.end = prev.end.max(word.end);
                continue;
            }
            if tr.words.len() >= 50_000 {
                return Err(fail("Too many words. Select a shorter recording."));
            }
            tr.words.push(word);
        }
        Ok(())
    }
}

fn language_code(language: &str) -> &str {
    match language {
        "rus" | "russian" => "ru",
        "eng" | "english" => "en",
        "deu" | "german" => "de",
        "fra" | "french" => "fr",
        "spa" | "spanish" => "es",
        "ita" | "italian" => "it",
        "por" | "portuguese" => "pt",
        "nld" | "dutch" => "nl",
        "jpn" | "japanese" => "ja",
        "kor" | "korean" => "ko",
        "zho" | "chinese" => "zh",
        "hin" | "hindi" => "hi",
        l if l.len() <= 3 && l.bytes().all(|b| b.is_ascii_alphabetic()) => l,
        _ => "auto",
    }
}

/// Whisper can collapse an exact repeat across a long pause into a single
/// sentence. Look for an uncovered, speech-like island, well clear of any
/// returned word. A short isolated retry cannot overwrite known words.
/// Bound both request count and extra audio even for music/noise.
fn missed(audio: &[f32], tr: &Transcript) -> Vec<Part> {
    if tr.words.is_empty() || audio.len() > super::MAX_AUDIO {
        return vec![];
    }
    let db = filmcraft_speech::vad::frame_db(audio);
    let threshold = filmcraft_speech::vad::threshold(&db).clamp(-58., -27.);
    let frame = RATE / 100;
    let index = |t: Tick| ((t.0.max(0) / filmcraft_speech::TICKS_PER_SAMPLE) as usize / frame).min(db.len());
    let mut budget = (audio.len() / 2).min(RATE * 90);
    let mut parts = Vec::new();
    let mut prev = 0usize;
    for next in tr.words.iter().map(Some).chain(std::iter::once(None)) {
        let a = prev;
        let b = next.map_or(db.len(), |w| index(w.start));
        prev = next.map_or(db.len(), |w| index(w.end));
        if b.saturating_sub(a) < 160 {
            continue;
        }
        let Some(gap) = db.get(a..b) else { continue };
        // Timestamps can end inside the last syllable. Start *after* a
        // quiet run so its tail does not obscure a subsequent missing take.
        let quiet = |frames: &[f32]| frames.iter().all(|v| *v <= threshold);
        let lo = if a == 0 {
            0
        } else if let Some(i) = gap.windows(30).position(quiet) {
            i + 30
        } else {
            continue;
        };
        let hi = if b == db.len() {
            gap.len()
        } else if let Some(i) = gap.windows(30).rposition(quiet) {
            i
        } else {
            continue;
        };
        let Some(interior) = gap.get(lo..hi) else { continue };
        let Some(l) = interior.iter().position(|v| *v > threshold) else { continue };
        let Some(r) = interior.iter().rposition(|v| *v > threshold) else { continue };
        if r.saturating_sub(l) < 80 || interior.iter().filter(|v| **v > threshold).count() < 50 {
            continue;
        }
        let from = (a + (lo + l).saturating_sub(20)) * frame;
        let to = ((a + lo + r + 21).min(b) * frame).min(audio.len());
        let n = to.saturating_sub(from);
        if n == 0 || n > budget || n > RATE * 30 {
            continue;
        }
        parts.push(Part { from, to, keep_from: from, keep_to: to });
        budget -= n;
        if parts.len() >= 3 {
            break;
        }
    }
    parts
}

impl Transcriber for Service {
    fn id(&self) -> String {
        match self {
            Self::Eleven => "elevenlabs-scribe-v2",
            Self::OpenAi => "openai-whisper-1",
        }
        .into()
    }
    fn transcribe(&self, audio: &[f32], opts: &Options, progress: ProgressFn) -> Result<Transcript> {
        let openai = *self == Self::OpenAi;
        let key =
            crate::credentials::load(openai).ok_or_else(|| fail(format!("{}: add your API key in Settings → Media Analysis & Transcription", self.id())))?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::Rustls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider()))
                    .build(),
            )
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(25)))
            .timeout_global(Some(Duration::from_secs(300)))
            .build()
            .into();
        let mut tr = Transcript { source: self.id(), ..Default::default() };
        let parts = split(audio, MAX_CHUNK)?;
        let labels = opts.diarize && !openai && parts.len() == 1;
        for (i, part) in parts.iter().enumerate() {
            let stage = format!("{} · {}/{}", self.id(), i + 1, parts.len());
            check(progress, 0.9 * i as f32 / parts.len() as f32, &stage)?;
            let chunk = audio.get(part.from..part.to).ok_or_else(|| fail("Invalid upload range"))?;
            if !chunk.iter().any(|v| v.abs() >= 1. / 32768.) {
                continue;
            }
            let data = self.payload(chunk, opts, labels)?;
            check(progress, 0.9 * i as f32 / parts.len() as f32, &stage)?;
            let reply = self.send(&agent, &key, data)?;
            check(progress, 0.9 * (i as f32 + 0.95) / parts.len() as f32, &stage)?;
            self.append(&mut tr, part, &reply, labels, opts.max_speakers)?;
        }
        tr.normalize();
        if openai {
            check(progress, 0.91, "Checking for missed speech")?;
            for part in missed(audio, &tr) {
                check(progress, 0.93, "Recovering missed speech")?;
                let chunk = audio.get(part.from..part.to).ok_or_else(|| fail("Invalid upload range"))?;
                let data = self.payload(chunk, opts, false)?;
                let reply = self.send(&agent, &key, data)?;
                self.append(&mut tr, &part, &reply, false, opts.max_speakers)?;
            }
            tr.normalize();
            filmcraft_speech::vad::tighten_words(audio, &mut tr.words);
        }
        if opts.diarize && !labels && !tr.words.is_empty() {
            check(progress, 0.99, "Identifying speakers")?;
            filmcraft_speech::diarize::diarize(
                audio,
                &mut tr,
                &filmcraft_speech::diarize::Params { max_speakers: opts.max_speakers.clamp(1, 32), ..Default::default() },
            );
        }
        tr.normalize();
        Ok(tr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn word_request_format_is_bounded_and_free_of_file_metadata() {
        let opts = Options { language: Some("ru".into()), ..Default::default() };
        for (api, fields) in [
            (Service::Eleven, ["scribe_v2", "language_code", "timestamps_granularity"]),
            (Service::OpenAi, ["whisper-1", "verbose_json", "timestamp_granularities[]"]),
        ] {
            let bytes = api.payload(&[0.01; 128], &opts, true).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for f in fields {
                assert!(text.contains(f));
            }
            assert!(text.contains("speech.wav") && text.contains("RIFF") && text.contains("\r\nru\r\n"));
            let bad = Options { language: Some("ru\r\nX".into()), ..Default::default() };
            assert!(api.payload(&[0.1; 128], &bad, false).is_err());
        }
        const {
            assert!(MAX_CHUNK * 2 + 2048 < 25_000_000);
        }
    }
    #[test]
    fn pause_boundaries_and_continuous_speech_cover_all_samples() {
        let mut a = vec![0.1; RATE * 32];
        for pause in [false, true] {
            if pause {
                a[RATE * 8..RATE * 9].fill(0.);
            }
            let parts = split(&a, RATE * 10).unwrap();
            assert_eq!(parts[0].from, 0);
            assert_eq!(parts[0].keep_from, 0);
            assert_eq!(parts.last().unwrap().keep_to, a.len());
            assert!(parts.iter().all(|p| p.to - p.from <= 10 * RATE && p.keep_to > p.keep_from));
            assert!(parts.windows(2).all(|p| p[0].keep_to == p[1].keep_from));
            if pause {
                assert_eq!(parts[0].to, RATE * 8 + RATE / 2);
                assert_eq!(parts[0].to, parts[1].from);
            } else {
                assert_eq!(parts[0].to - parts[1].from, 2 * OVERLAP);
            }
        }
    }
    #[test]
    fn overlapping_context_does_not_repeat_a_word_or_drop_the_next() {
        let mut tr = Transcript::default();
        for (part, words) in [
            (Part { from: 0, to: 6 * RATE, keep_from: 0, keep_to: 5 * RATE }, json!([{"word":" раз","start":4.65,"end":5.05}])),
            (
                Part { from: 4 * RATE, to: 10 * RATE, keep_from: 5 * RATE, keep_to: 10 * RATE },
                json!([{"word":"раз","start":0.95,"end":1.2},{"word":"два","start":1.4,"end":1.7}]),
            ),
        ] {
            Service::OpenAi.append(&mut tr, &part, &json!({"language":"russian","words":words}), false, 6).unwrap();
        }
        assert_eq!(tr.language, "ru");
        assert_eq!(tr.words.len(), 2);
        assert_eq!(tr.words[1].start, seconds_tick(5.4));
        tr.check().unwrap();
    }
    #[test]
    fn validates_both_responses_and_labels_without_trusting_speaker_numbers() {
        let part = Part { from: 0, to: RATE, keep_from: 0, keep_to: RATE };
        let mut tr = Transcript::default();
        let reply = json!({"language_code":"rus","words":[{"type":"word","text":"Да.","start":0.1,"end":0.4,"speaker_id":"speaker_99999999999"},{"type":"spacing"},{"type":"word","text":"Нет.","start":0.6,"end":1.02,"speaker_id":"speaker_9"}]});
        Service::Eleven.append(&mut tr, &part, &reply, true, 2).unwrap();
        tr.normalize();
        assert_eq!(tr.speakers.len(), 2);
        assert_eq!(tr.words[1].end, seconds_tick(1.));
        for w in [json!({"start":0,"end":null}), json!({"start":-1,"end":0}), json!({"start":0,"end":45}), json!({"start":0.8,"end":0.5})] {
            for api in [Service::OpenAi, Service::Eleven] {
                let mut bad = w.clone();
                bad["text"] = json!("ok");
                bad["word"] = json!("ok");
                bad["type"] = json!("word");
                assert!(api.append(&mut Transcript::default(), &part, &json!({"words":[bad]}), false, 6).is_err());
            }
        }
        assert!(Service::OpenAi.append(&mut tr, &part, &json!({"text":"test","words":[]}), false, 6).is_err());
    }
    #[test]
    fn recover_only_uncovered_speech_separated_by_real_silence() {
        let mut audio = vec![0.; RATE * 15];
        for i in [1, 9] {
            for (j, v) in audio[i * RATE..(i + 4) * RATE].iter_mut().enumerate() {
                *v = if j % RATE > RATE / 4 { 0.25 } else { 0.001 };
            }
        }
        let mut tr = Transcript { words: vec![Word::new("one", seconds_tick(1.), seconds_tick(5.))], ..Default::default() };
        // Even if the first word timestamp ends 100 ms before its sound.
        audio[5 * RATE..5 * RATE + RATE / 10].fill(0.1);
        let found = missed(&audio, &tr);
        assert_eq!(found.len(), 1);
        assert!(found[0].from > 8 * RATE && found[0].to < 14 * RATE);
        tr.words.push(Word::new("two", seconds_tick(9.), seconds_tick(13.)));
        assert!(missed(&audio, &tr).is_empty());
        assert!(missed(&vec![0.; RATE * 15], &tr).is_empty());
        assert!(missed(&audio, &Transcript::default()).is_empty());
    }
    #[test]
    fn speech_provider_fixture_when_requested() {
        let Ok(dir) = std::env::var("SMOTRI_BATCH_TEST_DIR") else { return };
        let d = std::path::Path::new(&dir);
        let pcm = std::fs::read(d.join("takes.pcm")).unwrap();
        let audio = pcm.as_chunks::<2>().0.iter().map(|p| f32::from(i16::from_le_bytes(*p)) / 32768.).collect::<Vec<_>>();
        let provider = std::env::var("SMOTRI_BATCH_TEST_PROVIDER").unwrap();
        let host = super::super::Host::default();
        use filmcraft_engine::SpeechHost;
        let backend = host.recognizer(&provider, "whisper-base");
        let opts = Options { language: Some("ru".into()), diarize: true, ..Default::default() };
        let tr = backend.transcribe(&audio, &opts, &mut |_, _| true).unwrap();
        let mut hit = false;
        let again = backend
            .transcribe(&audio, &opts, &mut |_, msg| {
                hit |= msg == "Using cached transcription";
                true
            })
            .unwrap();
        assert!(hit && again == tr);
        tr.check().unwrap();
        assert!(tr.words.len() > 15 && tr.words.iter().all(|w| w.start >= Tick::ZERO && w.end <= sample_tick(audio.len() as i64)));
        assert!(tr.words.iter().any(|w| w.start.seconds() > 10.) && tr.words.iter().any(|w| w.end.seconds() < 7.));
        println!(
            "{}: {} words, {} speakers, {} pauses, cached",
            tr.source,
            tr.words.len(),
            tr.speakers.len(),
            tr.words.windows(2).filter(|pair| (pair[1].start - pair[0].end).seconds() > 0.45).count()
        );
        std::fs::write(d.join(format!("{provider}.json")), serde_json::to_vec(&tr).unwrap()).unwrap();
    }
}
