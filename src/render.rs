use crate::scene::{ScaleMode, Scene};

/// Rectangle in buffer pixel coordinates for Wayland `wl_surface.damage_buffer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Source crop (in buffer pixels) for `wp_viewporter`, and where the picture goes on the
/// output (in logical surface units, `dst_x`/`dst_y` from the top left corner).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewportTransform {
    pub src_x: f64,
    pub src_y: f64,
    pub src_w: f64,
    pub src_h: f64,
    pub dst_x: i32,
    pub dst_y: i32,
    pub dst_w: i32,
    pub dst_h: i32,
}

/// Precomputed animated-pixel renderer supporting dirty updates and integer crisp pre-scaling.
#[derive(Debug, Clone)]
pub struct DirtyRenderer {
    src_width: u32,
    src_height: u32,
    scale_factor: u32,
    buf_width: u32,
    buf_height: u32,
    /// Position in the buffer of the top left corner of each animated pixel.
    animated_offsets: Vec<u32>,
    /// The palette index of each animated pixel, in the same order.
    animated_indices: Vec<u8>,
    /// Merged damage rectangles in *buffer* pixel coordinates.
    damage_rects: Vec<DamageRect>,
}

impl DirtyRenderer {
    /// Builds a renderer for `scene` with an integer buffer pre-scale `scale_factor` (>= 1).
    pub fn new(scene: &Scene, scale_factor: u32) -> Self {
        let scale_factor = scale_factor.max(1);
        let src_width = scene.width;
        let src_height = scene.height;
        let buf_width = src_width * scale_factor;
        let buf_height = src_height * scale_factor;
        let k = scale_factor as usize;
        let bw = buf_width as usize;

        let mut is_animated = [false; 256];
        for cycle in &scene.config.cycles {
            if cycle.rate > 0.0 && cycle.low < cycle.high {
                for idx in cycle.low..=cycle.high {
                    is_animated[idx as usize] = true;
                }
            }
        }

        let count = scene.indices.iter().filter(|i| is_animated[**i as usize]).count();
        let mut animated_offsets = Vec::with_capacity(count);
        let mut animated_indices = Vec::with_capacity(count);
        let tile_size = 32u32;
        let tiles_x = src_width.div_ceil(tile_size) as usize;
        let tiles_y = src_height.div_ceil(tile_size) as usize;
        let mut dirty_tiles = vec![false; tiles_x * tiles_y];

        for (pos, &idx) in scene.indices.iter().enumerate() {
            if is_animated[idx as usize] {
                let x = (pos as u32) % src_width;
                let y = (pos as u32) / src_width;
                animated_offsets.push(((y as usize * k) * bw + (x as usize * k)) as u32);
                animated_indices.push(idx);
                let tx = (x / tile_size) as usize;
                let ty = (y / tile_size) as usize;
                dirty_tiles[ty * tiles_x + tx] = true;
            }
        }

        let damage_rects = merge_dirty_tiles(
            &dirty_tiles,
            tiles_x,
            tiles_y,
            tile_size,
            src_width,
            src_height,
            scale_factor,
        );

        Self {
            src_width,
            src_height,
            scale_factor,
            buf_width,
            buf_height,
            animated_offsets,
            animated_indices,
            damage_rects,
        }
    }

    /// Chooses an optimal integer pre-scale factor when `crisp = true` while keeping memory low.
    pub fn choose_scale_factor(
        src_width: u32,
        src_height: u32,
        target_width: u32,
        target_height: u32,
        crisp: bool,
        mode: ScaleMode,
    ) -> u32 {
        if !crisp || src_width == 0 || src_height == 0 {
            return 1;
        }
        // Integer mode shows whole pixels only, so its buffer is exactly as large as the picture on
        // screen. It never exceeds the output, but takes more memory than the capped modes below.
        if mode == ScaleMode::Integer {
            return integer_multiple(src_width, src_height, target_width, target_height);
        }
        // Aim for crisp 2x or 3x integer pre-scale capped around 1920x1080 buffer size
        // so bilinear finish by wp_viewporter remains sharp while keeping wl_shm RAM small.
        let sx = (target_width / src_width).max(1);
        let sy = (target_height / src_height).max(1);
        let desired = sx.max(sy).min(3);
        let max_by_mem = (1920 / src_width).max(1).min((1200 / src_height).max(1));
        desired.min(max_by_mem).max(1)
    }

