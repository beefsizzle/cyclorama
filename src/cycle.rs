use std::f64::consts::PI;

use crate::scene::{ColorCycle, CycleMode, Scene};

/// Advances palette cycles over time and maintains ready-to-blit LUTs.
#[derive(Debug, Clone)]
pub struct PaletteStepper {
    base_palette: [[u8; 3]; 256],
    cycles: Vec<ColorCycle>,
    blend: bool,
    /// Tracks previous integer step per cycle for stepped-mode skip optimization.
    last_steps: Vec<Option<usize>>,
    initialized: bool,
    /// Current RGB palette (`[r, g, b]`).
    pub lut_rgb: [[u8; 3]; 256],
    /// Current packed `0xFF_RR_GG_BB` palette (Wayland `Xrgb8888`).
    pub lut_xrgb: [u32; 256],
}

impl PaletteStepper {
    pub fn from_scene(scene: &Scene) -> Self {
        Self::new(scene.base_palette, scene.config.cycles.clone(), scene.config.blend)
    }

    pub fn new(base_palette: [[u8; 3]; 256], cycles: Vec<ColorCycle>, blend: bool) -> Self {
        let mut lut_xrgb = [0xFF00_0000u32; 256];
        for (i, rgb) in base_palette.iter().enumerate() {
            lut_xrgb[i] = pack_xrgb(*rgb);
        }
        let last_steps = vec![None; cycles.len()];
        Self {
            base_palette,
            cycles,
            blend,
            last_steps,
            initialized: false,
            lut_rgb: base_palette,
            lut_xrgb,
        }
    }

    /// Replaces cycles & blend settings live (e.g. after `SIGUSR1` config reload).
    pub fn update_config(&mut self, cycles: Vec<ColorCycle>, blend: bool) {
        self.cycles = cycles;
        self.blend = blend;
        self.last_steps = vec![None; self.cycles.len()];
        self.initialized = false;
        self.lut_rgb = self.base_palette;
        for (i, rgb) in self.base_palette.iter().enumerate() {
            self.lut_xrgb[i] = pack_xrgb(*rgb);
        }
    }

    pub fn has_active_cycles(&self) -> bool {
        self.cycles.iter().any(|c| c.rate > 0.0 && c.low < c.high)
    }

    /// Computes the active palette at `elapsed_secs`.
    /// Returns `true` if the palette changed (or on the very first step),
    /// or `false` if nothing changed and the caller can skip redrawing.
    pub fn step(&mut self, elapsed_secs: f64) -> bool {
        if !self.has_active_cycles() {
            let first = !self.initialized;
            self.initialized = true;
            return first;
        }

        let mut changed = !self.initialized;

        // In stepped mode, check first whether any cycle actually moved to a new integer slot.
        if !self.blend && self.initialized {
            let mut any_step_changed = false;
            for (ci, cycle) in self.cycles.iter().enumerate() {
                if cycle.rate <= 0.0 {
                    continue;
                }
                let shift = compute_shift(cycle, elapsed_secs);
                let whole = (shift.floor() as usize) % cycle.len();
                if self.last_steps[ci] != Some(whole) {
                    any_step_changed = true;
                    break;
                }
            }
            if !any_step_changed {
                return false;
            }
        }

        // Start from base palette only for cycled entries (static entries never change).
        for (ci, cycle) in self.cycles.iter().enumerate() {
            if cycle.rate <= 0.0 {
                continue;
            }
            let low = cycle.low as usize;
            let len = cycle.len();
            let shift = compute_shift(cycle, elapsed_secs);
            let whole = (shift.floor() as usize) % len;
            let frac = if self.blend {
                (shift - shift.floor()) as f32
            } else {
                0.0
            };

            if self.blend || self.last_steps[ci] != Some(whole) {
                changed = true;
            }
            self.last_steps[ci] = Some(whole);

            let reverse = matches!(cycle.mode, CycleMode::Reverse);

            for i in 0..len {
                let (src0, src1) = if reverse {
                    let s0 = (i + whole) % len;
                    let s1 = (s0 + 1) % len;
                    (s0, s1)
                } else {
                    let s0 = (i + len - whole) % len;
                    let s1 = (s0 + len - 1) % len;
                    (s0, s1)
                };

                let c0 = self.base_palette[low + src0];
                let rgb = if frac > 1e-4 {
                    let c1 = self.base_palette[low + src1];
                    lerp_rgb(c0, c1, frac)
                } else {
                    c0
                };

                let dst_idx = low + i;
                self.lut_rgb[dst_idx] = rgb;
                self.lut_xrgb[dst_idx] = pack_xrgb(rgb);
            }
        }

        self.initialized = true;
        changed
    }

