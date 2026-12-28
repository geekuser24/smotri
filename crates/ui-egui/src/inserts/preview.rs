//! Decoding runs on the desktop worker. Keep one bounded animation, uploading only the current frame.
use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
use std::{io::Cursor, sync::Arc, time::Duration};
use web_time::Instant;

const MAX_FRAMES: usize = 240;
const MAX_RGBA: usize = 32 * 1024 * 1024;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;

pub struct Animation {
    frames: Vec<(Duration, Arc<egui::ColorImage>)>,
    duration: Duration,
}

fn decoder(bytes: &[u8], side: u32, alloc: u64) -> Option<GifDecoder<Cursor<&[u8]>>> {
    let mut gif = GifDecoder::new(Cursor::new(bytes)).ok()?;
    let (w, h) = gif.dimensions();
    if w == 0 || h == 0 || w > side || h > side {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(side);
    limits.max_image_height = Some(side);
    limits.max_alloc = Some(alloc);
    gif.set_limits(limits).ok()?;
    Some(gif)
}

/// Reject a broken GIF before creating the original on disk or asking the project to read it.
pub fn valid_original(bytes: &[u8]) -> bool {
    bytes.len() <= 25 * 1024 * 1024
        && bytes.last() == Some(&0x3b)
        && decoder(bytes, 4096, 96 * 1024 * 1024).and_then(|d| d.into_frames().next()).is_some_and(|f| f.is_ok())
}

pub fn thumbnail(bytes: &[u8]) -> Option<egui::ColorImage> {
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    let img = decoder(bytes, 512, 4 * 1024 * 1024)?.into_frames().next()?.ok()?.into_buffer();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

pub fn decode(bytes: &[u8]) -> Option<Animation> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut frames = Vec::new();
    let mut remaining = MAX_RGBA;
    let mut duration = Duration::ZERO;
    for frame in decoder(bytes, 512, 8 * 1024 * 1024)?.into_frames().take(MAX_FRAMES + 1) {
        let frame = frame.ok()?;
        if frames.len() >= MAX_FRAMES {
            return None;
        }
        let (num, den) = frame.delay().numer_denom_ms();
        let ms = num.checked_div(den)?;
        // Match the GIF policy used by filmcraft_media::animated.
        duration = duration.checked_add(Duration::from_millis(if ms <= 10 { 100 } else { u64::from(ms) }))?;
        let img = frame.into_buffer();
        remaining = remaining.checked_sub(img.as_raw().len())?;
        let pixels = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
        frames.push((duration, Arc::new(pixels)));
    }
    (frames.len() >= 2).then_some(Animation { frames, duration })
}

impl Animation {
    fn at(&self, elapsed: Duration) -> Option<(usize, Duration)> {
        let ms = elapsed.as_millis().checked_rem(self.duration.as_millis())?;
        let position = Duration::from_millis(u64::try_from(ms).ok()?);
        let index = self.frames.partition_point(|(end, _)| *end <= position);
        let (end, _) = self.frames.get(index)?;
        Some((index, end.saturating_sub(position)))
    }
}

pub(super) struct Player {
    animation: Animation,
    start: Instant,
    current: Option<(usize, egui::TextureHandle)>,
}
impl Player {
    pub(super) fn new(animation: Animation) -> Self {
        Self { animation, start: Instant::now(), current: None }
    }

    /// Called only when the selected result is visible.
    pub(super) fn texture(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        let (index, delay) = self.animation.at(self.start.elapsed())?;
        if self.current.as_ref().is_none_or(|(i, _)| *i != index) {
            let pixels = self.animation.frames.get(index)?.1.clone();
            if let Some((i, texture)) = &mut self.current {
                texture.set(pixels, egui::TextureOptions::LINEAR);
                *i = index;
            } else {
                self.current = Some((index, ctx.load_texture("giphy-preview", pixels, egui::TextureOptions::LINEAR)));
            }
        }
        ctx.request_repaint_after(delay);
        self.current.as_ref().map(|(_, texture)| texture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for ms in [0, 70] {
            let rgba = image::RgbaImage::from_pixel(2, 1, image::Rgba([ms as u8, 0, 0, 255]));
            encoder.encode_frame(image::Frame::from_parts(rgba, 0, 0, image::Delay::from_numer_denom_ms(ms, 1))).unwrap();
        }
        drop(encoder);
        bytes
    }
    #[test]
    fn gif_preview_obeys_frame_delays_and_loops() {
        let bytes = sample();
        assert!(valid_original(&bytes));
        assert_eq!(thumbnail(&bytes).unwrap().size, [2, 1]);
        let anim = decode(&bytes).unwrap();
        for (ms, index, remaining) in [(0, 0, 100), (99, 0, 1), (100, 1, 70), (169, 1, 1), (170, 0, 100), (511, 0, 99)] {
            assert_eq!(anim.at(Duration::from_millis(ms)), Some((index, Duration::from_millis(remaining))));
        }
    }
    #[test]
    fn corrupt_frames_and_sizes_are_bounded() {
        let mut bytes = sample();
        for n in 0..bytes.len() {
            let mut mutated = bytes.clone();
            mutated[n] ^= 0xff;
            for input in [&bytes[..n], mutated.as_slice()] {
                std::panic::catch_unwind(|| {
                    thumbnail(input);
                    decode(input);
                    valid_original(input);
                })
                .unwrap();
            }
        }
        bytes[6..10].fill(255);
        assert!(decode(&bytes).is_none());
        assert!(!valid_original(&bytes));
        assert!(decode(&vec![0; MAX_BYTES + 1]).is_none());
    }
}
