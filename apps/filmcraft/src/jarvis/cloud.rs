//! OpenAI accepts 24 kHz mono PCM over the transcription socket. File
//! transcription is separate: send a single bounded utterance as an in-memory WAV.
use super::*;
use serde_json::{Value, json};
pub(super) fn configure() -> Value {
    json!({"type":"session.update","session":{"type":"transcription","audio":{"input":{
        "format":{"type":"audio/pcm","rate":24000},
        "transcription":{"model":"gpt-live-transcribe"},"turn_detection":null
    }}}})
}
const MAX_PENDING: usize = 4;
const MAX_TEXT: usize = 2048;

#[derive(Default)]
struct Draft {
    text: String,
    oversized: bool,
}

#[derive(Default)]
pub(super) struct Live {
    pub detector: audio::Detector,
    // Preserve speech order even when two turns finish out of order.
    waiting: std::collections::VecDeque<(Instant, Option<String>)>,
    // Deltas may precede the commit acknowledgement. Keep at most one extra
    // item for the current uncommitted utterance. Only a matched final can act.
    drafts: std::collections::HashMap<String, Draft>,
    // Independent capacity: even a flood of unrecognized drafts cannot
    // displace final transcripts or prevent a valid command from completing.
    completed: std::collections::HashMap<String, String>,
    recent: std::collections::VecDeque<String>,
}
impl Live {
    pub fn commit(&mut self) -> Result<(), String> {
        if self.waiting.len() >= MAX_PENDING {
            return Err("Too many pending voice requests".into());
        }
        self.waiting.push_back((Instant::now(), None));
        Ok(())
    }
    pub fn check(&self) -> Result<(), String> {
        if self.waiting.front().is_some_and(|(t, _)| t.elapsed() > Duration::from_secs(12)) {
            return Err("OpenAI speech recognition timed out".into());
        }
        Ok(())
    }
    pub fn receive(&mut self, v: &Value, events: &SyncSender<Event>, preview: &audio::Preview) -> Result<(), String> {
        let kind = v["type"].as_str().unwrap_or_default();
        let id = || v["item_id"].as_str().filter(|s| !s.is_empty() && s.len() <= 256).ok_or("Missing OpenAI turn ID");
        let invalid_part = v.get("content_index").is_some_and(|index| index.as_u64() != Some(0));
        match kind {
            "error" | "conversation.item.input_audio_transcription.failed" => {
                return Err("OpenAI rejected transcription. Check the key, model access and quota.".into());
            }
            "input_audio_buffer.committed" => {
                let name = id()?;
                if self.waiting.iter().any(|(_, n)| n.as_deref() == Some(name)) || self.recent.iter().any(|n| n == name) {
                    return Err("Duplicate OpenAI turn".into());
                }
                let slot = self.waiting.iter_mut().find(|(_, n)| n.is_none()).ok_or("Unexpected OpenAI turn")?;
                slot.1 = Some(name.to_owned());
            }
            "conversation.item.input_audio_transcription.delta" => {
                let (Ok(name), Some(delta)) = (id(), v["delta"].as_str()) else { return Ok(()) };
                if invalid_part
                    || delta.is_empty()
                    || self.recent.iter().any(|n| n == name)
                    || self.completed.contains_key(name)
                    || (self.drafts.len() > MAX_PENDING && !self.drafts.contains_key(name))
                {
                    return Ok(());
                }
                let draft = self.drafts.entry(name.into()).or_default();
                if draft.oversized {
                    return Ok(());
                }
                // Append without trimming: spaces between words often arrive
                // in the following event. Never use a draft as a fallback final.
                if draft.text.len().saturating_add(delta.len()) > MAX_TEXT {
                    draft.oversized = true;
                    draft.text.clear();
                } else {
                    draft.text.push_str(delta);
                }
                if self.waiting.front().and_then(|(_, n)| n.as_deref()).is_none_or(|n| n == name) {
                    preview.partial(&draft.text);
                }
                return Ok(());
            }
            "conversation.item.input_audio_transcription.completed" => {
                let name = id()?;
                if self.recent.iter().any(|n| n == name)
                    || self.completed.contains_key(name)
                    || !self.waiting.iter().any(|(_, n)| n.as_deref().is_none_or(|n| n == name))
                {
                    return Ok(());
                }
                let text = v["transcript"].as_str().filter(|s| !invalid_part && s.len() <= MAX_TEXT).ok_or("Invalid OpenAI transcript")?;
                if self.completed.len() >= MAX_PENDING {
                    return Err("Too many OpenAI transcription items".into());
                }
                self.completed.insert(name.into(), text.to_owned());
            }
            _ => return Ok(()),
        }
        while let Some((_, Some(id))) = self.waiting.front() {
            let Some(text) = self.completed.remove(id) else {
                if let Some(draft) = self.drafts.get(id) {
                    preview.partial(&draft.text);
                }
                break;
            };
            self.drafts.remove(id);
            self.recent.push_back(id.clone());
            if self.recent.len() > 2 * MAX_PENDING {
                self.recent.pop_front();
            }
            self.waiting.pop_front();
            preview.clear();
            if !text.trim().is_empty() {
                events.try_send(Event::Transcript(text, Instant::now())).map_err(|_| "Voice queue closed")?;
            }
        }
        Ok(())
    }
}

