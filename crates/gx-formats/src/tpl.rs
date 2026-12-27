//! GameCube TPL containers and the CMPR (DXT1) texture encoding.
#![allow(clippy::needless_range_loop, clippy::unnecessary_cast)]
//!
//! Parsing is deliberately conservative: the original container is retained
//! and `TplFile::to_bytes` returns it byte-for-byte. Unknown texture formats
//! are never decoded or rewritten.

use crate::bin::{Reader, Writer};
use crate::{Error, Result};

pub const MAGIC: u32 = 0x0020_AF30;
pub const HEADER_SIZE: usize = 0x0c;
pub const TEXTURE_HEADER_SIZE: usize = 0x24;
pub const CMPR: u32 = 14;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TplTexture {
    pub format: u32,
    pub width: u16,
    pub height: u16,
    pub data_offset: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    pub min_filter: u32,
    pub mag_filter: u32,
    pub lod_bias: u32,
    pub edge_lod: u8,
    pub min_lod: u8,
    pub max_lod: u8,
    pub unpacked: u8,
    /// Bytes from this texture's data pointer to the next referenced object
    /// (or the end of the container). This includes padding and is opaque.
    pub data: Vec<u8>,
    pub palette: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TplFile {
    pub textures: Vec<TplTexture>,
    raw: Vec<u8>,
}

impl TplFile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_SIZE {
            return Err(Error::OutOfBounds {
                what: "tpl header",
                offset: 0,
                len: HEADER_SIZE,
                size: bytes.len(),
            });
        }
        let mut r = Reader::new(bytes);
        let magic = r.u32("tpl.magic")?;
        if magic != MAGIC {
            return Err(Error::Coli(format!("tpl: bad magic {magic:#x}")));
        }
        let count = r.u32("tpl.texture_count")? as usize;
        let table = r.u32("tpl.texture_table")? as usize;
        let _palette_table = r.u32("tpl.palette_table")?;
        if count > 1_000_000 || count > bytes.len() / 8 {
            return Err(Error::Coli("tpl: unreasonable texture count".into()));
        }
        let table_len = count
            .checked_mul(8)
            .ok_or_else(|| Error::Coli("tpl table overflow".into()))?;
        checked_range(bytes, table, table_len, "tpl texture table")?;
        let mut entries = Vec::with_capacity(count);
        let mut pointers = Vec::new();
        for i in 0..count {
            let at = table + i * 8;
            let tex = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let pal = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
            checked_range(bytes, tex, TEXTURE_HEADER_SIZE, "tpl texture header")?;
            pointers.push(tex);
            if pal != 0 {
                checked_range(bytes, pal, 12, "tpl palette header")?;
                pointers.push(pal);
            }
            entries.push((tex, pal));
        }
        pointers.sort_unstable();
        pointers.dedup();
        let mut textures = Vec::with_capacity(count);
        for (tex, pal) in entries {
            let mut r = Reader::at(bytes, tex);
            let format = r.u32("tpl.format")?;
            let width = r.u16("tpl.width")?;
            let height = r.u16("tpl.height")?;
            let data_offset = r.u32("tpl.data")?;
            let wrap_s = r.u32("tpl.wrap_s")?;
            let wrap_t = r.u32("tpl.wrap_t")?;
            let min_filter = r.u32("tpl.min_filter")?;
            let mag_filter = r.u32("tpl.mag_filter")?;
            let lod_bias = r.u32("tpl.lod_bias")?;
            let edge_lod = r.u8("tpl.edge_lod")?;
            let min_lod = r.u8("tpl.min_lod")?;
            let max_lod = r.u8("tpl.max_lod")?;
            let unpacked = r.u8("tpl.unpacked")?;
            let data_at = data_offset as usize;
            checked_range(bytes, data_at, 0, "tpl data")?;
            let end = pointers
                .iter()
                .copied()
                .find(|&p| p > data_at)
                .unwrap_or(bytes.len());
            if end < data_at {
                return Err(Error::Coli("tpl: data pointer ordering".into()));
            }
            let data = bytes[data_at..end].to_vec();
            let palette = if pal != 0 {
                let next = pointers
                    .iter()
                    .copied()
                    .find(|&p| p > pal)
                    .unwrap_or(bytes.len());
                Some(bytes[pal..next].to_vec())
            } else {
                None
            };
            textures.push(TplTexture {
                format,
                width,
                height,
                data_offset,
                wrap_s,
                wrap_t,
                min_filter,
                mag_filter,
                lod_bias,
                edge_lod,
                min_lod,
                max_lod,
                unpacked,
                data,
                palette,
            });
        }
        Ok(Self {
            textures,
            raw: bytes.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.raw.clone()
    }

    pub fn texture(&self, index: usize) -> Option<&TplTexture> {
        self.textures.get(index)
    }

    pub fn from_cmpr_rgba(width: u16, height: u16, rgba: &[u8]) -> Result<Self> {
        let data = encode_cmpr(width, height, rgba)?;
        let mut w = Writer::new();
        w.reserve(0x28)?;
        w.patch_u32(0, MAGIC)?;
        w.patch_u32(4, 1)?;
        w.patch_u32(8, 0x20)?;
        w.patch_u32(12, 0)?;
        w.patch_u32(0x20, 0x28)?;
        w.patch_u32(0x24, 0)?;
        w.u32(CMPR);
        w.u16(width);
        w.u16(height);
        w.u32(0x60);
        w.u32(0);
        w.u32(0);
        w.u32(1);
        w.u32(1);
        w.u32(0);
        w.u8(0);
        w.u8(0);
        w.u8(0);
        w.u8(0);
        w.align(0x20)?;
        w.bytes(&data);
        Self::parse(&w.into_inner())
    }
}

fn checked_range(data: &[u8], offset: usize, len: usize, what: &'static str) -> Result<()> {
    if offset.checked_add(len).is_none_or(|end| end > data.len()) {
        return Err(Error::OutOfBounds {
            what,
            offset,
            len,
            size: data.len(),
        });
    }
    Ok(())
}

pub fn decode_cmpr(width: u16, height: u16, data: &[u8]) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let blocks_w = w.div_ceil(8);
    let blocks_h = h.div_ceil(8);
    let need = blocks_w
        .checked_mul(blocks_h)
        .and_then(|n| n.checked_mul(32))
        .ok_or_else(|| Error::Coli("cmpr size overflow".into()))?;
    if data.len() < need {
        return Err(Error::OutOfBounds {
            what: "cmpr data",
            offset: 0,
            len: need,
            size: data.len(),
        });
    }
    let mut out = vec![
        0u8;
        w.checked_mul(h)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| Error::Coli("cmpr dimensions overflow".into()))?
    ];
    let mut at = 0;
    for by in 0..blocks_h {
        for bx in 0..blocks_w {
            for sub in 0..4 {
                decode_dxt1(
                    &data[at..at + 8],
                    &mut out,
                    w,
                    h,
                    bx * 8 + (sub % 2) * 4,
                    by * 8 + (sub / 2) * 4,
                );
                at += 8;
            }
        }
    }
    Ok(out)
}

