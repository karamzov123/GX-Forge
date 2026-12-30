//! Lossless shell/index parser for retail `stage/stNN.tpl` payloads.
//!
//! Stage TPLs share a descriptor shell with other GX texture containers, but
//! their texture and metadata payloads are not proven here. This module only
//! validates the corpus-wide framing and keeps every ambiguous byte opaque.

use crate::{Error, Result};

pub const DESCRIPTOR_SIZE: usize = 16;
const MARKER: u16 = 0x1234;
const ALIGNMENT: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    pub format: u32,
    pub data_offset: u32,
    pub width: u16,
    pub height: u16,
    pub auxiliary: u16,
    pub marker: u16,
    data_end: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    descriptors: Vec<Descriptor>,
    metadata: Vec<u8>,
    raw: Vec<u8>,
}

impl File {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let count = usize::try_from(be_u32(bytes, 0, "stage_tpl.descriptor_count")?)
            .map_err(|_| Error::Coli("stage_tpl descriptor count does not fit usize".into()))?;
        let table_len = count
            .checked_mul(DESCRIPTOR_SIZE)
            .ok_or_else(|| Error::Coli("stage_tpl descriptor table overflow".into()))?;
        let table_end = 4usize
            .checked_add(table_len)
            .ok_or_else(|| Error::Coli("stage_tpl descriptor table overflow".into()))?;
        if table_end > bytes.len() {
            return Err(Error::OutOfBounds {
                what: "stage_tpl.descriptor_table",
                offset: 4,
                len: table_len,
                size: bytes.len(),
            });
        }

        let first_data = align_up(table_end, ALIGNMENT)?;
        let mut descriptors = Vec::new();
        descriptors
            .try_reserve(count)
            .map_err(|_| Error::Coli("stage_tpl descriptor allocation failed".into()))?;
        let mut positive_offsets = Vec::new();
        positive_offsets
            .try_reserve(count)
            .map_err(|_| Error::Coli("stage_tpl offset allocation failed".into()))?;
        let mut previous = None;
        for index in 0..count {
            let at = 4 + index * DESCRIPTOR_SIZE;
            let format = be_u32(bytes, at, "stage_tpl.descriptor.format")?;
            let data_offset = be_u32(bytes, at + 4, "stage_tpl.descriptor.data_offset")?;
            let width = be_u16(bytes, at + 8, "stage_tpl.descriptor.width")?;
            let height = be_u16(bytes, at + 10, "stage_tpl.descriptor.height")?;
            let auxiliary = be_u16(bytes, at + 12, "stage_tpl.descriptor.auxiliary")?;
            let marker = be_u16(bytes, at + 14, "stage_tpl.descriptor.marker")?;
            if marker != MARKER {
                return Err(Error::Coli(format!(
                    "stage_tpl descriptor {index} has marker {marker:#x}, expected {MARKER:#x}"
                )));
            }
            let data_end = if data_offset == 0 {
                None
            } else {
                let offset = usize::try_from(data_offset)
                    .map_err(|_| Error::Coli("stage_tpl data offset does not fit usize".into()))?;
                if offset < first_data || offset >= bytes.len() || offset % ALIGNMENT != 0 {
                    return Err(Error::OutOfBounds {
                        what: "stage_tpl.descriptor.data",
                        offset,
                        len: 1,
                        size: bytes.len(),
                    });
                }
                if previous.is_some_and(|previous| offset <= previous) {
                    return Err(Error::Coli(
                        "stage_tpl positive data offsets are not increasing".into(),
                    ));
                }
                previous = Some(offset);
                positive_offsets.push(offset);
                Some(bytes.len())
            };
            descriptors.push(Descriptor {
                format,
                data_offset,
                width,
                height,
                auxiliary,
                marker,
                data_end,
            });
        }
        let metadata_end = positive_offsets.first().copied().unwrap_or(bytes.len());
        if metadata_end < table_end {
            return Err(Error::OutOfBounds {
                what: "stage_tpl.metadata",
                offset: table_end,
                len: 0,
                size: bytes.len(),
            });
        }
        if !positive_offsets.is_empty() && metadata_end != first_data {
            return Err(Error::Coli(
                "stage_tpl first positive data offset is not aligned after metadata".into(),
            ));
        }
        for descriptor in &mut descriptors {
            if let Some(offset) = descriptor.data_end {
                let start = descriptor.data_offset as usize;
                descriptor.data_end = positive_offsets
                    .iter()
                    .copied()
                    .find(|&next| next > start)
                    .or(Some(offset));
            }
        }
        let mut raw = Vec::new();
        raw.try_reserve_exact(bytes.len())
            .map_err(|_| Error::Coli("stage_tpl raw allocation failed".into()))?;
        raw.extend_from_slice(bytes);
        let mut metadata = Vec::new();
        metadata
            .try_reserve_exact(metadata_end - table_end)
            .map_err(|_| Error::Coli("stage_tpl metadata allocation failed".into()))?;
        metadata.extend_from_slice(&bytes[table_end..metadata_end]);
        Ok(Self {
            descriptors,
            metadata,
            raw,
        })
    }

    pub fn descriptors(&self) -> &[Descriptor] {
        &self.descriptors
    }
    pub fn metadata(&self) -> &[u8] {
        &self.metadata
    }
    pub fn descriptor_data(&self, index: usize) -> Option<&[u8]> {
        let descriptor = self.descriptors.get(index)?;
        let end = descriptor.data_end?;
        Some(&self.raw[descriptor.data_offset as usize..end])
    }
    pub fn to_bytes(&self) -> Vec<u8> {
        self.raw.clone()
    }
}

