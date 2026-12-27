use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::state::replace_file;

/// How the scene fits onto an output surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScaleMode {
    /// Fill the entire output, cropping excess edges centered.
    #[default]
    Cover,
    /// Fit completely inside the output, preserving aspect ratio.
    Contain,
    /// Largest integer pixel multiple that fits inside the output, centered.
    Integer,
    /// Stretch to match output dimensions exactly.
    Stretch,
}

/// Direction / waveform of a palette color cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CycleMode {
    /// Colors rotate from `low` toward `high` (classic forward flow).
    #[default]
    Forward,
    /// Colors rotate from `high` toward `low`.
    Reverse,
    /// Linear triangle wave oscillating back and forth across `[low..=high]`.
    PingPong,
    /// Smooth sinusoidal wave oscillating across `[low..=high]`.
    Sine,
}

/// A contiguous range of palette indices that animates together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorCycle {
    #[serde(default)]
    pub name: String,
    /// Inclusive start palette index (0..=255).
    pub low: u8,
    /// Inclusive end palette index (0..=255), must be > `low`.
    pub high: u8,
    /// Palette entries shifted per second.
    #[serde(default = "default_rate", serialize_with = "shortest")]
    pub rate: f32,
    #[serde(default)]
    pub mode: CycleMode,
}

impl ColorCycle {
    pub fn validate(&self) -> Result<()> {
        if self.low >= self.high {
            return Err(Error::InvalidScene(format!(
                "cycle '{}' has invalid range {}..={} (low must be < high)",
                self.name, self.low, self.high
            )));
        }
        if !self.rate.is_finite() || self.rate < 0.0 {
            return Err(Error::InvalidScene(format!(
                "cycle '{}' has invalid rate {}",
                self.name, self.rate
            )));
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        (self.high - self.low) as usize + 1
    }

    pub fn contains(&self, idx: u8) -> bool {
        idx >= self.low && idx <= self.high
    }
}

/// Sidecar configuration stored in `<scene>.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    /// Target frame cadence in Hz (used when `blend = true`, or upper bound in stepped mode).
    #[serde(default = "default_fps")]
    pub fps: u32,
    /// Smoothly interpolate adjacent palette colors for fractional cycle offsets.
    #[serde(default = "default_true")]
    pub blend: bool,
    #[serde(default)]
    pub scale: ScaleMode,
    /// Pre-scale wl_shm buffer by an integer factor for crisp pixel edges.
    #[serde(default = "default_true")]
    pub crisp: bool,
    /// Background RGB color for letterboxed modes (`contain` / `integer`).
    #[serde(default)]
    pub background: [u8; 3],
    #[serde(default)]
    pub cycles: Vec<ColorCycle>,
}

impl Default for SceneConfig {
    fn default() -> Self {
        Self {
            version: default_version(),
            fps: default_fps(),
            blend: true,
            scale: ScaleMode::Cover,
            crisp: true,
            background: [0, 0, 0],
            cycles: Vec::new(),
        }
    }
}

impl SceneConfig {
    pub fn from_toml_str(s: &str) -> Result<Self> {
        let mut cfg: Self = toml::from_str(s)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path).map_err(|e| Error::File(path.into(), e))?;
        Self::from_toml_str(&text)
    }

    pub fn validate(&mut self) -> Result<()> {
        if self.fps == 0 {
            self.fps = 1;
        } else if self.fps > 240 {
            self.fps = 240;
        }
        for c in &self.cycles {
            c.validate()?;
        }
        Ok(())
    }
}

/// Settings from the command line. They win over the config file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Overrides {
    pub scale: Option<ScaleMode>,
    pub crisp: Option<bool>,
    pub fps: Option<u32>,
    pub blend: Option<bool>,
}

impl Overrides {
    pub fn apply(&self, config: &mut SceneConfig) {
        if let Some(scale) = self.scale {
            config.scale = scale;
        }
        if let Some(crisp) = self.crisp {
            config.crisp = crisp;
        }
        if let Some(fps) = self.fps {
            config.fps = fps.clamp(1, 240);
        }
        if let Some(blend) = self.blend {
            config.blend = blend;
        }
    }
}

/// Writes 3.2 as 3.2. Turned into 64 bits directly, it becomes 3.200000047683716.
fn shortest<S: serde::Serializer>(rate: &f32, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_f64(rate.to_string().parse().unwrap_or(f64::from(*rate)))
}

fn default_version() -> u32 {
    1
}
fn default_fps() -> u32 {
    24
}
fn default_rate() -> f32 {
    6.0
}
fn default_true() -> bool {
    true
}

/// Complete indexed color-cycling scene loaded into memory.
#[derive(Debug, Clone)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    /// 8-bit palette index per pixel, row-major (`width * height` bytes).
    pub indices: Vec<u8>,
    /// Base RGB palette loaded from the PNG `PLTE` chunk.
    pub base_palette: [[u8; 3]; 256],
    /// Number of valid entries in `base_palette` (1..=256).
    pub palette_len: usize,
    pub config: SceneConfig,
}

