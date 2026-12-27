//! Deluxe Paint IFF/ILBM and IFF/PBM (`.lbm`, `.bbm`, `.iff`) decoder.
//!
//! Supports:
//! - Both `ILBM` (Amiga interleaved bitplanes, 1–8 planes) and `PBM ` (DOS Deluxe Paint IIe chunky 8-bit)
//! - Uncompressed and `ByteRun1` (PackBits RLE) `BODY` chunks
//! - `CMAP` palettes (with automatic 4-bit OCS/ECS Amiga nibble scaling detection)
//! - `CRNG` (Deluxe Paint) and `CCRT` (Graphicraft) color-cycling range chunks

use std::fs;
use std::path::Path;

use crate::error::{Error, Result};
use crate::scene::{ColorCycle, CycleMode, Scene, SceneConfig};

/// Loads a Deluxe Paint IFF/ILBM or IFF/PBM file into a `Scene`.
pub fn load_ilbm(path: &Path) -> Result<Scene> {
    let data = fs::read(path)?;
    parse_ilbm(&data)
}

/// Parses raw IFF/ILBM or IFF/PBM bytes into a `Scene`.
pub fn parse_ilbm(data: &[u8]) -> Result<Scene> {
    if data.len() < 12 || &data[0..4] != b"FORM" {
        return Err(Error::InvalidScene(
            "not a valid IFF file (missing FORM header)".into(),
        ));
    }

    let form_size = read_be_u32(data, 4)? as usize;
    let form_type = &data[8..12];
    let is_pbm = match form_type {
        b"ILBM" => false,
        b"PBM " => true,
        other => {
            return Err(Error::InvalidScene(format!(
                "unsupported IFF form type '{}' (expected ILBM or 'PBM ')",
                String::from_utf8_lossy(other)
            )));
        }
    };

    let end = (8 + form_size).min(data.len());
    let mut pos = 12usize;

    let mut bmhd: Option<Bmhd> = None;
    let mut base_palette = [[0u8; 3]; 256];
    let mut palette_len = 0usize;
    let mut cycles: Vec<ColorCycle> = Vec::new();
    let mut body: Option<&[u8]> = None;

    while pos + 8 <= end {
        let id = &data[pos..pos + 4];
        let chunk_len = read_be_u32(data, pos + 4)? as usize;
        let chunk_start = pos + 8;
        let chunk_end = chunk_start.saturating_add(chunk_len);
        if chunk_end > data.len() {
            return Err(Error::InvalidScene(format!(
                "truncated IFF chunk '{}'",
                String::from_utf8_lossy(id)
            )));
        }
        let chunk = &data[chunk_start..chunk_end];

        match id {
            b"BMHD" => {
                bmhd = Some(parse_bmhd(chunk)?);
            }
            b"CMAP" => {
                let count = (chunk.len() / 3).min(256);
                let mut all_low_zero = count > 0;
                for i in 0..count {
                    let r = chunk[i * 3];
                    let g = chunk[i * 3 + 1];
                    let b = chunk[i * 3 + 2];
                    if (r & 0x0F) != 0 || (g & 0x0F) != 0 || (b & 0x0F) != 0 {
                        all_low_zero = false;
                    }
                    base_palette[i] = [r, g, b];
                }
                // Classic 4-bit Amiga OCS/ECS CMAP stores colors in the upper nibble only.
                if all_low_zero {
                    for rgb in &mut base_palette[..count] {
                        rgb[0] |= rgb[0] >> 4;
                        rgb[1] |= rgb[1] >> 4;
                        rgb[2] |= rgb[2] >> 4;
                    }
                }
                palette_len = count;
            }
            b"CRNG" => {
                if let Some(cycle) = parse_crng(chunk, cycles.len()) {
                    cycles.push(cycle);
                }
            }
            b"CCRT" => {
                if let Some(cycle) = parse_ccrt(chunk, cycles.len()) {
                    cycles.push(cycle);
                }
            }
            b"BODY" => {
                body = Some(chunk);
            }
            _ => {}
        }

        // IFF chunks are word-aligned (2-byte boundary).
        pos = chunk_end + (chunk_len & 1);
    }

    let bmhd = bmhd.ok_or_else(|| Error::InvalidScene("IFF missing BMHD chunk".into()))?;
    let body = body.ok_or_else(|| Error::InvalidScene("IFF missing BODY chunk".into()))?;

    if bmhd.width == 0 || bmhd.height == 0 {
        return Err(Error::InvalidScene("IFF has zero width or height".into()));
    }
    if bmhd.n_planes == 0 || bmhd.n_planes > 8 {
        return Err(Error::InvalidScene(format!(
            "unsupported IFF bitplane depth {} (expected 1..=8 indexed)",
            bmhd.n_planes
        )));
    }
    if palette_len == 0 {
        palette_len = (1usize << bmhd.n_planes).min(256);
    }

    let w = bmhd.width as usize;
    let h = bmhd.height as usize;

    let expected_raw_len = if is_pbm {
        let row_bytes = w + (w & 1);
        row_bytes * h
    } else {
        let plane_row_bytes = w.div_ceil(16) * 2;
        let total_planes = bmhd.n_planes as usize + usize::from(bmhd.masking == 1);
        plane_row_bytes * total_planes * h
    };

    let unpacked: Vec<u8> = match bmhd.compression {
        0 => body.to_vec(),
        1 => decompress_byterun1(body, expected_raw_len)?,
        other => {
            return Err(Error::InvalidScene(format!(
                "unsupported IFF compression mode {other} (expected 0 or 1)"
            )));
        }
    };

    let indices = if is_pbm {
        decode_pbm(&unpacked, w, h)?
    } else {
        decode_ilbm_bitplanes(&unpacked, w, h, bmhd.n_planes, bmhd.masking == 1)?
    };

    let config = SceneConfig {
        cycles,
        ..SceneConfig::default()
    };

    Ok(Scene {
        width: bmhd.width as u32,
        height: bmhd.height as u32,
        indices,
        base_palette,
        palette_len,
        config,
    })
}

