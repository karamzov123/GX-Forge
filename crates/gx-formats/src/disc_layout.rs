//! Validated system-area and file-range layout of a plain GameCube image.
//!
//! The layout names only regions whose extents follow mechanically from the
//! disc header: boot header, bi2, apploader (header + code + trailer), DOL
//! (header and section extents), and FST. It is used to prove that in-place
//! patches never touch system data or overlapping file ranges.

use std::ops::Range;

use crate::bin::Reader;
use crate::disc::{Disc, FileEntry};
use crate::{Error, Result};

const BOOT_HEADER: Range<u64> = 0..0x440;
const BI2: Range<u64> = 0x440..0x2440;
const APPLOADER_OFFSET: u64 = 0x2440;
const APPLOADER_HEADER_SIZE: u64 = 0x20;
const DOL_HEADER_SIZE: u64 = 0x100;
const DOL_SECTIONS: usize = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SystemRegionKind {
    BootHeader,
    Bi2,
    Apploader,
    Dol,
    Fst,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRegion {
    pub kind: SystemRegionKind,
    pub range: Range<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscLayout {
    pub image_len: u64,
    pub system: Vec<SystemRegion>,
    /// Non-empty file ranges with their FST entry index in [`Disc::files`],
    /// sorted by start offset.
    pub files: Vec<(usize, Range<u64>)>,
}

impl DiscLayout {
    /// Derive and validate the layout of an opened disc.
    ///
    /// Rejects system regions past EOF or overlapping each other, file ranges
    /// past EOF or intersecting a system region. Overlapping file ranges are
    /// recorded, not rejected; [`Self::check_patchable`] refuses to patch them.
    pub fn from_disc(disc: &Disc) -> Result<Self> {
        let image_len = disc.len();
        let header = disc.read_range(0, BOOT_HEADER.end)?;
        let be = |offset: usize, what: &'static str| Reader::at(&header, offset).u32(what);

        let apploader_head = disc.read_range(APPLOADER_OFFSET, APPLOADER_HEADER_SIZE)?;
        let mut r = Reader::at(&apploader_head, 0x14);
        let code = u64::from(r.u32("apploader code size")?);
        let trailer = u64::from(r.u32("apploader trailer size")?);
        let apploader_end = checked_sum(&[APPLOADER_OFFSET, APPLOADER_HEADER_SIZE, code, trailer])?;

        let dol_offset = u64::from(be(0x420, "dol offset")?);
        let dol_header = disc.read_range(dol_offset, DOL_HEADER_SIZE)?;
        let mut dol_size = DOL_HEADER_SIZE;
        for section in 0..DOL_SECTIONS {
            let offset = u64::from(Reader::at(&dol_header, section * 4).u32("dol section offset")?);
            let size =
                u64::from(Reader::at(&dol_header, 0x90 + section * 4).u32("dol section size")?);
            if size != 0 {
                dol_size = dol_size.max(checked_sum(&[offset, size])?);
            }
        }
        let dol_end = checked_sum(&[dol_offset, dol_size])?;

        let fst_offset = u64::from(be(0x424, "fst offset")?);
        let fst_end = checked_sum(&[fst_offset, u64::from(be(0x428, "fst size")?)])?;

        let mut system = vec![
            SystemRegion {
                kind: SystemRegionKind::BootHeader,
                range: BOOT_HEADER,
            },
            SystemRegion {
                kind: SystemRegionKind::Bi2,
                range: BI2,
            },
            SystemRegion {
                kind: SystemRegionKind::Apploader,
                range: APPLOADER_OFFSET..apploader_end,
            },
            SystemRegion {
                kind: SystemRegionKind::Dol,
                range: dol_offset..dol_end,
            },
            SystemRegion {
                kind: SystemRegionKind::Fst,
                range: fst_offset..fst_end,
            },
        ];
        system.sort_by_key(|region| (region.range.start, region.kind));
        for region in &system {
            if region.range.end > image_len {
                return Err(Error::Disc(format!(
                    "{:?} region {:#x}..{:#x} exceeds image length {image_len:#x}",
                    region.kind, region.range.start, region.range.end
                )));
            }
        }
        for pair in system.windows(2) {
            if overlaps(&pair[0].range, &pair[1].range) {
                return Err(Error::Disc(format!(
                    "{:?} and {:?} system regions overlap",
                    pair[0].kind, pair[1].kind
                )));
            }
        }

        let mut files = Vec::new();
        files
            .try_reserve_exact(disc.files().len())
            .map_err(|_| Error::Disc("layout file range allocation failed".into()))?;
        for (index, entry) in disc.files().iter().enumerate() {
            let range = file_range(entry)?;
            if range.is_empty() {
                continue;
            }
            if range.end > image_len {
                return Err(Error::Disc(format!(
                    "file {:?} range exceeds image length",
                    entry.path
                )));
            }
            if let Some(region) = system.iter().find(|region| overlaps(&region.range, &range)) {
                return Err(Error::Disc(format!(
                    "file {:?} overlaps the {:?} system region",
                    entry.path, region.kind
                )));
            }
            files.push((index, range));
        }
        files.sort_by_key(|(index, range)| (range.start, range.end, *index));
        Ok(Self {
            image_len,
            system,
            files,
        })
    }

    /// Prove that `entry` may be rewritten in place: its range is non-empty,
    /// outside every system region (already guaranteed by construction), and
    /// shares no byte with any other FST file entry, including exact aliases.
    pub fn check_patchable(&self, entry: &FileEntry) -> Result<Range<u64>> {
        let range = file_range(entry)?;
        if range.is_empty() {
            return Err(Error::Disc(format!(
                "file {:?} is empty and cannot be patched",
                entry.path
            )));
        }
        let owners = self
            .files
            .iter()
            .filter(|(_, other)| overlaps(other, &range))
            .count();
        if owners != 1 {
            return Err(Error::Disc(format!(
                "file {:?} shares bytes with another FST entry",
                entry.path
            )));
        }
        Ok(range)
    }
}

fn file_range(entry: &FileEntry) -> Result<Range<u64>> {
    let start = u64::from(entry.offset);
    Ok(start..checked_sum(&[start, u64::from(entry.size)])?)
}

fn checked_sum(values: &[u64]) -> Result<u64> {
    values
        .iter()
        .try_fold(0u64, |sum, value| sum.checked_add(*value))
        .ok_or_else(|| Error::Disc("disc layout offset overflow".into()))
}

fn overlaps(a: &Range<u64>, b: &Range<u64>) -> bool {
    a.start < b.end && b.start < a.end
}
