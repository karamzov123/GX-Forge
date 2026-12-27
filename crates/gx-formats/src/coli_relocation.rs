//! The COLI_COURSE load-time pointer relocation inventory.
//!
//! After decompression, the stage loader (`main.rel` text+`0x13b98`, with the
//! recursive track-segment walk at text+`0x13a28`) turns file offsets into
//! absolute pointers by adding the buffer base to a fixed set of words. This
//! module models that walk over raw bytes. Every word it returns is a word the
//! game relocates; no other word in the file is ever used as a pointer by the
//! loader.
//!
//! Evidence (working notes "2026-09-22-coli-relocation-inventory"): the
//! model was derived from retail disassembly and compared with loaded COLI
//! buffers in 36 retail MEM1 dumps. Every word observed as `file + base`
//! is predicted, and every predicted word that is not observed was
//! overwritten later by the running game.
//!
//! The walk rejects inputs the retail loader would mishandle rather than
//! modelling the resulting corruption. These include a word relocated twice,
//! a null segment pointer on a track node, and a dereference outside the file.
//! This makes it usable as a validator for generated files.

use crate::{Error, Result};

/// One relocated word: its file offset and the file offset it points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelocationSite {
    pub offset: usize,
    pub target: u32,
}

const COLI_STATIC_RECORD: usize = 0x4b0;
const TRACK_NODE: usize = 12;
const TRACK_SEGMENT: usize = 0x50;

struct Walk<'a> {
    bytes: &'a [u8],
    relocated: Vec<bool>,
    sites: Vec<RelocationSite>,
}

impl<'a> Walk<'a> {
    fn u32(&self, offset: usize) -> Result<u32> {
        offset
            .checked_add(4)
            .and_then(|end| self.bytes.get(offset..end))
            .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
            .ok_or_else(|| {
                Error::Coli(format!("relocation walk reads outside the file at {offset:#x}"))
            })
    }

    fn i32(&self, offset: usize) -> Result<i32> {
        self.u32(offset).map(|value| value as i32)
    }

    /// Relocate the word at `offset`. Guarded sites mirror the loader's
    /// `cmplwi 0; beq` skip and return `None` for a zero word.
    fn relocate(&mut self, offset: usize, guarded: bool) -> Result<Option<usize>> {
        if !offset.is_multiple_of(4) {
            return Err(Error::Coli(format!(
                "relocated word at {offset:#x} is not 4-byte aligned"
            )));
        }
        let target = self.u32(offset)?;
        if guarded && target == 0 {
            return Ok(None);
        }
        let slot = &mut self.relocated[offset / 4];
        if *slot {
            return Err(Error::Coli(format!(
                "word at {offset:#x} would be relocated twice by the loader"
            )));
        }
        *slot = true;
        let target_offset = usize::try_from(target)
            .ok()
            .filter(|&target| target < self.bytes.len())
            .ok_or_else(|| {
                Error::Coli(format!(
                    "relocated word at {offset:#x} targets {target:#x}, outside the {:#x}-byte file",
                    self.bytes.len()
                ))
            })?;
        self.sites
            .try_reserve(1)
            .map_err(|_| Error::Coli("relocation inventory allocation failed".into()))?;
        self.sites.push(RelocationSite { offset, target });
        Ok(Some(target_offset))
    }

    fn guarded(&mut self, offset: usize) -> Result<Option<usize>> {
        self.relocate(offset, true)
    }

    fn always(&mut self, offset: usize) -> Result<usize> {
        self.relocate(offset, false)?.ok_or_else(|| {
            Error::Coli(format!("unguarded relocation at {offset:#x} yielded no target"))
        })
    }

    fn element(base: usize, index: usize, stride: usize) -> Result<usize> {
        index
            .checked_mul(stride)
            .and_then(|delta| base.checked_add(delta))
            .ok_or_else(|| Error::Coli("relocation walk element offset overflows".into()))
    }

    fn at(base: usize, field: usize) -> Result<usize> {
        base.checked_add(field)
            .ok_or_else(|| Error::Coli("relocation walk field offset overflows".into()))
    }

