//! Draws pictures and moving wallpapers: with real pixels where the terminal can, or else with
//! colored half blocks, two pixels in every cell.

use std::path::Path;
use std::time::{Duration, Instant};

use cyclorama::{ColorCycle, PaletteStepper, Scene, SceneConfig, Wallpaper};
use image::{DynamicImage, RgbImage};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use ratatui::Frame;

use super::pixels::Pixels;

/// Terminals have a lot more work with a frame than the wallpaper has, above all with text.
const MAX_FPS: u32 = 30;
const MAX_TEXT_FPS: u32 = 15;

pub struct Preview {
    pub scene: Scene,
    stepper: PaletteStepper,
    started: Instant,
}

impl Preview {
    pub fn load(wallpaper: &Wallpaper) -> cyclorama::Result<Self> {
        Ok(Self::new(wallpaper.load()?))
    }

    pub fn new(scene: Scene) -> Self {
        Self {
            stepper: PaletteStepper::from_scene(&scene),
            started: Instant::now(),
            scene,
        }
    }

    pub fn set_config(&mut self, config: SceneConfig) {
        self.stepper.update_config(config.cycles.clone(), config.blend);
        self.scene.config = config;
    }

    /// Moves the colors on to the current time.
    pub fn step(&mut self) {
        self.stepper.step(self.started.elapsed().as_secs_f64());
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, pixels: &Pixels) {
        if pixels.work() {
            self.show(&self.stepper.lut_rgb, frame, area, pixels);
        } else {
            frame.render_widget(self, area);
        }
    }

    fn show(&self, colors: &[[u8; 3]; 256], frame: &Frame, area: Rect, pixels: &Pixels) {
        let scene = &self.scene;
        let rgb = scene.indices.iter().flat_map(|i| colors[usize::from(*i)]).collect();
        pixels.show((scene.width, scene.height), rgb, area, frame.area());
    }

    /// Draws the still parts dark gray and every moving part in a color of its own.
    pub fn draw_marked(&self, frame: &mut Frame, area: Rect, pixels: &Pixels) {
        let legend = self.legend(area.width.into());
        let rows = (legend.len() as u16).min(area.height / 3);
        let [above, below] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(rows)]).areas(area);
        // Stays where it is without the names, if they fit below it.
        let size = (self.scene.width, self.scene.height);
        let place = if pixels.work() { pixels.place(size, area) } else { place(size, area) };
        let picture = if place.bottom() <= below.y { area } else { above };
        if pixels.work() {
            let mut colors = self.scene.base_palette.map(|c| [darkened(c.map(u32::from).iter().sum(), 1) as u8; 3]);
            for (i, cycle) in self.scene.config.cycles.iter().enumerate() {
                colors[cycle.low.into()..=cycle.high.into()].fill(mark_color(i));
            }
            self.show(&colors, frame, picture, pixels);
        } else {
            frame.render_widget(Marks(&self.scene), picture);
        }
        frame.render_widget(Paragraph::new(legend), below);
    }

    /// The names of the moving parts in their colors, as many on a line as fit.
    fn legend(&self, width: usize) -> Vec<Line<'static>> {
        let unused = self.scene.unused_cycles();
        let mut lines = vec![Line::default()];
        for (i, cycle) in self.scene.config.cycles.iter().enumerate() {
            let mut name = format!("■ {}", part_name(cycle, i));
            if unused.contains(&cycle) {
                name += " (moves nothing)";
            }
            let [r, g, b] = mark_color(i);
            let name = Span::raw(name).fg(Color::Rgb(r, g, b));
            let last = lines.len() - 1;
            if lines[last].width() > 0 && lines[last].width() + name.width() > width {
                lines.push(Line::default());
            }
            lines.last_mut().unwrap().extend([name, "  ".into()]);
        }
        lines
    }

    /// Time between frames, or `None` if nothing moves.
    pub fn frame_time(&self, pixels: bool) -> Option<Duration> {
        let fps = self.scene.config.fps.min(if pixels { MAX_FPS } else { MAX_TEXT_FPS });
        self.stepper
            .has_active_cycles()
            .then(|| Duration::from_millis(self.stepper.frame_interval_ms(fps)))
    }
}

