//! Retail F-Zero GX stage texture descriptor containers.
//!
//! GX stage `.tpl` payloads are not standard Nintendo TPL files. They begin
//! with a BE descriptor count followed by 16-byte descriptors. This module
//! preserves the complete source bytes and exposes only proven descriptor
//! fields; texture payloads remain opaque.
use crate::{Error, Result};

pub const DESCRIPTOR_SIZE: usize = 16;
const MARKER: u16 = 0x1234;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    pub format: u32,
    pub data_offset: u32,
    pub width: u16,
    pub height: u16,
    pub auxiliary: u16,
    pub marker: u16,
    pub data_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    descriptors: Vec<Descriptor>,
    raw: Vec<u8>,
}

impl File {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let count_bytes = bytes.get(..4).ok_or(Error::OutOfBounds {
            what: "gx_tpl.descriptor_count", offset: 0, len: 4, size: bytes.len(),
        })?;
        let count = usize::try_from(u32::from_be_bytes(count_bytes.try_into().unwrap()))
            .map_err(|_| Error::Coli("gx_tpl descriptor count does not fit usize".into()))?;
        let table_len = count.checked_mul(DESCRIPTOR_SIZE)
            .ok_or_else(|| Error::Coli("gx_tpl descriptor table overflow".into()))?;
        let table_end = 4usize.checked_add(table_len)
            .ok_or_else(|| Error::Coli("gx_tpl descriptor table overflow".into()))?;
        if table_end > bytes.len() {
            return Err(Error::OutOfBounds { what: "gx_tpl.descriptor_table", offset: 4, len: table_len, size: bytes.len() });
        }
        let mut descriptors = Vec::with_capacity(count);
        let mut offsets = Vec::with_capacity(count);
        for index in 0..count {
            let at = 4 + index * DESCRIPTOR_SIZE;
            let format = be_u32(bytes, at, "gx_tpl.descriptor.format")?;
            let data_offset = be_u32(bytes, at + 4, "gx_tpl.descriptor.data_offset")?;
            let width = be_u16(bytes, at + 8, "gx_tpl.descriptor.width")?;
            let height = be_u16(bytes, at + 10, "gx_tpl.descriptor.height")?;
            let auxiliary = be_u16(bytes, at + 12, "gx_tpl.descriptor.auxiliary")?;
            let marker = be_u16(bytes, at + 14, "gx_tpl.descriptor.marker")?;
            if marker != MARKER {
                return Err(Error::Coli(format!("gx_tpl descriptor {index} has marker {marker:#x}, expected {MARKER:#x}")));
            }
            let offset = usize::try_from(data_offset)
                .map_err(|_| Error::Coli("gx_tpl data offset does not fit usize".into()))?;
            if offset < table_end || offset > bytes.len() {
                return Err(Error::OutOfBounds { what: "gx_tpl.descriptor.data", offset, len: 0, size: bytes.len() });
            }
            offsets.push(offset);
            descriptors.push(Descriptor { format, data_offset, width, height, auxiliary, marker, data_end: bytes.len() });
        }
        let mut sorted = offsets.clone();
        sorted.sort_unstable();
        for descriptor in &mut descriptors {
            let start = descriptor.data_offset as usize;
            descriptor.data_end = sorted.iter().copied().find(|&offset| offset > start).unwrap_or(bytes.len());
        }
        Ok(Self { descriptors, raw: bytes.to_vec() })
    }

    pub fn descriptors(&self) -> &[Descriptor] { &self.descriptors }

    pub fn descriptor_data(&self, index: usize) -> Option<&[u8]> {
        let descriptor = self.descriptors.get(index)?;
        Some(&self.raw[descriptor.data_offset as usize..descriptor.data_end])
    }

    pub fn to_bytes(&self) -> Vec<u8> { self.raw.clone() }
}

fn be_u16(bytes: &[u8], offset: usize, what: &'static str) -> Result<u16> {
    let value = bytes.get(offset..offset.checked_add(2).ok_or_else(|| Error::Coli(format!("{what} offset overflow")))?).ok_or(Error::OutOfBounds { what, offset, len: 2, size: bytes.len() })?;
    Ok(u16::from_be_bytes(value.try_into().unwrap()))
}
fn be_u32(bytes: &[u8], offset: usize, what: &'static str) -> Result<u32> {
    let value = bytes.get(offset..offset.checked_add(4).ok_or_else(|| Error::Coli(format!("{what} offset overflow")))?).ok_or(Error::OutOfBounds { what, offset, len: 4, size: bytes.len() })?;
    Ok(u32::from_be_bytes(value.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_gx_descriptors_and_preserves_opaque_payload() {
        let mut bytes = vec![0u8; 4 + 2 * DESCRIPTOR_SIZE + 8];
        bytes[..4].copy_from_slice(&2u32.to_be_bytes());
        for (at, offset, width, height, aux) in [(4, 0x24u32, 8u16, 8u16, 4u16), (20, 0x28u32, 4, 4, 7)] {
            bytes[at..at + 4].copy_from_slice(&14u32.to_be_bytes());
            bytes[at + 4..at + 8].copy_from_slice(&offset.to_be_bytes());
            bytes[at + 8..at + 10].copy_from_slice(&width.to_be_bytes());
            bytes[at + 10..at + 12].copy_from_slice(&height.to_be_bytes());
            bytes[at + 12..at + 14].copy_from_slice(&aux.to_be_bytes());
            bytes[at + 14..at + 16].copy_from_slice(&MARKER.to_be_bytes());
        }
        bytes[0x24..0x28].copy_from_slice(&[1, 2, 3, 4]);
        bytes[0x28..0x2c].copy_from_slice(&[5, 6, 7, 8]);
        let file = File::parse(&bytes).unwrap();
        assert_eq!(file.descriptors().len(), 2);
        assert_eq!(file.descriptor_data(0).unwrap(), &[1, 2, 3, 4]);
        assert_eq!(file.to_bytes(), bytes);
    }
    #[test]
    fn rejects_bad_marker_and_truncated_table() {
        assert!(File::parse(&[0, 0, 0, 1]).is_err());
        let mut bytes = vec![0u8; 4 + DESCRIPTOR_SIZE];
        bytes[..4].copy_from_slice(&1u32.to_be_bytes());
        assert!(File::parse(&bytes).is_err());
    }
}