impl Scene {
    /// Returns the default sidecar TOML path next to a PNG file (`foo.png` -> `foo.toml`).
    pub fn sidecar_path_for(png_path: &Path) -> PathBuf {
        png_path.with_extension("toml")
    }

    /// Auto-detects format by magic bytes / extension and loads a scene:
    /// - 8-bit indexed PNG (`\x89PNG`) + optional `.toml` sidecar
    /// - Deluxe Paint IFF/ILBM or IFF/PBM (`FORM`, `.lbm` / `.bbm` / `.iff`)
    /// - CanvasCycle JSON or JSONP (`.json` / `.lbm.json`)
    pub fn load(path: &Path, config_path: Option<&Path>) -> Result<Self> {
        let mut header = [0u8; 16];
        let read_len = {
            let mut f = File::open(path).map_err(|e| Error::File(path.into(), e))?;
            f.read(&mut header)?
        };
        let head = &header[..read_len];

        let mut scene = if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            Self::load_png(path, config_path)?
        } else if head.starts_with(b"FORM") {
            crate::formats::load_ilbm(path)?
        } else {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let trimmed_start = head
                .iter()
                .copied()
                .find(|b| !b.is_ascii_whitespace())
                .unwrap_or(0);
            if ext == "json" || ext == "js" || trimmed_start == b'{' || head.starts_with(b"CanvasCycle") {
                crate::formats::load_canvascycle(path)?
            } else {
                // Fallback to PNG decoder so error message is clear.
                Self::load_png(path, config_path)?
            }
        };

        // For non-PNG retro formats, allow an optional sidecar TOML to override fps/scale/crisp/cycles.
        if !head.starts_with(b"\x89PNG\r\n\x1a\n") {
            if let Some(cfg_path) = config_path {
                scene.config = SceneConfig::load(cfg_path)?;
            } else {
                let sidecar = Self::sidecar_path_for(path);
                if sidecar.exists() {
                    scene.config = SceneConfig::load(&sidecar)?;
                }
            }
        }

        Ok(scene)
    }

    /// Loads an indexed PNG and its sidecar TOML config.
    /// If `config_path` is `None`, automatically looks for `<stem>.toml` beside `png_path`.
    pub fn load_png(png_path: &Path, config_path: Option<&Path>) -> Result<Self> {
        let file = File::open(png_path)?;
        let mut decoder = png::Decoder::new(BufReader::new(file));
        // Keep indexed palette untouched so we read raw palette indices.
        decoder.set_transformations(png::Transformations::IDENTITY);
        let mut reader = decoder.read_info()?;

        let info = reader.info();
        if info.color_type != png::ColorType::Indexed {
            return Err(Error::InvalidScene(format!(
                "{} is {:?}, expected 8-bit Indexed (PLTE) PNG",
                png_path.display(),
                info.color_type
            )));
        }

        let plte = info.palette.as_ref().ok_or_else(|| {
            Error::InvalidScene(format!("{} is missing a PLTE chunk", png_path.display()))
        })?;
        if plte.len() < 3 || plte.len() % 3 != 0 {
            return Err(Error::InvalidScene(format!(
                "{} has invalid PLTE length {}",
                png_path.display(),
                plte.len()
            )));
        }

        let palette_len = (plte.len() / 3).min(256);
        let mut base_palette = [[0u8; 3]; 256];
        for (i, chunk) in plte.chunks_exact(3).take(256).enumerate() {
            base_palette[i] = [chunk[0], chunk[1], chunk[2]];
        }

        let width = info.width;
        let height = info.height;
        let bit_depth = info.bit_depth;

        let mut raw = vec![0u8; reader.output_buffer_size()];
        let out_info = reader.next_frame(&mut raw)?;
        let raw = &raw[..out_info.buffer_size()];

        let indices = unpack_indexed_pixels(raw, width, height, bit_depth)?;

        let cfg_path = config_path
            .map(PathBuf::from)
            .unwrap_or_else(|| Self::sidecar_path_for(png_path));

        let config = if cfg_path.exists() {
            SceneConfig::load(&cfg_path)?
        } else if config_path.is_some() {
            return Err(Error::InvalidScene(format!(
                "config file not found: {}",
                cfg_path.display()
            )));
        } else {
            SceneConfig::default()
        };

        Ok(Self {
            width,
            height,
            indices,
            base_palette,
            palette_len,
            config,
        })
    }

    /// Cycles that no pixel uses, so they don't move anything.
    pub fn unused_cycles(&self) -> Vec<&ColorCycle> {
        let mut used = [false; 256];
        for &index in &self.indices {
            used[index as usize] = true;
        }
        self.config
            .cycles
            .iter()
            .filter(|c| !used[c.low as usize..=c.high as usize].contains(&true))
            .collect()
    }

    /// Saves the scene as an 8-bit indexed PNG and sidecar TOML file.
    pub fn save(&self, png_path: &Path, config_path: &Path) -> Result<()> {
        if let Some(parent) = png_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        if let Some(parent) = config_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let mut picture = Vec::new();
        let mut encoder = png::Encoder::new(&mut picture, self.width, self.height);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Best);

        let pal_count = self.palette_len.clamp(1, 256);
        let mut plte = Vec::with_capacity(pal_count * 3);
        for rgb in &self.base_palette[..pal_count] {
            plte.extend_from_slice(rgb);
        }
        encoder.set_palette(plte);

        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.indices)?;
        writer.finish()?;

        let toml_str = toml::to_string_pretty(&self.config)?;
        replace_file(png_path, &picture)?;
        replace_file(config_path, toml_str.as_bytes())
    }
}

