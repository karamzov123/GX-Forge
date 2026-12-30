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
/// Records in the table.
const CAMERAS: u16 = 0x2e;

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

/// Where `course`'s record starts in a decoded `main.rel`.
fn record_at(main_rel: &[u8], course: u16) -> Result<usize> {
    let sections = be_u32(main_rel, 0x0c)? as usize;
    let table = be_u32(main_rel, 0x10)? as usize;
    if sections <= DATA_SECTION {
        return Err(Error::Coli("main.rel has no data section".into()));
    }
    let entry = table + 8 * DATA_SECTION;
    let (offset, size) = ((be_u32(main_rel, entry)? & !1) as usize, be_u32(main_rel, entry + 4)? as usize);
    let index = if has_own_camera(course) { course as usize } else { 0 };
    let at = CAMERA_TABLE + CAMERA_RECORD * index;
    let start = offset.saturating_add(at);
    if at + CAMERA_RECORD > size || start.saturating_add(CAMERA_RECORD) > main_rel.len() {
        return Err(Error::Coli("minimap camera table is outside the data section".into()));
    }
    Ok(start)
}

/// Read course `course`'s minimap camera from a decoded `main.rel`.
pub fn camera(main_rel: &[u8], course: u16) -> Result<MinimapCamera> {
    let at = record_at(main_rel, course)?;
    let f = |k: usize| be_u32(main_rel, at + 4 * k).map(f32::from_bits);
    let camera = MinimapCamera {
        fov_degrees: f(0)?,
        eye: [f(1)?, f(2)?, f(3)?],
        target: [f(4)?, f(5)?, f(6)?],
    };
    if !camera.is_usable() {
        return Err(Error::Coli(format!("course {course} has no usable minimap camera")));
    }
    Ok(camera)
}

impl MinimapCamera {
    fn is_usable(&self) -> bool {
        self.fov_degrees > 0.0 && self.fov_degrees < 180.0 && self.eye != self.target
    }

    fn basis(&self) -> ([f64; 3], [f64; 3], [f64; 3]) {
        let sub = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|k| f64::from(a[k]) - f64::from(b[k]));
        let norm = |v: [f64; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
            v.map(|x| x / l)
        };
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let forward = norm(sub(self.target, self.eye));
        // Straight down (slots 25, 40, 41 and 42) the game turns the camera by
        // no angle: x is right and -z up.
        let level = forward[0].hypot(forward[2]) > 1e-6;
        let right = if level { norm(cross(forward, [0.0, 1.0, 0.0])) } else { [1.0, 0.0, 0.0] };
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

    /// This camera moved, looking the same way, to where all of `points` fill
    /// `share` of its view (1 is to the edge). As it is when there is none.
    pub fn fitted(&self, points: &[[f32; 3]], share: f32) -> MinimapCamera {
        if points.is_empty() {
            return *self;
        }
        let (forward, right, up) = self.basis();
        let open = (f64::from(self.fov_degrees) / 2.0).to_radians().tan();
        let mut at = [0, 1, 2].map(|k| points.iter().map(|p| f64::from(p[k])).sum::<f64>() / points.len() as f64);
        let reach = points.iter().map(|p| (0..3).map(|k| (f64::from(p[k]) - at[k]).powi(2)).sum::<f64>().sqrt()).fold(1.0, f64::max);
        // From outside the ball round them all, every point is in front.
        let nearest = 1.05 * reach;
        let mut away = nearest.max(reach / open);
        let placed = |at: [f64; 3], away: f64| MinimapCamera {
            fov_degrees: self.fov_degrees,
            eye: [0, 1, 2].map(|k| (at[k] - away * forward[k]) as f32),
            target: at.map(|v| v as f32),
        };
        // Centre what is seen and go in or out until it fills its share.
        for _ in 0..40 {
            let camera = placed(at, away);
            let seen = points.iter().filter_map(|&p| camera.project(p)).map(|p| p.map(f64::from));
            let [x0, y0, x1, y1] = seen.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |e, [x, y]| [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)]);
            let (x, y) = ((x0 + x1) / 2.0 * open * away, (y0 + y1) / 2.0 * open * away);
            at = [0, 1, 2].map(|k| at[k] + x * right[k] + y * up[k]);
            away = (away * ((x1 - x0).max(y1 - y0) / 2.0 / f64::from(share)).max(0.1)).max(nearest);
        }
        placed(at, away)
    }

    /// The point on the camera's axis at height `y`.
    pub fn axis_at_height(&self, y: f32) -> [f32; 3] {
        let (forward, _, _) = self.basis();
        let s = if forward[1].abs() > 1e-9 { (f64::from(y) - f64::from(self.eye[1])) / forward[1] } else { 0.0 };
        [0, 1, 2].map(|k| (f64::from(self.eye[k]) + forward[k] * s) as f32)
    }
}

/// Whether `course` has a camera record of its own (later ids use course 0's).
pub fn has_own_camera(course: u16) -> bool {
    course < CAMERAS
}

