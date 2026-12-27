use image::RgbImage;
use serde::{Deserialize, Serialize};

/// Ordered dithering mode for pixel-art quantization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DitherMode {
    #[default]
    None,
    Bayer2,
    Bayer4,
    Bayer8,
}

const BAYER2: [[u8; 2]; 2] = [[0, 2], [3, 1]];

const BAYER4: [[u8; 4]; 4] = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
];

const BAYER8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// Returns ordered Bayer threshold in `[-0.5, 0.5)`.
#[inline]
pub fn bayer_threshold(mode: DitherMode, x: u32, y: u32) -> f32 {
    match mode {
        DitherMode::None => 0.0,
        DitherMode::Bayer2 => (BAYER2[(y & 1) as usize][(x & 1) as usize] as f32 / 4.0) - 0.5,
        DitherMode::Bayer4 => (BAYER4[(y & 3) as usize][(x & 3) as usize] as f32 / 16.0) - 0.5,
        DitherMode::Bayer8 => (BAYER8[(y & 7) as usize][(x & 7) as usize] as f32 / 64.0) - 0.5,
    }
}

/// Returns a `[0.0, 1.0)` Bayer4 matrix value for smooth dithered mask transitions.
#[inline]
pub fn bayer4_unit(x: u32, y: u32) -> f32 {
    (BAYER4[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0
}

/// Reduces RGB bit depth (e.g. 5 bits = 32 steps per channel) for a cohesive retro palette look.
#[inline]
pub fn posterize_rgb(rgb: [u8; 3], bits: u8) -> [u8; 3] {
    let bits = bits.clamp(2, 8);
    if bits == 8 {
        return rgb;
    }
    let levels = ((1u32 << bits) - 1) as f32;
    let q = |c: u8| -> u8 {
        let v = (c as f32 / 255.0 * levels).round() / levels * 255.0;
        v.round().clamp(0.0, 255.0) as u8
    };
    [q(rgb[0]), q(rgb[1]), q(rgb[2])]
}

/// Picks up to `max_colors` RGB entries: a median cut, then a few rounds that move every entry
/// to the average of the pixels it is used for.
pub fn build_palette(samples: &[[u8; 3]], max_colors: usize) -> Vec<[u8; 3]> {
    let mut palette = median_cut_palette(samples, max_colors);
    for _ in 0..8 {
        let mut sums = vec![[0u64; 4]; palette.len()];
        for &c in samples {
            let sum = &mut sums[nearest_palette_index(c, &palette) as usize];
            for ch in 0..3 {
                sum[ch] += c[ch] as u64;
            }
            sum[3] += 1;
        }
        let mut moved = false;
        for (entry, sum) in palette.iter_mut().zip(&sums) {
            let n = sum[3];
            if n > 0 {
                let mean = [0, 1, 2].map(|ch| ((sum[ch] + n / 2) / n) as u8);
                moved |= mean != *entry;
                *entry = mean;
            }
        }
        if !moved {
            break;
        }
    }
    palette
}

/// Median-cut palette quantization into up to `max_colors` representative RGB entries.
fn median_cut_palette(samples: &[[u8; 3]], max_colors: usize) -> Vec<[u8; 3]> {
    let max_colors = max_colors.clamp(1, 256);
    if samples.is_empty() {
        return vec![[0, 0, 0]];
    }

    let mut boxes: Vec<Vec<[u8; 3]>> = vec![samples.to_vec()];

    while boxes.len() < max_colors {
        // Pick the box with the largest weighted color span that has > 1 pixel.
        let best_idx = boxes
            .iter()
            .enumerate()
            .filter(|(_, b)| b.len() >= 2)
            .map(|(i, b)| {
                let (ch, span) = widest_channel(b);
                // Weight slightly by log(count) so large gradients get more shades.
                let score = (span as f32) * (1.0 + (b.len() as f32).ln() * 0.15);
                (i, ch, span, score)
            })
            .filter(|(_, _, span, _)| *span > 0)
            .max_by(|a, b| a.3.total_cmp(&b.3));

        let Some((idx, channel, _, _)) = best_idx else {
            break;
        };

        let mut bucket = boxes.swap_remove(idx);
        bucket.sort_unstable_by_key(|c| c[channel]);
        let mid = bucket.len() / 2;
        let right = bucket.split_off(mid);
        if !bucket.is_empty() {
            boxes.push(bucket);
        }
        if !right.is_empty() {
            boxes.push(right);
        }
    }

    boxes
        .into_iter()
        .map(|b| {
            let mut r = 0u64;
            let mut g = 0u64;
            let mut bl = 0u64;
            let n = b.len() as u64;
            for c in b {
                r += c[0] as u64;
                g += c[1] as u64;
                bl += c[2] as u64;
            }
            [(r / n) as u8, (g / n) as u8, (bl / n) as u8]
        })
        .collect()
}

fn widest_channel(pixels: &[[u8; 3]]) -> (usize, u8) {
    let mut min_c = [255u8; 3];
    let mut max_c = [0u8; 3];
    for p in pixels {
        for ch in 0..3 {
            min_c[ch] = min_c[ch].min(p[ch]);
            max_c[ch] = max_c[ch].max(p[ch]);
        }
    }
    let ranges = [
        max_c[0].saturating_sub(min_c[0]),
        max_c[1].saturating_sub(min_c[1]),
        max_c[2].saturating_sub(min_c[2]),
    ];
    // The same weights as in `nearest_palette_index`, as square roots: 2, 4 and 3.
    let scores = [
        ranges[0] as u32 * 14,
        ranges[1] as u32 * 20,
        ranges[2] as u32 * 17,
    ];
    if scores[1] >= scores[0] && scores[1] >= scores[2] {
        (1, ranges[1])
    } else if scores[0] >= scores[2] {
        (0, ranges[0])
    } else {
        (2, ranges[2])
    }
}

/// Maps every pixel in `img` to its closest color in `palette` using ordered dithering.
pub fn quantize_image_dithered(
    img: &RgbImage,
    palette: &[[u8; 3]],
    dither: DitherMode,
    dither_strength: f32,
) -> Vec<u8> {
    let w = img.width();
    let h = img.height();
    let mut out = vec![0u8; (w * h) as usize];

    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(x, y).0;
            let rgb = if dither == DitherMode::None || dither_strength <= 0.0 {
                p
            } else {
                let d = bayer_threshold(dither, x, y) * dither_strength;
                [
                    (p[0] as f32 + d).round().clamp(0.0, 255.0) as u8,
                    (p[1] as f32 + d).round().clamp(0.0, 255.0) as u8,
                    (p[2] as f32 + d).round().clamp(0.0, 255.0) as u8,
                ]
            };
            out[(y * w + x) as usize] = nearest_palette_index(rgb, palette);
        }
    }
    out
}

