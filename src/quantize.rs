// SPDX-License-Identifier: GPL-3.0-or-later
use image::RgbaImage;

/// Reduces the image to at most `max_colors` opaque colors using median cut,
/// optionally with Floyd–Steinberg dithering. Fully transparent pixels are
/// left untouched and excluded from palette building. Returns the palette
/// that was applied (empty when the image had no opaque pixels).
pub fn limit_colors(img: &mut RgbaImage, max_colors: u32, dither: bool) -> Vec<[u8; 3]> {
    let pixels: Vec<[u8; 3]> = img
        .pixels()
        .filter(|p| p.0[3] != 0)
        .map(|p| [p.0[0], p.0[1], p.0[2]])
        .collect();
    if pixels.is_empty() {
        return Vec::new();
    }

    let palette = median_cut(pixels, max_colors.max(2) as usize);
    if dither {
        apply_dithered(img, &palette);
    } else {
        apply_nearest(img, &palette);
    }
    palette
}

fn median_cut(pixels: Vec<[u8; 3]>, max_colors: usize) -> Vec<[u8; 3]> {
    let mut boxes: Vec<Vec<[u8; 3]>> = vec![pixels];

    while boxes.len() < max_colors {
        // Split the box with the largest single-channel range.
        let mut best: Option<(usize, usize, u8)> = None; // (box idx, channel, range)
        for (i, b) in boxes.iter().enumerate() {
            if b.len() < 2 {
                continue;
            }
            for c in 0..3 {
                let (mut lo, mut hi) = (255u8, 0u8);
                for px in b {
                    lo = lo.min(px[c]);
                    hi = hi.max(px[c]);
                }
                let range = hi - lo;
                if best.map_or(true, |(_, _, r)| range > r) {
                    best = Some((i, c, range));
                }
            }
        }
        let Some((idx, channel, range)) = best else { break };
        if range == 0 {
            break; // every remaining box is a single color
        }

        let mut b = boxes.swap_remove(idx);
        b.sort_unstable_by_key(|px| px[channel]);
        let half = b.len() / 2;
        let right = b.split_off(half);
        boxes.push(b);
        boxes.push(right);
    }

    boxes
        .into_iter()
        .filter(|b| !b.is_empty())
        .map(|b| {
            let n = b.len() as u64;
            let mut sum = [0u64; 3];
            for px in &b {
                for c in 0..3 {
                    sum[c] += px[c] as u64;
                }
            }
            [
                (sum[0] / n) as u8,
                (sum[1] / n) as u8,
                (sum[2] / n) as u8,
            ]
        })
        .collect()
}

fn nearest(palette: &[[u8; 3]], r: i32, g: i32, b: i32) -> [u8; 3] {
    let mut best = palette[0];
    let mut best_d = i64::MAX;
    for &p in palette {
        let dr = (p[0] as i32 - r) as i64;
        let dg = (p[1] as i32 - g) as i64;
        let db = (p[2] as i32 - b) as i64;
        let d = dr * dr + dg * dg + db * db;
        if d < best_d {
            best_d = d;
            best = p;
        }
    }
    best
}

fn apply_nearest(img: &mut RgbaImage, palette: &[[u8; 3]]) {
    for px in img.pixels_mut() {
        if px.0[3] == 0 {
            continue;
        }
        let q = nearest(palette, px.0[0] as i32, px.0[1] as i32, px.0[2] as i32);
        px.0[0] = q[0];
        px.0[1] = q[1];
        px.0[2] = q[2];
    }
}

/// Floyd–Steinberg error diffusion. Transparent pixels neither receive nor
/// propagate error, so the object's silhouette stays clean.
fn apply_dithered(img: &mut RgbaImage, palette: &[[u8; 3]]) {
    let (w, h) = img.dimensions();
    let (wi, hi) = (w as i32, h as i32);
    let mut err = vec![[0f32; 3]; (w * h) as usize];

    for y in 0..hi {
        for x in 0..wi {
            let idx = (y * wi + x) as usize;
            let px = img.get_pixel(x as u32, y as u32);
            if px.0[3] == 0 {
                continue;
            }

            let r = (px.0[0] as f32 + err[idx][0]).clamp(0.0, 255.0);
            let g = (px.0[1] as f32 + err[idx][1]).clamp(0.0, 255.0);
            let b = (px.0[2] as f32 + err[idx][2]).clamp(0.0, 255.0);
            let q = nearest(palette, r as i32, g as i32, b as i32);

            let e = [r - q[0] as f32, g - q[1] as f32, b - q[2] as f32];
            let mut spread = |dx: i32, dy: i32, k: f32| {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || nx >= wi || ny < 0 || ny >= hi {
                    return;
                }
                if img.get_pixel(nx as u32, ny as u32).0[3] == 0 {
                    return;
                }
                let nidx = (ny * wi + nx) as usize;
                for c in 0..3 {
                    err[nidx][c] += e[c] * k;
                }
            };
            spread(1, 0, 7.0 / 16.0);
            spread(-1, 1, 3.0 / 16.0);
            spread(0, 1, 5.0 / 16.0);
            spread(1, 1, 1.0 / 16.0);

            let px = img.get_pixel_mut(x as u32, y as u32);
            px.0[0] = q[0];
            px.0[1] = q[1];
            px.0[2] = q[2];
        }
    }
}
