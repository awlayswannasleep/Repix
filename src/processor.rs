// SPDX-License-Identifier: GPL-3.0-or-later
use std::sync::mpsc::{Receiver, Sender};

use image::{imageops, Rgba, RgbaImage};
use ndarray::Array4;
use ort::session::{builder::GraphOptimizationLevel, Session};

const MODEL_BYTES: &[u8] = include_bytes!("../assets/u2netp.onnx");
const MODEL_INPUT_SIZE: u32 = 320;

/// Default max RGB euclidean distance for a pixel to count as "background colored".
pub const DEFAULT_BG_TOLERANCE: f32 = 60.0;
/// Default fraction of border pixels that must match the dominant color.
pub const DEFAULT_BG_UNIFORMITY: f32 = 0.65;

/// Snapshot of the UI settings that affect processing.
#[derive(Clone, Copy)]
pub struct ProcSettings {
    pub target_size: u32,
    pub remove_bg: bool,
    /// Confidence threshold for the segmentation mask, 0.0..=1.0.
    pub threshold: f32,
    pub limit_colors: bool,
    pub color_count: u32,
    pub dither: bool,
    /// Anchor removal to a detected (or forced) uniform backdrop.
    pub flood: bool,
    /// Forced uniform-backdrop color; skips border auto-detection.
    pub bg_color: Option<[u8; 3]>,
    /// Max RGB distance for a pixel to count as "background colored".
    pub bg_tolerance: f32,
    /// Fraction of border pixels that must match the dominant color.
    pub bg_uniformity: f32,
}

/// Which background-removal path was taken for a processed image.
#[derive(Clone, Copy, PartialEq)]
pub enum BgKind {
    /// Background removal disabled.
    None,
    /// Neural mask alone (no uniform backdrop detected).
    Neural,
    /// Neural mask anchored to a uniform-backdrop flood fill.
    Hybrid,
}

impl BgKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            BgKind::None => "none",
            BgKind::Neural => "neural",
            BgKind::Hybrid => "hybrid",
        }
    }
}

/// Result of one-shot processing: the image plus report metadata.
pub struct ProcessReport {
    pub img: RgbaImage,
    pub bg: BgKind,
    /// Palette applied by color limiting, if enabled.
    pub palette: Option<Vec<[u8; 3]>>,
    pub duration_ms: u64,
}

pub enum Job {
    /// A freshly imported image: runs segmentation, caches the mask.
    NewImage { img: RgbaImage, settings: ProcSettings },
    /// Settings changed: reuses the cached image + mask.
    Retune { settings: ProcSettings },
}

pub enum JobResult {
    Done { final_img: RgbaImage },
    Error(String),
}

/// Worker thread entry point. Owns the ONNX session and the cached
/// original image + segmentation mask so threshold/resolution tweaks
/// never re-run the network.
pub fn worker_loop(rx: Receiver<Job>, tx: Sender<JobResult>, ctx: egui::Context) {
    let mut session = match build_session() {
        Ok(s) => Some(s),
        Err(e) => {
            let _ = tx.send(JobResult::Error(format!("ONNX init failed: {e}")));
            ctx.request_repaint();
            None
        }
    };

    let mut cached_img: Option<RgbaImage> = None;
    let mut cached_mask: Option<Vec<f32>> = None; // MODEL_INPUT_SIZE^2, row-major
    let mut cached_flood: Option<Option<FloodBg>> = None; // per-image, lazily built

    while let Ok(mut job) = rx.recv() {
        // Drain the queue: only the most recent job matters.
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }

        let settings = match &job {
            Job::NewImage { settings, .. } | Job::Retune { settings } => *settings,
        };

        if let Job::NewImage { img, .. } = job {
            cached_mask = None;
            cached_flood = None;
            cached_img = Some(img);
        }

        let Some(img) = cached_img.as_ref() else {
            continue;
        };

        // Flood detection is cached per image; GUI settings never change the
        // flood knobs, so retuning keeps the first detection. The CLI is
        // one-shot and unaffected.
        if settings.remove_bg && settings.flood && cached_flood.is_none() {
            cached_flood = Some(detect_uniform_bg(
                img,
                settings.bg_tolerance,
                settings.bg_uniformity,
                settings.bg_color,
            ));
        }

        if settings.remove_bg && cached_mask.is_none() {
            match session.as_mut() {
                Some(sess) => match segment(sess, img) {
                    Ok(mask) => cached_mask = Some(mask),
                    Err(e) => {
                        let _ = tx.send(JobResult::Error(format!("Segmentation failed: {e}")));
                        ctx.request_repaint();
                        continue;
                    }
                },
                None => {
                    let _ = tx.send(JobResult::Error(
                        "Background removal unavailable: ONNX runtime failed to start".into(),
                    ));
                    ctx.request_repaint();
                    continue;
                }
            }
        }

        let mask = if settings.remove_bg { cached_mask.as_deref() } else { None };
        let flood = if settings.remove_bg && settings.flood {
            cached_flood.as_ref().and_then(|f| f.as_ref())
        } else {
            None
        };
        let (final_img, _) = compose(img, mask, flood, settings);

        let _ = tx.send(JobResult::Done { final_img });
        ctx.request_repaint();
    }
}

