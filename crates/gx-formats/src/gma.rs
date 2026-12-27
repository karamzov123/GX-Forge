//! Lossless shell parser for retail F-Zero GX stage GMA containers.
//!
//! The stage corpus proves a directory shell, not the meaning of its payloads.
//! This module exposes only the checked shell fields and preserves every byte;
//! post-header records and metadata remain opaque.
use crate::{Error, Result};

pub const DIRECTORY_OFFSET: usize = 0x10;
const DIRECTORY_RECORD_SIZE: usize = 8;
const SENTINEL_OFFSET: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectoryRecord {
    pub data_offset: u32,
    pub cumulative_value: u32,
}

impl DirectoryRecord {
    pub fn is_sentinel(self) -> bool {
        self.data_offset == SENTINEL_OFFSET
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    directory_count: u32,
    header_size: u32,
    reserved: [u8; 8],
    records: Vec<DirectoryRecord>,
    metadata: Vec<u8>,
    raw: Vec<u8>,
}

impl File {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let directory_count = be_u32(bytes, 0, "gma.directory_count")?;
        let header_size = be_u32(bytes, 4, "gma.header_size")?;
        let header_size_usize = usize::try_from(header_size)
            .map_err(|_| Error::Coli("gma header size does not fit usize".into()))?;
        let count = usize::try_from(directory_count)
            .map_err(|_| Error::Coli("gma directory count does not fit usize".into()))?;
        // The count includes the trailing name-table/sentinel slot.  The
        // corpus has count - 1 actual directory records; st49 therefore has
        // a count of one and no records.
        let record_count = count.saturating_sub(1);
        let directory_len = record_count
            .checked_mul(DIRECTORY_RECORD_SIZE)
            .ok_or_else(|| Error::Coli("gma directory size overflow".into()))?;
        let directory_end = DIRECTORY_OFFSET
            .checked_add(directory_len)
            .ok_or_else(|| Error::Coli("gma directory end overflow".into()))?;
        if header_size_usize < directory_end {
            return Err(Error::Coli(format!(
                "gma header size {header_size:#x} precedes directory end {directory_end:#x}"
            )));
        }
        if header_size_usize > bytes.len() {
            return Err(Error::OutOfBounds {
                what: "gma.header",
                offset: 0,
                len: header_size_usize,
                size: bytes.len(),
            });
        }
        let mut records = Vec::new();
        records
            .try_reserve(record_count)
            .map_err(|_| Error::Coli("gma directory allocation failed".into()))?;
        let mut previous_offset = None;
        let mut previous_cumulative = None;
        for index in 0..record_count {
            let at = DIRECTORY_OFFSET + index * DIRECTORY_RECORD_SIZE;
            let data_offset = be_u32(bytes, at, "gma.directory.data_offset")?;
            let cumulative_value = be_u32(bytes, at + 4, "gma.directory.cumulative_value")?;
            if data_offset != SENTINEL_OFFSET {
                let offset = usize::try_from(data_offset)
                    .map_err(|_| Error::Coli("gma data offset does not fit usize".into()))?;
                if offset >= bytes.len() {
                    return Err(Error::OutOfBounds {
                        what: "gma.directory.data",
                        offset,
                        len: 1,
                        size: bytes.len(),
                    });
                }
                if offset % 32 != 0 {
                    return Err(Error::Coli(format!(
                        "gma directory record {index} offset {data_offset:#x} is not 32-byte aligned"
                    )));
                }
                if previous_offset.is_some_and(|previous| offset <= previous) {
                    return Err(Error::Coli(format!(
                        "gma directory record {index} offset is not increasing"
                    )));
                }
                if previous_cumulative.is_some_and(|previous| cumulative_value <= previous) {
                    return Err(Error::Coli(format!(
                        "gma directory record {index} cumulative value is not increasing"
                    )));
                }
                previous_offset = Some(offset);
                previous_cumulative = Some(cumulative_value);
            }
            records.push(DirectoryRecord {
                data_offset,
                cumulative_value,
            });
        }
        let mut reserved = [0u8; 8];
        reserved.copy_from_slice(bytes.get(8..DIRECTORY_OFFSET).ok_or(Error::OutOfBounds {
            what: "gma.reserved",
            offset: 8,
            len: 8,
            size: bytes.len(),
        })?);
        let metadata_len = header_size_usize - directory_end;
        let mut metadata = Vec::new();
        metadata
            .try_reserve(metadata_len)
            .map_err(|_| Error::Coli("gma metadata allocation failed".into()))?;
        metadata.extend_from_slice(&bytes[directory_end..header_size_usize]);
        let mut raw = Vec::new();
        raw.try_reserve(bytes.len())
            .map_err(|_| Error::Coli("gma source allocation failed".into()))?;
        raw.extend_from_slice(bytes);
        Ok(Self {
            directory_count,
            header_size,
            reserved,
            records,
            metadata,
            raw,
        })
    }