struct Bmhd {
    width: u16,
    height: u16,
    n_planes: u8,
    masking: u8,
    compression: u8,
}

fn parse_bmhd(chunk: &[u8]) -> Result<Bmhd> {
    if chunk.len() < 12 {
        return Err(Error::InvalidScene("truncated BMHD chunk".into()));
    }
    Ok(Bmhd {
        width: read_be_u16(chunk, 0)?,
        height: read_be_u16(chunk, 2)?,
        n_planes: chunk[8],
        masking: chunk[9],
        compression: chunk[10],
    })
}

fn parse_crng(chunk: &[u8], idx: usize) -> Option<ColorCycle> {
    if chunk.len() < 8 {
        return None;
    }
    let rate_raw = i16::from_be_bytes([chunk[2], chunk[3]]);
    let flags = i16::from_be_bytes([chunk[4], chunk[5]]);
    let low = chunk[6];
    let high = chunk[7];

    let active = (flags & 1) != 0;
    if !active || rate_raw <= 0 || low >= high {
        return None;
    }

    // Deluxe Paint CRNG standard: 16384 = 60 steps/sec.
    let rate = (rate_raw as f32) * 60.0 / 16384.0;
    let mode = if (flags & 2) != 0 {
        CycleMode::Reverse
    } else {
        CycleMode::Forward
    };

    Some(ColorCycle {
        name: format!("crng_{idx}"),
        low,
        high,
        rate,
        mode,
    })
}

