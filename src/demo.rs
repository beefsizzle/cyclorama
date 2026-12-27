use crate::scene::{ColorCycle, CycleMode, ScaleMode, Scene, SceneConfig};

/// 4x4 ordered Bayer dithering matrix normalized to [0, 15].
const BAYER4: [[u8; 4]; 4] = [
    [0, 8, 2, 10],
    [12, 4, 14, 6],
    [3, 11, 1, 9],
    [15, 7, 13, 5],
];

/// Generates a procedural twilight waterfall & shimmering lake scene (480x270).
/// Exercises all four cycle modes: forward (waterfall), reverse (cloud drift),
/// pingpong (campfire/lantern glow), and sine (lake reflection + stars).
pub fn generate_demo_scene() -> Scene {
    let width = 480u32;
    let height = 270u32;
    let mut palette = [[0u8; 3]; 256];

    // --- Static palette layout ---
    // 0..31: Twilight sky gradient (deep indigo -> violet -> warm sunset coral)
    let sky_stops: &[(f32, [u8; 3])] = &[
        (0.00, [11, 12, 34]),
        (0.32, [25, 22, 62]),
        (0.62, [64, 34, 82]),
        (0.84, [138, 56, 78]),
        (1.00, [218, 112, 82]),
    ];
    fill_gradient(&mut palette, 0, 32, sky_stops);

    // 32..47: Distant mountain silhouette blues
    fill_gradient(
        &mut palette,
        32,
        16,
        &[(0.0, [22, 24, 52]), (1.0, [48, 38, 72])],
    );

    // 48..63: Midground cliff & pine forest dark tones
    fill_gradient(
        &mut palette,
        48,
        16,
        &[(0.0, [12, 14, 24]), (0.6, [24, 26, 38]), (1.0, [46, 40, 48])],
    );

    // 64..79: Foreground rocky shore & cabin silhouette
    fill_gradient(
        &mut palette,
        64,
        16,
        &[(0.0, [8, 9, 15]), (0.5, [22, 20, 26]), (1.0, [52, 40, 36])],
    );

    // 80..95: Static deep lake base tones
    fill_gradient(
        &mut palette,
        80,
        16,
        &[(0.0, [14, 20, 42]), (0.6, [30, 34, 66]), (1.0, [68, 44, 72])],
    );

    // --- Animated cycle ramps (seamless wrap!) ---
    // 160..175: Waterfall cascading foam (forward, fast)
    fill_cyclic_ramp(
        &mut palette,
        160,
        16,
        &[
            [42, 84, 132],
            [74, 138, 186],
            [148, 212, 238],
            [236, 250, 255],
            [132, 196, 226],
            [56, 108, 158],
        ],
    );

    // 176..191: Lake sunset reflection shimmer (sine/forward wave)
    fill_cyclic_ramp(
        &mut palette,
        176,
        16,
        &[
            [44, 34, 70],
            [118, 56, 84],
            [212, 114, 86],
            [252, 188, 118],
            [184, 84, 82],
            [64, 40, 74],
        ],
    );

    // 192..207: Waterfall splash mist & pool ripples (forward)
    fill_cyclic_ramp(
        &mut palette,
        192,
        16,
        &[
            [26, 46, 82],
            [56, 98, 146],
            [128, 184, 216],
            [208, 238, 248],
            [86, 142, 184],
            [34, 62, 102],
        ],
    );

    // 208..219: Warm lakeside campfire / cabin glow (pingpong)
    fill_cyclic_ramp(
        &mut palette,
        208,
        12,
        &[
            [92, 30, 18],
            [178, 68, 24],
            [244, 146, 42],
            [255, 228, 126],
            [212, 98, 28],
        ],
    );

    // 220..235: Slow twilight cloud wisps (reverse)
    fill_cyclic_ramp(
        &mut palette,
        220,
        16,
        &[
            [38, 26, 66],
            [78, 42, 86],
            [138, 66, 92],
            [182, 94, 96],
            [108, 52, 86],
            [48, 30, 70],
        ],
    );

    // 236..243: Twinkling twilight stars (sine)
    fill_cyclic_ramp(
        &mut palette,
        236,
        8,
        &[
            [22, 22, 54],
            [76, 80, 126],
            [188, 198, 232],
            [255, 252, 236],
            [110, 118, 164],
        ],
    );

    let mut indices = vec![0u8; (width * height) as usize];
    let horizon_y = 166.0f32;

    for y in 0..height {
        for x in 0..width {
            let fx = x as f32;
            let fy = y as f32;
            let nx = fx / width as f32;
            let dither = (BAYER4[(y & 3) as usize][(x & 3) as usize] as f32 / 16.0) - 0.5;
            let pos = (y * width + x) as usize;

            if fy < horizon_y {
                // 1. Sky backdrop
                let t = (fy / horizon_y).clamp(0.0, 1.0);
                let sky_idx = ((t * 31.0 + dither * 0.9).round().clamp(0.0, 31.0)) as u8;
                indices[pos] = sky_idx;

                // 2. Twinkling stars in upper sky
                if fy < 92.0 {
                    let h = hash2(x, y);
                    if h > 0.9965 {
                        let phase = ((h * 1000.0) as u8) % 8;
                        indices[pos] = 236 + phase;
                    }
                }

                // 3. Soft drifting sunset cloud bands
                if fy > 38.0 && fy < 128.0 {
                    let cn = fbm(nx * 5.5, fy * 0.032) - (fy - 84.0).abs() * 0.008;
                    if cn > 0.42 + dither * 0.05 {
                        let phase = ((fx * 0.07 + cn * 12.0).rem_euclid(16.0)) as u8;
                        indices[pos] = 220 + phase;
                    }
                }

                // 4. Distant mountain range
                let far_mtn = 122.0
                    - 34.0 * ((nx * 4.2 + 0.3).sin() * 0.5 + 0.5)
                    - 18.0 * ((nx * 11.0).cos() * 0.5 + 0.5)
                    - 8.0 * value_noise(nx * 18.0, 1.3);
                if fy >= far_mtn {
                    let shade = ((fy - far_mtn) / 48.0).clamp(0.0, 1.0);
                    let idx = 32 + ((shade * 15.0 + dither).round().clamp(0.0, 15.0)) as u8;
                    indices[pos] = idx;
                }

                // 5. Midground cliff (left-center) with pine ridge
                let cliff_top = if nx < 0.56 {
                    94.0 + 18.0 * (nx * 3.0).sin() + 6.0 * value_noise(nx * 24.0, 4.1)
                } else {
                    138.0 + 14.0 * ((nx - 0.56) * 6.0).sin() + 4.0 * value_noise(nx * 32.0, 7.2)
                };
                if fy >= cliff_top {
                    let rock = value_noise(fx * 0.08, fy * 0.09);
                    let idx = 48 + ((rock * 14.0 + dither).round().clamp(0.0, 15.0)) as u8;
                    indices[pos] = idx;
                }

                // 6. Cascading waterfall down the cliff face (nx in ~0.35..0.44, fy >= 96)
                let wf_center = 188.0 + (fy - 96.0) * 0.05;
                let wf_half_w = 13.0 + (fy - 96.0) * 0.11;
                let wf_dist = (fx - wf_center).abs();
                if fy >= 98.0 && wf_dist < wf_half_w + dither * 2.5 {
                    let turb = value_noise(fx * 0.18, fy * 0.09) * 5.0;
                    let edge_bias = (wf_dist / wf_half_w) * 2.5;
                    let phase = ((fy * 0.42 + turb + edge_bias).rem_euclid(16.0)) as u8;
                    indices[pos] = 160 + phase;
                }
            } else {
                // Lake water below horizon
                let wy = fy - horizon_y;
                let wt = (wy / (height as f32 - horizon_y)).clamp(0.0, 1.0);
                let base_idx = 80 + (((1.0 - wt) * 15.0 + dither).round().clamp(0.0, 15.0)) as u8;
                indices[pos] = base_idx;

                // Shimmering sunset reflection column on right half of lake
                let refl_center = width as f32 * 0.72 + (wy * 0.15).sin() * 6.0;
                let refl_half_w = 34.0 + wy * 0.55;
                let dist = (fx - refl_center).abs();
                let wave_mask = ((wy * 0.45 + value_noise(fx * 0.08, wy * 0.25) * 3.0).sin())
                    * 0.5
                    + 0.5;
                if dist < refl_half_w && wave_mask + (1.0 - dist / refl_half_w) * 0.55 > 0.72 + dither * 0.12
                {
                    let phase = ((wy * 0.35 + value_noise(fx * 0.12, wy * 0.2) * 6.0)
                        .rem_euclid(16.0)) as u8;
                    indices[pos] = 176 + phase;
                }

                // Waterfall splash ripples at base of cliff
                let splash_dx = (fx - 191.0) / 38.0;
                let splash_dy = (wy - 8.0) / 14.0;
                let r = (splash_dx * splash_dx + splash_dy * splash_dy).sqrt();
                if r < 1.35 + dither * 0.12 {
                    let phase = ((r * 14.0 + value_noise(fx * 0.15, wy * 0.2) * 3.0)
                        .rem_euclid(16.0)) as u8;
                    indices[pos] = 192 + phase;
                }
            }

            // 7. Foreground rocky peninsula & glowing campfire on bottom-left
            let shore_y = 228.0 + (nx * 9.0).sin() * 7.0 + (nx - 0.18) * 90.0;
            if nx < 0.34 && fy >= shore_y {
                let rock = value_noise(fx * 0.1, fy * 0.12);
                let idx = 64 + ((rock * 12.0 + dither).round().clamp(0.0, 15.0)) as u8;
                indices[pos] = idx;
            }

            // Campfire glow + flickering flames at (66, 232)
            let fdx = fx - 66.0;
            let fdy = fy - 232.0;
            let fdist = (fdx * fdx + fdy * fdy).sqrt();
            if fdist < 14.0 + dither * 3.0 {
                let flicker = value_noise(fx * 0.35, fy * 0.35) * 3.0;
                let norm = (1.0 - (fdist / 15.0)).clamp(0.0, 1.0);
                if norm > 0.18 + dither * 0.1 {
                    let phase = ((norm * 11.0 + flicker).rem_euclid(12.0)) as u8;
                    indices[pos] = 208 + phase;
                }
            }
        }
    }

    let config = SceneConfig {
        version: 1,
        fps: 24,
        blend: true,
        scale: ScaleMode::Cover,
        crisp: true,
        background: [11, 12, 34],
        cycles: vec![
            ColorCycle {
                name: "waterfall".into(),
                low: 160,
                high: 175,
                rate: 12.0,
                mode: CycleMode::Forward,
            },
            ColorCycle {
                name: "lake_shimmer".into(),
                low: 176,
                high: 191,
                rate: 4.5,
                mode: CycleMode::Sine,
            },
            ColorCycle {
                name: "waterfall_ripples".into(),
                low: 192,
                high: 207,
                rate: 7.5,
                mode: CycleMode::Forward,
            },
            ColorCycle {
                name: "campfire_glow".into(),
                low: 208,
                high: 219,
                rate: 6.0,
                mode: CycleMode::PingPong,
            },
            ColorCycle {
                name: "twilight_clouds".into(),
                low: 220,
                high: 235,
                rate: 1.4,
                mode: CycleMode::Reverse,
            },
            ColorCycle {
                name: "twinkling_stars".into(),
                low: 236,
                high: 243,
                rate: 2.2,
                mode: CycleMode::Sine,
            },
        ],
    };

    Scene {
        width,
        height,
        indices,
        base_palette: palette,
        palette_len: 244,
        config,
    }
}