#[inline]
pub fn nearest_palette_index(rgb: [u8; 3], palette: &[[u8; 3]]) -> u8 {
    let mut best_idx = 0usize;
    let mut best_dist = i64::MAX;
    let r = rgb[0] as i64;
    let g = rgb[1] as i64;
    let b = rgb[2] as i64;

    for (i, c) in palette.iter().enumerate() {
        let dr = r - c[0] as i64;
        let dg = g - c[1] as i64;
        let db = b - c[2] as i64;
        // Blue has to count for something, or orange and pink end up as the same color.
        let dist = 2 * dr * dr + 4 * dg * dg + 3 * db * db;
        if dist < best_dist {
            best_dist = dist;
            best_idx = i;
            if dist == 0 {
                break;
            }
        }
    }
    best_idx as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_that_differ_in_blue_stay_apart() {
        // Orange rock and pink cloud, both from dark to light and equally red and green.
        let shade = |v: u8, blue: f32| [v, (v as f32 * 0.66) as u8, (v as f32 * blue) as u8];
        let samples: Vec<[u8; 3]> =
            (90..=220).flat_map(|v| [shade(v, 0.45), shade(v, 0.72)]).collect();
        let palette = build_palette(&samples, 12);
        let off: u32 = samples
            .iter()
            .map(|&c| palette[nearest_palette_index(c, &palette) as usize][2].abs_diff(c[2]) as u32)
            .sum();
        let mean = off as f32 / samples.len() as f32;
        assert!(mean < 7.0, "blue is off by {mean} on average");
    }
}