    fn count(&self, offset: usize) -> Result<usize> {
        usize::try_from(self.u32(offset)?)
            .map_err(|_| Error::Coli(format!("count at {offset:#x} does not fit usize")))
    }

    /// text+0x13a28, iterated with an explicit stack instead of recursion.
    fn segments(&mut self, root: usize) -> Result<()> {
        let mut pending = vec![root];
        while let Some(segment) = pending.pop() {
            let curve = self.guarded(Self::at(segment, 4)?)?;
            self.guarded(Self::at(segment, 8)?)?;
            let children = self.guarded(Self::at(segment, 0x10)?)?;
            // The loader dereferences +0x04 without a null check.
            let curve = curve.ok_or_else(|| {
                Error::Coli(format!(
                    "track segment at {segment:#x} has a null curve pointer the loader dereferences"
                ))
            })?;
            for field in (0x24..0x48).step_by(4) {
                self.guarded(Self::at(curve, field)?)?;
            }
            let child_count = self.i32(Self::at(segment, 0xc)?)?;
            if child_count > 0 {
                let children = children.ok_or_else(|| {
                    Error::Coli(format!(
                        "track segment at {segment:#x} has {child_count} children but a null child pointer"
                    ))
                })?;
                for index in (0..child_count as usize).rev() {
                    let child = Self::element(children, index, TRACK_SEGMENT)?;
                    if child >= self.bytes.len() {
                        return Err(Error::Coli(format!(
                            "track segment child {child:#x} is outside the file"
                        )));
                    }
                    pending
                        .try_reserve(1)
                        .map_err(|_| Error::Coli("segment walk allocation failed".into()))?;
                    pending.push(child);
                }
            }
        }
        Ok(())
    }

    fn track_nodes(&mut self) -> Result<()> {
        let Some(nodes) = self.guarded(0x0c)? else {
            return Ok(());
        };
        let mut previous = 0u32;
        for index in 0..self.count(0x08)? {
            let node = Self::element(nodes, index, TRACK_NODE)?;
            self.guarded(Self::at(node, 4)?)?;
            let segment = self.guarded(Self::at(node, 8)?)?;
            let raw = self.u32(Self::at(node, 8)?)?;
            // The loader skips a node whose segment equals the previous
            // node's; any other repeat is relocated again.
            if raw != previous {
                let segment = segment.ok_or_else(|| {
                    Error::Coli(format!(
                        "track node {index} has a null segment the loader would walk"
                    ))
                })?;
                self.segments(segment)?;
            }
            previous = raw;
        }
        Ok(())
    }

    fn static_records(&mut self) -> Result<()> {
        let records = self.always(0x1c)?;
        for index in 0..self.count(0x18)? {
            let record = Self::element(records, index, COLI_STATIC_RECORD)?;
            if let Some(channels) = self.guarded(Self::at(record, 0x14)?)? {
                for field in [4, 0xc, 0x14, 0x1c, 0x24, 0x2c] {
                    self.guarded(Self::at(channels, field)?)?;
                }
            }
            self.guarded(Self::at(record, 0x24)?)?;
            let width = self.count(Self::at(record, 0x70)?)?;
            let height = self.count(Self::at(record, 0x74)?)?;
            let cells = width
                .checked_mul(height)
                .ok_or_else(|| Error::Coli("static record grid size overflows".into()))?;
            for group in [0x28, 0x7c] {
                if group == 0x7c {
                    self.guarded(Self::at(record, 0x78)?)?;
                }
                for pair in 0..7 {
                    for half in [0, 4] {
                        let field = Self::at(Self::element(Self::at(record, group)?, pair, 8)?, half)?;
                        if let Some(table) = self.guarded(field)? {
                            for cell in 0..cells {
                                self.guarded(Self::element(table, cell, 4)?)?;
                            }
                        }
                    }
                }
            }
            for field in [0xb8, 0xc0, 0xc8, 0xd0, 0xd8, 0xe0, 0xf4, 0xe8, 0x110, 0x114, 0x118, 0x11c] {
                self.guarded(Self::at(record, field)?)?;
            }
        }
        Ok(())
    }