fn multipart(provider: &str, pcm: &[u8]) -> Result<Vec<u8>, String> {
    let model = match provider {
        "whisper" => "whisper-1",
        "gpt" => "gpt-transcribe",
        _ => return Err("Unknown transcription model".into()),
    };
    if pcm.is_empty() || pcm.len() > 960000 || !pcm.len().is_multiple_of(2) {
        return Err("Invalid voice audio".into());
    }
    let bytes = pcm.len() as u32;
    let mut body=format!("--smotriCommand\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n--smotriCommand\r\nContent-Disposition: form-data; name=\"file\"; filename=\"command.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF").into_bytes();
    body.extend((bytes + 36).to_le_bytes());
    body.extend(b"WAVEfmt ");
    body.extend(16u32.to_le_bytes());
    body.extend(1u16.to_le_bytes());
    body.extend(1u16.to_le_bytes());
    body.extend(16000u32.to_le_bytes());
    body.extend(32000u32.to_le_bytes());
    body.extend(2u16.to_le_bytes());
    body.extend(16u16.to_le_bytes());
    body.extend(b"data");
    body.extend(bytes.to_le_bytes());
    body.extend(pcm);
    body.extend(b"\r\n--smotriCommand--\r\n");
    Ok(body)
}
pub(super) fn file(key: &str, provider: &str, pcm: &[u8]) -> Result<String, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider()))
                .build(),
        )
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(14)))
        .build()
        .into();
    let mut resp = agent
        .post("https://api.openai.com/v1/audio/transcriptions")
        .header("Authorization", &format!("Bearer {key}"))
        .header("Content-Type", "multipart/form-data; boundary=smotriCommand")
        .send(&multipart(provider, pcm)?)
        .map_err(|e| match e {
            ureq::Error::StatusCode(c) => format!("OpenAI HTTP {c}. Check your key, model and quota."),
            _ => "OpenAI transcription unavailable".into(),
        })?;
    let data = resp.body_mut().with_config().limit(65536).read_to_vec().map_err(|_| "Cannot read OpenAI transcription")?;
    let value: Value = serde_json::from_slice(&data).map_err(|_| "Invalid OpenAI transcription")?;
    value["text"].as_str().filter(|t| t.len() <= 2048).map(str::to_owned).ok_or_else(|| "Missing or oversized OpenAI transcription".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_and_session() {
        assert_eq!(configure()["session"]["audio"]["input"]["format"]["rate"], 24000);
        for id in ["whisper", "gpt"] {
            let body = multipart(id, &[1, 2, 3, 4]).unwrap();
            let start = body.windows(4).position(|w| w == b"RIFF").unwrap();
            assert_eq!(body[start + 40..start + 48], [4, 0, 0, 0, 1, 2, 3, 4]);
        }
        assert!(multipart("live", &[1, 2]).is_err());
        assert!(multipart("gpt", &[1]).is_err());
    }
    #[test]
    fn ordered_finals_once() {
        let mut live = Live::default();
        let (tx, rx) = mpsc::sync_channel(4);
        let preview = audio::Preview::default();
        for id in ["a", "b"] {
            live.commit().unwrap();
            live.receive(&json!({"type":"input_audio_buffer.committed","item_id":id}), &tx, &preview).unwrap();
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.delta","item_id":id,"delta":"delete"}), &tx, &preview).unwrap();
        }
        for id in ["b", "a", "a"] {
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":id,"transcript":id}), &tx, &preview).unwrap();
        }
        for expected in ["a", "b"] {
            assert!(matches!(rx.try_recv(),Ok(Event::Transcript(s,_)) if s==expected));
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn early_deltas_are_display_only_and_early_final_waits_for_matching_ack() {
        let mut live = Live::default();
        let preview = audio::Preview::default();
        let (tx, rx) = mpsc::sync_channel(1);
        for delta in ["удали", " этот", " клип"] {
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.delta","item_id":"a","delta":delta}), &tx, &preview).unwrap();
        }
        assert!(matches!(preview.poll(), Some(Event::Partial(text)) if text == "удали этот клип"));
        assert!(rx.try_recv().is_err());
        live.commit().unwrap();
        let final_event = json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"не удаляй этот клип"});
        live.receive(&final_event, &tx, &preview).unwrap();
        assert!(rx.try_recv().is_err());
        live.receive(&json!({"type":"input_audio_buffer.committed","item_id":"a"}), &tx, &preview).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::Transcript(text,_)) if text == "не удаляй этот клип"));
        live.receive(&final_event, &tx, &preview).unwrap();
        live.receive(&json!({"type":"conversation.item.input_audio_transcription.delta","item_id":"a","delta":"поздно"}), &tx, &preview).unwrap();
        assert!(preview.poll().is_none());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn oversized_draft_is_discarded_without_losing_final() {
        let mut live = Live::default();
        let preview = audio::Preview::default();
        let (tx, rx) = mpsc::sync_channel(1);
        let delta = |text| json!({"type":"conversation.item.input_audio_transcription.delta","item_id":"a","delta":text});
        for text in ["я".repeat(1024), "я".into(), "удали".into()] {
            live.receive(&delta(text), &tx, &preview).unwrap();
        }
        assert!(preview.poll().is_none());
        live.commit().unwrap();
        live.receive(&json!({"type":"input_audio_buffer.committed","item_id":"a"}), &tx, &preview).unwrap();
        live.receive(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"a","transcript":"стоп"}), &tx, &preview).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::Transcript(text,_)) if text == "стоп"));
    }

    #[test]
    fn forged_items_cannot_grow_memory_or_emit_commands() {
        let mut live = Live::default();
        let preview = audio::Preview::default();
        let (tx, rx) = mpsc::sync_channel(1);
        for i in 0..500 {
            let id = i.to_string();
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.delta","item_id":id,"delta":"cut"}), &tx, &preview).unwrap();
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":id,"transcript":"cut"}), &tx, &preview).unwrap();
        }
        assert_eq!(live.drafts.len(), MAX_PENDING + 1);
        assert!(live.completed.is_empty());
        assert!(rx.try_recv().is_err());
        live.commit().unwrap();
        live.receive(&json!({"type":"input_audio_buffer.committed","item_id":"real"}), &tx, &preview).unwrap();
        live.receive(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":"real","transcript":"play"}), &tx, &preview).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Event::Transcript(text,_)) if text == "play"));
    }
}
