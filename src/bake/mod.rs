pub mod grid;
pub mod patterns;
pub mod quantize;
pub mod zones;

use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

use image::codecs::gif::{GifEncoder, Repeat};
use image::imageops::FilterType;
use image::{Delay, DynamicImage, Frame, ImageDecoder, ImageReader, RgbImage, RgbaImage};
use serde::{Deserialize, Serialize};

use crate::cycle::PaletteStepper;
use crate::error::{Error, Result};
use crate::render::DirtyRenderer;
use crate::scene::{ColorCycle, CycleMode, ScaleMode, Scene, SceneConfig};

use self::patterns::{evaluate_phase, FlowPattern};
use self::quantize::{
    bayer4_unit, build_palette, posterize_rgb, quantize_image_dithered, DitherMode,
};
use self::zones::{build_cyclic_ramp, rgb_to_hsl_luma, ColorFilter, PaletteSource, ShapeSpec};

/// Declarative LLM/human recipe describing how to convert a static wallpaper into animated pixel art.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    #[serde(default)]
    pub output: OutputSpec,
    #[serde(default)]
    pub zones: Vec<ZoneSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSpec {
    #[serde(default = "default_width")]
    pub width: u32,
    pub height: Option<u32>,
    #[serde(default)]
    pub dither: DitherMode,
    /// Strength of ordered dithering (default: 8.0).
    #[serde(default = "default_dither_strength")]
    pub dither_strength: f32,
    /// Most palette slots the static background may take (default: 256, all that the zones leave).
    #[serde(default = "default_static_colors")]
    pub static_colors: usize,
    /// Optional color bit-depth reduction (e.g. 5 or 6 bits per channel) for a retro feel.
    pub posterize_bits: Option<u8>,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_true")]
    pub blend: bool,
    #[serde(default)]
    pub scale: ScaleMode,
    #[serde(default = "default_true")]
    pub crisp: bool,
}