impl Widget for &Preview {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let scene = &self.scene;
        let full = (scene.width, scene.height);
        let pixel = |x, y| self.stepper.lut_rgb[scene.indices[(y * scene.width + x) as usize] as usize];
        draw_half_blocks(full, area, buf, |size, at| shrunk_pixel(full, size, at, pixel));
    }
}

pub fn part_name(cycle: &ColorCycle, index: usize) -> String {
    match cycle.name.as_str() {
        "" => format!("part {}", index + 1),
        name => name.into(),
    }
}

fn mark_color(part: usize) -> [u8; 3] {
    const COLORS: [[u8; 3]; 10] = [
        [255, 70, 70],
        [70, 220, 90],
        [80, 150, 255],
        [255, 220, 50],
        [255, 90, 230],
        [60, 230, 230],
        [255, 150, 40],
        [180, 130, 255],
        [180, 255, 60],
        [255, 180, 190],
    ];
    COLORS[part % COLORS.len()]
}

struct Marks<'a>(&'a Scene);

impl Widget for Marks<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let scene = self.0;
        let cycles = &scene.config.cycles;
        let parts: Vec<_> = (0..=255).map(|i| cycles.iter().position(|c| c.contains(i))).collect();
        let pixel = |x, y| {
            let index = scene.indices[(y * scene.width + x) as usize] as usize;
            (parts[index], scene.base_palette[index])
        };
        let full = (scene.width, scene.height);
        draw_half_blocks(full, area, buf, |size, at| marked_pixel(full, size, at, pixel));
    }
}

/// The gray for a still part, from the sum of the channels of `count` pixels.
fn darkened(light: u32, count: u32) -> f32 {
    (light / (count * 3)) as f32 * 0.35
}

/// Looks at every pixel, as a single star would get lost in an average.
fn marked_pixel(
    full: (u32, u32),
    size: (u32, u32),
    at: (u32, u32),
    pixel: impl Fn(u32, u32) -> (Option<usize>, [u8; 3]),
) -> [u8; 3] {
    let range = |full: u32, small: u32, at: u32| {
        let start = at * full / small;
        start..((at + 1) * full / small).max(start + 1)
    };
    let (mut counts, mut light, mut total) = (Vec::new(), 0, 0);
    for y in range(full.1, size.1, at.1) {
        for x in range(full.0, size.0, at.0) {
            let (part, color) = pixel(x, y);
            if let Some(part) = part {
                counts.resize(counts.len().max(part + 1), 0u32);
                counts[part] += 1;
            }
            light += color.iter().map(|c| u32::from(*c)).sum::<u32>();
            total += 1;
        }
    }
    let gray = darkened(light, total);
    let moving: u32 = counts.iter().sum();
    let largest = (0..counts.len()).max_by_key(|i| counts[*i]);
    match largest {
        // Never too dark to see, but brighter where more of it moves.
        Some(part) => {
            let strength = 0.45 + 0.55 * moving as f32 / total as f32;
            mark_color(part).map(|c| (f32::from(c) * strength + gray * (1.0 - strength)) as u8)
        }
        None => [gray as u8; 3],
    }
}

/// An ordinary picture that doesn't move.
pub struct Photo {
    small: RgbImage,
    /// The size of the original.
    pub size: (u32, u32),
}

impl Photo {
    pub fn load(path: &Path) -> cyclorama::Result<Self> {
        let picture = cyclorama::bake::open_picture(path)?;
        let size = picture.dimensions();
        // Enough for any terminal, and a lot less to keep around.
        let small = DynamicImage::ImageRgb8(picture).thumbnail(1280, 1280).into_rgb8();
        Ok(Self { small, size })
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, pixels: &Pixels) {
        if pixels.work() {
            pixels.show(self.small.dimensions(), self.small.as_raw().clone(), area, frame.area());
        } else {
            frame.render_widget(self, area);
        }
    }
}

impl Widget for &Photo {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let full = self.small.dimensions();
        let pixel = |x, y| self.small[(x, y)].0;
        draw_half_blocks(full, area, buf, |size, at| shrunk_pixel(full, size, at, pixel));
    }
}

