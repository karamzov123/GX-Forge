//! In-race minimap data (Rung 3m).
//!
//! The minimap is the stage GMA model whose name matches `C??_MAP`
//! (`fn_1_791B0` checks bytes 0, 3..=7), a HUD sprite drawn from its two
//! texture configs (`fn_1_7926C`). Player markers are projected through a
//! per-course perspective camera, a 0x1c-byte record at main.rel `.data`
//! (section 5) + 0x1DFB0, indexed by course id (0 for ids >= 0x2e):
//! `{fov_degrees, eye[3], target[3]}` passed to `PSMTXLookAtNoUp`. The retail
//! map image is a render from that camera: all 182 COURSE01 checkpoints land
//! on the road in `st01.tpl` texture 39 with 64 pixels per NDC unit.

use crate::{Error, Result};

const CAMERA_TABLE: usize = 0x1dfb0;
const CAMERA_RECORD: usize = 0x1c;
const DATA_SECTION: usize = 5;

/// A course's minimap camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapCamera {
    pub fov_degrees: f32,
    pub eye: [f32; 3],
    pub target: [f32; 3],
}

fn be_u32(bytes: &[u8], at: usize) -> Result<u32> {
    at.checked_add(4)
        .and_then(|end| bytes.get(at..end))
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| Error::Coli(format!("main.rel read at {at:#x} is out of range")))
}

/// Read course `course`'s minimap camera from a decoded `main.rel`.
pub fn camera(main_rel: &[u8], course: u16) -> Result<MinimapCamera> {
    let sections = be_u32(main_rel, 0x0c)? as usize;
    let table = be_u32(main_rel, 0x10)? as usize;
    if sections <= DATA_SECTION {
        return Err(Error::Coli("main.rel has no data section".into()));
    }
    let entry = table + 8 * DATA_SECTION;
    let (offset, size) = ((be_u32(main_rel, entry)? & !1) as usize, be_u32(main_rel, entry + 4)? as usize);
    let index = if course < 0x2e { course as usize } else { 0 };
    let at = CAMERA_TABLE + CAMERA_RECORD * index;
    if at + CAMERA_RECORD > size {
        return Err(Error::Coli("minimap camera table is outside the data section".into()));
    }
    let f = |k: usize| be_u32(main_rel, offset + at + 4 * k).map(f32::from_bits);
    let camera = MinimapCamera {
        fov_degrees: f(0)?,
        eye: [f(1)?, f(2)?, f(3)?],
        target: [f(4)?, f(5)?, f(6)?],
    };
    if !(camera.fov_degrees > 0.0 && camera.fov_degrees < 180.0) || camera.eye == camera.target {
        return Err(Error::Coli(format!("course {course} has no usable minimap camera")));
    }
    Ok(camera)
}

impl MinimapCamera {
    fn basis(&self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let sub = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|k| f64::from(a[k]) - f64::from(b[k]));
        let norm = |v: [f64; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
            v.map(|x| x / l)
        };
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let forward = norm(sub(self.target, self.eye));
        let right = norm(cross(forward, [0.0, 1.0, 0.0]));
        (forward, right, cross(right, forward))
    }

    /// Normalized view coordinates of a world point (x right, y up, both
    /// −1..1 across the view), or `None` behind the camera.
    pub fn project(&self, point: [f32; 3]) -> Option<[f32; 2]> {
        let (forward, right, up) = self.basis();
        let d = [0, 1, 2].map(|k| f64::from(point[k]) - f64::from(self.eye[k]));
        let dot = |a: [f64; 3]| a[0] * d[0] + a[1] * d[1] + a[2] * d[2];
        let depth = dot(forward);
        if depth <= 1e-3 {
            return None;
        }
        let t = (f64::from(self.fov_degrees) / 2.0).to_radians().tan();
        Some([(dot(right) / depth / t) as f32, (dot(up) / depth / t) as f32])
    }

    /// The point on the camera's axis at height `y`.
    pub fn axis_at_height(&self, y: f32) -> [f32; 3] {
        let (forward, _, _) = self.basis();
        let s = if forward[1].abs() > 1e-9 { (f64::from(y) - f64::from(self.eye[1])) / forward[1] } else { 0.0 };
        [0, 1, 2].map(|k| (f64::from(self.eye[k]) + forward[k] * s) as f32)
    }
}

/// Map pixels per NDC unit on the 128-pixel retail map textures.
pub const PIXELS_PER_NDC: f32 = 64.0;

/// Encode an 8-bit intensity image as GX I4 (8x8 tiles, high nibble first).
pub fn encode_i4(width: usize, height: usize, intensity: &[u8]) -> Result<Vec<u8>> {
    if intensity.len() != width * height {
        return Err(Error::Coli("I4 image size mismatch".into()));
    }
    let mut out = Vec::with_capacity(width.div_ceil(8) * height.div_ceil(8) * 32);
    for by in (0..height.max(1)).step_by(8) {
        for bx in (0..width.max(1)).step_by(8) {
            for y in by..by + 8 {
                for x in (bx..bx + 8).step_by(2) {
                    let px = |x: usize| if x < width && y < height { intensity[y * width + x] >> 4 } else { 0 };
                    out.push((px(x) << 4) | px(x + 1));
                }
            }
        }
    }
    Ok(out)
}