impl Default for OutputSpec {
    fn default() -> Self {
        Self {
            width: default_width(),
            height: None,
            dither: DitherMode::default(),
            dither_strength: default_dither_strength(),
            static_colors: default_static_colors(),
            posterize_bits: None,
            fps: default_fps(),
            blend: true,
            scale: ScaleMode::Cover,
            crisp: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneSpec {
    pub name: String,
    pub shape: ShapeSpec,
    #[serde(default)]
    pub filter: Option<ColorFilter>,
    /// Normalized edge feathering width. Edges only dissolve with dithering, and are sharp without it.
    #[serde(default = "default_feather")]
    pub feather: f32,
    #[serde(default)]
    pub pattern: FlowPattern,
    /// Angle in degrees for `pattern = "diagonal"` (default 45).
    #[serde(default = "default_angle")]
    pub angle_deg: f32,
    /// Spatial wavelength in output pixels per full color cycle.
    #[serde(default = "default_wavelength")]
    pub wavelength: f32,
    /// Organic FBM noise distortion (`0.0` = clean stripes, `0.35` = natural water/fire).
    #[serde(default = "default_turbulence")]
    pub turbulence: f32,
    /// How strongly original image luminance biases the cycle phase (`0.0..1.0`).
    #[serde(default = "default_luma_influence")]
    pub luma_influence: f32,
    /// Contrast width of auto-sampled cyclic ramps (`0.1` = whisper-subtle mist, `0.85` = vivid water/fire).
    #[serde(default = "default_contrast")]
    pub contrast: f32,
    /// Number of palette slots allocated to this zone (`2..=64`).
    #[serde(default = "default_zone_colors")]
    pub colors: usize,
    #[serde(default)]
    pub palette: PaletteSource,
    /// Cycle speed in palette entries per second.
    #[serde(default = "default_rate")]
    pub rate: f32,
    #[serde(default)]
    pub mode: CycleMode,
}

fn default_width() -> u32 {
    640
}
fn default_dither_strength() -> f32 {
    8.0
}
fn default_static_colors() -> usize {
    256
}
fn default_fps() -> u32 {
    20
}
fn default_true() -> bool {
    true
}
fn default_feather() -> f32 {
    0.015
}
fn default_angle() -> f32 {
    45.0
}
fn default_wavelength() -> f32 {
    18.0
}
fn default_turbulence() -> f32 {
    0.35
}
fn default_luma_influence() -> f32 {
    0.45
}
fn default_contrast() -> f32 {
    0.55
}
fn default_zone_colors() -> usize {
    16
}
fn default_rate() -> f32 {
    8.0
}

/// Opens a picture the right way up. The content decides the format, as downloads often have the
/// wrong extension.
pub fn open_picture(path: &Path) -> Result<RgbImage> {
    let mut decoder = ImageReader::open(path)
        .map_err(|e| Error::File(path.into(), e))?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);
    Ok(picture.into_rgb8())
}

/// Converts a source wallpaper image + `recipe.toml` into an indexed 8-bit `Scene`.
pub fn bake_scene(image_path: &Path, recipe_path: &Path) -> Result<Scene> {
    let recipe_text =
        fs::read_to_string(recipe_path).map_err(|e| Error::File(recipe_path.into(), e))?;
    let recipe: Recipe = toml::from_str(&recipe_text)?;
    bake_scene_from_recipe(image_path, &recipe)
}

pub fn bake_scene_from_recipe(image_path: &Path, recipe: &Recipe) -> Result<Scene> {
    let src = open_picture(image_path)?;
    let (src_w, src_h) = src.dimensions();

    let out_w = recipe.output.width.clamp(32, 1920);
    let same_shape = (f64::from(src_h) * (f64::from(out_w) / f64::from(src_w.max(1)))).round() as u32;
    let out_h = recipe.output.height.unwrap_or(same_shape).clamp(32, 1200);

    let mut resized = image::imageops::resize(&src, out_w, out_h, FilterType::CatmullRom);
    if let Some(bits) = recipe.output.posterize_bits {
        for px in resized.pixels_mut() {
            px.0 = posterize_rgb(px.0, bits);
        }
    }

    // Validate total palette budget (must fit within 256 PLTE entries).
    let zone_slots_total: usize = recipe.zones.iter().map(|z| z.colors.clamp(2, 64)).sum();
    if zone_slots_total > 240 {
        return Err(Error::InvalidScene(format!(
            "zones request {zone_slots_total} palette slots (max 240 so static background has room)"
        )));
    }
    let static_budget = recipe
        .output
        .static_colors
        .min(256 - zone_slots_total)
        .max(16);

    // Zone edges and ramps dither with their own pattern, unless the recipe turns dithering off.
    let zone_dither = |x, y| match recipe.output.dither {
        DitherMode::None => 0.5,
        _ => bayer4_unit(x, y),
    };

    // Pre-assign each pixel either to static background or the highest-priority matching zone.
    let total_px = (out_w * out_h) as usize;
    let mut zone_owner: Vec<Option<usize>> = vec![None; total_px];
    let mut zone_samples: Vec<Vec<[u8; 3]>> = vec![Vec::new(); recipe.zones.len()];

    for y in 0..out_h {
        let ny = (y as f32 + 0.5) / out_h as f32;
        for x in 0..out_w {
            let nx = (x as f32 + 0.5) / out_w as f32;
            let rgb = resized.get_pixel(x, y).0;
            let dither_cut = zone_dither(x, y);
            let pos = (y * out_w + x) as usize;

            // Later zones override earlier ones when overlapping.
            for (zi, zone) in recipe.zones.iter().enumerate() {
                let mut cov = zone.shape.coverage(nx, ny, zone.feather);
                if cov <= 0.0 {
                    continue;
                }
                if let Some(filter) = &zone.filter {
                    cov *= filter.match_weight(rgb);
                }
                if cov <= dither_cut {
                    continue;
                }
                zone_owner[pos] = Some(zi);
            }

            if let Some(zi) = zone_owner[pos] {
                zone_samples[zi].push(rgb);
            }
        }
    }

    // Quantize static background pixels (or whole image if all pixels fell into zones).
    let mut static_samples: Vec<[u8; 3]> = Vec::with_capacity(total_px);
    for (pos, px) in resized.pixels().enumerate() {
        if zone_owner[pos].is_none() {
            static_samples.push(px.0);
        }
    }
    if static_samples.is_empty() {
        static_samples.extend(resized.pixels().map(|p| p.0));
    }

    let static_palette = build_palette(&static_samples, static_budget);
    let mut indices = quantize_image_dithered(
        &resized,
        &static_palette,
        recipe.output.dither,
        recipe.output.dither_strength,
    );

    let mut base_palette = [[0u8; 3]; 256];
    for (i, &rgb) in static_palette.iter().enumerate() {
        base_palette[i] = rgb;
    }

    let mut next_slot = static_palette.len();
    let mut cycles = Vec::with_capacity(recipe.zones.len());

    for (zi, zone) in recipe.zones.iter().enumerate() {
        let count = zone.colors.clamp(2, 64);
        if next_slot + count > 256 {
            return Err(Error::InvalidScene(format!(
                "palette overflow at zone '{}' (exceeds 256 entries)",
                zone.name
            )));
        }

        let ramp = build_cyclic_ramp(&zone_samples[zi], count, &zone.palette, zone.contrast)?;
        for (offset, &rgb) in ramp.iter().enumerate() {
            base_palette[next_slot + offset] = rgb;
        }

        let low = next_slot as u8;
        let high = (next_slot + count - 1) as u8;
        let (cx, cy) = zone.shape.center();
        let center_px_x = cx * out_w as f32;
        let center_px_y = cy * out_h as f32;

        for y in 0..out_h {
            for x in 0..out_w {
                let pos = (y * out_w + x) as usize;
                if zone_owner[pos] != Some(zi) {
                    continue;
                }
                let rgb = resized.get_pixel(x, y).0;
                let (_, _, luma) = rgb_to_hsl_luma(rgb);
                let phase = evaluate_phase(
                    zone.pattern,
                    zone.angle_deg,
                    x,
                    y,
                    center_px_x,
                    center_px_y,
                    zone.wavelength,
                    zone.turbulence,
                    luma,
                    zone.luma_influence,
                );
                let dither = (zone_dither(x, y) - 0.5) * 0.75;
                let slot_offset = ((phase * count as f32 + dither).rem_euclid(count as f32).floor()
                    as usize)
                    .min(count - 1);
                indices[pos] = low + slot_offset as u8;
            }
        }

        cycles.push(ColorCycle {
            name: zone.name.clone(),
            low,
            high,
            rate: zone.rate,
            mode: zone.mode,
        });
        next_slot += count;
    }

    let config = SceneConfig {
        version: 1,
        fps: recipe.output.fps.clamp(1, 240),
        blend: recipe.output.blend,
        scale: recipe.output.scale,
        crisp: recipe.output.crisp,
        background: [0, 0, 0],
        cycles,
    };

    Ok(Scene {
        width: out_w,
        height: out_h,
        indices,
        base_palette,
        palette_len: next_slot.clamp(1, 256),
        config,
    })
}

/// Renders an animated preview GIF of a `Scene` so users can inspect baked wallpapers quickly.
pub fn export_preview_gif(scene: &Scene, gif_path: &Path, duration_secs: f32) -> Result<()> {
    if let Some(parent) = gif_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let fps = scene.config.fps.clamp(4, 24);
    let total_frames = ((duration_secs.max(0.5) * fps as f32).round() as usize).clamp(4, 180);
    let frame_ms = (1000.0 / fps as f32).round() as u32;

    let file = File::create(gif_path)?;
    let mut encoder = GifEncoder::new_with_speed(BufWriter::new(file), 10);
    encoder.set_repeat(Repeat::Infinite)?;

    let mut stepper = PaletteStepper::from_scene(scene);
    let renderer = DirtyRenderer::new(scene, 1);
    let mut rgba = vec![0u8; (scene.width * scene.height * 4) as usize];

    for i in 0..total_frames {
        let t = i as f64 / fps as f64;
        stepper.step(t);
        renderer.render_full_rgba(&scene.indices, &stepper.lut_rgb, &mut rgba);
        let img = RgbaImage::from_raw(scene.width, scene.height, rgba.clone())
            .ok_or_else(|| Error::InvalidScene("failed to build RGBA preview frame".into()))?;
        let frame = Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(frame_ms, 1));
        encoder.encode_frame(frame)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn bake_and_grid_work_end_to_end() {
        let dir = std::env::temp_dir().join("cyclorama_test_bake");
        let _ = fs::create_dir_all(&dir);
        let src_path = dir.join("input.png");
        let grid_path = dir.join("input_grid.png");
        let recipe_path = dir.join("recipe.toml");
        let gif_path = dir.join("preview.gif");

        // Synthetic 160x90 gradient image with a bright blue waterfall strip in the center.
        let mut img = RgbImage::new(160, 90);
        for y in 0..90 {
            for x in 0..160 {
                let rgb = if (65..95).contains(&x) && y > 20 {
                    Rgb([90, 170, 240])
                } else {
                    Rgb([(x as u8).saturating_mul(1), (y as u8).saturating_mul(2), 40])
                };
                img.put_pixel(x, y, rgb);
            }
        }
        img.save(&src_path).unwrap();

        grid::write_grid_overlay(&src_path, &grid_path).unwrap();
        assert!(grid_path.exists());

        let recipe = r##"
[output]
width = 80
dither = "bayer4"
static_colors = 64
fps = 12
blend = true

[[zones]]
name = "waterfall"
shape = { type = "rect", x = 0.38, y = 0.20, w = 0.24, h = 0.80 }
filter = { min_luma = 0.45, hue_range = [180, 240] }
feather = 0.02
pattern = "flow_down"
wavelength = 12.0
turbulence = 0.3
colors = 12
palette = "sample"
rate = 8.0
mode = "forward"
"##;
        fs::write(&recipe_path, recipe).unwrap();

        let scene = bake_scene(&src_path, &recipe_path).unwrap();
        assert_eq!(scene.width, 80);
        assert_eq!(scene.height, 45);
        assert_eq!(scene.config.cycles.len(), 1);

        let renderer = DirtyRenderer::new(&scene, 1);
        assert!(renderer.animated_pixel_count() > 50);

        export_preview_gif(&scene, &gif_path, 0.5).unwrap();
        assert!(gif_path.metadata().unwrap().len() > 100);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn misspelled_recipe_fields_are_errors() {
        let zone = |extra: &str| {
            format!("[[zones]]\nname = \"z\"\nshape = {{ type = \"full\" }}\n{extra}")
        };
        assert!(toml::from_str::<Recipe>(&zone("rate = 3.0")).is_ok());
        for (recipe, name) in [
            (zone("raet = 3.0"), "raet"),
            (zone("filter = { min_lume = 0.5 }"), "min_lume"),
            ("[output]\nwidht = 320".into(), "widht"),
            (
                "[[zones]]\nname = \"z\"\nshape = { type = \"rect\", x = 0, y = 0, w = 1, h = 1, r = 2 }".into(),
                "`r`",
            ),
        ] {
            let message = toml::from_str::<Recipe>(&recipe).unwrap_err().to_string();
            assert!(message.contains(name), "{message}");
        }
    }

    #[test]
    fn no_dithering_means_none_in_the_zones_too() {
        let dir = std::env::temp_dir().join("cyclorama_test_dither");
        let _ = fs::create_dir_all(&dir);
        let src_path = dir.join("input.png");
        RgbImage::from_pixel(64, 64, Rgb([90, 170, 240])).save(&src_path).unwrap();

        // Straight stripes across the picture, so without dithering every row has a single color.
        let bake = |dither: &str| {
            let recipe: Recipe = toml::from_str(&format!(
                r#"
[output]
width = 64
dither = "{dither}"
[[zones]]
name = "sea"
shape = {{ type = "rect", x = -1.0, y = 0.3, w = 3.0, h = 0.4 }}
feather = 0.1
pattern = "flow_down"
turbulence = 0.0
"#
            ))
            .unwrap();
            bake_scene_from_recipe(&src_path, &recipe).unwrap()
        };
        let flat_rows = |scene: &Scene| {
            scene
                .indices
                .chunks(scene.width as usize)
                .filter(|row| row.iter().all(|i| *i == row[0]))
                .count()
        };
        let plain = bake("none");
        assert_eq!(flat_rows(&plain), 64);
        assert!(plain.unused_cycles().is_empty());
        assert!(flat_rows(&bake("bayer4")) < 60);

        // New wallpapers have none, with and without an `[output]`.
        for recipe in ["", "[output]\nwidth = 64"] {
            let recipe: Recipe = toml::from_str(recipe).unwrap();
            assert_eq!(recipe.output.dither, DitherMode::None);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zones_that_match_nothing_are_found() {
        let dir = std::env::temp_dir().join("cyclorama_test_unused");
        let _ = fs::create_dir_all(&dir);
        let src_path = dir.join("input.png");
        RgbImage::from_pixel(64, 64, Rgb([90, 170, 240])).save(&src_path).unwrap();

        // The second zone is in pixels instead of 0.0 to 1.0.
        let recipe: Recipe = toml::from_str(
            r#"
[[zones]]
name = "sea"
shape = { type = "rect", x = 0.0, y = 0.0, w = 1.0, h = 0.5 }
[[zones]]
name = "sky"
shape = { type = "rect", x = 20, y = 20, w = 30, h = 30 }
"#,
        )
        .unwrap();
        let scene = bake_scene_from_recipe(&src_path, &recipe).unwrap();
        let unused: Vec<_> = scene.unused_cycles().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(unused, ["sky"]);

        let _ = fs::remove_dir_all(&dir);
    }
}