/// GX texture format 14 (CMPR, 4 bits per pixel in 8x8 blocks).
pub const CMPR: u32 = 14;

/// Bytes of a CMPR mip chain: each level halves (at least 1 pixel) and is
/// padded to whole 8x8 blocks of 32 bytes.
pub fn cmpr_chain_len(width: u16, height: u16, levels: u16) -> Option<usize> {
    chain_len(CMPR, width, height, levels)
}

/// Texel block (width, height) of the GX formats retail stage models use;
/// every block is 32 bytes. I4 0, I8 1, RGB565 4, RGB5A3 5, CMPR 14.
fn block(format: u32) -> Option<(usize, usize)> {
    match format {
        0 | CMPR => Some((8, 8)),
        1 => Some((8, 4)),
        4 | 5 => Some((4, 4)),
        _ => None,
    }
}

/// Bytes of a mip chain of `format` ([`block`] formats): each level halves
/// (at least 1 pixel) and is padded to whole 32-byte blocks.
pub fn chain_len(format: u32, width: u16, height: u16, levels: u16) -> Option<usize> {
    let (bw, bh) = block(format)?;
    if width == 0 || height == 0 || levels == 0 || levels > 16 {
        return None;
    }
    (0..levels).try_fold(0usize, |total, level| {
        let blocks = |v: u16, b: usize| (usize::from(v) >> level).max(1).div_ceil(b);
        total.checked_add(blocks(width, bw) * blocks(height, bh) * 32)
    })
}

/// The first mip of texture `index` as RGBA8 (row-major), for display.
/// Formats: I4, I8, RGB565, RGB5A3 (GX tiled layouts) and CMPR.
pub fn decode_rgba(file: &File, index: usize) -> Option<crate::texture::RgbaImage> {
    let d = file.descriptors().get(index)?;
    let (w, h) = (usize::from(d.width), usize::from(d.height));
    let len = chain_len(d.format, d.width, d.height, 1)?;
    let data = file.descriptor_data(index)?.get(..len)?;
    if d.format == CMPR {
        let rgba = crate::tpl::decode_cmpr(d.width, d.height, data).ok()?;
        return Some(crate::texture::RgbaImage { width: u32::from(d.width), height: u32::from(d.height), rgba });
    }
    let (bw, bh) = block(d.format)?;
    let texel_bits = match d.format { 0 => 4, 1 => 8, 4 | 5 => 16, _ => return None };
    let mut rgba = vec![0u8; w * h * 4];
    let blocks_x = w.div_ceil(bw);
    let block_bytes = 32;
    for by in 0..h.div_ceil(bh) {
        for bx in 0..blocks_x {
            let base = (by * blocks_x + bx) * block_bytes;
            for ty in 0..bh {
                for tx in 0..bw {
                    let (x, y) = (bx * bw + tx, by * bh + ty);
                    let t = ty * bw + tx;
                    let px = match texel_bits {
                        4 => {
                            let b = *data.get(base + t / 2)?;
                            let v = (if t % 2 == 0 { b >> 4 } else { b & 15 }) * 17;
                            [v, v, v, 255]
                        }
                        8 => {
                            let v = *data.get(base + t)?;
                            [v, v, v, 255]
                        }
                        _ => {
                            let v = u16::from_be_bytes([*data.get(base + 2 * t)?, *data.get(base + 2 * t + 1)?]);
                            if d.format == 4 {
                                [((v >> 11) as u8) << 3 | (v >> 13) as u8, (((v >> 5) & 63) as u8) << 2 | ((v >> 9) & 3) as u8, ((v & 31) as u8) << 3 | ((v >> 2) & 7) as u8, 255]
                            } else if v & 0x8000 != 0 {
                                let c = |s: u16| { let c = ((v >> s) & 31) as u8; c << 3 | c >> 2 };
                                [c(10), c(5), c(0), 255]
                            } else {
                                let c = |s: u16| ((v >> s) & 15) as u8 * 17;
                                [c(8), c(4), c(0), (((v >> 12) & 7) * 255 / 7) as u8]
                            }
                        }
                    };
                    if x < w && y < h {
                        rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&px);
                    }
                }
            }
        }
    }
    Some(crate::texture::RgbaImage { width: u32::from(d.width), height: u32::from(d.height), rgba })
}

