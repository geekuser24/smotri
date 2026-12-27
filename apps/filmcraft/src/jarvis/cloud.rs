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
#[derive(Default)]
pub(super) struct Live {
    pub detector: audio::Detector,
    // Preserve speech order even when two turns finish out of order.
    waiting: std::collections::VecDeque<(Instant, Option<String>, Option<String>)>,
}
impl Live {
    pub fn commit(&mut self) -> Result<(), String> {
        if self.waiting.len() >= 4 {
            return Err("Too many pending voice requests".into());
        }
        self.waiting.push_back((Instant::now(), None, None));
        Ok(())
    }
    pub fn check(&self) -> Result<(), String> {
        if self.waiting.front().is_some_and(|(t, _, _)| t.elapsed() > Duration::from_secs(12)) {
            return Err("OpenAI speech recognition timed out".into());
        }
        Ok(())
    }
    pub fn receive(&mut self, v: &Value, events: &SyncSender<Event>) -> Result<(), String> {
        let kind = v["type"].as_str().unwrap_or_default();
        let id = || v["item_id"].as_str().filter(|s| !s.is_empty() && s.len() <= 256).ok_or("Missing OpenAI turn ID");
        match kind {
            "error" | "conversation.item.input_audio_transcription.failed" => {
                return Err("OpenAI rejected transcription. Check the key, model access and quota.".into());
            }
            "input_audio_buffer.committed" => {
                let name = id()?;
                if self.waiting.iter().any(|(_, n, _)| n.as_deref() == Some(name)) {
                    return Err("Duplicate OpenAI turn".into());
                }
                let slot = self.waiting.iter_mut().find(|(_, n, _)| n.is_none()).ok_or("Unexpected OpenAI turn")?;
                slot.1 = Some(name.to_owned());
            }
            "conversation.item.input_audio_transcription.completed" => {
                let name = id()?;
                let Some(slot) = self.waiting.iter_mut().find(|(_, n, _)| n.as_deref() == Some(name)) else { return Ok(()) };
                let text = v["transcript"].as_str().filter(|s| s.len() <= 2048).ok_or("Invalid OpenAI transcript")?;
                if slot.2.is_some() {
                    return Ok(());
                }
                slot.2 = Some(text.into());
                while self.waiting.front().is_some_and(|(_, _, s)| s.is_some()) {
                    if let Some((_, _, Some(text))) = self.waiting.pop_front()
                        && !text.trim().is_empty()
                    {
                        events.try_send(Event::Transcript(text, Instant::now())).map_err(|_| "Voice queue closed")?;
                    }
                }
            }
            _ => {}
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
        for id in ["a", "b"] {
            live.commit().unwrap();
            live.receive(&json!({"type":"input_audio_buffer.committed","item_id":id}), &tx).unwrap();
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.delta","item_id":id,"delta":"delete"}), &tx).unwrap();
        }
        for id in ["b", "a", "a"] {
            live.receive(&json!({"type":"conversation.item.input_audio_transcription.completed","item_id":id,"transcript":id}), &tx).unwrap();
        }
        for expected in ["a", "b"] {
            assert!(matches!(rx.try_recv(),Ok(Event::Transcript(s,_)) if s==expected));
        }
        assert!(rx.try_recv().is_err());
    }
}
