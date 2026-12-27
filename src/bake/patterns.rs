use serde::{Deserialize, Serialize};

/// Motion pattern controlling how palette indices are painted across a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowPattern {
    #[default]
    FlowDown,
    FlowUp,
    FlowLeft,
    FlowRight,
    /// Long strands that fall straight down, where `FlowDown` paints bands across.
    Waterfall,
    WaveH,
    WaveV,
    /// Horizontal lake/ocean reflection ripples (stretched horizontally, shimmering gently).
    WaterShimmer,
    /// Slanting streaks of falling rain/virga aligned along `angle_deg`.
    Rain,
    RadialOut,
    RadialIn,
    Diagonal,
    Twinkle,
    Flicker,
}

/// Evaluates a normalized phase in `[0.0, 1.0)` for pixel `(x, y)` inside a zone.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_phase(
    pattern: FlowPattern,
    angle_deg: f32,
    x: u32,
    y: u32,
    center_px_x: f32,
    center_px_y: f32,
    wavelength: f32,
    turbulence: f32,
    luma: f32,
    luma_influence: f32,
) -> f32 {
    let fx = x as f32;
    let fy = y as f32;
    let wl = wavelength.max(2.0);
    let noise = fbm(fx * 0.09, fy * 0.09);
    let turb = (noise - 0.5) * turbulence * 2.0;

    let base = match pattern {
        FlowPattern::FlowDown => fy / wl + turb,
        FlowPattern::FlowUp => -fy / wl + turb,
        FlowPattern::FlowLeft => -fx / wl + turb,
        FlowPattern::FlowRight => fx / wl + turb,
        FlowPattern::WaveH => {
            let ripple = (fy / (wl * 0.5)).sin() * 0.35;
            fx / wl + ripple + turb
        }
        FlowPattern::WaveV => {
            let ripple = (fx / (wl * 0.5)).sin() * 0.35;
            fy / wl + ripple + turb
        }
        FlowPattern::WaterShimmer => {
            // Horizontally stretched FBM creates wide flat lake/ocean reflection bands
            // instead of vertical snakes.
            let water_noise = fbm(fx * 0.03, fy * 0.22);
            let gentle_ripple = (fx / (wl * 2.2)).sin() * 0.12;
            fy / wl + gentle_ripple + (water_noise - 0.5) * turbulence * 2.2
        }
        FlowPattern::Waterfall => {
            // Every strand falls at its own phase. The noise may only change slowly on the way
            // down, or parts of a strand would run upwards.
            let strand = fbm(fx * 0.36, fy * 0.01);
            let fine = value_noise(fx * 0.95, fy * 0.02) - 0.5;
            fy / wl + (strand - 0.5) * (1.25 + turbulence * 1.8) + fine * 0.35
        }
        FlowPattern::Rain => {
            // Rotated rain coordinates: `v` runs down along the fall angle, `u` cuts across streaks.
            // High frequency in `u` and low frequency in `v` produces long, silky falling rain shafts.
            let rad = angle_deg.to_radians();
            let v = fx * rad.cos() + fy * rad.sin();
            let u = -fx * rad.sin() + fy * rad.cos();
            let streak = fbm(u * 0.36, v * 0.032);
            let fine = value_noise(u * 0.95, v * 0.06) - 0.5;
            v / wl + (streak - 0.5) * (1.25 + turbulence * 1.8) + fine * 0.35
        }
        FlowPattern::RadialOut => {
            let dx = fx - center_px_x;
            let dy = fy - center_px_y;
            (dx * dx + dy * dy).sqrt() / wl + turb
        }
        FlowPattern::RadialIn => {
            let dx = fx - center_px_x;
            let dy = fy - center_px_y;
            -(dx * dx + dy * dy).sqrt() / wl + turb
        }
        FlowPattern::Diagonal => {
            let rad = angle_deg.to_radians();
            let proj = fx * rad.cos() + fy * rad.sin();
            proj / wl + turb
        }
        FlowPattern::Twinkle => {
            // Each small sparkle cell gets an independent phase so stars shimmer asynchronously.
            hash2(x / 2, y / 2)
        }
        FlowPattern::Flicker => {
            let dx = fx - center_px_x;
            let dy = fy - center_px_y;
            let r = (dx * dx + dy * dy).sqrt();
            (-fy / wl) * 0.8 + (r / wl) * 0.4 + turb * 1.4
        }
    };

    // Preserve source highlights/shadows by biasing phase with pixel luminance.
    let combined = base + (luma - 0.5) * luma_influence;
    combined.rem_euclid(1.0)
}

fn hash2(x: u32, y: u32) -> f32 {
    let mut n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_216.0
}

fn value_noise(x: f32, y: f32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let xf = x - x.floor();
    let yf = y - y.floor();
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = yf * yf * (3.0 - 2.0 * yf);

    let a = hash2(xi as u32, yi as u32);
    let b = hash2((xi + 1) as u32, yi as u32);
    let c = hash2(xi as u32, (yi + 1) as u32);
    let d = hash2((xi + 1) as u32, (yi + 1) as u32);

    let x0 = a + (b - a) * u;
    let x1 = c + (d - c) * u;
    x0 + (x1 - x0) * v
}

fn fbm(x: f32, y: f32) -> f32 {
    0.55 * value_noise(x, y)
        + 0.30 * value_noise(x * 2.05 + 11.3, y * 2.03 + 5.7)
        + 0.15 * value_noise(x * 4.13 + 3.1, y * 4.09 + 9.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waterfall_has_strands_that_fall() {
        let phase = |x, y| {
            evaluate_phase(FlowPattern::Waterfall, 0.0, x, y, 0.0, 0.0, 40.0, 0.3, 0.5, 0.0)
        };
        // How far apart two phases are, and which way, as they start over at 1.
        let step = |a: f32, b: f32| (b - a + 0.5).rem_euclid(1.0) - 0.5;
        let (mut across, mut along, mut falling) = (0.0, 0.0, 0);
        for (x, y) in (0..100).flat_map(|x| (0..100).map(move |y| (x, y))) {
            across += step(phase(x, y), phase(x + 1, y)).abs();
            along += step(phase(x, y), phase(x, y + 1)).abs();
            falling += i32::from(step(phase(x, y), phase(x, y + 1)) > 0.0);
        }
        assert!(across > along * 2.0, "{across} {along}");
        assert!(falling > 9_800, "{falling} of 10000");
    }
}
