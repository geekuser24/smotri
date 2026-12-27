//! Streaming microphone adapter. All inputs are mono, 100 ms, little endian i16.
//! Keep 300 ms of pre-roll. Never submit the prefix of an overlong request.
use super::*;
#[derive(Default)]
pub(super) struct Detector {
    pre: std::collections::VecDeque<Vec<u8>>,
    speech: usize,
    quiet: usize,
    floor: f64,
    hot: bool,
}
pub(super) struct Packet {
    pub audio: Vec<u8>,
    pub end: bool,
}
impl Detector {
    pub fn push(&mut self, data: Vec<u8>) -> Result<Option<Packet>, String> {
        if data.is_empty() || !data.len().is_multiple_of(2) || data.len() > 9600 {
            return Err("Invalid voice packet".into());
        }
        let rms = (data.as_chunks::<2>().0.iter().map(|p| f64::from(i16::from_le_bytes(*p)).powi(2)).sum::<f64>() / (data.len() / 2) as f64).sqrt();
        let voiced = rms > (self.floor * 2.7).clamp(115., 850.);
        if self.speech == 0 {
            self.pre.push_back(data);
            if self.pre.len() > 4 {
                self.pre.pop_front();
            }
            let start = voiced && self.hot;
            self.hot = voiced;
            if !voiced {
                self.floor = 0.85 * self.floor + 0.15 * rms;
            }
            if !start {
                return Ok(None);
            }
            self.speech = self.pre.len();
            return Ok(Some(Packet { audio: self.pre.drain(..).flatten().collect(), end: false }));
        }
        self.speech += 1;
        if self.speech > 280 {
            return Err("Voice request too long. Use shorter phrases and reconnect.".into());
        }
        self.quiet = if voiced { 0 } else { self.quiet + 1 };
        let end = self.quiet >= 9;
        if end {
            *self = Self::default();
        }
        Ok(Some(Packet { audio: data, end }))
    }
}

// Resample on exact chunk boundaries (supported rates all contain an integral
// number of samples in 100 ms). Area averaging prevents every other sample
// from being dropped on 48 kHz devices.
pub(super) fn convert(data: &[u8], rate: u32, out: u32) -> Result<Vec<u8>, String> {
    let (src, extra) = data.as_chunks::<2>();
    if !extra.is_empty() || !(8000..=48000).contains(&rate) || src.len() != rate as usize / 10 || !matches!(out, 16000 | 24000) {
        return Err("Invalid microphone input format".into());
    }
    let mut dst = Vec::with_capacity(out as usize / 5);
    let mut sum = 0_i64;
    let mut used = 0_u32;
    for bytes in src {
        let mut left = out;
        let sample = i64::from(i16::from_le_bytes(*bytes));
        while left > 0 {
            let take = left.min(rate - used);
            sum += sample * i64::from(take);
            used += take;
            left -= take;
            if used == rate {
                dst.extend_from_slice(&((sum / i64::from(rate)) as i16).to_le_bytes());
                sum = 0;
                used = 0;
            }
        }
    }
    Ok(dst)
}

