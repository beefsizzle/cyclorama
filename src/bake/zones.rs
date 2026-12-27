use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Normalized `0.0..1.0` geometric region describing where a color cycle applies.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum ShapeSpec {
    Full,
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
    },
    Polygon {
        points: Vec<[f32; 2]>,
    },
}

/// Optional color/luminance mask so loose LLM shapes snap tightly to real image features.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorFilter {
    pub min_luma: Option<f32>,
    pub max_luma: Option<f32>,
    pub min_sat: Option<f32>,
    pub max_sat: Option<f32>,
    /// Inclusive `[start_deg, end_deg]` in `0..360`. Supports wrap-around (e.g. `[340, 30]`).
    pub hue_range: Option<[f32; 2]>,
}

/// Source of colors for a zone's seamless cyclic palette ramp.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PaletteSource {
    /// `"sample"` extracts a seamless cyclic ramp directly from the zone's image pixels.
    Keyword(String),
    /// Explicit list of `#RRGGBB` hex colors interpolated into a seamless cyclic ramp.
    Explicit(Vec<String>),
}

impl Default for PaletteSource {
    fn default() -> Self {
        PaletteSource::Keyword("sample".into())
    }
}

impl ShapeSpec {
    /// Approximate center `(cx, cy)` in normalized `0.0..1.0` coordinates (used by radial patterns).
    pub fn center(&self) -> (f32, f32) {
        match self {
            ShapeSpec::Full => (0.5, 0.5),
            ShapeSpec::Rect { x, y, w, h } => (x + w * 0.5, y + h * 0.5),
            ShapeSpec::Ellipse { cx, cy, .. } => (*cx, *cy),
            ShapeSpec::Polygon { points } => {
                if points.is_empty() {
                    return (0.5, 0.5);
                }
                let (mut sx, mut sy) = (0.0f32, 0.0f32);
                for p in points {
                    sx += p[0];
                    sy += p[1];
                }
                let n = points.len() as f32;
                (sx / n, sy / n)
            }
        }
    }

    /// Coverage in `[0.0, 1.0]` at normalized coordinate `(nx, ny)` with edge feather width `feather`.
    pub fn coverage(&self, nx: f32, ny: f32, feather: f32) -> f32 {
        let sd = self.signed_distance(nx, ny);
        if feather <= 1e-5 {
            if sd <= 0.0 { 1.0 } else { 0.0 }
        } else {
            ((feather - sd) / (2.0 * feather)).clamp(0.0, 1.0)
        }
    }

    /// Negative inside the shape, positive outside, in normalized coordinate units.
    fn signed_distance(&self, nx: f32, ny: f32) -> f32 {
        match self {
            ShapeSpec::Full => -1.0,
            ShapeSpec::Rect { x, y, w, h } => {
                let cx = x + w * 0.5;
                let cy = y + h * 0.5;
                let dx = (nx - cx).abs() - w * 0.5;
                let dy = (ny - cy).abs() - h * 0.5;
                let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                let inside = dx.max(dy).min(0.0);
                outside + inside
            }
            ShapeSpec::Ellipse { cx, cy, rx, ry } => {
                let rx = rx.max(1e-4);
                let ry = ry.max(1e-4);
                let dx = (nx - cx) / rx;
                let dy = (ny - cy) / ry;
                let norm = (dx * dx + dy * dy).sqrt();
                (norm - 1.0) * rx.min(ry)
            }
            ShapeSpec::Polygon { points } => {
                if points.len() < 3 {
                    return 1.0;
                }
                let inside = point_in_polygon(nx, ny, points);
                let mut min_d2 = f32::MAX;
                let n = points.len();
                for i in 0..n {
                    let a = points[i];
                    let b = points[(i + 1) % n];
                    let d2 = dist_sq_point_segment(nx, ny, a[0], a[1], b[0], b[1]);
                    if d2 < min_d2 {
                        min_d2 = d2;
                    }
                }
                let d = min_d2.sqrt();
                if inside { -d } else { d }
            }
        }
    }
}