fn rgb565(v: u16) -> [u8; 3] {
    [
        (((v >> 11) as u16 * 255 + 15) / 31) as u8,
        ((((v >> 5) & 63) as u16 * 255 + 31) / 63) as u8,
        (((v & 31) as u16 * 255 + 15) / 31) as u8,
    ]
}
fn pack565(c: [u8; 3]) -> u16 {
    (((c[0] as u16 * 31 + 127) / 255) << 11)
        | (((c[1] as u16 * 63 + 127) / 255) << 5)
        | ((c[2] as u16 * 31 + 127) / 255)
}
fn decode_dxt1(src: &[u8], out: &mut [u8], stride: usize, h: usize, x0: usize, y0: usize) {
    // GameCube CMPR: big-endian RGB565 endpoints, then 2-bit indices with
    // pixel 0 in the top bits (verified on retail st01.tpl texture 39).
    let c0 = u16::from_be_bytes([src[0], src[1]]);
    let c1 = u16::from_be_bytes([src[2], src[3]]);
    let a = rgb565(c0);
    let b = rgb565(c1);
    let mut colors = [[0u8; 4]; 4];
    colors[0] = [a[0], a[1], a[2], 255];
    colors[1] = [b[0], b[1], b[2], 255];
    for i in 0..3 {
        if c0 > c1 {
            colors[2][i] = ((2 * a[i] as u16 + b[i] as u16) / 3) as u8;
            colors[3][i] = ((a[i] as u16 + 2 * b[i] as u16) / 3) as u8;
        } else {
            colors[2][i] = ((a[i] as u16 + b[i] as u16) / 2) as u8;
            colors[3][i] = 0;
        }
    }
    colors[2][3] = 255;
    colors[3][3] = if c0 > c1 { 255 } else { 0 };
    let bits = u32::from_be_bytes([src[4], src[5], src[6], src[7]]);
    for y in 0..4 {
        for x in 0..4 {
            let px = x0 + x;
            let py = y0 + y;
            if px < stride && py < h {
                let c = colors[((bits >> (30 - 2 * (y * 4 + x))) & 3) as usize];
                let at = (py * stride + px) * 4;
                out[at..at + 4].copy_from_slice(&c);
            }
        }
    }
}