/// Average colour (RGB) of the first mip level of texture `index` of a stage
/// TPL in the formats models use (I4, I8, RGB565, RGB5A3, CMPR; texel order
/// does not matter for an average), or `None`.
pub fn average_color(file: &File, index: usize) -> Option<[u8; 3]> {
    let d = file.descriptors().get(index)?;
    let len = chain_len(d.format, d.width, d.height, 1)?;
    let data = file.descriptor_data(index)?.get(..len)?;
    let mut sum = [0u64; 3];
    let mut n = 0u64;
    let mut add = |rgb: [u8; 3]| {
        for k in 0..3 {
            sum[k] += u64::from(rgb[k]);
        }
        n += 1;
    };
    match d.format {
        0 => data.iter().flat_map(|&b| [b >> 4, b & 15]).for_each(|v| add([v * 17; 3])),
        1 => data.iter().for_each(|&v| add([v; 3])),
        4 => data.chunks(2).for_each(|c| {
            let v = u16::from_be_bytes([c[0], c[1]]);
            add([((v >> 11) as u8) << 3, (((v >> 5) & 63) as u8) << 2, ((v & 31) as u8) << 3]);
        }),
        5 => data.chunks(2).for_each(|c| {
            let v = u16::from_be_bytes([c[0], c[1]]);
            if v & 0x8000 != 0 {
                add([(((v >> 10) & 31) as u8) << 3, (((v >> 5) & 31) as u8) << 3, ((v & 31) as u8) << 3]);
            } else {
                add([(((v >> 8) & 15) as u8) * 17, (((v >> 4) & 15) as u8) * 17, ((v & 15) as u8) * 17]);
            }
        }),
        CMPR => {
            let (w, h) = (d.width.div_ceil(8) * 8, d.height.div_ceil(8) * 8);
            crate::tpl::decode_cmpr(w, h, data).ok()?.chunks(4).filter(|p| p[3] > 0).for_each(|p| add([p[0], p[1], p[2]]));
        }
        _ => return None,
    }
    (n > 0).then(|| sum.map(|v| (v / n) as u8))
}

/// Append textures `indices` of stage TPL `source` (descriptor plus the
/// exact mip chain; the auxiliary field is the level count; formats I4, I8,
/// RGB565, RGB5A3 and CMPR, the ones retail stage models use) to
/// `destination`.
/// The descriptor table grows, so every existing data offset moves by the
/// same 32-byte-aligned amount; the destination's pre-data bytes must be
/// alignment padding, which retail writes as the counting bytes 0, 1, 2, ...
/// (zeros are accepted too) and this writes the retail way. Returns the new file and each requested texture's
/// destination index (a repeated source index is imported once, and a
/// texture already in the destination with the same descriptor and chain is
/// reused, so importing twice changes nothing).
pub fn import_textures(destination: &[u8], source: &[u8], indices: &[usize]) -> Result<(Vec<u8>, Vec<u32>)> {
    let src = File::parse(source)?;
    let mut unique: Vec<usize> = Vec::new();
    for &index in indices {
        if !unique.contains(&index) {
            unique.push(index);
        }
    }
    let mut chains = Vec::new();
    for &index in &unique {
        let d = src
            .descriptors
            .get(index)
            .ok_or_else(|| Error::Coli(format!("source stage TPL has no texture {index}")))?;
        let len = chain_len(d.format, d.width, d.height, d.auxiliary)
            .ok_or_else(|| Error::Coli(format!("source texture {index} (format {}, {}x{}, {} levels) cannot be imported", d.format, d.width, d.height, d.auxiliary)))?;
        // Narrow retail textures store fewer levels than `auxiliary` says:
        // copy what is there, up to the chain's end.
        let data = src
            .descriptor_data(index)
            .filter(|data| !data.is_empty())
            .ok_or_else(|| Error::Coli(format!("source texture {index} has no data")))?;
        chains.push(Chain { format: d.format, width: d.width, height: d.height, levels: d.auxiliary, data: &data[..len.min(data.len())] });
    }
    let (out, unique_indices) = append_chains(destination, &chains)?;
    let map = indices
        .iter()
        .map(|index| unique_indices[unique.iter().position(|u| u == index).unwrap_or_default()])
        .collect();
    Ok((out, map))
}