fn fill_gradient(palette: &mut [[u8; 3]; 256], start: usize, count: usize, stops: &[(f32, [u8; 3])]) {
    for i in 0..count {
        let t = if count <= 1 {
            0.0
        } else {
            i as f32 / (count - 1) as f32
        };
        palette[start + i] = sample_stops(stops, t);
    }
}

/// Fills a seamlessly wrapping cyclic palette ramp (end blends back to start).
fn fill_cyclic_ramp(palette: &mut [[u8; 3]; 256], start: usize, count: usize, colors: &[[u8; 3]]) {
    let n = colors.len();
    for i in 0..count {
        let pos = (i as f32 / count as f32) * n as f32;
        let idx0 = (pos.floor() as usize) % n;
        let idx1 = (idx0 + 1) % n;
        let frac = pos - pos.floor();
        palette[start + i] = lerp3(colors[idx0], colors[idx1], frac);
    }
}

fn sample_stops(stops: &[(f32, [u8; 3])], t: f32) -> [u8; 3] {
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let local = ((t - t0) / (t1 - t0).max(1e-5)).clamp(0.0, 1.0);
            return lerp3(c0, c1, local);
        }
    }
    stops.last().map(|s| s.1).unwrap_or([0, 0, 0])
}

fn lerp3(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    [
        (a[0] as f32 * (1.0 - t) + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * (1.0 - t) + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * (1.0 - t) + b[2] as f32 * t).round() as u8,
    ]
}

fn hash2(x: u32, y: u32) -> f32 {
    let mut n = x.wrapping_mul(374761393).wrapping_add(y.wrapping_mul(668265263));
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16777216.0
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
        + 0.30 * value_noise(x * 2.03 + 7.1, y * 2.01 + 3.4)
        + 0.15 * value_noise(x * 4.11 + 1.9, y * 4.07 + 8.2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::DirtyRenderer;

    #[test]
    fn demo_scene_is_valid_and_partially_animated() {
        let scene = generate_demo_scene();
        assert_eq!(scene.width, 480);
        assert_eq!(scene.height, 270);
        assert_eq!(scene.indices.len(), 480 * 270);
        assert_eq!(scene.config.cycles.len(), 6);

        let renderer = DirtyRenderer::new(&scene, 1);
        let ratio = renderer.animated_ratio();
        assert!(ratio > 0.05 && ratio < 0.65, "unexpected animated ratio: {ratio}");
        assert!(!renderer.damage_rects().is_empty());
    }
}