    pub fn directory_count(&self) -> u32 {
        self.directory_count
    }

    pub fn header_size(&self) -> u32 {
        self.header_size
    }

    pub fn reserved(&self) -> &[u8; 8] {
        &self.reserved
    }

    pub fn records(&self) -> &[DirectoryRecord] {
        &self.records
    }

    pub fn metadata(&self) -> &[u8] {
        &self.metadata
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.raw.clone()
    }

    /// Return the starting byte offset within the container for every model.
    pub fn model_offsets(&self) -> Vec<usize> {
        let mut offsets = Vec::with_capacity(self.records.len() + 1);
        let header = self.header_size as usize;
        offsets.push(header);
        for rec in &self.records {
            if !rec.is_sentinel() {
                let off = header + rec.data_offset as usize;
                if !offsets.contains(&off) {
                    offsets.push(off);
                }
            }
        }
        offsets.sort();
        offsets
    }

    /// Return raw byte slices for every model payload in the container.
    pub fn model_slices(&self) -> Vec<&[u8]> {
        let offsets = self.model_offsets();
        let mut slices = Vec::with_capacity(offsets.len());
        for i in 0..offsets.len() {
            let start = offsets[i];
            let end = if i + 1 < offsets.len() {
                offsets[i + 1]
            } else {
                self.raw.len()
            };
            if start <= end && end <= self.raw.len() {
                slices.push(&self.raw[start..end]);
            }
        }
        slices
    }

