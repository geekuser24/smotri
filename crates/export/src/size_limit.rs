//! Bounded size-targeted H.264 exports. Only accepted files reach the destination.
use crate::{AudioCodec, BitrateMode, ExportError, ExportSettings, Format, HardwareEncoding, Result};
use filmcraft_time::{FrameRate, TICKS_PER_SECOND, Tick, TimeRange};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

impl ExportSettings {
    pub(crate) fn validate_size_limit(&self) -> Result<()> {
        if let Some(limit) = self.target_size_bytes {
            if !(1_000_000..=100_000_000_000).contains(&limit) {
                return Err(ExportError::Unsupported("Size limit must be between 1 and 100000 MB (1 MB = 1000000 bytes)".into()));
            }
            if self.format != Format::H264 || self.output_file.is_some() {
                return Err(ExportError::Unsupported("Size-limited export requires H.264 and a regular output path".into()));
            }
        }
        Ok(())
    }

    /// Fit a duration starting at zero. Prefer fit_size_limit_for_range when the sequence rate is known.
    pub fn fit_size_limit(&mut self, duration: Tick) -> Result<()> {
        self.fit_size_limit_for_range(FrameRate::FPS_30, TimeRange::new(Tick::ZERO, duration))
    }

    /// Use the same covered output frames in the UI, queue, control channel and encoder.
    pub fn fit_size_limit_for_range(&mut self, sequence_rate: FrameRate, range: TimeRange) -> Result<()> {
        self.validate_size_limit()?;
        let Some(limit) = self.target_size_bytes else { return Ok(()) };
        crate::validate_range(range)?;
        let rate = self.frame_rate.unwrap_or(sequence_rate);
        if rate.num <= 0 || rate.den <= 0 || i128::from(rate.num) > 1000 * i128::from(rate.den) {
            return Err(ExportError::Unsupported("output frame rate must be positive and at most 1000 fps".into()));
        }
        let (first, end) = crate::frame_span(rate, range);
        let ticks = (rate.tick_of(end) - rate.tick_of(first)).0;
        if ticks <= 0 {
            return Err(ExportError::Unsupported("Size-limited export requires a positive duration".into()));
        }
        // Budget headers, variable sample tables, interleaving and a small rate-control margin.
        // Count UTF-8 bytes directly, without allocating a second copy of the metadata on every UI frame.
        let m = &self.metadata;
        let tags = [&m.title, &m.creator, &m.copyright, &m.description, &m.comment].into_iter().fold(0u64, |sum, s| sum.saturating_add(s.trim().len() as u64));
        let frames = end.saturating_sub(first) as u64;
        let packets = if self.has_audio() {
            let sr = self.audio.sample_rate.unwrap_or(48_000);
            (u128::from(ticks as u64) * u128::from(sr)).div_ceil(TICKS_PER_SECOND as u128 * 1024) as u64
        } else {
            0
        };
        let overhead = (4096 + limit * 6 / 1000).saturating_add(tags).saturating_add(frames.saturating_mul(16)).saturating_add(packets.saturating_mul(4));
        let payload = limit.saturating_sub(overhead);
        let total = (u128::from(payload) * 8 * TICKS_PER_SECOND as u128 / (ticks as u128 * 1000)).min(1_000_000) as u32;
        let audio = if self.has_audio() {
            let stereo = match total {
                12_000.. => 320,
                8_000.. => 256,
                4_000.. => 192,
                800.. => 128,
                500.. => 96,
                200.. => 64,
                _ => 32,
            };
            if self.audio.channels == 1 { (stereo / 2).max(32) } else { stereo }
        } else {
            0
        };
        let video = total.saturating_sub(audio);
        if video < 100 {
            return Err(ExportError::Unsupported("Size limit is too small for this duration; increase it or shorten the export".into()));
        }
        self.bitrate_kbps = video;
        self.max_bitrate_kbps = Some(video.saturating_mul(2));
        self.adaptive_bitrate = None;
        self.bitrate_mode = BitrateMode::Vbr2Pass;
        self.hardware_encoding = HardwareEncoding::Off;
        if audio > 0 {
            self.audio.codec = AudioCodec::Aac;
            self.audio.bitrate_kbps = audio;
            self.audio.channels = self.audio.channels.clamp(1, 2);
        }
        Ok(())
    }

    pub(crate) fn check_output_size(&self, actual: u64) -> Result<()> {
        if let Some(limit) = self.target_size_bytes
            && actual > limit
        {
            return Err(ExportError::SizeLimit { actual, limit });
        }
        Ok(())
    }

    /// AAC, tags and the container do not shrink with video bitrate. Use their measured cost
    /// and leave more headroom on the final retry for clips with unusually expensive keyframes.
    pub(crate) fn lower_size_bitrate(&mut self, actual: u64, limit: u64, video_bytes: u64, last: bool) -> bool {
        if actual <= limit || video_bytes == 0 || video_bytes > actual || self.bitrate_kbps <= 100 {
            return false;
        }
        let available = limit.saturating_sub(actual - video_bytes);
        if available == 0 {
            return false;
        }
        let margin = if last { 940 } else { 985 };
        let next = (u128::from(self.bitrate_kbps) * u128::from(available) * margin / (u128::from(video_bytes) * 1000)).max(100) as u32;
        self.bitrate_kbps = next;
        self.max_bitrate_kbps = Some(next.saturating_mul(2));
        true
    }
}

/// Unique staging file in the destination directory; errors/cancellation remove it.
/// The writer is owned before this guard so it closes first on Windows too.
pub(crate) struct StagePath(PathBuf);
impl StagePath {
    pub(crate) fn create(destination: &str) -> Result<(std::fs::File, Self)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = Path::new(destination).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        for _ in 0..100 {
            let path = parent.join(format!(".smotri-export-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((file, Self(path))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(ExportError::Io(e.to_string())),
            }
        }
        Err(ExportError::Io("Cannot reserve an export staging file".into()))
    }
    pub(crate) fn publish(self, destination: &str) -> Result<()> {
        // rename is atomic on supported filesystems; if replacement is unsupported, leave the old file intact.
        std::fs::rename(&self.0, destination).map_err(|e| ExportError::Io(e.to_string()))
    }
}
impl Drop for StagePath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