fn point_in_polygon(x: f32, y: f32, pts: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let n = pts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (pts[i][0], pts[i][1]);
        let (xj, yj) = (pts[j][0], pts[j][1]);
        let intersects = ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist_sq_point_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let abx = bx - ax;
    let aby = by - ay;
    let len2 = abx * abx + aby * aby;
    if len2 < 1e-12 {
        return (px - ax).powi(2) + (py - ay).powi(2);
    }
    let t = (((px - ax) * abx + (py - ay) * aby) / len2).clamp(0.0, 1.0);
    let cx = ax + abx * t;
    let cy = ay + aby * t;
    (px - cx).powi(2) + (py - cy).powi(2)
}

/// Converts sRGB `[0..255]` to `(hue_degrees 0..360, saturation 0..1, perceived_luma 0..1)`.
pub fn rgb_to_hsl_luma(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let l = 0.5 * (max + min);
    let sat = if delta < 1e-5 {
        0.0
    } else {
        delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5)
    };

    let hue = if delta < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };

    (hue.rem_euclid(360.0), sat.clamp(0.0, 1.0), luma.clamp(0.0, 1.0))
}

impl ColorFilter {
    /// Returns a soft `[0.0, 1.0]` match weight so filter boundaries dissolve smoothly via dithering.
    pub fn match_weight(&self, rgb: [u8; 3]) -> f32 {
        let (h, s, luma) = rgb_to_hsl_luma(rgb);
        let mut w = 1.0f32;
        let margin = 0.08f32;

        if let Some(min_l) = self.min_luma {
            w = w.min(((luma - (min_l - margin)) / margin).clamp(0.0, 1.0));
        }
        if let Some(max_l) = self.max_luma {
            w = w.min((((max_l + margin) - luma) / margin).clamp(0.0, 1.0));
        }
        if let Some(min_s) = self.min_sat {
            w = w.min(((s - (min_s - margin)) / margin).clamp(0.0, 1.0));
        }
        if let Some(max_s) = self.max_sat {
            w = w.min((((max_s + margin) - s) / margin).clamp(0.0, 1.0));
        }
        // A whole turn, such as [0, 360], leaves no hue out.
        if let Some([h0, h1]) = self.hue_range.filter(|[h0, h1]| (h1 - h0).abs() < 360.0) {
            let h0 = h0.rem_euclid(360.0);
            let h1 = h1.rem_euclid(360.0);
            let in_range = if h0 <= h1 {
                h >= h0 && h <= h1
            } else {
                h >= h0 || h <= h1
            };
            if !in_range {
                let d0 = hue_distance(h, h0);
                let d1 = hue_distance(h, h1);
                let dist = d0.min(d1);
                w = w.min((1.0 - dist / 18.0).clamp(0.0, 1.0));
            }
        }
        w
    }

    pub fn matches(&self, rgb: [u8; 3]) -> bool {
        self.match_weight(rgb) > 0.5
    }
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    if d > 180.0 { 360.0 - d } else { d }
}

/// Builds a seamlessly wrapping `count`-color cyclic ramp from either explicit hex stops or sampled zone pixels.
/// `contrast` in `0.05..=1.0` controls how wide the sampled luminance excursion is (lower = subtler/peaceful).
pub fn build_cyclic_ramp(
    zone_pixels: &[[u8; 3]],
    count: usize,
    source: &PaletteSource,
    contrast: f32,
) -> Result<Vec<[u8; 3]>> {
    let count = count.clamp(2, 64);

    let anchors: Vec<[u8; 3]> = match source {
        PaletteSource::Explicit(hex_list) => {
            if hex_list.len() < 2 {
                return Err(Error::InvalidScene(
                    "explicit zone palette must contain at least 2 hex colors".into(),
                ));
            }
            hex_list
                .iter()
                .map(|s| parse_hex_rgb(s))
                .collect::<Result<Vec<_>>>()?
        }
        PaletteSource::Keyword(kw) => {
            if kw != "sample" {
                return Err(Error::InvalidScene(format!(
                    "unknown palette keyword '{kw}' (expected \"sample\" or list of #RRGGBB colors)"
                )));
            }
            sample_seamless_anchors(zone_pixels, contrast)
        }
    };

    let n = anchors.len();
    let mut ramp = Vec::with_capacity(count);
    for i in 0..count {
        let pos = (i as f32 / count as f32) * (n as f32);
        let idx0 = (pos.floor() as usize) % n;
        let idx1 = (idx0 + 1) % n;
        let frac = pos - pos.floor();
        ramp.push(lerp_rgb(anchors[idx0], anchors[idx1], frac));
    }
    Ok(ramp)
}