fn parse_ccrt(chunk: &[u8], idx: usize) -> Option<ColorCycle> {
    if chunk.len() < 12 {
        return None;
    }
    let direction = i16::from_be_bytes([chunk[0], chunk[1]]);
    let low = chunk[2];
    let high = chunk[3];
    let secs = i32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
    let usecs = i32::from_be_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);

    if direction == 0 || low >= high {
        return None;
    }
    let period = (secs as f64) + (usecs as f64) / 1_000_000.0;
    if period <= 1e-6 {
        return None;
    }
    let mode = if direction < 0 {
        CycleMode::Reverse
    } else {
        CycleMode::Forward
    };

    Some(ColorCycle {
        name: format!("ccrt_{idx}"),
        low,
        high,
        rate: (1.0 / period) as f32,
        mode,
    })
}

fn decompress_byterun1(src: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len);
    let mut i = 0usize;
    while i < src.len() && out.len() < expected_len {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = (n as usize) + 1;
            if i + count > src.len() {
                // Tolerate slight trailing truncation at end of image if mostly complete.
                out.extend_from_slice(&src[i..]);
                break;
            }
            out.extend_from_slice(&src[i..i + count]);
            i += count;
        } else if n != -128 {
            let count = (-(n as i32) as usize) + 1;
            if i >= src.len() {
                break;
            }
            let val = src[i];
            i += 1;
            out.resize(out.len() + count, val);
        }
    }
    Ok(out)
}

fn decode_pbm(raw: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    // Some DOS PBM writers pad odd widths to an even byte boundary; handle both padded and exact.
    let padded_row = w + (w & 1);
    let stride = if raw.len() >= padded_row * h {
        padded_row
    } else if raw.len() >= w * h {
        w
    } else {
        return Err(Error::InvalidScene(format!(
            "truncated PBM BODY: got {} bytes, expected at least {}",
            raw.len(),
            w * h
        )));
    };

    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let start = y * stride;
        out.extend_from_slice(&raw[start..start + w]);
    }
    Ok(out)
}

fn decode_ilbm_bitplanes(
    raw: &[u8],
    w: usize,
    h: usize,
    n_planes: u8,
    has_mask_plane: bool,
) -> Result<Vec<u8>> {
    let plane_row_bytes = w.div_ceil(16) * 2;
    let total_planes = n_planes as usize + usize::from(has_mask_plane);
    let scanline_bytes = plane_row_bytes * total_planes;

    if raw.len() < scanline_bytes * h {
        return Err(Error::InvalidScene(format!(
            "truncated ILBM BODY: got {} bytes, expected {}",
            raw.len(),
            scanline_bytes * h
        )));
    }

    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let scanline = &raw[y * scanline_bytes..(y + 1) * scanline_bytes];
        let dst_row = &mut out[y * w..(y + 1) * w];
        for p in 0..(n_planes as usize) {
            let plane = &scanline[p * plane_row_bytes..(p + 1) * plane_row_bytes];
            let bit_val = 1u8 << p;
            for x in 0..w {
                let byte = plane[x >> 3];
                let mask = 0x80 >> (x & 7);
                if (byte & mask) != 0 {
                    dst_row[x] |= bit_val;
                }
            }
        }
    }
    Ok(out)
}

fn read_be_u16(b: &[u8], off: usize) -> Result<u16> {
    if off + 2 > b.len() {
        return Err(Error::InvalidScene("unexpected EOF reading u16".into()));
    }
    Ok(u16::from_be_bytes([b[off], b[off + 1]]))
}