    pub fn buf_width(&self) -> u32 {
        self.buf_width
    }

    pub fn buf_height(&self) -> u32 {
        self.buf_height
    }

    pub fn scale_factor(&self) -> u32 {
        self.scale_factor
    }

    pub fn damage_rects(&self) -> &[DamageRect] {
        &self.damage_rects
    }

    /// `(position_in_the_buffer, palette_index)` of the animated pixels.
    fn animated(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        self.animated_offsets.iter().map(|o| *o as usize).zip(self.animated_indices.iter().copied())
    }

    pub fn animated_pixel_count(&self) -> usize {
        self.animated_indices.len()
    }

    pub fn animated_ratio(&self) -> f32 {
        let total = (self.src_width as usize * self.src_height as usize).max(1);
        self.animated_indices.len() as f32 / total as f32
    }

    /// Renders the entire image into a packed `Xrgb8888` (`u32`) buffer.
    pub fn render_full_xrgb(&self, indices: &[u8], lut_xrgb: &[u32; 256], dst: &mut [u32]) {
        debug_assert_eq!(dst.len(), (self.buf_width * self.buf_height) as usize);
        let k = self.scale_factor as usize;
        if k == 1 {
            for (out, &idx) in dst.iter_mut().zip(indices.iter()) {
                *out = lut_xrgb[idx as usize];
            }
            return;
        }

        let sw = self.src_width as usize;
        let sh = self.src_height as usize;
        let bw = self.buf_width as usize;

        for sy in 0..sh {
            let src_row = &indices[sy * sw..(sy + 1) * sw];
            let dst_y0 = sy * k;
            // Expand first scaled row.
            let first_row_start = dst_y0 * bw;
            for (sx, &idx) in src_row.iter().enumerate() {
                let color = lut_xrgb[idx as usize];
                let x0 = first_row_start + sx * k;
                for dx in 0..k {
                    dst[x0 + dx] = color;
                }
            }
            // Duplicate the expanded row k-1 times.
            for dy in 1..k {
                let dst_start = (dst_y0 + dy) * bw;
                dst.copy_within(first_row_start..first_row_start + bw, dst_start);
            }
        }
    }

    /// Updates ONLY the animated pixels in an already-initialized `Xrgb8888` buffer.
    pub fn render_dirty_xrgb(&self, lut_xrgb: &[u32; 256], dst: &mut [u32]) {
        debug_assert_eq!(dst.len(), (self.buf_width * self.buf_height) as usize);
        let k = self.scale_factor as usize;
        if k == 1 {
            for (pos, idx) in self.animated() {
                dst[pos] = lut_xrgb[idx as usize];
            }
            return;
        }

        let bw = self.buf_width as usize;
        for (pos, idx) in self.animated() {
            let color = lut_xrgb[idx as usize];
            for dy in 0..k {
                let row_off = pos + dy * bw;
                for dx in 0..k {
                    dst[row_off + dx] = color;
                }
            }
        }
    }

    /// Renders the entire image into packed little-endian `Xrgb8888` bytes (`wl_shm::Format::Xrgb8888`).
    pub fn render_full_xrgb_bytes(&self, indices: &[u8], lut_xrgb: &[u32; 256], dst: &mut [u8]) {
        debug_assert_eq!(dst.len(), (self.buf_width * self.buf_height * 4) as usize);
        let k = self.scale_factor as usize;
        if k == 1 {
            for (px, &idx) in dst.chunks_exact_mut(4).zip(indices.iter()) {
                px.copy_from_slice(&lut_xrgb[idx as usize].to_ne_bytes());
            }
            return;
        }

        let sw = self.src_width as usize;
        let sh = self.src_height as usize;
        let row_bytes = self.buf_width as usize * 4;
        for sy in 0..sh {
            let src_row = &indices[sy * sw..(sy + 1) * sw];
            let dst_y0 = sy * k;
            let first_start = dst_y0 * row_bytes;
            for (sx, &idx) in src_row.iter().enumerate() {
                let bytes = lut_xrgb[idx as usize].to_ne_bytes();
                for dx in 0..k {
                    let off = first_start + (sx * k + dx) * 4;
                    dst[off..off + 4].copy_from_slice(&bytes);
                }
            }
            for dy in 1..k {
                let dst_start = (dst_y0 + dy) * row_bytes;
                dst.copy_within(first_start..first_start + row_bytes, dst_start);
            }
        }
    }