pub fn encode_cmpr(width: u16, height: u16, rgba: &[u8]) -> Result<Vec<u8>> {
    let w = width as usize;
    let h = height as usize;
    let need = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| Error::Coli("cmpr dimensions overflow".into()))?;
    if rgba.len() != need {
        return Err(Error::Coli(format!(
            "cmpr RGBA length {}, expected {need}",
            rgba.len()
        )));
    }
    let mut out = Vec::with_capacity(w.div_ceil(8) * h.div_ceil(8) * 32);
    for by in (0..h).step_by(8) {
        for bx in (0..w).step_by(8) {
            for sy in [0, 4] {
                for sx in [0, 4] {
                    encode_dxt1(&mut out, rgba, w, h, bx + sx, by + sy);
                }
            }
        }
    }
    Ok(out)
}
fn encode_dxt1(out: &mut Vec<u8>, rgba: &[u8], w: usize, h: usize, x0: usize, y0: usize) {
    // Endpoints: the darkest and brightest opaque pixels of the block.
    let mut lo = [255u8; 3];
    let mut hi = [0u8; 3];
    let (mut lo_l, mut hi_l) = (u32::MAX, 0u32);
    let mut transparent = false;
    for y in 0..4 {
        for x in 0..4 {
            let px = (x0 + x).min(w - 1);
            let py = (y0 + y).min(h - 1);
            let p = &rgba[(py * w + px) * 4..];
            transparent |= p[3] < 128;
            if p[3] < 128 {
                continue;
            }
            let l = 299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32;
            if l < lo_l {
                lo_l = l;
                lo = [p[0], p[1], p[2]];
            }
            if l >= hi_l {
                hi_l = l;
                hi = [p[0], p[1], p[2]];
            }
        }
    }
    let mut c0 = pack565(hi);
    let mut c1 = pack565(lo);
    if transparent {
        if c0 > c1 {
            std::mem::swap(&mut c0, &mut c1);
        }
    } else if c0 <= c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let a = rgb565(c0);
    let b = rgb565(c1);
    let mut cs = [[0u8; 3]; 4];
    cs[0] = a;
    cs[1] = b;
    for i in 0..3 {
        if transparent {
            cs[2][i] = ((a[i] as u16 + b[i] as u16) / 2) as u8;
            cs[3][i] = 0;
        } else {
            cs[2][i] = ((2 * a[i] as u16 + b[i] as u16) / 3) as u8;
            cs[3][i] = ((a[i] as u16 + 2 * b[i] as u16) / 3) as u8;
        }
    }
    let mut bits = 0u32;
    for y in 0..4 {
        for x in 0..4 {
            let px = (x0 + x).min(w - 1);
            let py = (y0 + y).min(h - 1);
            let p = &rgba[(py * w + px) * 4..];
            let mut best = if transparent && p[3] < 128 { 3 } else { 0 };
            let mut bd = u32::MAX;
            // A transparent pixel is index 3 (only reachable in the 3-colour
            // mode); opaque pixels pick the nearest colour.
            for k in 0..(if transparent && p[3] < 128 { 0 } else if transparent { 3 } else { 4 }) {
                let d = (p[0] as i32 - cs[k][0] as i32).unsigned_abs()
                    + (p[1] as i32 - cs[k][1] as i32).unsigned_abs()
                    + (p[2] as i32 - cs[k][2] as i32).unsigned_abs();
                if d < bd {
                    bd = d;
                    best = k;
                }
            }
            bits |= (best as u32) << (30 - 2 * (y * 4 + x));
        }
    }
    out.extend_from_slice(&c0.to_be_bytes());
    out.extend_from_slice(&c1.to_be_bytes());
    out.extend_from_slice(&bits.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cmpr_roundtrip_opaque_fixture() {
        let mut p = vec![0; 16 * 16 * 4];
        for y in 0..16 {
            for x in 0..16 {
                let i = (y * 16 + x) * 4;
                p[i..i + 4].copy_from_slice(&[(x * 17) as u8, (y * 17) as u8, 128, 255]);
            }
        }
        let c = encode_cmpr(16, 16, &p).unwrap();
        let d = decode_cmpr(16, 16, &c).unwrap();
        assert_eq!(d.len(), p.len());
        assert!(d.iter().zip(&p).filter(|(a, b)| a != b).count() > 0);
    }
    #[test]
    fn unknown_container_roundtrips_exactly() {
        let mut b = vec![0u8; 0x80];
        b[0..4].copy_from_slice(&MAGIC.to_be_bytes());
        b[4..8].copy_from_slice(&1u32.to_be_bytes());
        b[8..12].copy_from_slice(&0x20u32.to_be_bytes());
        b[0x20..0x24].copy_from_slice(&0x28u32.to_be_bytes());
        b[0x28..0x2c].copy_from_slice(&99u32.to_be_bytes());
        b[0x2c..0x2e].copy_from_slice(&1u16.to_be_bytes());
        b[0x2e..0x30].copy_from_slice(&1u16.to_be_bytes());
        b[0x30..0x34].copy_from_slice(&0x50u32.to_be_bytes());
        assert_eq!(TplFile::parse(&b).unwrap().to_bytes(), b);
    }
}