fn read_be_u32(b: &[u8], off: usize) -> Result<u32> {
    if off + 4 > b.len() {
        return Err(Error::InvalidScene("unexpected EOF reading u32".into()));
    }
    Ok(u32::from_be_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_chunk(buf: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
        buf.extend_from_slice(id);
        buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        buf.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            buf.push(0);
        }
    }

    fn build_form(form_type: &[u8; 4], chunks: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"FORM");
        out.extend_from_slice(&((chunks.len() + 4) as u32).to_be_bytes());
        out.extend_from_slice(form_type);
        out.extend_from_slice(chunks);
        out
    }

    #[test]
    fn parses_pbm_with_byterun1_and_crng() {
        let mut chunks = Vec::new();
        // BMHD: 4x2, 8 planes, masking=0, compression=1 (ByteRun1)
        let mut bmhd = vec![0u8; 20];
        bmhd[0..2].copy_from_slice(&4u16.to_be_bytes());
        bmhd[2..4].copy_from_slice(&2u16.to_be_bytes());
        bmhd[8] = 8;
        bmhd[10] = 1;
        push_chunk(&mut chunks, b"BMHD", &bmhd);

        // CMAP: 4 colors
        let cmap = [10, 20, 30, 40, 50, 60, 100, 150, 200, 250, 250, 255];
        push_chunk(&mut chunks, b"CMAP", &cmap);

        // CRNG: active + reverse, rate = 2731 (~10 steps/sec), range 2..=3
        let mut crng = [0u8; 8];
        crng[2..4].copy_from_slice(&2731i16.to_be_bytes());
        crng[4..6].copy_from_slice(&3i16.to_be_bytes()); // active(1) | reverse(2)
        crng[6] = 2;
        crng[7] = 3;
        push_chunk(&mut chunks, b"CRNG", &crng);

        // BODY (ByteRun1): literal [0, 1, 2, 3], then repeat 2 four times
        let body = [3u8, 0, 1, 2, 3, (-3i8) as u8, 2];
        push_chunk(&mut chunks, b"BODY", &body);

        let iff = build_form(b"PBM ", &chunks);
        let scene = parse_ilbm(&iff).unwrap();

        assert_eq!(scene.width, 4);
        assert_eq!(scene.height, 2);
        assert_eq!(scene.indices, vec![0, 1, 2, 3, 2, 2, 2, 2]);
        assert_eq!(scene.palette_len, 4);
        assert_eq!(scene.base_palette[3], [250, 250, 255]);
        assert_eq!(scene.config.cycles.len(), 1);
        assert_eq!(scene.config.cycles[0].low, 2);
        assert_eq!(scene.config.cycles[0].high, 3);
        assert_eq!(scene.config.cycles[0].mode, CycleMode::Reverse);
        assert!((scene.config.cycles[0].rate - 10.0).abs() < 0.05);
    }

    #[test]
    fn parses_ilbm_bitplanes_and_amiga_4bit_cmap() {
        let mut chunks = Vec::new();
        // BMHD: 2x1, 2 planes, uncompressed
        let mut bmhd = vec![0u8; 20];
        bmhd[0..2].copy_from_slice(&2u16.to_be_bytes());
        bmhd[2..4].copy_from_slice(&1u16.to_be_bytes());
        bmhd[8] = 2;
        bmhd[10] = 0;
        push_chunk(&mut chunks, b"BMHD", &bmhd);

        // 4-bit Amiga CMAP (low nibbles all 0 -> auto-scaled to 0xFF)
        let cmap = [0x00, 0x00, 0x00, 0xF0, 0x00, 0x00, 0x00, 0xF0, 0x00, 0xF0, 0xF0, 0xF0];
        push_chunk(&mut chunks, b"CMAP", &cmap);

        // Bitplanes for 2 pixels [index 3 (0b11), index 2 (0b10)]:
        // plane 0 (LSB): bit0=1, bit1=0 -> 0b1000_0000, 0x00 (word-aligned)
        // plane 1 (MSB): bit0=1, bit1=1 -> 0b1100_0000, 0x00 (word-aligned)
        let body = [0b1000_0000, 0x00, 0b1100_0000, 0x00];
        push_chunk(&mut chunks, b"BODY", &body);

        let iff = build_form(b"ILBM", &chunks);
        let scene = parse_ilbm(&iff).unwrap();

        assert_eq!(scene.indices, vec![3, 2]);
        assert_eq!(scene.base_palette[3], [255, 255, 255]);
    }
}