    /// Updates ONLY the animated pixels in an already-initialized `Xrgb8888` byte buffer.
    /// Uses precomputed destination offsets and specialized `1x`/`2x`/`3x` fast paths (zero divisions).
    pub fn render_dirty_xrgb_bytes(&self, lut_xrgb: &[u32; 256], dst: &mut [u8]) {
        debug_assert_eq!(dst.len(), (self.buf_width * self.buf_height * 4) as usize);
        let k = self.scale_factor as usize;
        let row_bytes = self.buf_width as usize * 4;

        match k {
            1 => {
                let mut lut_b = [[0u8; 4]; 256];
                for i in 0..256 {
                    lut_b[i] = lut_xrgb[i].to_ne_bytes();
                }
                for (off, idx) in self.animated().map(|(o, i)| (o * 4, i)) {
                    dst[off..off + 4].copy_from_slice(&lut_b[idx as usize]);
                }
            }
            2 => {
                let mut lut_pair = [[0u8; 8]; 256];
                for i in 0..256 {
                    let b = lut_xrgb[i].to_ne_bytes();
                    lut_pair[i] = [b[0], b[1], b[2], b[3], b[0], b[1], b[2], b[3]];
                }
                for (off, idx) in self.animated().map(|(o, i)| (o * 4, i)) {
                    let pair = &lut_pair[idx as usize];
                    dst[off..off + 8].copy_from_slice(pair);
                    let r1 = off + row_bytes;
                    dst[r1..r1 + 8].copy_from_slice(pair);
                }
            }
            3 => {
                let mut lut_triple = [[0u8; 12]; 256];
                for i in 0..256 {
                    let b = lut_xrgb[i].to_ne_bytes();
                    lut_triple[i] = [
                        b[0], b[1], b[2], b[3], b[0], b[1], b[2], b[3], b[0], b[1], b[2], b[3],
                    ];
                }
                for (off, idx) in self.animated().map(|(o, i)| (o * 4, i)) {
                    let triple = &lut_triple[idx as usize];
                    dst[off..off + 12].copy_from_slice(triple);
                    let r1 = off + row_bytes;
                    dst[r1..r1 + 12].copy_from_slice(triple);
                    let r2 = r1 + row_bytes;
                    dst[r2..r2 + 12].copy_from_slice(triple);
                }
            }
            _ => {
                for (off, idx) in self.animated().map(|(o, i)| (o * 4, i)) {
                    let bytes = lut_xrgb[idx as usize].to_ne_bytes();
                    for dy in 0..k {
                        let r = off + dy * row_bytes;
                        for dx in 0..k {
                            let p = r + dx * 4;
                            dst[p..p + 4].copy_from_slice(&bytes);
                        }
                    }
                }
            }
        }
    }

    /// Renders the entire image into tightly packed `RGBA8` bytes (handy for embedding in Daru or GIF export).
    pub fn render_full_rgba(&self, indices: &[u8], lut_rgb: &[[u8; 3]; 256], dst: &mut [u8]) {
        debug_assert_eq!(dst.len(), (self.buf_width * self.buf_height * 4) as usize);
        let k = self.scale_factor as usize;
        if k == 1 {
            for (px, &idx) in dst.chunks_exact_mut(4).zip(indices.iter()) {
                let rgb = lut_rgb[idx as usize];
                px[0] = rgb[0];
                px[1] = rgb[1];
                px[2] = rgb[2];
                px[3] = 255;
            }
            return;
        }

        let sw = self.src_width as usize;
        let sh = self.src_height as usize;
        let row_bytes = self.buf_width as usize * 4;
        for sy in 0..sh {
            let src_row = &indices[sy * sw..(sy + 1) * sw];
            let dst_y0 = sy * k;
            let first_start = dst_y0 * row_bytes;
            for (sx, &idx) in src_row.iter().enumerate() {
                let rgb = lut_rgb[idx as usize];
                for dx in 0..k {
                    let off = first_start + (sx * k + dx) * 4;
                    dst[off] = rgb[0];
                    dst[off + 1] = rgb[1];
                    dst[off + 2] = rgb[2];
                    dst[off + 3] = 255;
                }
            }
            for dy in 1..k {
                let dst_start = (dst_y0 + dy) * row_bytes;
                dst.copy_within(first_start..first_start + row_bytes, dst_start);
            }
        }
    }

