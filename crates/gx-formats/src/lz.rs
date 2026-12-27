//! Amusement Vision LZSS (`.lz`), shared by F-Zero GX and Super Monkey Ball.
//! Ported from rayanht/fzgx `tools/avlz.py` (CC0). Decompression is exact by
//! construction; compression is greedy longest-match and is not guaranteed to
//! reproduce Sega's bytes (only the decoded payload must match).

use crate::{Error, Result};

const RING: usize = 0x1000;
const RING_START: usize = 0xFEE;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 18;

fn le_u32(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes")) as usize
}

pub fn decompress(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 8 {
        return Err(Error::Lz(format!(
            "{} bytes is shorter than the 8-byte header",
            data.len()
        )));
    }
    let payload = le_u32(data, 0);
    let size = le_u32(data, 4);
    let end = payload
        .checked_add(8)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| {
            Error::Lz(format!(
                "header says {payload} payload bytes, have {}",
                data.len() - 8
            ))
        })?;

    let mut ring = [0u8; RING];
    let mut pos = RING_START;
    // Avoid reserving according to an unchecked decompressed-size field.
    // This also makes allocation proportional to input, not attacker data.
    let max_output = data.len().saturating_mul(0x1000);
    if size > max_output {
        return Err(Error::Lz(format!(
            "decoded size {size} exceeds safe input-relative limit {max_output}"
        )));
    }
    let mut out = Vec::new();
    let mut src = 8;
    let mut flags: u32 = 0;
    loop {
        flags >>= 1;
        if flags & 0x100 == 0 {
            if src >= end {
                break;
            }
            flags = data[src] as u32 | 0xFF00;
            src += 1;
        }
        if flags & 1 != 0 {
            if src >= end {
                break;
            }
            let b = data[src];
            src += 1;
            out.push(b);
            ring[pos] = b;
            pos = (pos + 1) & 0xFFF;
        } else {
            if src + 1 >= end {
                break;
            }
            let (b0, b1) = (data[src] as usize, data[src + 1] as usize);
            src += 2;
            let off = b0 | ((b1 << 4) & 0xF00);
            for k in 0..(b1 & 0xF) + MIN_MATCH {
                let b = ring[(off + k) & 0xFFF];
                out.push(b);
                ring[pos] = b;
                pos = (pos + 1) & 0xFFF;
            }
        }
        if out.len() > size {
            break;
        }
    }
    if out.len() != size {
        return Err(Error::Lz(format!(
            "header says {size} bytes, decoded {}",
            out.len()
        )));
    }
    Ok(out)
}

/// Zero-pad a compressed stream to an existing file extent.
///
/// The header payload size must describe exactly `compressed` (as every retail
/// COLI does). Whether trailing padding is safe depends on the loader: callers
/// must only use this for files whose in-game loader bounds its read and
/// decode by the header payload size.
pub fn pad_to_extent(mut compressed: Vec<u8>, extent: usize) -> Result<Vec<u8>> {
    if compressed.len() < 8 || le_u32(&compressed, 0).checked_add(8) != Some(compressed.len()) {
        return Err(Error::Lz(
            "compressed header payload size does not match stream length".into(),
        ));
    }
    if compressed.len() > extent {
        return Err(Error::Lz(format!(
            "compressed stream of {} bytes exceeds the {extent}-byte file extent",
            compressed.len()
        )));
    }
    compressed.resize(extent, 0);
    Ok(compressed)
}

