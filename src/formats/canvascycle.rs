//! Joseph Huckaby's CanvasCycle JSON (`.json`, `.lbm.json`, JSONP) decoder.
//!
//! Handles standard CanvasCycle JSON payloads as well as raw EffectGames JSONP wrappers
//! (`CanvasCycle.processImage({ ... });`).

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::error::{Error, Result};
use crate::scene::{ColorCycle, CycleMode, Scene, SceneConfig};

/// Loads a CanvasCycle `.json` (or JSONP `.LBM.json`) file into a `Scene`.
pub fn load_canvascycle(path: &Path) -> Result<Scene> {
    let text = fs::read_to_string(path)?;
    parse_canvascycle(&text)
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ReverseField {
    Int(i32),
    Bool(bool),
}

impl Default for ReverseField {
    fn default() -> Self {
        ReverseField::Int(0)
    }
}

#[derive(Debug, Deserialize)]
struct RawCycle {
    #[serde(default)]
    reverse: ReverseField,
    #[serde(default)]
    rate: f64,
    low: u8,
    high: u8,
}

#[derive(Debug, Deserialize)]
struct RawCanvasScene {
    width: u32,
    height: u32,
    #[serde(alias = "palette")]
    colors: Option<Vec<[u8; 3]>>,
    #[serde(default)]
    cycles: Vec<RawCycle>,
    pixels: Vec<u8>,
    /// Optional Living Worlds / multi-palette container fallback.
    #[serde(default)]
    base: Option<RawPaletteBlock>,
}

#[derive(Debug, Deserialize)]
struct RawPaletteBlock {
    #[serde(alias = "palette")]
    colors: Vec<[u8; 3]>,
    #[serde(default)]
    cycles: Vec<RawCycle>,
}

/// Parses CanvasCycle JSON or JSONP text into a `Scene`.
pub fn parse_canvascycle(text: &str) -> Result<Scene> {
    let json_slice = strip_jsonp(text)?;
    let raw: RawCanvasScene = serde_json::from_str(json_slice)?;

    if raw.width == 0 || raw.height == 0 {
        return Err(Error::InvalidScene(format!(
            "CanvasCycle picture is {}x{} pixels large",
            raw.width, raw.height
        )));
    }
    let expected_pixels = (raw.width as usize)
        .checked_mul(raw.height as usize)
        .ok_or_else(|| Error::InvalidScene("CanvasCycle dimensions overflow".into()))?;
    if raw.pixels.len() < expected_pixels {
        return Err(Error::InvalidScene(format!(
            "CanvasCycle pixel buffer truncated: got {}, expected {}",
            raw.pixels.len(),
            expected_pixels
        )));
    }

    let (colors, raw_cycles) = if let Some(colors) = raw.colors {
        (colors, raw.cycles)
    } else if let Some(base) = raw.base {
        (base.colors, base.cycles)
    } else {
        return Err(Error::InvalidScene(
            "CanvasCycle JSON is missing a `colors` (or `base.colors`) palette array".into(),
        ));
    };

    let palette_len = colors.len().clamp(1, 256);
    let mut base_palette = [[0u8; 3]; 256];
    for (i, rgb) in colors.into_iter().take(256).enumerate() {
        base_palette[i] = rgb;
    }

    let mut cycles = Vec::new();
    for (idx, c) in raw_cycles.into_iter().enumerate() {
        if c.rate <= 0.0 || c.low >= c.high {
            continue;
        }
        // CanvasCycle's palette.js divides Deluxe Paint rate by CYCLE_SPEED (280.0).
        let rate = (c.rate / 280.0) as f32;
        let mode = match c.reverse {
            ReverseField::Bool(false) | ReverseField::Int(0) => CycleMode::Forward,
            ReverseField::Bool(true) | ReverseField::Int(2) => CycleMode::Reverse,
            ReverseField::Int(3) => CycleMode::PingPong,
            ReverseField::Int(4) | ReverseField::Int(5) => CycleMode::Sine,
            ReverseField::Int(n) if n < 0 => CycleMode::Reverse,
            ReverseField::Int(_) => CycleMode::Forward,
        };
        cycles.push(ColorCycle {
            name: format!("cycle_{idx}"),
            low: c.low,
            high: c.high,
            rate,
            mode,
        });
    }

    Ok(Scene {
        width: raw.width,
        height: raw.height,
        indices: raw.pixels[..expected_pixels].to_vec(),
        base_palette,
        palette_len,
        config: SceneConfig {
            fps: 30,
            blend: true,
            cycles,
            ..SceneConfig::default()
        },
    })
}

/// Strips optional EffectGames JSONP wrappers like `CanvasCycle.processImage({...});`.
fn strip_jsonp(text: &str) -> Result<&str> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        return Ok(trimmed);
    }
    let start = trimmed.find('{').ok_or_else(|| {
        Error::InvalidScene("CanvasCycle JSON does not contain a JSON object".into())
    })?;
    let end = trimmed.rfind('}').ok_or_else(|| {
        Error::InvalidScene("CanvasCycle JSON has an unclosed JSON object".into())
    })?;
    if end < start {
        return Err(Error::InvalidScene("malformed CanvasCycle JSON".into()));
    }
    Ok(&trimmed[start..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canvascycle_jsonp_and_modes() {
        let jsonp = r#"
        CanvasCycle.processImage({
            "width": 2,
            "height": 2,
            "colors": [[0,0,0], [10,20,30], [100,150,200], [240,250,255]],
            "cycles": [
                { "reverse": 0, "rate": 2800, "low": 1, "high": 2 },
                { "reverse": 2, "rate": 1400, "low": 2, "high": 3 },
                { "reverse": 0, "rate": 0, "low": 0, "high": 3 }
            ],
            "pixels": [0, 1, 2, 3]
        });
        "#;

        let scene = parse_canvascycle(jsonp).unwrap();
        assert_eq!(scene.width, 2);
        assert_eq!(scene.height, 2);
        assert_eq!(scene.indices, vec![0, 1, 2, 3]);
        assert_eq!(scene.palette_len, 4);
        assert_eq!(scene.config.cycles.len(), 2);
        assert_eq!(scene.config.cycles[0].mode, CycleMode::Forward);
        assert!((scene.config.cycles[0].rate - 10.0).abs() < 1e-3);
        assert_eq!(scene.config.cycles[1].mode, CycleMode::Reverse);
        assert!((scene.config.cycles[1].rate - 5.0).abs() < 1e-3);
    }

    #[test]
    fn pictures_without_a_size_are_refused() {
        for (width, height) in [(0, 0), (5, 0), (0, 5)] {
            let json = format!(
                r#"{{"width": {width}, "height": {height}, "colors": [[1, 2, 3]], "pixels": []}}"#
            );
            let error = parse_canvascycle(&json).unwrap_err().to_string();
            assert!(error.contains(&format!("{width}x{height}")), "{error}");
        }
    }
}
