//! Fixed, CPU-only YuNet March 2023 graph. The detector sees a reduced RGB frame,
//! never a video path. No model loader, network, FFI or landmark identification.
//! See packaging/yunet_weights.py for the pinned graph and channel layout.

use std::sync::LazyLock;

static PARAMETERS: LazyLock<Vec<f32>> = LazyLock::new(|| {
    const DATA: &[u8; 203_416] = include_bytes!("../../../../../assets/yunet/face.f32");
    DATA.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
});

/// Each convolution uses C adjacent output channels per bias and kernel row.
struct Weights<'a>(&'a [f32]);

impl<'a> Weights<'a> {
    fn rows<const C: usize>(&mut self, n: usize) -> Result<&'a [[f32; C]], String> {
        let (values, tail) = self.0.split_at_checked(n * C).ok_or("Incomplete YuNet weights")?;
        self.0 = tail;
        Ok(values.as_chunks::<C>().0)
    }
}

/// HWC. The validated frame bounds all feature maps. The largest unpadded map
/// is 256 × 256 × 16, and the graph uses at most 64 channels.
struct Map {
    w: usize,
    h: usize,
    channels: usize,
    data: Vec<f32>,
}

#[inline]
fn accumulate<const C: usize>(pixel: &mut [f32; C], input: f32, kernel: &[f32; C]) {
    for (out, &k) in pixel.iter_mut().zip(kernel) {
        *out += input * k;
    }
}

impl Map {
    fn stem(rgb: &[u8], width: usize, height: usize, model: &mut Weights<'_>) -> Result<Self, String> {
        if !(1..=512).contains(&width) || !(1..=512).contains(&height) || rgb.len() != 3 * width * height {
            return Err("YuNet requires packed RGB with both dimensions in 1..=512".into());
        }
        // Zero-fill right and bottom to the pyramid stride. A further one-pixel
        // halo on all sides permits every 3×3 convolution tap, including corners.
        let w = width.next_multiple_of(32) / 2;
        let h = height.next_multiple_of(32) / 2;
        let pitch = w * 2 + 2;
        let mut input = vec![[0.0; 3]; pitch * (h * 2 + 2)];
        for (row, pixels) in input.chunks_exact_mut(pitch).skip(1).zip(rgb.chunks_exact(width * 3)) {
            for (dst, src) in row.iter_mut().skip(1).zip(pixels.as_chunks::<3>().0) {
                *dst = src.map(f32::from);
            }
        }
        let bias = model.rows::<16>(1)?[0];
        let kernel = model.rows::<16>(27)?;
        let mut data = vec![0.0; w * h * 16];
        for (i, pixel) in data.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            *pixel = bias;
            let origin = 2 * (i / w * pitch + i % w);
            for ky in 0..3 {
                for kx in 0..3 {
                    let source = input[origin + ky * pitch + kx];
                    let tap = (ky * 3 + kx) * 3;
                    for (ch, sample) in source.into_iter().enumerate() {
                        accumulate(pixel, sample, &kernel[tap + ch]);
                    }
                }
            }
            *pixel = pixel.map(|x| x.max(0.0));
        }
        Ok(Self { w, h, channels: 16, data })
    }

    /// Pointwise projection, then a depthwise 3×3 filter. All intermediate
    /// blocks use ReLU. The three output heads instead need signed logits.
    fn block<const C: usize>(&self, model: &mut Weights<'_>, relu: bool) -> Result<Self, String> {
        let (w, h) = (self.w, self.h);
        let bias = model.rows::<C>(1)?[0];
        let projection = model.rows::<C>(self.channels)?;
        let pitch = w + 2;
        let mut padded = vec![[0.0; C]; pitch * (h + 2)];
        for (row, src) in padded.chunks_exact_mut(pitch).skip(1).zip(self.data.chunks_exact(w * self.channels)) {
            for (pixel, src) in row.iter_mut().skip(1).zip(src.chunks_exact(self.channels)) {
                *pixel = bias;
                for (&value, k) in src.iter().zip(projection) {
                    accumulate(pixel, value, k);
                }
            }
        }
        let bias = model.rows::<C>(1)?[0];
        let kernel = model.rows::<C>(9)?;
        let mut data = vec![0.0; w * h * C];
        for (i, pixel) in data.as_chunks_mut::<C>().0.iter_mut().enumerate() {
            *pixel = bias;
            let origin = i / w * pitch + i % w;
            for (tap, k) in kernel.iter().enumerate() {
                let src = &padded[origin + tap / 3 * pitch + tap % 3];
                for ((value, &sample), &weight) in pixel.iter_mut().zip(src).zip(k) {
                    *value += sample * weight;
                }
            }
            if relu {
                *pixel = pixel.map(|x| x.max(0.0));
            }
        }
        Ok(Self { w, h, channels: C, data })
    }

    /// All four stride-2 pools receive even dimensions (input padded to 32).
    fn pool(&self) -> Self {
        let (w, h, channels) = (self.w / 2, self.h / 2, self.channels);
        let pitch = self.w * channels;
        let mut data = vec![0.0; w * h * channels];
        for (i, pixel) in data.chunks_exact_mut(channels).enumerate() {
            let origin = 2 * (i / w * pitch + i % w * channels);
            for (ch, dst) in pixel.iter_mut().enumerate() {
                let p = origin + ch;
                *dst = self.data[p].max(self.data[p + channels]).max(self.data[p + pitch]).max(self.data[p + pitch + channels]);
            }
        }
        Self { w, h, channels, data }
    }

    /// Add nearest-neighbour upsampling from the next coarser pyramid level.
    fn combine(&mut self, lower: &Self) -> Result<(), String> {
        if (self.w, self.h, self.channels) != (2 * lower.w, 2 * lower.h, lower.channels) {
            return Err("Invalid YuNet pyramid dimensions".into());
        }
        for (i, pixel) in self.data.chunks_exact_mut(self.channels).enumerate() {
            let p = (i / self.w / 2 * lower.w + i % self.w / 2) * self.channels;
            for (value, &term) in pixel.iter_mut().zip(&lower.data[p..p + self.channels]) {
                *value += term;
            }
        }
        Ok(())
    }
}