pub(super) fn microphone(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    tx: SyncSender<Vec<u8>>,
    failed: &Arc<AtomicBool>,
    stop: &Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    let mic = match format {
        cpal::SampleFormat::F32 => input_stream::<f32>(device, config, tx, failed.clone(), stop.clone()),
        cpal::SampleFormat::I16 => input_stream::<i16>(device, config, tx, failed.clone(), stop.clone()),
        cpal::SampleFormat::I32 => input_stream::<i32>(device, config, tx, failed.clone(), stop.clone()),
        cpal::SampleFormat::U16 => input_stream::<u16>(device, config, tx, failed.clone(), stop.clone()),
        cpal::SampleFormat::F64 => input_stream::<f64>(device, config, tx, failed.clone(), stop.clone()),
        _ => Err("Unsupported microphone sample format".into()),
    }?;
    mic.play().map_err(|e| format!("Cannot start microphone: {e}"))?;
    Ok(mic)
}
pub(super) struct Source<'a> {
    pub provider: &'a str,
    pub key: &'a str,
    pub wake_name: &'a str,
}
pub(super) fn phrases(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    format: cpal::SampleFormat,
    stop: &Arc<AtomicBool>,
    events: &SyncSender<Event>,
    Source { provider, key, wake_name }: Source<'_>,
) -> Result<(), String> {
    let mut local = if provider == "local" { Some(local::Recognizer::load()?) } else { None };
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let failed = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel(24);
    let _mic = microphone(device, config, format, tx, &failed, stop)?;
    events.try_send(Event::Ready).map_err(|_| "Voice queue closed")?;
    let mut detector = Detector::default();
    let mut pcm = Vec::new();
    let mut pending = std::collections::VecDeque::new();
    let mut last = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if failed.load(Ordering::Acquire) || last.elapsed() > Duration::from_secs(5) {
            return Err("Microphone stopped providing audio".into());
        }
        let Some(raw) = pending.pop_front().or_else(|| rx.recv_timeout(Duration::from_millis(150)).ok()) else { continue };
        last = Instant::now();
        if let Some(packet) = detector.push(convert(&raw, config.sample_rate.0, 16000)?)? {
            pcm.extend(packet.audio);
            if packet.end {
                // Preserve the start of the next phrase during inference, including
                // negations. Never play back stale requests or execute a suffix after a gap.
                let ended = Instant::now();
                let result = std::thread::scope(|scope| -> Result<String, String> {
                    let (tx, result) = mpsc::sync_channel(1);
                    let samples = std::mem::take(&mut pcm);
                    let engine = local.as_mut();
                    std::thread::Builder::new()
                        .name("Voice phrase".into())
                        .spawn_scoped(scope, move || {
                            let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match engine {
                                Some(model) => {
                                    model.transcribe(&samples.as_chunks::<2>().0.iter().copied().map(i16::from_le_bytes).collect::<Vec<_>>(), wake_name)
                                }
                                None => super::cloud::file(key, provider, &samples),
                            }))
                            .unwrap_or_else(|_| Err("Voice inference failed".into()));
                            let _ = tx.send(value);
                        })
                        .map_err(|_| "Could not start speech recognition")?;
                    loop {
                        if stop.load(Ordering::Acquire) {
                            return Ok(String::new());
                        }
                        match result.recv_timeout(Duration::from_millis(60)) {
                            Ok(v) => return v,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("Voice worker disconnected".into()),
                            Err(_) => {
                                for _ in 0..4 {
                                    let Ok(chunk) = rx.try_recv() else { break };
                                    if pending.len() >= 24 {
                                        // Slow network, but no follow-up speech. Retain the pre-roll.
                                        let quiet = pending
                                            .front()
                                            .is_some_and(|p: &Vec<u8>| p.as_chunks::<2>().0.iter().all(|b| i16::from_le_bytes(*b).unsigned_abs() <= 115));
                                        if !quiet {
                                            return Err("Speech recognition timed out. Repeat the command.".into());
                                        }
                                        pending.pop_front();
                                    }
                                    pending.push_back(chunk);
                                }
                            }
                        }
                    }
                })?;
                last = Instant::now();
                if ended.elapsed() > Duration::from_secs(15) {
                    return Err("Speech recognition timed out. Repeat the command.".into());
                }
                if !stop.load(Ordering::Acquire) && !failed.load(Ordering::Acquire) && !result.is_empty() && result.len() <= 2048 {
                    events.try_send(Event::Transcript(result, Instant::now())).map_err(|_| "Voice queue closed")?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_and_boundaries() {
        for rate in [8000, 16000, 22050, 24000, 44100, 48000] {
            let data = (-23i16).to_le_bytes().repeat(rate / 10);
            for dest in [16000, 24000] {
                assert_eq!(convert(&data, rate as u32, dest).unwrap(), (-23i16).to_le_bytes().repeat(dest as usize / 10));
            }
        }
        for r in [0, 8000, u32::MAX] {
            assert!(convert(&[0], r, 16000).is_err());
        }
        let mut vad = Detector::default();
        for _ in 0..100 {
            assert!(vad.push(vec![0; 3200]).unwrap().is_none())
        }
        let loud = || 1000i16.to_le_bytes().repeat(1600);
        assert!(vad.push(loud()).unwrap().is_none());
        assert_eq!(vad.push(loud()).unwrap().unwrap().audio.len(), 12800);
        for _ in 0..8 {
            assert!(!vad.push(vec![0; 3200]).unwrap().unwrap().end)
        }
        assert!(!vad.push(loud()).unwrap().unwrap().end);
        for i in 0..9 {
            assert_eq!(vad.push(vec![0; 3200]).unwrap().unwrap().end, i == 8)
        }
        assert!(vad.push(vec![0; 3200]).unwrap().is_none());
        assert!((0..290).any(|_| vad.push(loud()).is_err()));
    }
}