/// Processing with a caller-owned session so batch runs load the model once.
pub fn process_with_session(
    session: Option<&mut Session>,
    img: &RgbaImage,
    settings: ProcSettings,
) -> Result<ProcessReport, String> {
    let started = std::time::Instant::now();
    let (mask, flood) = if settings.remove_bg {
        let session = session.ok_or("background removal requested without an ONNX session")?;
        let flood = if settings.flood {
            detect_uniform_bg(img, settings.bg_tolerance, settings.bg_uniformity, settings.bg_color)
        } else {
            None
        };
        (Some(segment(session, img)?), flood)
    } else {
        (None, None)
    };
    let bg = if !settings.remove_bg {
        BgKind::None
    } else if flood.is_some() {
        BgKind::Hybrid
    } else {
        BgKind::Neural
    };
    let (final_img, palette) = compose(img, mask.as_deref(), flood.as_ref(), settings);
    Ok(ProcessReport {
        img: final_img,
        bg,
        palette,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Builds the ONNX session. Exposed so the batch CLI loads the model once.
pub fn build_session() -> Result<Session, String> {
    Ok(Session::builder()
        .map_err(|e| e.to_string())?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| e.to_string())?
        .with_intra_threads(num_threads())
        .map_err(|e| e.to_string())?
        .commit_from_memory(MODEL_BYTES)
        .map_err(|e| e.to_string())?)
}

fn num_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(4)
}

/// Runs u2netp on the image and returns a MODEL_INPUT_SIZE^2 mask
/// normalized to 0.0..=1.0.
fn segment(session: &mut Session, img: &RgbaImage) -> Result<Vec<f32>, String> {
    let s = MODEL_INPUT_SIZE;
    let resized = imageops::resize(img, s, s, imageops::FilterType::Triangle);

    // ImageNet-style normalization used by u2net family.
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];

    let mut input = Array4::<f32>::zeros((1, 3, s as usize, s as usize));
    for (x, y, px) in resized.enumerate_pixels() {
        for c in 0..3 {
            input[[0, c, y as usize, x as usize]] =
                (px.0[c] as f32 / 255.0 - MEAN[c]) / STD[c];
        }
    }

    let input_name = session.inputs[0].name.clone();
    let tensor = ort::value::Tensor::from_array(input).map_err(|e| e.to_string())?;
    let outputs = session
        .run(ort::inputs![input_name.as_str() => tensor])
        .map_err(|e| e.to_string())?;

    // First output (d0) is the fused, most accurate saliency map.
    let (_, data) = outputs[0]
        .try_extract_tensor::<f32>()
        .map_err(|e| e.to_string())?;

    let n = (s * s) as usize;
    if data.len() < n {
        return Err(format!("unexpected model output size: {}", data.len()));
    }

    let mut mask: Vec<f32> = data[..n].to_vec();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &v in &mask {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let range = (hi - lo).max(1e-6);
    for v in &mut mask {
        *v = (*v - lo) / range;
    }
    Ok(mask)
}

/// Background info for images with a near-uniform backdrop (e.g. a white
/// sheet): the dominant border color and a flood-fill map of every pixel
/// connected to the border through that color.
pub struct FloodBg {
    /// true = pixel belongs to the uniform background region
    map: Vec<bool>,
    color: [f32; 3],
}

fn color_dist(px: &Rgba<u8>, c: &[f32; 3]) -> f32 {
    let dr = px.0[0] as f32 - c[0];
    let dg = px.0[1] as f32 - c[1];
    let db = px.0[2] as f32 - c[2];
    (dr * dr + dg * dg + db * db).sqrt()
}

/// Detects a near-uniform border background and flood-fills it inward.
/// Returns None when the border is too varied (photos, busy scenes) —
/// in that case the neural mask alone decides.
///
/// `forced` skips detection entirely: the given color is used as the backdrop
/// regardless of what the border looks like (color-keyed removal anchored to
/// the image edges).
fn detect_uniform_bg(
    img: &RgbaImage,
    tolerance: f32,
    uniformity: f32,
    forced: Option<[u8; 3]>,
) -> Option<FloodBg> {
    let (w, h) = img.dimensions();
    if w < 3 || h < 3 {
        return None;
    }

    let mut border: Vec<&Rgba<u8>> = Vec::new();
    for x in 0..w {
        border.push(img.get_pixel(x, 0));
        border.push(img.get_pixel(x, h - 1));
    }
    for y in 1..h.saturating_sub(1) {
        border.push(img.get_pixel(0, y));
        border.push(img.get_pixel(w - 1, y));
    }

    let mean = match forced {
        Some([r, g, b]) => [r as f32, g as f32, b as f32],
        None => {
            let n = border.len() as f32;
            let mut mean = [0f32; 3];
            for px in &border {
                for c in 0..3 {
                    mean[c] += px.0[c] as f32;
                }
            }
            for c in mean.iter_mut() {
                *c /= n;
            }

            let matching = border
                .iter()
                .filter(|px| color_dist(px, &mean) <= tolerance)
                .count() as f32;
            if matching / n < uniformity {
                return None;
            }
            mean
        }
    };

    // BFS from every matching border pixel across background-colored pixels.
    let wi = w as usize;
    let mut map = vec![false; wi * h as usize];
    let mut queue = std::collections::VecDeque::new();
    let push = |x: u32, y: u32, map: &mut Vec<bool>, queue: &mut std::collections::VecDeque<(u32, u32)>| {
        let idx = y as usize * wi + x as usize;
        if !map[idx] && color_dist(img.get_pixel(x, y), &mean) <= tolerance {
            map[idx] = true;
            queue.push_back((x, y));
        }
    };
    for x in 0..w {
        push(x, 0, &mut map, &mut queue);
        push(x, h - 1, &mut map, &mut queue);
    }
    for y in 0..h {
        push(0, y, &mut map, &mut queue);
        push(w - 1, y, &mut map, &mut queue);
    }
    while let Some((x, y)) = queue.pop_front() {
        if x > 0 {
            push(x - 1, y, &mut map, &mut queue);
        }
        if x + 1 < w {
            push(x + 1, y, &mut map, &mut queue);
        }
        if y > 0 {
            push(x, y - 1, &mut map, &mut queue);
        }
        if y + 1 < h {
            push(x, y + 1, &mut map, &mut queue);
        }
    }

    Some(FloodBg { map, color: mean })
}

/// Bilinear sample of the segmentation mask at normalized coords (0..=1).
fn sample_mask(mask: &[f32], u: f32, v: f32) -> f32 {
    let s = MODEL_INPUT_SIZE as usize;
    let fx = (u * (s - 1) as f32).clamp(0.0, (s - 1) as f32);
    let fy = (v * (s - 1) as f32).clamp(0.0, (s - 1) as f32);
    let x0 = fx as usize;
    let y0 = fy as usize;
    let x1 = (x0 + 1).min(s - 1);
    let y1 = (y0 + 1).min(s - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;

    let m00 = mask[y0 * s + x0];
    let m10 = mask[y0 * s + x1];
    let m01 = mask[y1 * s + x0];
    let m11 = mask[y1 * s + x1];
    let top = m00 + (m10 - m00) * tx;
    let bot = m01 + (m11 - m01) * tx;
    top + (bot - top) * ty
}

/// Applies the mask (hard threshold) at full resolution, then downscales
/// with nearest-neighbor into a centered square canvas with transparent
/// padding. Alpha is binarized so pixel-art edges stay crisp. Returns the
/// canvas plus the palette when color limiting was applied.
///
/// When a uniform backdrop was detected (`flood`), removal is anchored to
/// it: the flood-filled region always goes, and the neural mask may only
/// erase pixels that match the backdrop color — so it can't eat dark parts
/// of the object anymore.
fn compose(
    img: &RgbaImage,
    mask: Option<&[f32]>,
    flood: Option<&FloodBg>,
    settings: ProcSettings,
) -> (RgbaImage, Option<Vec<[u8; 3]>>) {
    let (w, h) = img.dimensions();

    let mut cut = img.clone();
    if let Some(mask) = mask {
        let inv_w = 1.0 / (w.max(1) - 1).max(1) as f32;
        let inv_h = 1.0 / (h.max(1) - 1).max(1) as f32;
        let wi = w as usize;
        for (x, y, px) in cut.enumerate_pixels_mut() {
            let nn_bg =
                sample_mask(mask, x as f32 * inv_w, y as f32 * inv_h) < settings.threshold;
            let remove = match flood {
                Some(f) => {
                    f.map[y as usize * wi + x as usize]
                        || (nn_bg && color_dist(px, &f.color) <= settings.bg_tolerance)
                }
                None => nn_bg,
            };
            if remove {
                px.0[3] = 0;
            }
        }
    }

    let target = settings.target_size;
    let scale = (target as f32 / w as f32).min(target as f32 / h as f32);
    let nw = ((w as f32 * scale).round() as u32).clamp(1, target);
    let nh = ((h as f32 * scale).round() as u32).clamp(1, target);

    let small = imageops::resize(&cut, nw, nh, imageops::FilterType::Nearest);

    let mut canvas = RgbaImage::from_pixel(target, target, Rgba([0, 0, 0, 0]));
    let ox = (target - nw) / 2;
    let oy = (target - nh) / 2;
    for (x, y, px) in small.enumerate_pixels() {
        let mut p = *px;
        // Hard edges: fully opaque or fully transparent.
        p.0[3] = if p.0[3] >= 128 { 255 } else { 0 };
        if p.0[3] == 0 {
            p = Rgba([0, 0, 0, 0]);
        }
        canvas.put_pixel(ox + x, oy + y, p);
    }

    let palette = if settings.limit_colors {
        Some(crate::quantize::limit_colors(
            &mut canvas,
            settings.color_count,
            settings.dither,
        ))
    } else {
        None
    };
    (canvas, palette)
}