    /// Suggested minimum sleep duration until the next palette update (in milliseconds).
    /// In blend mode, uses `1000 / fps`. In stepped mode, wakes only as fast as the fastest cycle.
    pub fn frame_interval_ms(&self, fps: u32) -> u64 {
        let base_ms = (1000.0 / fps.max(1) as f64).round().max(4.0) as u64;
        if self.blend {
            return base_ms;
        }
        let max_rate = self
            .cycles
            .iter()
            .map(|c| c.rate as f64)
            .fold(0.0_f64, f64::max);
        if max_rate <= 0.0 {
            return 1000;
        }
        // Sample at 2x the fastest cycle rate (capped at base_ms) to keep step timing crisp.
        let step_ms = (500.0 / max_rate).floor().max(4.0) as u64;
        step_ms.max(base_ms)
    }
}

/// Computes a continuous shift offset in `[0, len)`.
fn compute_shift(cycle: &ColorCycle, elapsed_secs: f64) -> f64 {
    let len = cycle.len() as f64;
    let t = (elapsed_secs.max(0.0)) * (cycle.rate as f64);

    match cycle.mode {
        CycleMode::Forward | CycleMode::Reverse => t.rem_euclid(len),
        CycleMode::PingPong => {
            let span = (cycle.len() - 1) as f64;
            if span <= 0.0 {
                return 0.0;
            }
            let period = 2.0 * span;
            let p = t.rem_euclid(period);
            if p <= span {
                p
            } else {
                period - p
            }
        }
        CycleMode::Sine => {
            let span = (cycle.len() - 1) as f64;
            if span <= 0.0 {
                return 0.0;
            }
            0.5 * (1.0 - (t * PI / span).cos()) * span
        }
    }
}

#[inline]
pub fn pack_xrgb(rgb: [u8; 3]) -> u32 {
    0xFF00_0000 | ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32)
}

#[inline]
fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round().clamp(0.0, 255.0) as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round().clamp(0.0, 255.0) as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round().clamp(0.0, 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_palette() -> [[u8; 3]; 256] {
        let mut p = [[0u8; 3]; 256];
        p[10] = [0, 0, 0];
        p[11] = [100, 0, 0];
        p[12] = [200, 0, 0];
        p[13] = [50, 50, 50];
        p
    }

    #[test]
    fn forward_cycle_steps_and_blends_smoothly() {
        let cycle = ColorCycle {
            name: "fwd".into(),
            low: 10,
            high: 12,
            rate: 1.0,
            mode: CycleMode::Forward,
        };

        let mut stepper = PaletteStepper::new(test_palette(), vec![cycle], true);

        // At t=0: slot 10 = base[10] (0), slot 11 = base[11] (100), slot 12 = base[12] (200)
        assert!(stepper.step(0.0));
        assert_eq!(stepper.lut_rgb[10][0], 0);
        assert_eq!(stepper.lut_rgb[11][0], 100);
        assert_eq!(stepper.lut_rgb[12][0], 200);

        // At t=0.5: slot 11 blends halfway from base[11] (100) toward base[10] (0) => 50
        assert!(stepper.step(0.5));
        assert_eq!(stepper.lut_rgb[11][0], 50);
        assert_eq!(stepper.lut_rgb[12][0], 150);
        assert_eq!(stepper.lut_rgb[10][0], 100); // wraps from base[12] (200) to base[10] (0)

        // At t=1.0: shifted by 1 forward (base[10] moved into slot 11)
        assert!(stepper.step(1.0));
        assert_eq!(stepper.lut_rgb[10][0], 200);
        assert_eq!(stepper.lut_rgb[11][0], 0);
        assert_eq!(stepper.lut_rgb[12][0], 100);
    }

    #[test]
    fn stepped_mode_skips_unchanged_frames() {
        let cycle = ColorCycle {
            name: "stepped".into(),
            low: 10,
            high: 12,
            rate: 2.0, // steps every 0.5s
            mode: CycleMode::Reverse,
        };
        let mut stepper = PaletteStepper::new(test_palette(), vec![cycle], false);

        assert!(stepper.step(0.0));
        assert!(!stepper.step(0.1));
        assert!(!stepper.step(0.49));
        assert!(stepper.step(0.51));
        // Reverse shift by 1: slot 10 receives base[11] (100)
        assert_eq!(stepper.lut_rgb[10][0], 100);
    }

    #[test]
    fn pingpong_and_sine_stay_in_bounds() {
        for mode in [CycleMode::PingPong, CycleMode::Sine] {
            let cycle = ColorCycle {
                name: "osc".into(),
                low: 10,
                high: 13,
                rate: 3.0,
                mode,
            };
            let mut stepper = PaletteStepper::new(test_palette(), vec![cycle], true);
            for step in 0..100 {
                stepper.step(step as f64 * 0.05);
            }
            // Static index 0 should remain untouched.
            assert_eq!(stepper.lut_rgb[0], [0, 0, 0]);
        }
    }
}