/// Compress `data` with a minimum-size parse.
///
/// The longest match is found at every position; any prefix of a match is also
/// a valid match, so a backward dynamic program over literal (1 flag bit + 8
/// bits) and match (1 flag bit + 16 bits) tokens yields a parse that is optimal
/// to within the final partial flag byte. Matches never reference the initial
/// ring contents: the in-game COLI decoder (`main.rel` 0x801CD2D8) zero-fills
/// only ring slots `0..0xFEE`, and other loaders are not yet characterized.
pub fn compress(data: &[u8]) -> Vec<u8> {
    let (lengths, positions) = longest_matches(data);
    let n = data.len();
    // cost[i] = minimum bits to encode data[i..]; take[i] = token length at i.
    let mut cost = vec![0u64; n + 1];
    let mut take = vec![1u8; n];
    for i in (0..n).rev() {
        let mut best = cost[i + 1] + 9;
        let mut best_take = 1;
        for k in MIN_MATCH..=lengths[i] as usize {
            let candidate = cost[i + k] + 17;
            if candidate < best {
                (best, best_take) = (candidate, k);
            }
        }
        cost[i] = best;
        take[i] = best_take as u8;
    }

    let mut out = vec![0u8; 8];
    let mut flag_pos = out.len();
    out.push(0);
    let (mut flags, mut nflag) = (0u8, 0);
    let mut i = 0;
    while i < n {
        let step = take[i] as usize;
        if step >= MIN_MATCH {
            let ring_idx = (positions[i] as usize + RING_START) & 0xFFF;
            out.push((ring_idx & 0xFF) as u8);
            out.push((((ring_idx >> 4) & 0xF0) | (step - MIN_MATCH)) as u8);
        } else {
            flags |= 1 << nflag;
            out.push(data[i]);
        }
        i += step;
        nflag += 1;
        if nflag == 8 {
            out[flag_pos] = flags;
            (flags, nflag) = (0, 0);
            flag_pos = out.len();
            out.push(0);
        }
    }
    if nflag > 0 {
        out[flag_pos] = flags;
    } else {
        out.truncate(flag_pos);
    }
    let payload = (out.len() - 8) as u32;
    out[0..4].copy_from_slice(&payload.to_le_bytes());
    out[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

/// Fast greedy LZ77 compressor (bounded hash-chain depth, no backward DP).
/// Ideal for rapid FZGX-Native playtest overlays and Grand Prix mod builds where
/// build speed matters more than squeezing the final 1–2% for GameCube disc extents.
pub fn compress_fast(data: &[u8]) -> Vec<u8> {
    const HASH_BITS: usize = 16;
    const HASH_SIZE: usize = 1 << HASH_BITS;
    const NONE: u32 = u32::MAX;
    const MAX_CHAIN: usize = 64;

    let n = data.len();
    let hash = |p: usize| -> usize {
        let key = data[p] as u32 | ((data[p + 1] as u32) << 8) | ((data[p + 2] as u32) << 16);
        (key.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut head = vec![NONE; HASH_SIZE];
    let mut prev = vec![NONE; RING];
    let mut out = Vec::with_capacity(n / 2 + 16);
    out.resize(8, 0);
    let mut flag_pos = out.len();
    out.push(0);
    let (mut flags, mut nflag) = (0u8, 0);

    let mut i = 0;
    while i < n {
        let mut best = 0usize;
        let mut best_pos = 0usize;
        if i + MIN_MATCH <= n {
            let limit = MAX_MATCH.min(n - i);
            let h = hash(i);
            let (b0, b1, b2) = (data[i], data[i + 1], data[i + 2]);
            let mut p = head[h];
            let mut steps = 0usize;
            while p != NONE && steps < MAX_CHAIN {
                steps += 1;
                let pu = p as usize;
                if i - pu >= RING {
                    break;
                }
                if data[pu] == b0 && data[pu + 1] == b1 && data[pu + 2] == b2 {
                    let mut l = 3;
                    while l < limit && data[pu + l] == data[i + l] {
                        l += 1;
                    }
                    if l > best {
                        best = l;
                        best_pos = pu;
                        if l == limit {
                            break;
                        }
                    }
                }
                p = prev[pu & (RING - 1)];
            }
            prev[i & (RING - 1)] = head[h];
            head[h] = i as u32;
        }
        if best >= MIN_MATCH {
            let ring_idx = (best_pos + RING_START) & 0xFFF;
            out.push((ring_idx & 0xFF) as u8);
            out.push((((ring_idx >> 4) & 0xF0) | (best - MIN_MATCH)) as u8);
            // Insert skipped positions into the hash chain for better ratios.
            let end = (i + best).min(n.saturating_sub(MIN_MATCH - 1));
            for j in (i + 1)..end {
                let hj = hash(j);
                prev[j & (RING - 1)] = head[hj];
                head[hj] = j as u32;
            }
            i += best;
        } else {
            flags |= 1 << nflag;
            out.push(data[i]);
            i += 1;
        }
        nflag += 1;
        if nflag == 8 {
            out[flag_pos] = flags;
            (flags, nflag) = (0, 0);
            flag_pos = out.len();
            out.push(0);
        }
    }
    if nflag > 0 {
        out[flag_pos] = flags;
    } else {
        out.truncate(flag_pos);
    }
    let payload = (out.len() - 8) as u32;
    out[0..4].copy_from_slice(&payload.to_le_bytes());
    out[4..8].copy_from_slice(&(n as u32).to_le_bytes());
    out
}

/// Longest in-window match (length, source index) starting at every position.
/// Lengths below `MIN_MATCH` are reported as 0.
///
/// Uses a fixed-size hash-chain ring buffer (272 KiB total, zero per-trigram
/// heap allocations) while producing the exact same longest match per position.
fn longest_matches(data: &[u8]) -> (Vec<u8>, Vec<u32>) {
    const HASH_BITS: usize = 16;
    const HASH_SIZE: usize = 1 << HASH_BITS;
    const NONE: u32 = u32::MAX;

    let n = data.len();
    let hash = |p: usize| -> usize {
        let key =
            data[p] as u32 | ((data[p + 1] as u32) << 8) | ((data[p + 2] as u32) << 16);
        (key.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let mut head = vec![NONE; HASH_SIZE];
    let mut prev = vec![NONE; RING];
    let mut lengths = vec![0u8; n];
    let mut positions = vec![0u32; n];
    for i in 0..n {
        if i + MIN_MATCH > n {
            break;
        }
        let limit = MAX_MATCH.min(n - i);
        let h = hash(i);
        let (b0, b1, b2) = (data[i], data[i + 1], data[i + 2]);
        let mut best = 0;
        let mut p = head[h];
        while p != NONE {
            let pu = p as usize;
            if i - pu >= RING {
                break;
            }
            if data[pu] == b0 && data[pu + 1] == b1 && data[pu + 2] == b2 {
                let mut l = 3;
                while l < limit && data[pu + l] == data[i + l] {
                    l += 1;
                }
                if l > best {
                    best = l;
                    positions[i] = p;
                    if l == limit {
                        break;
                    }
                }
            }
            p = prev[pu & (RING - 1)];
        }
        if best >= MIN_MATCH {
            lengths[i] = best as u8;
        }
        prev[i & (RING - 1)] = head[h];
        head[h] = i as u32;
    }
    (lengths, positions)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC: [u8; 12] = [4, 0, 0, 0, 3, 0, 0, 0, 0x07, b'a', b'b', b'c'];
    const ABC3: [u8; 14] = [6, 0, 0, 0, 9, 0, 0, 0, 0x07, b'a', b'b', b'c', 0xEE, 0xF3];

    fn xorshift_bytes(n: usize) -> Vec<u8> {
        let mut s: u32 = 0x1234_5678;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn literals_encode_exactly() {
        assert_eq!(compress(b"abc"), ABC);
        assert_eq!(decompress(&ABC).unwrap(), b"abc");
    }

    #[test]
    fn back_reference_encodes_exactly() {
        assert_eq!(compress(b"abcabcabc"), ABC3);
        assert_eq!(decompress(&ABC3).unwrap(), b"abcabcabc");
    }

    #[test]
    fn round_trips() {
        let mut cases: Vec<Vec<u8>> = vec![vec![], b"a".to_vec(), vec![0; 100_000]];
        cases.push(xorshift_bytes(50_000));
        cases.push(b"F-ZERO GX ".repeat(2_000));
        for case in cases {
            assert_eq!(
                decompress(&compress(&case)).unwrap(),
                case,
                "len {}",
                case.len()
            );
        }
    }

    #[test]
    fn rejects_short_input() {
        assert!(matches!(decompress(&[1, 2, 3]), Err(Error::Lz(_))));
    }

    #[test]
    fn rejects_payload_size_past_end() {
        assert!(matches!(
            decompress(&[0xFF, 0, 0, 0, 3, 0, 0, 0, 7]),
            Err(Error::Lz(_))
        ));
    }

    #[test]
    fn rejects_wrong_uncompressed_size() {
        let mut bad = ABC;
        bad[4] = 4;
        assert!(matches!(decompress(&bad), Err(Error::Lz(_))));
    }

    #[test]
    fn rejects_huge_uncompressed_size() {
        assert!(matches!(
            decompress(&[0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]),
            Err(Error::Lz(_))
        ));
    }

    #[test]
    fn pads_to_extent_without_changing_decoded_payload() {
        let padded = pad_to_extent(ABC3.to_vec(), 32).unwrap();
        assert_eq!(padded.len(), 32);
        assert!(padded[ABC3.len()..].iter().all(|byte| *byte == 0));
        assert_eq!(decompress(&padded).unwrap(), b"abcabcabc");
        assert!(pad_to_extent(ABC3.to_vec(), ABC3.len() - 1).is_err());
        assert!(pad_to_extent(padded, 64).is_err());
    }

    #[test]
    fn compress_fast_round_trips_structured_and_random_data() {
        let mut buf = vec![0u8; 4096];
        buf.extend_from_slice(&xorshift_bytes(8192));
        buf.extend(std::iter::repeat_n(b"F-ZERO GX STAGE DATA!", 200).flatten());
        let fast = compress_fast(&buf);
        assert_eq!(decompress(&fast).unwrap(), buf);
        assert!(fast.len() < buf.len());
    }
}