/// Decode level 0 of a GX I4 texture to 8-bit intensity (nibble × 17).
pub fn decode_i4(width: usize, height: usize, data: &[u8]) -> Result<Vec<u8>> {
    let (bw, bh) = (width.div_ceil(8), height.div_ceil(8));
    if data.len() < bw * bh * 32 {
        return Err(Error::Coli("I4 texture data is truncated".into()));
    }
    let mut out = vec![0u8; width * height];
    for (block, tile) in data.chunks(32).take(bw * bh).enumerate() {
        let (bx, by) = (block % bw * 8, block / bw * 8);
        for (i, byte) in tile.iter().enumerate() {
            let (x, y) = (bx + (i % 4) * 2, by + i / 4);
            for (dx, v) in [(0, byte >> 4), (1, byte & 15)] {
                if x + dx < width && y < height {
                    out[y * width + x + dx] = v * 17;
                }
            }
        }
    }
    Ok(out)
}

/// Halve an image (box filter), `channels` bytes per pixel.
///
/// For RGBA (`channels == 4`), RGB channels are weighted by alpha so fully
/// transparent pixels never bleed dark or arbitrary colors into opaque edges.
fn halve(width: usize, height: usize, channels: usize, image: &[u8]) -> (usize, usize, Vec<u8>) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut out = vec![0u8; w * h * channels];
    for y in 0..h {
        for x in 0..w {
            let samples = [
                (2 * x, 2 * y),
                (2 * x + 1, 2 * y),
                (2 * x, 2 * y + 1),
                (2 * x + 1, 2 * y + 1),
            ];
            if channels == 4 {
                let mut sum_rgb = [0u32; 3];
                let mut plain_rgb = [0u32; 3];
                let mut sum_a = 0u32;
                let mut n = 0u32;
                for (sx, sy) in samples {
                    if sx < width && sy < height {
                        let base = (sy * width + sx) * 4;
                        let a = u32::from(image[base + 3]);
                        sum_a += a;
                        for c in 0..3 {
                            let v = u32::from(image[base + c]);
                            sum_rgb[c] += v * a;
                            plain_rgb[c] += v;
                        }
                        n += 1;
                    }
                }
                let dst = (y * w + x) * 4;
                for c in 0..3 {
                    out[dst + c] = sum_rgb[c]
                        .checked_div(sum_a)
                        .unwrap_or_else(|| plain_rgb[c] / n.max(1)) as u8;
                }
                out[dst + 3] = (sum_a / n.max(1)) as u8;
            } else {
                for c in 0..channels {
                    let mut sum = 0u32;
                    let mut n = 0u32;
                    for (sx, sy) in samples {
                        if sx < width && sy < height {
                            sum += u32::from(image[(sy * width + sx) * channels + c]);
                            n += 1;
                        }
                    }
                    out[(y * w + x) * channels + c] = (sum / n.max(1)) as u8;
                }
            }
        }
    }
    (w, h, out)
}

/// A texture and its mip chain (`levels` levels), each level padded to whole
/// 8x8 blocks, as stored in retail stage TPLs.
pub fn i4_chain(width: usize, height: usize, intensity: &[u8], levels: usize) -> Result<Vec<u8>> {
    let (mut w, mut h, mut image) = (width, height, intensity.to_vec());
    let mut out = Vec::new();
    for level in 0..levels {
        if level > 0 {
            (w, h, image) = halve(w, h, 1, &image);
        }
        out.extend(encode_i4(w, h, &image)?);
    }
    Ok(out)
}

/// CMPR version of [`i4_chain`] from RGBA pixels.
pub fn cmpr_chain(width: usize, height: usize, rgba: &[u8], levels: usize) -> Result<Vec<u8>> {
    let (mut w, mut h, mut image) = (width, height, rgba.to_vec());
    let mut out = Vec::new();
    for level in 0..levels {
        if level > 0 {
            (w, h, image) = halve(w, h, 4, &image);
        }
        let dims = |v: usize| u16::try_from(v).map_err(|_| Error::Coli("texture too large".into()));
        out.extend(crate::tpl::encode_cmpr(dims(w)?, dims(h)?, &image)?);
    }
    Ok(out)
}

/// A stage TPL texture descriptor (`4 + 16 * index`): format, data offset,
/// width, height, mip levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureSlot {
    pub format: u32,
    pub offset: usize,
    pub width: usize,
    pub height: usize,
    pub levels: usize,
}

pub fn texture_slot(tpl: &[u8], index: usize) -> Result<TextureSlot> {
    let count = be_u32(tpl, 0)? as usize;
    if index >= count {
        return Err(Error::Coli(format!("stage TPL has no texture {index}")));
    }
    let at = 4 + 16 * index;
    let dims = be_u32(tpl, at + 8)?;
    let levels = tpl.get(at + 12..at + 14).map(|b| u16::from_be_bytes([b[0], b[1]])).unwrap_or(0);
    Ok(TextureSlot {
        format: be_u32(tpl, at)?,
        offset: be_u32(tpl, at + 4)? as usize,
        width: (dims >> 16) as usize,
        height: (dims & 0xffff) as usize,
        levels: usize::from(levels).max(1),
    })
}

/// Replace texture `index`'s data in place with `data` (same format and
/// size as the descriptor promises, so the file keeps its length).
pub fn replace_texture(tpl: &[u8], index: usize, data: &[u8]) -> Result<Vec<u8>> {
    let slot = texture_slot(tpl, index)?;
    let end = slot
        .offset
        .checked_add(data.len())
        .filter(|&end| end <= tpl.len())
        .ok_or_else(|| Error::Coli(format!("texture {index} data runs past the TPL")))?;
    // No other texture may start inside the replaced range.
    let count = be_u32(tpl, 0)? as usize;
    for other in 0..count {
        let o = texture_slot(tpl, other)?;
        if other != index && o.offset > slot.offset && o.offset < end {
            return Err(Error::Coli(format!("texture {index} data would overwrite texture {other}")));
        }
    }
    let mut out = tpl.to_vec();
    out[slot.offset..end].copy_from_slice(data);
    Ok(out)
}