fn candidates(rgb: &[u8], width: usize, height: usize, threshold: f32) -> Result<Vec<[f32; 5]>, String> {
    let model = &mut Weights(&PARAMETERS);
    let base = Map::stem(rgb, width, height, model)?.block::<16>(model, true)?.pool();
    let features = base.block::<16>(model, true)?.block::<32>(model, true)?.block::<32>(model, true)?.block::<64>(model, true)?.pool();
    let mut fine = features.block::<64>(model, true)?.block::<64>(model, true)?;
    let mut mid = fine.pool().block::<64>(model, true)?.block::<64>(model, true)?;
    let coarse = mid.pool().block::<64>(model, true)?.block::<64>(model, true)?.block::<64>(model, true)?;
    mid.combine(&coarse)?;
    let mid = mid.block::<64>(model, true)?;
    fine.combine(&mid)?;
    let fine = fine.block::<64>(model, true)?;

    let sigmoid = |x: f32| 1.0 / (1.0 + (-x).exp());
    let mut faces = Vec::new();
    for (level, stride) in [(fine, 8.0), (mid, 16.0), (coarse, 32.0)] {
        let class = level.block::<1>(model, false)?;
        let object = level.block::<1>(model, false)?;
        let boxes = level.block::<4>(model, false)?;
        for (i, ((&cls, &obj), &[dx, dy, dw, dh])) in class.data.iter().zip(&object.data).zip(boxes.data.as_chunks::<4>().0).enumerate() {
            let score = (sigmoid(cls) * sigmoid(obj)).sqrt();
            if !score.is_finite() || score < threshold {
                continue;
            }
            let cx = (dx + (i % level.w) as f32) * stride;
            let cy = (dy + (i / level.w) as f32) * stride;
            let rx = dw.exp() * stride * 0.5;
            let ry = dh.exp() * stride * 0.5;
            if ![cx, cy, rx, ry].into_iter().all(f32::is_finite) {
                continue;
            }
            let x = (cx - rx).max(0.0);
            let y = (cy - ry).max(0.0);
            let w = (cx + rx).min(width as f32) - x;
            let h = (cy + ry).min(height as f32) - y;
            if w >= 5.0 && h >= 5.0 {
                faces.push([x, y, w, h, score]);
            }
        }
    }
    if !model.0.is_empty() {
        return Err("Unexpected YuNet weight count".into());
    }
    Ok(faces)
}

fn suppress(mut faces: Vec<[f32; 5]>) -> Vec<[f32; 5]> {
    faces.sort_unstable_by(|a, b| b[4].total_cmp(&a[4]));
    let mut kept: Vec<[f32; 5]> = Vec::new();
    for face @ [x, y, w, h, _] in faces.into_iter().take(256) {
        if kept.iter().any(|&[u, v, a, b, _]| {
            let overlap = ((x + w).min(u + a) - x.max(u)).max(0.0) * ((y + h).min(v + b) - y.max(v)).max(0.0);
            overlap > 0.3 * (w * h + a * b - overlap)
        }) {
            continue;
        }
        kept.push(face);
        if kept.len() == 16 {
            break;
        }
    }
    kept
}

/// Return non-overlapping [left, top, width, height, confidence] in the input's
/// pixel coordinates, strongest first. Bottom/right padding never leaves here.
pub(super) fn detect(rgb: &[u8], width: usize, height: usize) -> Result<Vec<[f32; 5]>, String> {
    Ok(suppress(candidates(rgb, width, height, 0.6)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_rgb_before_allocation() {
        for (w, h) in [(0, 1), (1, 0), (usize::MAX, 1), (1, 513), (9, 9)] {
            assert!(detect(&[0; 12], w, h).is_err());
        }
        assert!(detect(&[0; 3], 1, 1).unwrap().is_empty());
        assert!(detect(&[0; 33 * 19 * 3], 33, 19).unwrap().is_empty());
    }

    #[test]
    fn strongest_matches_original_onnx_for_generated_rgb() {
        // Compare even below threshold so blank detections cannot pass if
        // channel order, the pyramid, or packing changes. No photo fixture.
        let rgb: Vec<u8> = (0..128 * 96 * 3).map(|i| ((i * 37 + i / 115) % 256) as u8).collect();
        let hits = suppress(candidates(&rgb, 128, 96, 0.0).unwrap());
        let expected = [103.99829, 62.52099, 8.30699, 10.38421, 0.015230];
        for (value, reference) in hits[0].into_iter().zip(expected) {
            assert!((value - reference).abs() < 0.001, "{value} != {reference}");
        }
        assert!(detect(&rgb, 128, 96).unwrap().is_empty());
    }

    #[test]
    fn suppresses_duplicate_boxes_across_strides() {
        let good = [16.0, 12.0, 20.0, 25.0, 0.92];
        let other = [66.0, 14.0, 20.0, 25.0, 0.74];
        let duplicate = [17.0, 11.0, 21.0, 25.0, 0.83];
        assert_eq!(suppress(vec![duplicate, other, good]), vec![good, other]);
    }
}
