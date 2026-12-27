use std::path::Path;

use image::imageops::FilterType;
use image::{Rgb, RgbImage};

use crate::error::Result;

/// Generates a copy of `input` with a crisp `0.0–1.0` coordinate grid and labels
/// so any multimodal LLM can estimate zone coordinates accurately.
pub fn write_grid_overlay(input: &Path, output: &Path) -> Result<()> {
    let img = super::open_picture(input)?;
    let (orig_w, orig_h) = img.dimensions();

    // Keep grid image compact and readable for LLM vision tokens (~1280px max width).
    let mut canvas: RgbImage = if orig_w > 1280 {
        let new_h = ((orig_h as f64) * (1280.0 / orig_w as f64)).round().max(1.0) as u32;
        image::imageops::resize(&img, 1280, new_h, FilterType::Triangle)
    } else {
        img
    };

    let (w, h) = canvas.dimensions();

    // Subtle 0.05 minor grid lines
    for step in 1..20 {
        if step % 2 == 0 {
            continue;
        }
        let frac = step as f32 / 20.0;
        let gx = (frac * (w - 1) as f32).round() as u32;
        let gy = (frac * (h - 1) as f32).round() as u32;
        for y in (0..h).step_by(3) {
            blend_pixel(&mut canvas, gx, y, [255, 255, 255], 0.25);
        }
        for x in (0..w).step_by(3) {
            blend_pixel(&mut canvas, x, gy, [255, 255, 255], 0.25);
        }
    }

    // Major 0.1 grid lines with dark shadow for contrast over bright skies/snow
    for step in 1..10 {
        let frac = step as f32 / 10.0;
        let gx = (frac * (w - 1) as f32).round() as u32;
        let gy = (frac * (h - 1) as f32).round() as u32;

        for y in 0..h {
            if gx + 1 < w {
                blend_pixel(&mut canvas, gx + 1, y, [0, 0, 0], 0.55);
            }
            blend_pixel(&mut canvas, gx, y, [255, 240, 80], 0.72);
        }
        for x in 0..w {
            if gy + 1 < h {
                blend_pixel(&mut canvas, x, gy + 1, [0, 0, 0], 0.55);
            }
            blend_pixel(&mut canvas, x, gy, [255, 240, 80], 0.72);
        }

        let label = format!("0.{step}");
        // Top & bottom X labels
        draw_label(&mut canvas, gx.saturating_sub(10), 4, &label);
        draw_label(&mut canvas, gx.saturating_sub(10), h.saturating_sub(18), &label);
        // Left & right Y labels
        draw_label(&mut canvas, 4, gy.saturating_sub(6), &label);
        draw_label(&mut canvas, w.saturating_sub(36), gy.saturating_sub(6), &label);
    }

    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    canvas.save(output)?;
    Ok(())
}

fn blend_pixel(img: &mut RgbImage, x: u32, y: u32, color: [u8; 3], alpha: f32) {
    if x >= img.width() || y >= img.height() {
        return;
    }
    let p = img.get_pixel(x, y).0;
    let inv = 1.0 - alpha;
    img.put_pixel(
        x,
        y,
        Rgb([
            (p[0] as f32 * inv + color[0] as f32 * alpha).round() as u8,
            (p[1] as f32 * inv + color[1] as f32 * alpha).round() as u8,
            (p[2] as f32 * inv + color[2] as f32 * alpha).round() as u8,
        ]),
    );
}

/// Draws a tiny 2x-scaled 3x5 bitmap label with a dark pill background.
fn draw_label(img: &mut RgbImage, x0: u32, y0: u32, text: &str) {
    let scale = 2u32;
    let char_w = 4 * scale;
    let pad = 2u32;
    let box_w = text.len() as u32 * char_w + pad * 2;
    let box_h = 5 * scale + pad * 2;

    for dy in 0..box_h {
        for dx in 0..box_w {
            blend_pixel(img, x0 + dx, y0 + dy, [0, 0, 0], 0.72);
        }
    }

    for (ci, ch) in text.chars().enumerate() {
        let glyph = digit_glyph(ch);
        let cx = x0 + pad + ci as u32 * char_w;
        let cy = y0 + pad;
        for (row_idx, row_bits) in glyph.iter().enumerate() {
            for col in 0..3 {
                if (row_bits >> (2 - col)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + col * scale + sx;
                            let py = cy + row_idx as u32 * scale + sy;
                            if px < img.width() && py < img.height() {
                                img.put_pixel(px, py, Rgb([255, 248, 120]));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn digit_glyph(ch: char) -> [u8; 5] {
    match ch {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        _ => [0; 5],
    }
}