/// Draws a picture of size `full` as large as it fits, in the middle of `area`. `color` gets the
/// size it's drawn at and the position there.
fn draw_half_blocks(
    full: (u32, u32),
    area: Rect,
    buf: &mut Buffer,
    color: impl Fn((u32, u32), (u32, u32)) -> [u8; 3],
) {
    let place = place(full, area);
    let (width, height) = (u32::from(place.width), u32::from(place.height) * 2);
    for y in 0..height / 2 {
        for x in 0..width {
            let color = |y| {
                let [r, g, b] = color((width, height), (x, y));
                Color::Rgb(r, g, b)
            };
            buf[(place.x + x as u16, place.y + y as u16)]
                .set_symbol("▀")
                .set_fg(color(y * 2))
                .set_bg(color(y * 2 + 1));
        }
    }
}

/// The cells for a picture that is as large as it fits, in the middle of `area`.
fn place(picture: (u32, u32), area: Rect) -> Rect {
    let (width, height) = fit(picture, (area.width.into(), u32::from(area.height) * 2));
    let (width, height) = (width as u16, (height / 2) as u16);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

/// The largest size inside `space` with the shape of `picture`. The height is even, as a cell holds two.
fn fit(picture: (u32, u32), space: (u32, u32)) -> (u32, u32) {
    let (pw, ph) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let scale = (f64::from(space.0) / pw).min(f64::from(space.1) / ph);
    let width = ((pw * scale).round() as u32).min(space.0);
    let height = ((ph * scale / 2.0).round() as u32 * 2).min(space.1);
    (width, height)
}

/// One pixel of a picture of size `full` drawn at `size`: the average of up to 4x4 of its pixels.
fn shrunk_pixel(
    full: (u32, u32),
    size: (u32, u32),
    at: (u32, u32),
    pixel: impl Fn(u32, u32) -> [u8; 3],
) -> [u8; 3] {
    let samples = |full: u32, small: u32, at: u32| {
        let count = full.div_ceil(small).clamp(1, 4);
        (0..count).map(move |i| {
            let middle = (at * count + i) * 2 + 1;
            (u64::from(middle) * u64::from(full) / u64::from(small * count * 2)) as u32
        })
    };
    let (mut sum, mut count) = ([0u32; 3], 0);
    for y in samples(full.1, size.1, at.1) {
        for x in samples(full.0, size.0, at.0) {
            for (total, channel) in sum.iter_mut().zip(pixel(x, y)) {
                *total += u32::from(channel);
            }
            count += 1;
        }
    }
    sum.map(|total| (total / count) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_picture_fits() {
        assert_eq!(fit((640, 426), (90, 60)), (90, 60));
        assert_eq!(fit((640, 320), (100, 100)), (100, 50));
        assert_eq!(fit((100, 400), (100, 100)), (25, 100));
        assert_eq!(fit((640, 426), (0, 10)), (0, 0));
        for width in 0..60 {
            for height in 0..30 {
                let (w, h) = fit((641, 427), (width, height * 2));
                assert!(w <= width && h <= height * 2 && h % 2 == 0);
            }
        }
    }

    #[test]
    fn shrinking_averages_and_growing_repeats() {
        let picture = [[0, 1, 0, 0], [1, 0, 0, 0]];
        let pixel = |x: u32, y: u32| [200, 100, 50].map(|c| c * picture[y as usize][x as usize]);
        let shrunk = |size, at| shrunk_pixel((4, 2), size, at, pixel);

        assert_eq!(shrunk((2, 1), (0, 0)), [100, 50, 25]);
        assert_eq!(shrunk((2, 1), (1, 0)), [0, 0, 0]);
        // Twice the size.
        assert_eq!(shrunk((8, 4), (2, 0)), [200, 100, 50]);
        assert_eq!(shrunk((8, 4), (4, 0)), [0, 0, 0]);
        assert_eq!(shrunk((8, 4), (7, 3)), [0, 0, 0]);
    }

    #[test]
    fn a_single_moving_pixel_is_marked() {
        let star = |x, y| ((x, y) == (5, 2)).then_some(1);
        let marked = |at| marked_pixel((8, 4), (2, 1), at, |x, y| (star(x, y), [100, 100, 100]));
        assert_eq!(marked((0, 0)), [35, 35, 35]);
        let [r, g, b] = marked((1, 0));
        assert!(g > r && g > b && g > 100, "{r} {g} {b}");
        // Larger than the picture.
        let large = marked_pixel((8, 4), (16, 8), (11, 5), |x, y| (star(x, y), [0; 3]));
        assert_eq!(large, mark_color(1));
    }
}