/// One CMPR texture to append: its size, mip level count and the exact mip
/// chain bytes ([`cmpr_chain_len`] long).
#[derive(Debug, Clone, Copy)]
pub struct Chain<'a> {
    pub format: u32,
    pub width: u16,
    pub height: u16,
    pub levels: u16,
    pub data: &'a [u8],
}

/// Append a CMPR texture built outside the game (for example from a PNG,
/// see `gx_formats::texture`) to `destination`; same rules as
/// [`import_textures`]: idempotent, retail padding, returns the new file and
/// the texture's index.
pub fn import_cmpr(destination: &[u8], texture: &crate::texture::CmprTexture) -> Result<(Vec<u8>, u32)> {
    let expected = cmpr_chain_len(texture.width, texture.height, texture.levels)
        .ok_or_else(|| Error::Coli("custom texture has no valid CMPR size".into()))?;
    if texture.data.len() != expected {
        return Err(Error::Coli(format!("custom texture data is {} bytes, its mip chain is {expected}", texture.data.len())));
    }
    let chain = Chain { format: CMPR, width: texture.width, height: texture.height, levels: texture.levels, data: &texture.data };
    let (out, indices) = append_chains(destination, &[chain])?;
    Ok((out, indices[0]))
}

/// A stage TPL of `chains` alone, and where each is in it.
pub fn of_chains(chains: &[Chain<'_>]) -> Result<(Vec<u8>, Vec<u32>)> {
    append_chains(&[0; ALIGNMENT], chains)
}

/// Append distinct `chains` to `destination`, deduplicating each chain
/// individually against both existing textures in `destination` and earlier
/// entries in `chains`; returns each chain's final index.
fn append_chains(destination: &[u8], chains: &[Chain<'_>]) -> Result<(Vec<u8>, Vec<u32>)> {
    let dst = File::parse(destination)?;
    let counting = dst.metadata.iter().enumerate().all(|(i, &b)| usize::from(b) == i);
    if !counting && dst.metadata.iter().any(|&b| b != 0) {
        return Err(Error::Coli("stage_tpl bytes before the texture data are not alignment padding".into()));
    }
    let count = dst.descriptors.len();
    let offset = |v: usize| u32::try_from(v).map_err(|_| Error::Coli("stage_tpl offset overflow".into()));

    // Resolve each incoming chain: reuse an existing texture in `dst`, or an
    // earlier new chain in `to_append`, or queue it to be appended.
    let mut to_append: Vec<Chain<'_>> = Vec::new();
    let mut resolved: Vec<usize> = Vec::with_capacity(chains.len());
    for &c in chains {
        if let Some(hit) = (0..count).find(|&i| {
            let o = &dst.descriptors[i];
            (o.format, o.width, o.height, o.auxiliary) == (c.format, c.width, c.height, c.levels)
                && dst.descriptor_data(i).is_some_and(|data| data.starts_with(c.data))
        }) {
            resolved.push(hit);
        } else if let Some(pos) = to_append.iter().position(|o| {
            (o.format, o.width, o.height, o.levels) == (c.format, c.width, c.height, c.levels) && o.data == c.data
        }) {
            resolved.push(count + pos);
        } else {
            let idx = count + to_append.len();
            to_append.push(c);
            resolved.push(idx);
        }
    }

    if to_append.is_empty() {
        let map = resolved.into_iter().map(offset).collect::<Result<Vec<_>>>()?;
        return Ok((destination.to_vec(), map));
    }

    let old_first = 4 + count * DESCRIPTOR_SIZE + dst.metadata.len();
    let new_first = align_up(4 + (count + to_append.len()) * DESCRIPTOR_SIZE, ALIGNMENT)?;
    let shift = new_first
        .checked_sub(old_first)
        .ok_or_else(|| Error::Coli("stage_tpl data starts after its padded table".into()))?;
    let body = &destination[old_first..];
    let mut out = Vec::new();
    let total = new_first
        .checked_add(body.len())
        .and_then(|v| to_append.iter().try_fold(v, |v, c| v.checked_add(c.data.len() + ALIGNMENT)))
        .ok_or_else(|| Error::Coli("stage_tpl import size overflow".into()))?;
    out.try_reserve_exact(total).map_err(|_| Error::Coli("stage_tpl import allocation failed".into()))?;
    out.extend_from_slice(&u32::try_from(count + to_append.len()).map_err(|_| Error::Coli("stage_tpl count overflow".into()))?.to_be_bytes());
    for (index, d) in dst.descriptors.iter().enumerate() {
        let at = 4 + index * DESCRIPTOR_SIZE;
        out.extend_from_slice(&destination[at..at + 4]);
        let moved = if d.data_offset == 0 { 0 } else { offset(d.data_offset as usize + shift)? };
        out.extend_from_slice(&moved.to_be_bytes());
        out.extend_from_slice(&destination[at + 8..at + DESCRIPTOR_SIZE]);
    }
    let mut data = body.to_vec();
    data.resize(align_up(data.len(), ALIGNMENT)?, 0);
    for c in &to_append {
        out.extend_from_slice(&c.format.to_be_bytes());
        out.extend_from_slice(&offset(new_first + data.len())?.to_be_bytes());
        for v in [c.width, c.height, c.levels, MARKER] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        data.extend_from_slice(c.data);
        data.resize(align_up(data.len(), ALIGNMENT)?, 0);
    }
    let padding = new_first - out.len();
    out.extend((0..padding).map(|i| i as u8));
    out.extend_from_slice(&data);
    let map = resolved.into_iter().map(offset).collect::<Result<Vec<_>>>()?;
    File::parse(&out)?;
    Ok((out, map))
}

/// A slot without a picture as the retail files have it: the game skips it for
/// its flag 0x100, not for its offset of 0.
const EMPTY_SLOT: [u8; DESCRIPTOR_SIZE] = [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x12, 0x34];

/// Compact a stage TPL by dropping pixel payloads for descriptor indices NOT in
/// `keep_indices`, while keeping all descriptor slots in place (an unused
/// one becomes [`EMPTY_SLOT`]) so no
/// GMA model texture indices change.
pub fn prune_unreferenced(source: &[u8], keep_indices: &std::collections::HashSet<u16>) -> Result<(Vec<u8>, usize)> {
    let src = File::parse(source)?;
    let count = src.descriptors.len();
    let table_end = align_up(4 + count * DESCRIPTOR_SIZE, ALIGNMENT)?;
    let offset = |v: usize| u32::try_from(v).map_err(|_| Error::Coli("stage_tpl offset overflow".into()));

    let mut data = Vec::new();
    let mut new_offsets = vec![0u32; count];
    let mut pruned = 0usize;
    for (i, d) in src.descriptors.iter().enumerate() {
        let idx_u16 = u16::try_from(i).unwrap_or(u16::MAX);
        if d.data_offset == 0 || !keep_indices.contains(&idx_u16) {
            if d.data_offset != 0 {
                pruned += 1;
            }
            continue;
        }
        let Some(slice) = src.descriptor_data(i) else {
            continue;
        };
        let len = chain_len(d.format, d.width, d.height, d.auxiliary)
            .map(|l| l.min(slice.len()))
            .unwrap_or(slice.len());
        new_offsets[i] = offset(table_end + data.len())?;
        data.extend_from_slice(&slice[..len]);
        data.resize(align_up(data.len(), ALIGNMENT)?, 0);
    }

    if pruned == 0 {
        return Ok((source.to_vec(), 0));
    }

    let mut out = Vec::with_capacity(table_end + data.len());
    out.extend_from_slice(&u32::try_from(count).map_err(|_| Error::Coli("stage_tpl count overflow".into()))?.to_be_bytes());
    for (i, d) in src.descriptors.iter().enumerate() {
        if new_offsets[i] == 0 && d.data_offset != 0 {
            out.extend_from_slice(&EMPTY_SLOT);
            continue;
        }
        let at = 4 + i * DESCRIPTOR_SIZE;
        out.extend_from_slice(&source[at..at + 4]);
        out.extend_from_slice(&new_offsets[i].to_be_bytes());
        out.extend_from_slice(&source[at + 8..at + DESCRIPTOR_SIZE]);
    }
    let padding = table_end - out.len();
    out.extend((0..padding).map(|i| i as u8));
    out.extend_from_slice(&data);
    File::parse(&out)?;
    Ok((out, pruned))
}

fn align_up(value: usize, alignment: usize) -> Result<usize> {
    let remainder = value % alignment;
    if remainder == 0 {
        return Ok(value);
    }
    value
        .checked_add(alignment - remainder)
        .ok_or_else(|| Error::Coli("stage_tpl alignment overflow".into()))
}
fn be_u16(bytes: &[u8], offset: usize, what: &'static str) -> Result<u16> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| Error::Coli(format!("{what} offset overflow")))?;
    let value = bytes.get(offset..end).ok_or(Error::OutOfBounds {
        what,
        offset,
        len: 2,
        size: bytes.len(),
    })?;
    Ok(u16::from_be_bytes([value[0], value[1]]))
}
fn be_u32(bytes: &[u8], offset: usize, what: &'static str) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| Error::Coli(format!("{what} offset overflow")))?;
    let value = bytes.get(offset..end).ok_or(Error::OutOfBounds {
        what,
        offset,
        len: 4,
        size: bytes.len(),
    })?;
    Ok(u32::from_be_bytes([value[0], value[1], value[2], value[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(textures: &[(u32, u16, u16, u16, &[u8])]) -> Vec<u8> {
        let table_end = 4 + textures.len() * DESCRIPTOR_SIZE;
        let mut bytes = vec![0u8; align_up(table_end, ALIGNMENT).unwrap()];
        bytes[..4].copy_from_slice(&(textures.len() as u32).to_be_bytes());
        for (index, (format, width, height, levels, data)) in textures.iter().enumerate() {
            let at = 4 + index * DESCRIPTOR_SIZE;
            if !data.is_empty() {
                let start = bytes.len() as u32;
                bytes[at + 4..at + 8].copy_from_slice(&start.to_be_bytes());
                bytes.extend_from_slice(data);
                bytes.resize(align_up(bytes.len(), ALIGNMENT).unwrap(), 0);
            }
            bytes[at..at + 4].copy_from_slice(&format.to_be_bytes());
            bytes[at + 8..at + 10].copy_from_slice(&width.to_be_bytes());
            bytes[at + 10..at + 12].copy_from_slice(&height.to_be_bytes());
            bytes[at + 12..at + 14].copy_from_slice(&levels.to_be_bytes());
            bytes[at + 14..at + 16].copy_from_slice(&MARKER.to_be_bytes());
        }
        bytes
    }

    #[test]
    fn decode_rgba_untiles_i8_and_rgb5a3() {
        // I8, 8x4 block: texels 0..32 in one block = row-major 8x4 image.
        let i8: Vec<u8> = (0..32).collect();
        let bytes = shell(&[(1, 8, 4, 1, &i8)]);
        let file = File::parse(&bytes).unwrap();
        let image = decode_rgba(&file, 0).unwrap();
        assert_eq!((image.width, image.height), (8, 4));
        assert_eq!(&image.rgba[4 * 9..4 * 10], &[9, 9, 9, 255]);
        // RGB5A3 4x4: an opaque white texel (0xffff) and a half-alpha red (0x3f00 -> a=3/7, r=15).
        let mut rgb5a3 = vec![0u8; 32];
        rgb5a3[0..2].copy_from_slice(&0xffffu16.to_be_bytes());
        rgb5a3[2..4].copy_from_slice(&0x3f00u16.to_be_bytes());
        let bytes = shell(&[(5, 4, 4, 1, &rgb5a3)]);
        let image = decode_rgba(&File::parse(&bytes).unwrap(), 0).unwrap();
        assert_eq!(&image.rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&image.rgba[4..8], &[255, 0, 0, 109]);
    }

    #[test]
    fn cmpr_chains_round_each_level_up_to_whole_blocks() {
        assert_eq!(cmpr_chain_len(128, 128, 8), Some(0x2b00));
        assert_eq!(cmpr_chain_len(8, 8, 1), Some(32));
        assert_eq!(cmpr_chain_len(16, 4, 2), Some(64 + 32));
        assert_eq!(cmpr_chain_len(0, 8, 1), None);
        assert_eq!(cmpr_chain_len(8, 8, 0), None);
    }

    #[test]
    fn imported_textures_are_appended_and_existing_offsets_shift() {
        let a: Vec<u8> = (0..32).collect();
        let b: Vec<u8> = (100..132).collect();
        let destination = shell(&[(CMPR, 8, 8, 1, &a), (0, 0, 0, 0, &[])]);
        let chain: Vec<u8> = (0..96).map(|v| v as u8 ^ 0x5a).collect();
        let source = shell(&[(CMPR, 8, 8, 1, &b), (CMPR, 16, 4, 2, &chain)]);
        let (out, indices) = import_textures(&destination, &source, &[1, 0, 1]).unwrap();
        assert_eq!(indices, vec![2, 3, 2], "a repeated source texture is imported once");
        let file = File::parse(&out).unwrap();
        assert_eq!(file.descriptors().len(), 4);
        assert_eq!(&file.descriptor_data(0).unwrap()[..32], &a[..]);
        assert_eq!(file.descriptors()[1].data_offset, 0, "empty slots stay empty");
        assert_eq!(&file.descriptor_data(2).unwrap()[..96], &chain[..]);
        assert_eq!(&file.descriptor_data(3).unwrap()[..32], &b[..]);
        let d = &file.descriptors()[2];
        assert_eq!((d.format, d.width, d.height, d.auxiliary), (CMPR, 16, 4, 2));
        assert!(file.descriptors().iter().all(|d| d.data_offset % 32 == 0));
        assert_eq!(file.metadata(), (0..28).collect::<Vec<u8>>(), "retail counting padding");
        assert_eq!(import_textures(&out, &source, &[0, 1]).unwrap(), (out.clone(), vec![3, 2]), "importing again reuses");
    }

    #[test]
    fn a_custom_cmpr_texture_is_appended_once() {
        let destination = shell(&[(CMPR, 8, 8, 1, &[7; 32]), (0, 0, 0, 0, &[])]);
        let texture = crate::texture::encode_chain(&crate::texture::tests::sample_image(32)).unwrap();
        let (out, index) = import_cmpr(&destination, &texture).unwrap();
        assert_eq!(index, 2);
        let file = File::parse(&out).unwrap();
        let d = &file.descriptors()[2];
        assert_eq!((d.format, d.width, d.height, d.auxiliary), (CMPR, 32, 32, 6));
        assert_eq!(&file.descriptor_data(2).unwrap()[..texture.data.len()], &texture.data[..]);
        assert_eq!(&file.descriptor_data(0).unwrap()[..32], &[7; 32], "existing textures survive");
        assert_eq!(import_cmpr(&out, &texture).unwrap(), (out.clone(), 2), "importing again reuses");
        let mut short = texture.clone();
        short.data.pop();
        assert!(import_cmpr(&destination, &short).is_err());
        let zero = crate::texture::CmprTexture { width: 0, height: 8, levels: 1, data: vec![] };
        assert!(import_cmpr(&destination, &zero).is_err());
    }

    #[test]
    fn import_takes_model_formats_and_rejects_others_and_missing_textures() {
        let destination = shell(&[(CMPR, 8, 8, 1, &[0; 32])]);
        let mut dirty = destination.clone();
        dirty[4 + DESCRIPTOR_SIZE + 3] = 9;
        assert!(import_textures(&dirty, &destination, &[0]).is_err(), "padding that is neither zero nor counting");
        // I4, I8, RGB565, RGB5A3 come across with their format.
        for format in [0, 1, 4, 5] {
            let source = shell(&[(format, 8, 8, 1, &[7; 128])]);
            let (out, map) = import_textures(&destination, &source, &[0]).unwrap();
            let file = File::parse(&out).unwrap();
            let d = &file.descriptors()[map[0] as usize];
            assert_eq!(d.format, format);
            let len = chain_len(format, 8, 8, 1).unwrap();
            assert_eq!(len, if format < 2 { if format == 0 { 32 } else { 64 } } else { 128 });
            assert_eq!(&file.descriptor_data(map[0] as usize).unwrap()[..len], &[7; 128][..len]);
        }
        // RGBA8 (6) and other formats are not model formats.
        let rgba8 = shell(&[(6, 8, 8, 1, &[0; 32])]);
        assert!(import_textures(&destination, &rgba8, &[0]).is_err());
        // A shorter chain than the descriptor says (retail narrow textures)
        // is copied as stored.
        let short = shell(&[(CMPR, 16, 16, 1, &[5; 32]), (CMPR, 8, 8, 1, &[6; 32])]);
        let (out, map) = import_textures(&destination, &short, &[0]).unwrap();
        assert_eq!(File::parse(&out).unwrap().descriptor_data(map[0] as usize).unwrap()[..32], [5; 32]);
        assert!(import_textures(&destination, &destination, &[1]).is_err());
        for len in [0, 3, 4, 20] {
            let _ = import_textures(&vec![0xff; len], &destination, &[0]);
            let _ = import_textures(&destination, &vec![0xff; len], &[0]);
        }
    }

    #[test]
    fn parses_shell_and_preserves_metadata_and_spans() {
        let mut bytes = vec![0u8; 0x68];
        bytes[..4].copy_from_slice(&2u32.to_be_bytes());
        for (at, offset) in [(4, 0x40u32), (20, 0x60)] {
            bytes[at + 4..at + 8].copy_from_slice(&offset.to_be_bytes());
            bytes[at + 8..at + 10].copy_from_slice(&8u16.to_be_bytes());
            bytes[at + 10..at + 12].copy_from_slice(&8u16.to_be_bytes());
            bytes[at + 14..at + 16].copy_from_slice(&MARKER.to_be_bytes());
        }
        bytes[0x40..0x60].fill(0xa5);
        bytes[0x60..0x68].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let file = File::parse(&bytes).unwrap();
        assert_eq!(file.descriptors().len(), 2);
        assert_eq!(file.metadata().len(), 28);
        assert_eq!(file.descriptor_data(0).unwrap().len(), 32);
        assert_eq!(file.descriptor_data(1).unwrap(), &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(file.to_bytes(), bytes);
    }

    #[test]
    fn accepts_zero_offsets_and_rejects_bad_shells() {
        let mut bytes = vec![0u8; 0x40];
        bytes[..4].copy_from_slice(&1u32.to_be_bytes());
        bytes[4 + 14..4 + 16].copy_from_slice(&MARKER.to_be_bytes());
        let file = File::parse(&bytes).unwrap();
        assert!(file.descriptor_data(0).is_none());
        assert!(File::parse(&[0, 0, 0, 1]).is_err());
        bytes[8..12].copy_from_slice(&0x21u32.to_be_bytes());
        assert!(File::parse(&bytes).is_err());
    }

    #[test]
    fn partial_dedup_reuses_existing_and_prunes_unreferenced() {
        let mut base = vec![0u8; 4];
        base.extend((0..28).map(|i| i as u8));
        let d0 = vec![0xAAu8; 32];
        let d1 = vec![0xBBu8; 32];
        let d2 = vec![0xCCu8; 32];
        let c0 = Chain { format: CMPR, width: 8, height: 8, levels: 1, data: &d0 };
        let c1 = Chain { format: CMPR, width: 8, height: 8, levels: 1, data: &d1 };
        let c2 = Chain { format: CMPR, width: 8, height: 8, levels: 1, data: &d2 };
        let (tpl1, map1) = append_chains(&base, &[c0, c1]).unwrap();
        assert_eq!(map1, vec![0, 1]);
        // Importing [c1 (existing), c2 (new), c2 (dup in batch)] must only append c2 once!
        let (tpl2, map2) = append_chains(&tpl1, &[c1, c2, c2]).unwrap();
        assert_eq!(map2, vec![1, 2, 2]);
        assert_eq!(File::parse(&tpl2).unwrap().descriptors().len(), 3);
        // Prune index 0 and keep 1 & 2: descriptor count stays 3, payload shrinks, 1 & 2 stay intact.
        let keep: std::collections::HashSet<u16> = [1, 2].into_iter().collect();
        let (pruned_tpl, pruned_count) = prune_unreferenced(&tpl2, &keep).unwrap();
        assert_eq!(pruned_count, 1);
        assert!(pruned_tpl.len() < tpl2.len());
        let parsed = File::parse(&pruned_tpl).unwrap();
        assert_eq!(parsed.descriptors().len(), 3);
        assert!(parsed.descriptor_data(0).is_none());
        assert_eq!(pruned_tpl[4..4 + DESCRIPTOR_SIZE], EMPTY_SLOT);
        assert_eq!(parsed.descriptor_data(1).unwrap(), &d1[..]);
        assert_eq!(parsed.descriptor_data(2).unwrap(), &d2[..]);
    }
}