    /// Updates ONLY the animated pixels in an already-initialized `RGBA8` byte buffer.
    pub fn render_dirty_rgba(&self, lut_rgb: &[[u8; 3]; 256], dst: &mut [u8]) {
        debug_assert_eq!(dst.len(), (self.buf_width * self.buf_height * 4) as usize);
        let k = self.scale_factor as usize;
        if k == 1 {
            for (pos, idx) in self.animated() {
                let rgb = lut_rgb[idx as usize];
                let off = pos * 4;
                dst[off] = rgb[0];
                dst[off + 1] = rgb[1];
                dst[off + 2] = rgb[2];
                dst[off + 3] = 255;
            }
            return;
        }

        let bw = self.buf_width as usize;
        for (pos, idx) in self.animated() {
            let rgb = lut_rgb[idx as usize];
            for dy in 0..k {
                let row = pos + dy * bw;
                for dx in 0..k {
                    let off = (row + dx) * 4;
                    dst[off] = rgb[0];
                    dst[off + 1] = rgb[1];
                    dst[off + 2] = rgb[2];
                    dst[off + 3] = 255;
                }
            }
        }
    }
}

/// Largest whole multiple of the source that fits the target, or 1 when the source is larger.
fn integer_multiple(src_w: u32, src_h: u32, target_w: u32, target_h: u32) -> u32 {
    (target_w / src_w.max(1)).min(target_h / src_h.max(1)).max(1)
}

/// Computes the source crop and the centered destination rect for a given `ScaleMode`.
///
/// `buf_w`/`buf_h` is the buffer, pre-scaled by `scale_factor`; `out_w`/`out_h` is the output in
/// logical units and `out_scale` its physical pixels per logical unit.
pub fn compute_viewport_transform(
    buf_w: u32,
    buf_h: u32,
    scale_factor: u32,
    out_w: u32,
    out_h: u32,
    out_scale: u32,
    mode: ScaleMode,
) -> ViewportTransform {
    let bw = buf_w.max(1) as f64;
    let bh = buf_h.max(1) as f64;
    let ow = out_w.max(1) as f64;
    let oh = out_h.max(1) as f64;

    match mode {
        ScaleMode::Cover => {
            let src_aspect = bw / bh;
            let out_aspect = ow / oh;
            let (src_x, src_y, src_w, src_h) = if src_aspect > out_aspect {
                // Buffer is wider than output -> crop left/right.
                let visible_w = bh * out_aspect;
                ((bw - visible_w) * 0.5, 0.0, visible_w, bh)
            } else {
                // Buffer is taller than output -> crop top/bottom.
                let visible_h = bw / out_aspect;
                (0.0, (bh - visible_h) * 0.5, bw, visible_h)
            };
            ViewportTransform {
                src_x,
                src_y,
                src_w: src_w.max(1.0),
                src_h: src_h.max(1.0),
                dst_x: 0,
                dst_y: 0,
                dst_w: out_w as i32,
                dst_h: out_h as i32,
            }
        }
        ScaleMode::Stretch => ViewportTransform {
            src_x: 0.0,
            src_y: 0.0,
            src_w: bw,
            src_h: bh,
            dst_x: 0,
            dst_y: 0,
            dst_w: out_w as i32,
            dst_h: out_h as i32,
        },
        ScaleMode::Contain => {
            let scale = (ow / bw).min(oh / bh);
            let dst_w = (bw * scale).round().max(1.0) as i32;
            let dst_h = (bh * scale).round().max(1.0) as i32;
            ViewportTransform {
                src_x: 0.0,
                src_y: 0.0,
                src_w: bw,
                src_h: bh,
                dst_x: (out_w as i32 - dst_w) / 2,
                dst_y: (out_h as i32 - dst_h) / 2,
                dst_w,
                dst_h,
            }
        }
        ScaleMode::Integer => {
            // Counted in physical pixels, so a scaled output still gets whole ones.
            let k = scale_factor.max(1);
            let s = out_scale.max(1);
            let (src_w, src_h) = ((buf_w / k).max(1), (buf_h / k).max(1));
            let (phys_w, phys_h) = (out_w.max(1) * s, out_h.max(1) * s);
            let multiple = integer_multiple(src_w, src_h, phys_w, phys_h);

            // A picture larger than the output is cropped around its center, not squeezed.
            let shown_w = (src_w * multiple).min(phys_w);
            let shown_h = (src_h * multiple).min(phys_h);
            let to_buffer = k as f64 / multiple as f64;
            let crop_w = shown_w as f64 * to_buffer;
            let crop_h = shown_h as f64 * to_buffer;

            let to_logical = |v: u32| ((v as f64 / s as f64).round() as i32).max(1);
            let (dst_w, dst_h) = (to_logical(shown_w), to_logical(shown_h));
            ViewportTransform {
                src_x: ((bw - crop_w) * 0.5).floor(),
                src_y: ((bh - crop_h) * 0.5).floor(),
                src_w: crop_w,
                src_h: crop_h,
                dst_x: (out_w as i32 - dst_w) / 2,
                dst_y: (out_h as i32 - dst_h) / 2,
                dst_w,
                dst_h,
            }
        }
    }
}