    /// Build a new stage GMA container from named model byte buffers.
    pub fn build(models: &[(&str, &[u8])]) -> Result<Vec<u8>> {
        if models.is_empty() {
            return Err(Error::Coli("cannot build GMA container with zero models".into()));
        }

        let directory_count = u32::try_from(models.len())
            .map_err(|_| Error::Coli("model count exceeds u32".into()))?;

        let record_count = models.len().saturating_sub(1);
        let directory_len = record_count
            .checked_mul(DIRECTORY_RECORD_SIZE)
            .ok_or_else(|| Error::Coli("directory length overflow".into()))?;
        let directory_end = DIRECTORY_OFFSET
            .checked_add(directory_len)
            .ok_or_else(|| Error::Coli("directory end overflow".into()))?;

        // Build metadata containing sequential null-terminated ASCII names
        let mut metadata = Vec::new();
        for (name, _) in models {
            metadata.extend_from_slice(name.as_bytes());
            metadata.push(0);
        }

        let raw_header_size = directory_end
            .checked_add(metadata.len())
            .ok_or_else(|| Error::Coli("header size overflow".into()))?;
        let header_size = raw_header_size
            .checked_next_multiple_of(32)
            .ok_or_else(|| Error::Coli("aligned header size overflow".into()))?;

        let mut writer = crate::bin::Writer::new();
        writer.u32(directory_count);
        writer.u32(u32::try_from(header_size).map_err(|_| Error::Coli("header size exceeds u32".into()))?);
        writer.bytes(&[0u8; 8]); // reserved

        // Compute offsets for models 1..models.len()
        let mut model_offsets = Vec::new();
        let mut current_offset: usize = 0;
        for (i, (_, payload)) in models.iter().enumerate() {
            if i > 0 {
                model_offsets.push(current_offset);
            }
            let aligned = payload.len()
                .checked_next_multiple_of(32)
                .ok_or_else(|| Error::Coli("payload alignment overflow".into()))?;
            current_offset = current_offset
                .checked_add(aligned)
                .ok_or_else(|| Error::Coli("model offset overflow".into()))?;
        }

        // Write directory records (cumulative = byte offset of each name in metadata)
        let mut name_offsets = Vec::with_capacity(models.len());
        let mut name_pos: usize = 0;
        for (name, _) in models {
            name_offsets.push(name_pos);
            name_pos = name_pos
                .checked_add(name.len() + 1)
                .ok_or_else(|| Error::Coli("name table offset overflow".into()))?;
        }
        for (i, &offset) in model_offsets.iter().enumerate() {
            let data_offset = u32::try_from(offset)
                .map_err(|_| Error::Coli("model offset exceeds u32".into()))?;
            let cumulative = u32::try_from(name_offsets[i + 1])
                .map_err(|_| Error::Coli("cumulative overflow".into()))?;
            writer.u32(data_offset);
            writer.u32(cumulative);
        }

        // Write metadata
        writer.bytes(&metadata);

        // Pad header to 32 bytes
        while writer.pos() < header_size {
            writer.u8(0);
        }

        // Write model payloads, each padded to 32 bytes
        for (_, payload) in models {
            writer.bytes(payload);
            let aligned_end = writer.pos()
                .checked_next_multiple_of(32)
                .ok_or_else(|| Error::Coli("payload alignment overflow".into()))?;
            while writer.pos() < aligned_end {
                writer.u8(0);
            }
        }

        Ok(writer.into_inner())
    }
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
    Ok(u32::from_be_bytes(value.try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    #[test]
    fn parses_shell_and_preserves_opaque_regions() {
        let mut bytes = vec![0u8; 0x80];
        put_u32(&mut bytes, 0, 3);
        put_u32(&mut bytes, 4, 0x40);
        bytes[8..16].copy_from_slice(b"reserved");
        put_u32(&mut bytes, 0x10, 0x60);
        put_u32(&mut bytes, 0x14, 7);
        put_u32(&mut bytes, 0x18, u32::MAX);
        put_u32(&mut bytes, 0x1c, 99);
        bytes[0x20..0x38].copy_from_slice(b"metadata-is-opaque\0\0\0\0\0\0");
        bytes[0x60..0x64].copy_from_slice(b"data");
        let file = File::parse(&bytes).unwrap();
        assert_eq!(file.directory_count(), 3);
        assert_eq!(file.header_size(), 0x40);
        assert!(file.records()[1].is_sentinel());
        assert_eq!(&file.metadata()[..18], b"metadata-is-opaque");
        assert_eq!(file.metadata().len(), 0x20);
        assert_eq!(file.to_bytes(), bytes);
    }

    #[test]
    fn rejects_bad_directory_bounds_alignment_and_order() {
        assert!(File::parse(&[0; 15]).is_err());
        let mut bytes = vec![0u8; 0x40];
        put_u32(&mut bytes, 0, 2);
        put_u32(&mut bytes, 4, 0x20);
        put_u32(&mut bytes, 0x10, 0x22);
        assert!(File::parse(&bytes).is_err());
        put_u32(&mut bytes, 0x10, 0x20);
        put_u32(&mut bytes, 0x14, 2);
        put_u32(&mut bytes, 4, 0x10);
        assert!(File::parse(&bytes).is_err());
    }

    #[test]
    fn builds_valid_container_and_roundtrips() {
        let model0 = b"GCMF-payload-00000000000000000000";
        let model1 = b"GCMF-payload-11111111111111111111";
        let models = [("MODEL_A", &model0[..]), ("MODEL_B", &model1[..])];

        let built_bytes = File::build(&models).unwrap();
        let parsed = File::parse(&built_bytes).unwrap();

        assert_eq!(parsed.directory_count(), 2);
        assert_eq!(parsed.model_offsets().len(), 2);

        let slices = parsed.model_slices();
        assert_eq!(slices.len(), 2);
        assert_eq!(&slices[0][..model0.len()], model0);
        assert_eq!(&slices[1][..model1.len()], model1);
    }
}

/// Named model entries of a stage GMA, read with the retail layout: `count`
/// 8-byte records at `+0x08`, each `{u32 data offset from header_size,
/// u32 name offset from the name table}`; the name table follows the records.
/// (`File`'s `DIRECTORY_OFFSET`/`cumulative_value` view is the same bytes
/// shifted by record 0, which is `(0, 0)` in retail.) Returns
/// `(name, model start, model end)`, where the end is the next model's start
/// or the end of the file.
pub fn named_models(bytes: &[u8]) -> Result<Vec<(String, usize, usize)>> {
    let count = be_u32(bytes, 0, "gma.count")? as usize;
    let header = be_u32(bytes, 4, "gma.header_size")? as usize;
    let names = count
        .checked_mul(DIRECTORY_RECORD_SIZE)
        .and_then(|len| len.checked_add(8))
        .filter(|&names| names <= header && header <= bytes.len())
        .ok_or_else(|| Error::Coli("gma directory exceeds its header".into()))?;
    let mut models = Vec::new();
    for index in 0..count {
        let data = be_u32(bytes, 8 + 8 * index, "gma.data_offset")?;
        if data == SENTINEL_OFFSET {
            continue;
        }
        let start = header
            .checked_add(data as usize)
            .filter(|&start| start <= bytes.len())
            .ok_or_else(|| Error::Coli(format!("gma model {index} starts outside the file")))?;
        let name_at = names
            .checked_add(be_u32(bytes, 12 + 8 * index, "gma.name_offset")? as usize)
            .filter(|&at| at < header)
            .ok_or_else(|| Error::Coli(format!("gma model {index} name is outside the header")))?;
        let name_end = bytes[name_at..header]
            .iter()
            .position(|&byte| byte == 0)
            .ok_or_else(|| Error::Coli(format!("gma model {index} name is unterminated")))?;
        let name = String::from_utf8_lossy(&bytes[name_at..name_at + name_end]).into_owned();
        models.push((name, start, bytes.len()));
    }
    let mut starts: Vec<usize> = models.iter().map(|m| m.1).collect();
    starts.sort_unstable();
    for model in &mut models {
        model.2 = starts.iter().copied().find(|&s| s > model.1).unwrap_or(bytes.len());
    }
    Ok(models)
}

/// Replace model `name` with `model` (zero-padded to 32 bytes), moving every
/// later model and adding the size change to their directory data offsets.
/// The header, name table and every other model's bytes are unchanged; the
/// file length changes by the size difference.
pub fn resize_model(bytes: &[u8], name: &str, model: &[u8]) -> Result<Vec<u8>> {
    let models = named_models(bytes)?;
    let (_, start, end) = models
        .iter()
        .find(|entry| entry.0 == name)
        .cloned()
        .ok_or_else(|| Error::Coli(format!("gma has no model named {name}")))?;
    let header = be_u32(bytes, 4, "gma.header_size")? as usize;
    let padded = model
        .len()
        .checked_next_multiple_of(32)
        .ok_or_else(|| Error::Coli("model size overflows".into()))?;
    let mut out = Vec::new();
    out.try_reserve(bytes.len() - (end - start) + padded)
        .map_err(|_| Error::Coli("gma allocation failed".into()))?;
    out.extend_from_slice(&bytes[..start]);
    out.extend_from_slice(model);
    out.resize(start + padded, 0);
    out.extend_from_slice(&bytes[end..]);
    let target = (start - header) as u32;
    for index in 0..be_u32(bytes, 0, "gma.count")? as usize {
        let at = 8 + 8 * index;
        let data = be_u32(bytes, at, "gma.data_offset")?;
        if data == SENTINEL_OFFSET || data <= target {
            continue;
        }
        let moved = (data as usize + padded)
            .checked_sub(end - start)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| Error::Coli("moved model offset does not fit".into()))?;
        out[at..at + 4].copy_from_slice(&moved.to_be_bytes());
    }
    // Every other model keeps its bytes under its name.
    let after = named_models(&out)?;
    for ((old_name, old_start, old_end), (new_name, new_start, new_end)) in models.iter().zip(&after) {
        if old_name != new_name {
            return Err(Error::Coli("resized gma changed its model names".into()));
        }
        if old_name != name && bytes[*old_start..*old_end] != out[*new_start..*new_end] {
            return Err(Error::Coli(format!("resized gma changed model {old_name}")));
        }
    }
    Ok(out)
}

/// Add `models` (name, GCMF bytes) after every existing model. The
/// directory gains one record each (data offset after the last model, name
/// offset after the last name), so the header grows and every existing
/// model keeps its bytes and its data offset (offsets count from the end of
/// the header). Names must be new, non-empty ASCII without NUL.
pub fn append_models(bytes: &[u8], models: &[(&str, &[u8])]) -> Result<Vec<u8>> {
    let existing = named_models(bytes)?;
    let count = be_u32(bytes, 0, "gma.count")? as usize;
    let header = be_u32(bytes, 4, "gma.header_size")? as usize;
    let names = 8 + DIRECTORY_RECORD_SIZE * count;
    let mut used = 0usize;
    for index in 0..count {
        if be_u32(bytes, 8 + 8 * index, "gma.data_offset")? == SENTINEL_OFFSET {
            continue;
        }
        let at = names + be_u32(bytes, 12 + 8 * index, "gma.name_offset")? as usize;
        let len = bytes[at..header].iter().position(|&b| b == 0).unwrap_or(0);
        used = used.max(at + len + 1 - names);
    }
    for (name, model) in models {
        if name.is_empty() || !name.is_ascii() || name.contains('\0') || existing.iter().any(|m| m.0 == *name) {
            return Err(Error::Coli(format!("model name {name:?} is empty, not ASCII or already in the GMA")));
        }
        if model.is_empty() {
            return Err(Error::Coli(format!("model {name} is empty")));
        }
    }
    let new_count = count + models.len();
    let mut table = bytes[names..names + used].to_vec();
    let mut records = Vec::new();
    let mut data = bytes.len() - header;
    data = data.checked_next_multiple_of(32).ok_or_else(|| Error::Coli("gma size overflows".into()))?;
    let mut payload = Vec::new();
    for (name, model) in models {
        let (data_at, name_at) = (u32::try_from(data + payload.len()), u32::try_from(table.len()));
        records.push((data_at.map_err(|_| Error::Coli("gma offset overflows".into()))?, name_at.map_err(|_| Error::Coli("gma name offset overflows".into()))?));
        table.extend_from_slice(name.as_bytes());
        table.push(0);
        payload.extend_from_slice(model);
        payload.resize(payload.len().next_multiple_of(32), 0);
    }
    let new_header = (8 + DIRECTORY_RECORD_SIZE * new_count + table.len()).next_multiple_of(32);
    let mut out = Vec::new();
    out.try_reserve(new_header + data + payload.len()).map_err(|_| Error::Coli("gma allocation failed".into()))?;
    out.extend_from_slice(&u32::try_from(new_count).map_err(|_| Error::Coli("gma count overflows".into()))?.to_be_bytes());
    out.extend_from_slice(&u32::try_from(new_header).map_err(|_| Error::Coli("gma header overflows".into()))?.to_be_bytes());
    out.extend_from_slice(&bytes[8..names]);
    for (data_at, name_at) in &records {
        out.extend_from_slice(&data_at.to_be_bytes());
        out.extend_from_slice(&name_at.to_be_bytes());
    }
    out.extend_from_slice(&table);
    out.resize(new_header, 0);
    out.extend_from_slice(&bytes[header..]);
    out.resize(new_header + data, 0);
    out.extend_from_slice(&payload);
    // Every model keeps its bytes under its name; the new ones follow.
    let after = named_models(&out)?;
    for (old, new) in existing.iter().zip(&after) {
        if old.0 != new.0 || bytes[old.1..old.2] != out[new.1..new.1 + (old.2 - old.1)] {
            return Err(Error::Coli(format!("appending models changed model {}", old.0)));
        }
    }
    for ((name, model), new) in models.iter().zip(&after[existing.len()..]) {
        if new.0 != *name || out[new.1..new.1 + model.len()] != **model {
            return Err(Error::Coli(format!("appended model {name} did not read back")));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod named_model_tests {
    use super::*;

    fn gma() -> Vec<u8> {
        // Two models, "A" (0x20 bytes) and "BB"; names at 0x18.
        let mut b = vec![0u8; 0x40];
        b[0..4].copy_from_slice(&2u32.to_be_bytes());
        b[4..8].copy_from_slice(&0x20u32.to_be_bytes());
        b[0x10..0x14].copy_from_slice(&0x20u32.to_be_bytes());
        b[0x14..0x18].copy_from_slice(&2u32.to_be_bytes());
        b[0x18..0x1d].copy_from_slice(b"A\0BB\0");
        b.extend([7u8; 0x20]);
        b
    }

    #[test]
    fn appends_models_keeping_every_existing_one() {
        let bytes = gma();
        let out = append_models(&bytes, &[("CCC", &[9u8; 40]), ("D", &[5u8; 3])]).unwrap();
        let models = named_models(&out).unwrap();
        assert_eq!(models.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["A", "BB", "CCC", "D"]);
        let before = named_models(&bytes).unwrap();
        for (old, new) in before.iter().zip(&models) {
            assert_eq!(&out[new.1..new.1 + (old.2 - old.1)], &bytes[old.1..old.2], "{}", old.0);
        }
        assert_eq!(&out[models[2].1..models[2].1 + 40], &[9u8; 40][..]);
        assert_eq!(&out[models[3].1..models[3].1 + 3], &[5u8; 3][..]);
        assert_eq!((out.len() - models[3].1) % 32, 0);
        assert!(append_models(&bytes, &[("A", &[1])]).is_err(), "names stay unique");
        assert!(append_models(&bytes, &[("", &[1])]).is_err());
    }

    #[test]
    fn lists_and_replaces_models_in_place() {
        let bytes = gma();
        assert_eq!(
            named_models(&bytes).unwrap(),
            vec![("A".into(), 0x20, 0x40), ("BB".into(), 0x40, 0x60)]
        );
        let same = resize_model(&bytes, "A", &[1, 2]).unwrap();
        assert_eq!(same.len(), bytes.len());
        assert_eq!(&same[0x20..0x23], &[1, 2, 0]);
        assert_eq!(&same[0x40..], &bytes[0x40..]);
        let grown = resize_model(&bytes, "A", &[9; 0x21]).unwrap();
        assert_eq!(grown.len(), bytes.len() + 0x20);
        assert_eq!(named_models(&grown).unwrap()[1], ("BB".into(), 0x60, 0x80));
        assert_eq!(&grown[0x60..], &bytes[0x40..]);
        let shrunk = resize_model(&bytes, "BB", &[]).unwrap();
        assert_eq!(shrunk.len(), 0x40);
        assert!(resize_model(&bytes, "C", &[0]).is_err());
        for len in [0, 4, 8, 0x1c, 0x30] {
            let _ = named_models(&bytes[..len]);
        }
    }
}