    fn header_arrays(&mut self) -> Result<()> {
        for field in [0x20, 0x24, 0x2c, 0x3c, 0x44] {
            self.guarded(field)?;
        }
        if let Some(array) = self.guarded(0x60)? {
            for index in 0..self.count(0x5c)? {
                self.always(Self::element(array, index, 36)?)?;
            }
        }
        if let Some(array) = self.guarded(0x70)? {
            for index in 0..self.count(0x6c)? {
                self.always(Self::element(array, index, 4)?)?;
            }
        }
        if let Some(block) = self.guarded(0x80)? {
            for field in [4, 0xc, 0x14, 0x1c, 0x24, 0x2c] {
                self.always(Self::at(block, field)?)?;
            }
        }
        self.guarded(0x84)?;
        if let Some(array) = self.guarded(0x8c)? {
            for index in 0..self.count(0x88)? {
                let record = Self::element(array, index, 0xa0)?;
                for field in [0xc, 0x14, 0x1c] {
                    self.guarded(Self::at(record, field)?)?;
                }
            }
        }
        if let Some(array) = self.guarded(0x78)? {
            for index in 0..self.count(0x74)? {
                let record = Self::element(array, index, 0x70)?;
                self.always(record)?;
                for field in [0x24, 0x2c, 0x34, 0x3c, 0x44, 0x4c, 0x54] {
                    self.guarded(Self::at(record, field)?)?;
                }
                if self.u32(Self::at(record, 0x4c)?)? != 0 {
                    self.always(Self::at(record, 0x5c)?)?;
                }
            }
        }
        for field in [0x90, 0x98, 0xa0, 0xa8, 0xb0] {
            self.guarded(field)?;
        }
        if let Some(array) = self.guarded(0xb8)? {
            for index in 0..self.count(0xb4)? {
                let record = Self::element(array, index, 56)?;
                if let Some(channels) = self.guarded(Self::at(record, 0x10)?)? {
                    for field in [4, 0xc, 0x14, 0x1c, 0x24, 0x2c] {
                        self.guarded(Self::at(channels, field)?)?;
                    }
                }
            }
        }
        if let Some(grid) = self.guarded(0xbc)? {
            let cells = self
                .count(0xd0)?
                .checked_mul(self.count(0xd4)?)
                .ok_or_else(|| Error::Coli("checkpoint grid size overflows".into()))?;
            for cell in 0..cells {
                self.guarded(Self::element(grid, cell, 4)?)?;
            }
        }
        if let Some(array) = self.guarded(0x54)? {
            for index in 0..self.count(0x48)? {
                let record = Self::element(array, index, 64)?;
                if let Some(table) = self.guarded(Self::at(record, 0x30)?)? {
                    for field in (0x30..=0x120).step_by(24) {
                        self.guarded(Self::at(table, field)?)?;
                    }
                }
                if let Some(table) = self.guarded(Self::at(record, 0x34)?)? {
                    for field in [0, 4, 8, 0xc] {
                        self.guarded(Self::at(table, field)?)?;
                    }
                }
                if let Some(table) = self.guarded(Self::at(record, 0x38)?)? {
                    self.guarded(Self::at(table, 0xc)?)?;
                }
                self.guarded(Self::at(record, 0x3c)?)?;
                self.always(Self::at(record, 8)?)?;
            }
        }
        if self.i32(0x64)? > 0 {
            let array = self.always(0x68)?;
            for index in 0..self.count(0x64)? {
                let record = Self::element(array, index, 16)?;
                let entries = self.always(Self::at(record, 8)?)?;
                for entry in 0..self.count(Self::at(record, 4)?)? {
                    self.always(Self::at(Self::element(entries, entry, 16)?, 4)?)?;
                }
                if let Some(table) = self.guarded(Self::at(record, 0xc)?)? {
                    self.guarded(Self::at(table, 0x1c)?)?;
                    self.guarded(Self::at(table, 0x20)?)?;
                }
            }
        }
        Ok(())
    }
}