/// Write `course`'s camera into a decoded `main.rel`; its length stays.
pub fn set_camera(main_rel: &mut [u8], course: u16, camera: &MinimapCamera) -> Result<()> {
    let [e0, e1, e2] = camera.eye;
    let [t0, t1, t2] = camera.target;
    let record = [camera.fov_degrees, e0, e1, e2, t0, t1, t2];
    if !has_own_camera(course) || record.iter().any(|v| !v.is_finite()) || !camera.is_usable() {
        return Err(Error::Coli(format!("course {course} cannot be given this minimap camera")));
    }
    let at = record_at(main_rel, course)?;
    for (k, value) in record.iter().enumerate() {
        main_rel[at + 4 * k..at + 4 * k + 4].copy_from_slice(&value.to_be_bytes());
    }
    Ok(())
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

/// RGB5A3 version of [`i4_chain`] from RGBA pixels: opaque ones have 5 bits
/// a colour, the others 4 and 3 of alpha.
pub fn rgb5a3_chain(width: usize, height: usize, rgba: &[u8], levels: usize) -> Vec<u8> {
    let (mut w, mut h, mut image) = (width, height, rgba.to_vec());
    let mut out = Vec::new();
    for level in 0..levels {
        if level > 0 {
            (w, h, image) = halve(w, h, 4, &image);
        }
        for (by, bx) in (0..h.div_ceil(4)).flat_map(|by| (0..w.div_ceil(4)).map(move |bx| (by, bx))) {
            for (y, x) in (0..16).map(|k| ((by * 4 + k / 4).min(h - 1), (bx * 4 + k % 4).min(w - 1))) {
                let p = &image[(y * w + x) * 4..][..4];
                let to = |k: usize, most: u16| (u16::from(p[k]) * most + 127) / 255;
                let texel = match to(3, 7) {
                    7 => 0x8000 | to(0, 31) << 10 | to(1, 31) << 5 | to(2, 31),
                    alpha => alpha << 12 | to(0, 15) << 8 | to(1, 15) << 4 | to(2, 15),
                };
                out.extend_from_slice(&texel.to_be_bytes());
            }
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_that_looks_straight_down_has_north_up() {
        let camera = MinimapCamera { fov_degrees: 90.0, eye: [10.0, 1000.0, 20.0], target: [10.0, 0.0, 20.0] };
        let at = |x: f32, z: f32| camera.project([x, 0.0, z]).unwrap().map(|v| (v * 100.0).round());
        assert_eq!((at(510.0, 20.0), at(10.0, -480.0)), ([50.0, 0.0], [0.0, 50.0]));
    }
}

#[cfg(test)]
mod camera_tests {
    use super::*;

    fn rel() -> Vec<u8> {
        // A header, a section table with .data as the sixth, and the records.
        let mut rel = vec![0u8; 0x100 + CAMERA_TABLE + 46 * CAMERA_RECORD + 16];
        let size = (rel.len() - 0x100) as u32;
        rel[0x0c..0x10].copy_from_slice(&8u32.to_be_bytes());
        rel[0x10..0x14].copy_from_slice(&0x40u32.to_be_bytes());
        rel[0x40 + 40..0x40 + 44].copy_from_slice(&0x100u32.to_be_bytes());
        rel[0x40 + 44..0x40 + 48].copy_from_slice(&size.to_be_bytes());
        rel
    }

    #[test]
    fn a_camera_is_written_where_it_is_read_and_nowhere_else() {
        let (mut bytes, before) = (rel(), rel());
        let own = MinimapCamera { fov_degrees: 30.0, eye: [1.0, 9000.0, -3.0], target: [4.0, 5.0, 6.0] };
        set_camera(&mut bytes, 9, &own).unwrap();
        assert_eq!(camera(&bytes, 9).unwrap(), own);
        let at = 0x100 + CAMERA_TABLE + 9 * CAMERA_RECORD;
        assert_eq!((&bytes[..at], &bytes[at + CAMERA_RECORD..]), (&before[..at], &before[at + CAMERA_RECORD..]));
        // Slots 49 and 50 are drawn with course 0's: not theirs to change.
        assert!(has_own_camera(45) && !has_own_camera(46));
        assert!(set_camera(&mut bytes, 49, &own).is_err());
        assert!(set_camera(&mut bytes[..0x200], 9, &own).is_err());
        assert!(set_camera(&mut bytes, 9, &MinimapCamera { eye: [f32::NAN; 3], ..own }).is_err());
    }

    #[test]
    fn a_fitted_camera_shows_every_point_whatever_the_size() {
        let from = [
            MinimapCamera { fov_degrees: 30.0, eye: [1059.23, 9204.63, 1028.65], target: [830.559, 23.423, 874.964] },
            MinimapCamera { fov_degrees: 30.0, eye: [7056.94, 1792.42, -7486.2], target: [2344.72, -1532.6, 172.119] },
            MinimapCamera { fov_degrees: 60.0, eye: [326.564, 17348.8, -5992.4], target: [326.564, -10.0, -5992.4] },
        ];
        for camera in from {
            for size in [50.0, 3000.0, 60_000.0] {
                let points: Vec<[f32; 3]> = (0..64)
                    .map(|i| {
                        let a = i as f32 / 64.0 * std::f32::consts::TAU;
                        [size * a.cos() + 2.0 * size, 0.2 * size * (3.0 * a).sin(), 0.6 * size * a.sin() - size]
                    })
                    .collect();
                let fitted = camera.fitted(&points, 0.8);
                assert_eq!(fitted.fov_degrees, camera.fov_degrees);
                let (a, b) = (camera.basis().0, fitted.basis().0);
                assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-3), "looks the same way: {a:?} {b:?}");
                let seen: Vec<[f32; 2]> = points.iter().map(|&p| fitted.project(p).unwrap()).collect();
                let most = seen.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!((most - 0.8).abs() < 0.01, "size {size}: {most}");
            }
        }
        assert_eq!(from[0].fitted(&[], 0.8), from[0]);
        assert!(from[0].fitted(&[[5.0; 3]; 3], 0.8).project([5.0; 3]).is_some_and(|p| p[0].abs() < 0.01));
    }
}
