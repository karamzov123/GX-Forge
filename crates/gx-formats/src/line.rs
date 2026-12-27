//! `enemy_line/line__.bin` = main.rel, AV-LZ compressed then encrypted.
//! Cipher ported from rayanht/fzgx `tools/linecrypt.py` (CC0).

use crate::{Result, lz};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    /// GFZE01 (USA) and GFZP01 (Europe).
    Int,
    /// GFZJ01.
    Jpn,
}

impl Region {
    /// (additive, multiplier, initial state)
    fn keys(self) -> (u32, u32, u32) {
        match self {
            Region::Int => (0x000C_D8F3, 0x9B36_BB94, 0xAF89_10BE),
            Region::Jpn => (0x0004_F107, 0xB5FB_6483, 0xDEAD_DEAD),
        }
    }
}

/// Encrypts or decrypts (the operation is its own inverse).
pub fn crypt(data: &[u8], region: Region) -> Vec<u8> {
    let (add, mul, mut state) = region.keys();
    let mut out = data.to_vec();
    out.resize(data.len().div_ceil(4) * 4, 0);
    for word in out.as_chunks_mut::<4>().0 {
        state = state.wrapping_mul(mul).wrapping_add(add);
        let v = u32::from_be_bytes(*word) ^ state;
        *word = v.to_be_bytes();
    }
    out.truncate(data.len());
    out
}

pub fn decode_main_rel(line_bin: &[u8], region: Region) -> Result<Vec<u8>> {
    lz::decompress(&crypt(line_bin, region))
}

pub fn encode_main_rel(rel: &[u8], region: Region) -> Vec<u8> {
    crypt(&lz::compress(rel), region)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystream_matches_reference_lcg() {
        let out = crypt(&[0; 8], Region::Int);
        assert_eq!(out, [0x2c, 0x99, 0x50, 0xcb, 0xba, 0x85, 0xd7, 0x4f]);
    }

    #[test]
    fn crypt_is_an_involution_including_partial_word() {
        let data: Vec<u8> = (0u8..=250).collect();
        for region in [Region::Int, Region::Jpn] {
            let enc = crypt(&data, region);
            assert_eq!(enc.len(), data.len());
            assert_ne!(enc, data);
            assert_eq!(crypt(&enc, region), data);
        }
    }

    #[test]
    fn main_rel_round_trips() {
        let rel = b"REL module body ".repeat(500);
        assert_eq!(decode_main_rel(&encode_main_rel(&rel, Region::Int), Region::Int).unwrap(), rel);
    }
}