/// Return every word the retail loader relocates, in the loader's order.
///
/// Errors when the walk would read outside the file, relocate a word twice,
/// point a relocated word outside the file, or follow a null pointer the
/// loader dereferences unconditionally.
pub fn relocation_sites(bytes: &[u8]) -> Result<Vec<RelocationSite>> {
    let words = bytes.len() / 4;
    let mut relocated = Vec::new();
    relocated
        .try_reserve_exact(words)
        .map_err(|_| Error::Coli("relocation bitmap allocation failed".into()))?;
    relocated.resize(words, false);
    let mut walk = Walk {
        bytes,
        relocated,
        sites: Vec::new(),
    };
    walk.track_nodes()?;
    walk.guarded(0x14)?;
    walk.static_records()?;
    walk.header_arrays()?;
    Ok(walk.sites)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }

    /// Minimal file: static records pointer (unguarded) at the header, one
    /// track node whose segment has a curve config with one channel.
    fn minimal() -> Vec<u8> {
        let mut bytes = vec![0u8; 0x400];
        put(&mut bytes, 0x1c, 0x100); // zero static records, but always relocated
        put(&mut bytes, 0x08, 1);
        put(&mut bytes, 0x0c, 0x100);
        put(&mut bytes, 0x108, 0x200); // node 0 -> segment
        put(&mut bytes, 0x204, 0x300); // segment -> curve config
        put(&mut bytes, 0x324, 0x380); // curve channel 0
        bytes
    }

    #[test]
    fn walks_header_track_node_segment_and_curve() {
        let sites = relocation_sites(&minimal()).unwrap();
        let offsets: Vec<_> = sites.iter().map(|site| site.offset).collect();
        assert_eq!(offsets, [0x0c, 0x108, 0x204, 0x324, 0x1c]);
    }

    #[test]
    fn consecutive_nodes_sharing_a_segment_walk_it_once() {
        let mut bytes = minimal();
        put(&mut bytes, 0x08, 2);
        put(&mut bytes, 0x114, 0x200);
        let sites = relocation_sites(&bytes).unwrap();
        assert_eq!(sites.iter().filter(|site| site.offset == 0x204).count(), 1);
    }

    #[test]
    fn non_consecutive_segment_reuse_is_a_double_relocation() {
        let mut bytes = minimal();
        put(&mut bytes, 0x08, 3);
        put(&mut bytes, 0x114, 0x250);
        put(&mut bytes, 0x254, 0x300 + 0x48); // a second, distinct curve config
        put(&mut bytes, 0x120, 0x200);
        let error = relocation_sites(&bytes).unwrap_err().to_string();
        assert!(error.contains("relocated twice"), "{error}");
    }

    #[test]
    fn rejects_null_curve_null_segment_and_outside_targets() {
        let mut bytes = minimal();
        put(&mut bytes, 0x204, 0);
        assert!(relocation_sites(&bytes).unwrap_err().to_string().contains("null curve"));

        // A null segment after a non-null one is walked from address zero.
        let mut bytes = minimal();
        put(&mut bytes, 0x08, 2);
        assert!(relocation_sites(&bytes).unwrap_err().to_string().contains("null segment"));
        // A leading null equals the loader's initial "previous" and is skipped.
        let mut bytes = minimal();
        put(&mut bytes, 0x108, 0);
        assert!(relocation_sites(&bytes).is_ok());

        let mut bytes = minimal();
        put(&mut bytes, 0x324, 0x400);
        assert!(relocation_sites(&bytes).unwrap_err().to_string().contains("outside"));
    }

    #[test]
    fn huge_counts_fail_on_bounds_instead_of_looping() {
        let mut bytes = minimal();
        put(&mut bytes, 0x08, u32::MAX);
        assert!(relocation_sites(&bytes).is_err());
        let mut bytes = minimal();
        put(&mut bytes, 0x18, u32::MAX);
        assert!(relocation_sites(&bytes).is_err());
    }

    #[test]
    fn truncated_input_is_an_error_not_a_panic() {
        for len in [0, 3, 0x20, 0xe8] {
            let _ = relocation_sites(&minimal()[..len]);
        }
    }
}