/// Merges contiguous dirty tiles row-by-row and then merges vertically identical spans.
fn merge_dirty_tiles(
    dirty_tiles: &[bool],
    tiles_x: usize,
    tiles_y: usize,
    tile_size: u32,
    src_width: u32,
    src_height: u32,
    scale_factor: u32,
) -> Vec<DamageRect> {
    let mut row_rects: Vec<DamageRect> = Vec::new();
    for ty in 0..tiles_y {
        let mut tx = 0;
        while tx < tiles_x {
            if !dirty_tiles[ty * tiles_x + tx] {
                tx += 1;
                continue;
            }
            let start = tx;
            while tx < tiles_x && dirty_tiles[ty * tiles_x + tx] {
                tx += 1;
            }
            let x0 = (start as u32) * tile_size;
            let x1 = ((tx as u32) * tile_size).min(src_width);
            let y0 = (ty as u32) * tile_size;
            let y1 = (((ty + 1) as u32) * tile_size).min(src_height);
            row_rects.push(DamageRect {
                x: x0 * scale_factor,
                y: y0 * scale_factor,
                width: (x1 - x0) * scale_factor,
                height: (y1 - y0) * scale_factor,
            });
        }
    }

    // Merge vertically stacked rectangles sharing exact x and width.
    let mut merged: Vec<DamageRect> = Vec::with_capacity(row_rects.len());
    for rect in row_rects {
        if let Some(prev) = merged
            .iter_mut()
            .find(|r| r.x == rect.x && r.width == rect.width && r.y + r.height == rect.y)
        {
            prev.height += rect.height;
        } else {
            merged.push(rect);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cycle::PaletteStepper;
    use crate::scene::{ColorCycle, CycleMode, SceneConfig};

    #[test]
    fn dirty_render_matches_full_render() {
        let mut base_palette = [[0u8; 3]; 256];
        base_palette[0] = [10, 20, 30];
        base_palette[10] = [255, 0, 0];
        base_palette[11] = [0, 255, 0];

        let mut indices = vec![0u8; 32 * 32];
        indices[3 * 32 + 5] = 10;
        indices[20 * 32 + 22] = 11;

        let scene = Scene {
            width: 32,
            height: 32,
            indices,
            base_palette,
            palette_len: 12,
            config: SceneConfig {
                cycles: vec![ColorCycle {
                    name: "c".into(),
                    low: 10,
                    high: 11,
                    rate: 2.0,
                    mode: CycleMode::Forward,
                }],
                ..SceneConfig::default()
            },
        };

        // 1x to 3x have their own fast paths, the rest share one.
        for k in 1..=5 {
            let mut stepper = PaletteStepper::from_scene(&scene);
            let renderer = DirtyRenderer::new(&scene, k);
            assert_eq!(renderer.animated_pixel_count(), 2);
            assert_eq!(renderer.damage_rects().len(), 1);

            stepper.step(0.0);
            let mut buf_dirty = vec![0u32; (renderer.buf_width() * renderer.buf_height()) as usize];
            let mut buf_full = vec![0u32; buf_dirty.len()];
            let mut bytes_dirty = vec![0u8; buf_dirty.len() * 4];
            let mut bytes_full = vec![0u8; buf_dirty.len() * 4];
            let mut rgba_dirty = vec![0u8; buf_dirty.len() * 4];
            let mut rgba_full = vec![0u8; buf_dirty.len() * 4];
            renderer.render_full_xrgb(&scene.indices, &stepper.lut_xrgb, &mut buf_dirty);
            renderer.render_full_xrgb_bytes(&scene.indices, &stepper.lut_xrgb, &mut bytes_dirty);
            renderer.render_full_rgba(&scene.indices, &stepper.lut_rgb, &mut rgba_dirty);

            stepper.step(0.35);
            renderer.render_dirty_xrgb(&stepper.lut_xrgb, &mut buf_dirty);
            renderer.render_full_xrgb(&scene.indices, &stepper.lut_xrgb, &mut buf_full);
            renderer.render_dirty_xrgb_bytes(&stepper.lut_xrgb, &mut bytes_dirty);
            renderer.render_full_xrgb_bytes(&scene.indices, &stepper.lut_xrgb, &mut bytes_full);
            renderer.render_dirty_rgba(&stepper.lut_rgb, &mut rgba_dirty);
            renderer.render_full_rgba(&scene.indices, &stepper.lut_rgb, &mut rgba_full);
            assert_eq!(rgba_dirty, rgba_full);
            assert_eq!(buf_dirty, buf_full);
            assert_eq!(bytes_dirty, bytes_full);
        }
    }

    #[test]
    fn cover_viewport_crops_excess_axis() {
        // 4:3 buffer on 16:9 screen crops top/bottom.
        let vt = compute_viewport_transform(640, 480, 1, 1920, 1080, 1, ScaleMode::Cover);
        assert!((vt.src_w - 640.0).abs() < 1e-3);
        assert!((vt.src_h - 360.0).abs() < 1e-3);
        assert!((vt.src_y - 60.0).abs() < 1e-3);
        assert_eq!(vt.dst_w, 1920);
        assert_eq!(vt.dst_h, 1080);
    }

    #[test]
    fn contain_is_centered() {
        // 3:2 picture on a 16:9 screen leaves bars left and right.
        let vt = compute_viewport_transform(1280, 852, 2, 2560, 1440, 1, ScaleMode::Contain);
        assert_eq!((vt.dst_x, vt.dst_y, vt.dst_w, vt.dst_h), (198, 0, 2163, 1440));
    }

    #[test]
    fn integer_uses_the_largest_whole_multiple_centered() {
        let k = DirtyRenderer::choose_scale_factor(480, 270, 2560, 1440, true, ScaleMode::Integer);
        assert_eq!(k, 5);
        // The multiple is the same whether the buffer is pre-scaled or not.
        for k in [1, k] {
            let vt = compute_viewport_transform(480 * k, 270 * k, k, 2560, 1440, 1, ScaleMode::Integer);
            assert_eq!((vt.dst_x, vt.dst_y, vt.dst_w, vt.dst_h), (80, 45, 2400, 1350));
            assert_eq!((vt.src_x, vt.src_w), (0.0, (480 * k) as f64));
        }
        // The same screen at scale 2 is half as large in logical units.
        let vt = compute_viewport_transform(480 * 5, 270 * 5, 5, 1280, 720, 2, ScaleMode::Integer);
        assert_eq!((vt.dst_x, vt.dst_y, vt.dst_w, vt.dst_h), (40, 22, 1200, 675));
    }

    #[test]
    fn integer_crops_a_picture_larger_than_the_screen() {
        let vt = compute_viewport_transform(2560, 1600, 1, 1920, 1080, 1, ScaleMode::Integer);
        assert_eq!((vt.dst_x, vt.dst_y, vt.dst_w, vt.dst_h), (0, 0, 1920, 1080));
        assert_eq!((vt.src_x, vt.src_y, vt.src_w, vt.src_h), (320.0, 260.0, 1920.0, 1080.0));
    }
}