/// Extracts dark -> mid -> highlight -> mid cyclic anchors from sampled zone pixels so rotation never pops.
fn sample_seamless_anchors(pixels: &[[u8; 3]], contrast: f32) -> Vec<[u8; 3]> {
    if pixels.is_empty() {
        return vec![[40, 70, 120], [110, 160, 210], [220, 240, 255], [100, 145, 195]];
    }
    let mut sorted = pixels.to_vec();
    sorted.sort_unstable_by(|a, b| {
        let la = 299 * a[0] as u32 + 587 * a[1] as u32 + 114 * a[2] as u32;
        let lb = 299 * b[0] as u32 + 587 * b[1] as u32 + 114 * b[2] as u32;
        la.cmp(&lb)
    });

    let pct = |p: f32| -> [u8; 3] {
        let idx = ((sorted.len() - 1) as f32 * p.clamp(0.0, 1.0)).round() as usize;
        let lo = idx.saturating_sub(6);
        let hi = (idx + 7).min(sorted.len());
        let mut r = 0u32;
        let mut g = 0u32;
        let mut b = 0u32;
        let n = (hi - lo) as u32;
        for c in &sorted[lo..hi] {
            r += c[0] as u32;
            g += c[1] as u32;
            b += c[2] as u32;
        }
        [(r / n) as u8, (g / n) as u8, (b / n) as u8]
    };

    let c = contrast.clamp(0.08, 1.0);
    let lo_p = 0.50 - 0.38 * c;
    let mid_lo_p = 0.50 - 0.14 * c;
    let mid_hi_p = 0.50 + 0.16 * c;
    let hi_p = 0.50 + 0.42 * c;

    let dark = pct(lo_p);
    let mid_lo = pct(mid_lo_p);
    let mid_hi = pct(mid_hi_p);
    let bright = boost_highlight(pct(hi_p), (14.0 * c).round() as u8);

    // Seamless triangle loop: dark -> mid_lo -> mid_hi -> bright -> mid_hi -> mid_lo (wraps to dark)
    vec![dark, mid_lo, mid_hi, bright, mid_hi, mid_lo]
}

fn boost_highlight(rgb: [u8; 3], amount: u8) -> [u8; 3] {
    [
        rgb[0].saturating_add(amount),
        rgb[1].saturating_add(amount),
        rgb[2].saturating_add(amount),
    ]
}

pub fn parse_hex_rgb(s: &str) -> Result<[u8; 3]> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return Err(Error::InvalidScene(format!(
            "invalid hex color '{s}' (expected #RRGGBB)"
        )));
    }
    let r = u8::from_str_radix(&hex[0..2], 16)
        .map_err(|_| Error::InvalidScene(format!("invalid hex color '{s}'")))?;
    let g = u8::from_str_radix(&hex[2..4], 16)
        .map_err(|_| Error::InvalidScene(format!("invalid hex color '{s}'")))?;
    let b = u8::from_str_radix(&hex[4..6], 16)
        .map_err(|_| Error::InvalidScene(format!("invalid hex color '{s}'")))?;
    Ok([r, g, b])
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    [
        (a[0] as f32 * (1.0 - t) + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * (1.0 - t) + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * (1.0 - t) + b[2] as f32 * t).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_turn_of_hue_matches_every_color() {
        let filter = |a, b| ColorFilter {
            hue_range: Some([a, b]),
            ..ColorFilter::default()
        };
        let blue = [90, 170, 240];
        assert!(filter(0.0, 360.0).matches(blue));
        assert!(filter(180.0, 240.0).matches(blue));
        assert!(!filter(340.0, 35.0).matches(blue));
    }

    #[test]
    fn bad_hex_colors_are_errors() {
        assert_eq!(parse_hex_rgb("#1b3556").unwrap(), [0x1b, 0x35, 0x56]);
        assert!(parse_hex_rgb("#12345").is_err());
        assert!(parse_hex_rgb("#é1234").is_err());
    }
}