fn unpack_indexed_pixels(
    raw: &[u8],
    width: u32,
    height: u32,
    bit_depth: png::BitDepth,
) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let total = w.checked_mul(h).ok_or_else(|| {
        Error::InvalidScene(format!("image dimensions overflow: {width}x{height}"))
    })?;

    match bit_depth {
        png::BitDepth::Eight => {
            if raw.len() < total {
                return Err(Error::InvalidScene("truncated 8-bit PNG frame".into()));
            }
            Ok(raw[..total].to_vec())
        }
        png::BitDepth::Four => {
            let row_bytes = (w + 1) / 2;
            let mut out = Vec::with_capacity(total);
            for y in 0..h {
                let row = &raw[y * row_bytes..(y + 1) * row_bytes];
                for x in 0..w {
                    let b = row[x / 2];
                    let idx = if x % 2 == 0 { b >> 4 } else { b & 0x0F };
                    out.push(idx);
                }
            }
            Ok(out)
        }
        png::BitDepth::Two => {
            let row_bytes = (w + 3) / 4;
            let mut out = Vec::with_capacity(total);
            for y in 0..h {
                let row = &raw[y * row_bytes..(y + 1) * row_bytes];
                for x in 0..w {
                    let b = row[x / 4];
                    let shift = 6 - (x % 4) * 2;
                    out.push((b >> shift) & 0x03);
                }
            }
            Ok(out)
        }
        png::BitDepth::One => {
            let row_bytes = (w + 7) / 8;
            let mut out = Vec::with_capacity(total);
            for y in 0..h {
                let row = &raw[y * row_bytes..(y + 1) * row_bytes];
                for x in 0..w {
                    let b = row[x / 8];
                    let shift = 7 - (x % 8);
                    out.push((b >> shift) & 0x01);
                }
            }
            Ok(out)
        }
        other => Err(Error::InvalidScene(format!(
            "unsupported indexed PNG bit depth: {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_win_over_the_config() {
        let overrides = Overrides {
            fps: Some(5),
            crisp: Some(false),
            ..Overrides::default()
        };
        let mut config = SceneConfig::from_toml_str("fps = 24\nscale = \"contain\"").unwrap();
        overrides.apply(&mut config);

        assert_eq!(config.fps, 5);
        assert!(!config.crisp);
        // What the command line didn't set still comes from the file.
        assert_eq!(config.scale, ScaleMode::Contain);
        assert!(config.blend);
    }

    #[test]
    fn a_misspelled_setting_is_an_error() {
        for text in ["crips = true", "[[cycles]]\nlow = 1\nhigh = 2\nrtae = 3"] {
            assert!(SceneConfig::from_toml_str(text).is_err());
        }
    }

    #[test]
    fn roundtrip_indexed_png_and_toml() {
        let mut base_palette = [[0u8; 3]; 256];
        base_palette[0] = [10, 20, 30];
        base_palette[1] = [100, 150, 200];
        base_palette[2] = [255, 250, 240];

        let scene = Scene {
            width: 4,
            height: 2,
            indices: vec![0, 1, 2, 1, 2, 0, 1, 2],
            base_palette,
            palette_len: 3,
            config: SceneConfig {
                fps: 30,
                blend: true,
                cycles: vec![ColorCycle {
                    name: "test".into(),
                    low: 1,
                    high: 2,
                    rate: 3.2,
                    mode: CycleMode::Forward,
                }],
                ..SceneConfig::default()
            },
        };

        let dir = std::env::temp_dir().join("cyclorama_test_roundtrip");
        let _ = fs::create_dir_all(&dir);
        let png_path = dir.join("test.png");
        let toml_path = dir.join("test.toml");

        scene.save(&png_path, &toml_path).unwrap();
        let loaded = Scene::load(&png_path, None).unwrap();

        assert_eq!(loaded.width, 4);
        assert_eq!(loaded.height, 2);
        assert_eq!(loaded.indices, scene.indices);
        assert_eq!(loaded.palette_len, 3);
        assert_eq!(loaded.base_palette[0], [10, 20, 30]);
        assert_eq!(loaded.base_palette[2], [255, 250, 240]);
        assert_eq!(loaded.config.fps, 30);
        assert_eq!(loaded.config.cycles.len(), 1);
        assert_eq!(loaded.config.cycles[0].low, 1);
        assert_eq!(loaded.config.cycles[0].rate, 3.2);
        assert!(fs::read_to_string(&toml_path).unwrap().contains("rate = 3.2\n"));

        let _ = fs::remove_dir_all(&dir);
    }
}
