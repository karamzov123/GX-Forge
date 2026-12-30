//! Deterministic synthetic GameCube-like FST/image construction.
//!
//! This module is deliberately not a retail ISO repacker. It creates a
//! minimal plain image fixture that `gx_formats::disc::Disc` can reopen.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    ops::Range,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::disc_layout::DiscLayout;
use crate::{Error, Result};

const MAGIC: u32 = 0xC233_9F3D;
/// Minimal system area: boot header + bi2, an empty apploader header at
/// 0x2440, an all-zero DOL header at 0x2460, then the FST.
const APPLOADER_OFFSET: usize = 0x2440;
const DOL_OFFSET: usize = 0x2460;
const FST_OFFSET: usize = 0x2560;
const HEADER_SIZE: usize = FST_OFFSET;
const COMPARE_CHUNK: usize = 1 << 20;
const MAX_FILES: usize = 1_000_000;
const MAX_PATH: usize = 1024;
static WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscFile {
    pub raw_path: Vec<u8>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FstWriterOptions {
    pub file_alignment: usize,
}

impl Default for FstWriterOptions {
    fn default() -> Self {
        Self {
            file_alignment: 0x20,
        }
    }
}

#[derive(Default)]
struct Node {
    file: Option<usize>,
    children: BTreeMap<Vec<u8>, Node>,
}

struct Entry {
    directory: bool,
    name_offset: u32,
    parent: u32,
    end_or_size: u32,
    file: Option<usize>,
    data_offset: u32,
}

/// Build a deterministic synthetic plain image for parser/readback tests.
pub fn build_synthetic_iso(files: &[DiscFile], options: FstWriterOptions) -> Result<Vec<u8>> {
    if files.len() > MAX_FILES {
        return Err(Error::Disc("too many synthetic FST files".into()));
    }
    let alignment = options.file_alignment;
    if alignment == 0 || !alignment.is_power_of_two() {
        return Err(Error::Disc(
            "synthetic file alignment must be a power of two".into(),
        ));
    }
    let mut root = Node::default();
    for (file_index, file) in files.iter().enumerate() {
        if file.raw_path.is_empty() || file.raw_path.len() > MAX_PATH {
            return Err(Error::Disc("invalid synthetic FST path length".into()));
        }
        let mut node = &mut root;
        for component in file.raw_path.split(|byte| *byte == b'/') {
            if component.is_empty()
                || component == b"."
                || component == b".."
                || component.contains(&0)
                || component.contains(&b'\\')
            {
                return Err(Error::Disc("invalid synthetic FST path component".into()));
            }
            node = node.children.entry(component.to_vec()).or_default();
        }
        if node.file.replace(file_index).is_some() || !node.children.is_empty() {
            return Err(Error::Disc(
                "duplicate synthetic file/directory path".into(),
            ));
        }
    }

    let mut strings = vec![0u8];
    let mut entries = vec![Entry {
        directory: true,
        name_offset: 0,
        parent: 0,
        end_or_size: 0,
        file: None,
        data_offset: 0,
    }];
    emit(&root, 0, &mut entries, &mut strings)?;
    entries[0].end_or_size = u32::try_from(entries.len())
        .map_err(|_| Error::Disc("synthetic FST entry count exceeds u32".into()))?;

    let table_size = entries
        .len()
        .checked_mul(12)
        .and_then(|size| size.checked_add(strings.len()))
        .ok_or_else(|| Error::Disc("synthetic FST size overflow".into()))?;
    let fst_end = FST_OFFSET
        .checked_add(table_size)
        .ok_or_else(|| Error::Disc("synthetic FST offset overflow".into()))?;
    let mut image_size = HEADER_SIZE.max(fst_end);
    for entry in &mut entries {
        if let Some(file_index) = entry.file {
            image_size = align_up(image_size, alignment)?;
            entry.data_offset = u32::try_from(image_size)
                .map_err(|_| Error::Disc("synthetic file offset exceeds u32".into()))?;
            image_size = image_size
                .checked_add(files[file_index].bytes.len())
                .ok_or_else(|| Error::Disc("synthetic image size overflow".into()))?;
        }
    }
    image_size = align_up(image_size, 0x800)?;
    let fst_size = u32::try_from(table_size)
        .map_err(|_| Error::Disc("synthetic FST size exceeds u32".into()))?;
    let mut image = Vec::new();
    image
        .try_reserve_exact(image_size)
        .map_err(|_| Error::Disc("synthetic image allocation failed".into()))?;
    image.resize(image_size, 0);
    image[0x1c..0x20].copy_from_slice(&MAGIC.to_be_bytes());
    image[0x420..0x424].copy_from_slice(&(DOL_OFFSET as u32).to_be_bytes());
    debug_assert!(
        image[APPLOADER_OFFSET..DOL_OFFSET]
            .iter()
            .all(|byte| *byte == 0)
    );
    image[0x424..0x428].copy_from_slice(&(FST_OFFSET as u32).to_be_bytes());
    image[0x428..0x42c].copy_from_slice(&fst_size.to_be_bytes());
    image[0x42c..0x430].copy_from_slice(&fst_size.to_be_bytes());
    for (index, entry) in entries.iter().enumerate() {
        let at = FST_OFFSET + index * 12;
        let flags = if entry.directory { 1u32 << 24 } else { 0 } | entry.name_offset;
        let second = if entry.directory {
            entry.parent
        } else {
            entry.data_offset
        };
        let third = if entry.directory {
            entry.end_or_size
        } else {
            let Some(file_index) = entry.file else {
                return Err(Error::Disc("synthetic file entry missing payload".into()));
            };
            u32::try_from(files[file_index].bytes.len())
                .map_err(|_| Error::Disc("synthetic file size exceeds u32".into()))?
        };
        image[at..at + 4].copy_from_slice(&flags.to_be_bytes());
        image[at + 4..at + 8].copy_from_slice(&second.to_be_bytes());
        image[at + 8..at + 12].copy_from_slice(&third.to_be_bytes());
    }
    let strings_at = FST_OFFSET + entries.len() * 12;
    image[strings_at..strings_at + strings.len()].copy_from_slice(&strings);
    for entry in &entries {
        let Some(file_index) = entry.file else {
            continue;
        };
        let start = entry.data_offset as usize;
        let end = start
            .checked_add(files[file_index].bytes.len())
            .ok_or_else(|| Error::Disc("synthetic payload range overflow".into()))?;
        image[start..end].copy_from_slice(&files[file_index].bytes);
    }
    Ok(image)
}

/// Atomically write a synthetic image beside `destination`.
///
/// Existing destinations are rejected deliberately; this fixture writer never
/// replaces a caller's file and never mutates an input source.
pub fn write_synthetic_iso(
    files: &[DiscFile],
    options: FstWriterOptions,
    destination: &Path,
) -> Result<()> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(Error::Disc("synthetic destination already exists".into()));
    }
    let image = build_synthetic_iso(files, options)?;
    let parent = destination_parent(destination);
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::Disc("synthetic destination has no valid file name".into()))?;
    let nonce = WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(".{name}.tmp-{}-{nonce}", std::process::id()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|source| Error::Context {
                path: temporary.display().to_string(),
                source: Box::new(Error::Io(source)),
            })?;
        file.write_all(&image)?;
        file.flush()?;
        file.sync_all()?;
        publish_file_noreplace(&temporary, destination)?;
        settle(destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Replace existing source-ISO files without changing their sizes or layout.
///
/// The source is never opened for writing. Every target must be a non-empty
/// FST file outside the boot header, bi2, apploader, DOL, and FST, sharing no
/// byte with another FST entry. Before publishing, the output layout must equal
/// the source layout and every byte outside the replaced ranges must be
/// identical to the source. This is not a general repacker.
pub(crate) fn destination_parent(destination: &Path) -> &Path {
    destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

pub fn write_same_size_replacements(
    source: &Path,
    replacements: &[DiscFile],
    destination: &Path,
) -> Result<()> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(Error::Disc("replacement destination already exists".into()));
    }
    if source == destination {
        return Err(Error::Disc(
            "replacement source and destination must differ".into(),
        ));
    }
    // The source directory may be read-only, and `/tmp` is often a small tmpfs
    // that cannot hold a full 1.46 GB disc snapshot. A private temporary
    // directory inside the destination's parent uses the target filesystem and
    // still prevents other users from replacing a snapshot we reopen by path.
    let snapshot_directory = tempfile::tempdir_in(destination_parent(destination))?;
    let snapshot = tempfile::NamedTempFile::new_in(snapshot_directory.path())?;
    {
        let mut input = File::open(source)?;
        let mut frozen = snapshot.as_file();
        std::io::copy(&mut input, &mut frozen)?;
        frozen.flush()?;
    }
    write_same_size_replacements_from_snapshot(snapshot.path(), replacements, destination)
}

fn write_same_size_replacements_from_snapshot(
    snapshot: &Path,
    replacements: &[DiscFile],
    destination: &Path,
) -> Result<()> {
    let disc = crate::disc::Disc::open(snapshot)?;
    let layout = DiscLayout::from_disc(&disc)?;
    let mut targets = BTreeMap::new();
    for replacement in replacements {
        let entry = disc
            .find_raw(&replacement.raw_path)
            .ok_or_else(|| Error::Disc("replacement path is not present in source ISO".into()))?;
        if entry.size as usize != replacement.bytes.len() {
            return Err(Error::Disc(
                "replacement file size must be unchanged".into(),
            ));
        }
        let range = layout.check_patchable(entry)?;
        if targets
            .insert(replacement.raw_path.clone(), (range, replacement))
            .is_some()
        {
            return Err(Error::Disc("duplicate replacement raw FST path".into()));
        }
    }
    let parent = destination_parent(destination);
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::Disc("replacement destination has no valid file name".into()))?;
    let nonce = WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(".{name}.tmp-{}-{nonce}", std::process::id()));
    let result = (|| {
        let mut source_file = File::open(snapshot)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;

        // The snapshot is still required: it freezes the source bytes before
        // validation and publication.  Stream that frozen image once into the
        // sibling staging file, replacing ranges as they pass instead of
        // copying it and then seeking back over it for each patch.
        let mut patches: Vec<_> = targets
            .values()
            .map(|(range, replacement)| (range.clone(), replacement))
            .collect();
        patches.sort_by_key(|(range, _)| range.start);
        let mut cursor = 0u64;
        for (range, replacement) in patches {
            if range.start < cursor || range.end < range.start {
                return Err(Error::Disc("replacement ranges overlap or are reversed".into()));
            }
            let gap = range.start - cursor;
            copy_exact_bytes(&mut source_file, &mut output, gap)?;
            output.write_all(&replacement.bytes)?;
            let mut sink = std::io::sink();
            copy_exact_bytes(
                &mut source_file,
                &mut sink,
                range.end - range.start,
            )?;
            cursor = range.end;
        }
        std::io::copy(&mut source_file, &mut output)?;
        output.flush()?;
        output.sync_all()?;
        drop(output);
        let written = crate::disc::Disc::open(&temporary)?;
        if DiscLayout::from_disc(&written)? != layout || written.files() != disc.files() {
            return Err(Error::Disc("replacement output layout changed".into()));
        }
        for (range, replacement) in targets.values() {
            if written.read_range(range.start, range.end - range.start)? != replacement.bytes {
                return Err(Error::Disc("replacement readback mismatch".into()));
            }
        }
        let patched: Vec<_> = targets.values().map(|(range, _)| range.clone()).collect();
        verify_untouched_bytes(snapshot, &temporary, &patched)?;
        publish_file_noreplace(&temporary, destination)?;
        settle(destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Alignment and guard margin for relocated file data.
pub const RELOCATION_ALIGNMENT: u64 = 0x8000;
const ZERO_SCAN_CHUNK: u64 = 1 << 20;

/// Where [`write_with_relocations`] placed a relocated file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocation {
    pub raw_path: Vec<u8>,
    pub range: Range<u64>,
}

/// Replace files in a copy of `source`: `same_size` files in place, and
/// `relocated` files (any size) at new extents in unused space.
///
/// Unused space is image bytes that belong to no system region and no FST
/// file and that are all zero in the source. A relocated file is placed
/// first-fit at a [`RELOCATION_ALIGNMENT`]-aligned start, with at least that
/// much zero margin on both sides. Only its FST entry's offset and size words
/// change, so FST topology, names and size are preserved. The old extent is
/// left as it was, with nothing referencing it. Before publishing, the
/// output must reopen with the same system layout and the same files except
/// the relocated entries. Every written range must read back, and every other
/// byte must equal the source.
pub fn write_with_relocations(
    source: &Path,
    same_size: &[DiscFile],
    relocated: &[DiscFile],
    destination: &Path,
) -> Result<Vec<Relocation>> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(Error::Disc("replacement destination already exists".into()));
    }
    if source == destination {
        return Err(Error::Disc("replacement source and destination must differ".into()));
    }
    let snapshot_directory = tempfile::tempdir_in(destination_parent(destination))?;
    let snapshot = tempfile::NamedTempFile::new_in(snapshot_directory.path())?;
    {
        let mut input = File::open(source)?;
        let mut frozen = snapshot.as_file();
        std::io::copy(&mut input, &mut frozen)?;
        frozen.flush()?;
    }
    write_with_relocations_from_snapshot(snapshot.path(), same_size, relocated, destination)
}

pub(crate) fn zero_runs(disc: &crate::disc::Disc, range: Range<u64>) -> Result<Vec<Range<u64>>> {
    let mut runs = Vec::new();
    let mut run_start: Option<u64> = None;
    let mut offset = range.start;
    while offset < range.end {
        let len = (range.end - offset).min(ZERO_SCAN_CHUNK);
        let chunk = disc.read_range(offset, len)?;
        for (index, &byte) in chunk.iter().enumerate() {
            let at = offset + index as u64;
            match (byte == 0, run_start) {
                (true, None) => run_start = Some(at),
                (false, Some(start)) => {
                    runs.push(start..at);
                    run_start = None;
                }
                _ => {}
            }
        }
        offset += len;
    }
    if let Some(start) = run_start {
        runs.push(start..range.end);
    }
    Ok(runs)
}

fn unused_zero_runs(disc: &crate::disc::Disc, layout: &DiscLayout) -> Result<Vec<Range<u64>>> {
    let mut occupied: Vec<Range<u64>> = layout
        .system
        .iter()
        .map(|region| region.range.clone())
        .chain(layout.files.iter().map(|(_, range)| range.clone()))
        .collect();
    occupied.sort_by_key(|range| range.start);
    let mut runs = Vec::new();
    let mut cursor = 0u64;
    for range in occupied {
        if range.start > cursor {
            runs.extend(zero_runs(disc, cursor..range.start)?);
        }
        cursor = cursor.max(range.end);
    }
    if cursor < layout.image_len {
        runs.extend(zero_runs(disc, cursor..layout.image_len)?);
    }
    Ok(runs)
}

fn place(runs: &mut [Range<u64>], len: u64) -> Option<Range<u64>> {
    for run in runs.iter_mut() {
        let start = run.start.checked_add(RELOCATION_ALIGNMENT)?.next_multiple_of(RELOCATION_ALIGNMENT);
        let end = start.checked_add(len)?;
        if end.checked_add(RELOCATION_ALIGNMENT)? <= run.end {
            run.start = end;
            return Some(start..end);
        }
    }
    None
}

fn write_with_relocations_from_snapshot(
    snapshot: &Path,
    same_size: &[DiscFile],
    relocated: &[DiscFile],
    destination: &Path,
) -> Result<Vec<Relocation>> {
    let disc = crate::disc::Disc::open(snapshot)?;
    let layout = DiscLayout::from_disc(&disc)?;
    let header = disc.read_range(0x424, 8)?;
    let fst_offset = u64::from(u32::from_be_bytes([header[0], header[1], header[2], header[3]]));
    let fst_size = u64::from(u32::from_be_bytes([header[4], header[5], header[6], header[7]]));
    let indexed = crate::disc::parse_fst_indexed(&disc.read_range(fst_offset, fst_size)?)?;

    let mut patches: Vec<(Range<u64>, Vec<u8>)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for file in same_size {
        let entry = disc
            .find_raw(&file.raw_path)
            .ok_or_else(|| Error::Disc("replacement path is not present in source ISO".into()))?;
        if entry.size as usize != file.bytes.len() {
            return Err(Error::Disc("replacement file size must be unchanged".into()));
        }
        if !seen.insert(file.raw_path.clone()) {
            return Err(Error::Disc("duplicate replacement raw FST path".into()));
        }
        patches.push((layout.check_patchable(entry)?, file.bytes.clone()));
    }
    let mut runs = unused_zero_runs(&disc, &layout)?;
    let mut placements = Vec::new();
    let mut expected_files = disc.files().to_vec();
    for file in relocated {
        if !seen.insert(file.raw_path.clone()) {
            return Err(Error::Disc("duplicate replacement raw FST path".into()));
        }
        let (index, entry) = indexed
            .iter()
            .find(|(_, entry)| entry.raw_path == file.raw_path)
            .ok_or_else(|| Error::Disc("relocated path is not present in source ISO".into()))?;
        layout.check_patchable(entry)?;
        let size = u32::try_from(file.bytes.len())
            .ok()
            .filter(|&size| size > 0)
            .ok_or_else(|| Error::Disc("relocated file must be non-empty and fit u32".into()))?;
        let range = place(&mut runs, u64::from(size))
            .ok_or_else(|| Error::Disc("no unused zero space fits the relocated file".into()))?;
        let offset = u32::try_from(range.start)
            .map_err(|_| Error::Disc("relocated offset does not fit u32".into()))?;
        let record = fst_offset + (*index as u64) * 12 + 4;
        let mut fields = offset.to_be_bytes().to_vec();
        fields.extend_from_slice(&size.to_be_bytes());
        patches.push((record..record + 8, fields));
        patches.push((range.clone(), file.bytes.clone()));
        for expected in &mut expected_files {
            if expected.raw_path == file.raw_path {
                expected.offset = offset;
                expected.size = size;
            }
        }
        placements.push(Relocation {
            raw_path: file.raw_path.clone(),
            range,
        });
    }
    patches.sort_by_key(|(range, _)| range.start);
    if patches.windows(2).any(|pair| pair[0].0.end > pair[1].0.start) {
        return Err(Error::Disc("replacement ranges overlap".into()));
    }

    let parent = destination_parent(destination);
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::Disc("replacement destination has no valid file name".into()))?;
    let nonce = WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(".{name}.tmp-{}-{nonce}", std::process::id()));
    let result = (|| {
        let mut source_file = File::open(snapshot)?;
        let mut output = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        let mut cursor = 0u64;
        for (range, bytes) in &patches {
            copy_exact_bytes(&mut source_file, &mut output, range.start - cursor)?;
            output.write_all(bytes)?;
            copy_exact_bytes(&mut source_file, &mut std::io::sink(), range.end - range.start)?;
            cursor = range.end;
        }
        std::io::copy(&mut source_file, &mut output)?;
        output.flush()?;
        output.sync_all()?;
        drop(output);

        let written = crate::disc::Disc::open(&temporary)?;
        let written_layout = DiscLayout::from_disc(&written)?;
        if written_layout.system != layout.system
            || written_layout.image_len != layout.image_len
            || written.files() != expected_files.as_slice()
        {
            return Err(Error::Disc("relocation output layout is not the expected one".into()));
        }
        for (range, bytes) in &patches {
            if written.read_range(range.start, range.end - range.start)? != *bytes {
                return Err(Error::Disc("relocation readback mismatch".into()));
            }
        }
        for file in relocated {
            if written.read_raw(&file.raw_path)? != file.bytes {
                return Err(Error::Disc("relocated file does not read back through the FST".into()));
            }
        }
        let patched: Vec<_> = patches.iter().map(|(range, _)| range.clone()).collect();
        verify_untouched_bytes(snapshot, &temporary, &patched)?;
        publish_file_noreplace(&temporary, destination)?;
        settle(destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map(|()| placements)
}

fn copy_exact_bytes<R: Read, W: Write>(reader: &mut R, writer: &mut W, length: u64) -> Result<()> {
    let copied = std::io::copy(&mut reader.take(length), writer)?;
    if copied != length {
        return Err(Error::Disc("replacement range exceeds source image".into()));
    }
    Ok(())
}

/// Make sure that the name of the finished `path` outlives a power cut, not
/// only its contents. An error here means that it is written and whole, and
/// says so.
pub fn settle(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let folder = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        fs::File::open(folder).and_then(|folder| folder.sync_all()).map_err(|e| std::io::Error::new(e.kind(), format!("it was written, but a power cut now might still lose it: {e}")))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn publish_file_noreplace(source: &Path, destination: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| Error::Disc("temporary path contains NUL".into()))?;
    let destination = CString::new(destination.as_os_str().as_bytes())
        .map_err(|_| Error::Disc("destination path contains NUL".into()))?;
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(Error::Io(std::io::Error::last_os_error()))
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn publish_file_noreplace(source: &Path, destination: &Path) -> Result<()> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(Error::Disc("destination already exists".into()));
    }
    fs::rename(source, destination).map_err(Error::Io)
}

/// Prove `output` has the same length as `source` and differs only inside
/// `patched` ranges. Returns the number of differing bytes.
pub fn verify_untouched_bytes(source: &Path, output: &Path, patched: &[Range<u64>]) -> Result<u64> {
    let mut differing = 0u64;
    for_each_difference(source, output, |offset| {
        if !patched.iter().any(|range| range.contains(&offset)) {
            return Err(Error::Disc(format!(
                "patched image differs from source outside replaced files at {offset:#x}"
            )));
        }
        differing += 1;
        Ok(())
    })?;
    Ok(differing)
}

/// One FST file whose bytes differ between a source image and a patched copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub raw_path: Vec<u8>,
    pub path: String,
    pub differing_bytes: u64,
}

/// Attribute every differing byte between a source image and a patched copy
/// to exactly one FST file.
/// Diff a patched ISO against its source image, reporting every changed or
/// relocated FST file.
///
/// Fails if the system areas (boot, bi2, apploader, DOL, FST bounds) or FST
/// file paths differ, if the source has overlapping file ranges, or if any
/// byte outside the FST and changed/relocated file ranges differs. Files are
/// returned in FST order.
pub fn diff_images(source: &Path, output: &Path) -> Result<Vec<ChangedFile>> {
    let source_disc = crate::disc::Disc::open(source)?;
    let output_disc = crate::disc::Disc::open(output)?;
    let source_layout = DiscLayout::from_disc(&source_disc)?;
    let output_layout = DiscLayout::from_disc(&output_disc)?;
    if source_layout.files.windows(2).any(|pair| pair[1].1.start < pair[0].1.end) {
        return Err(Error::Disc(
            "source image has overlapping FST file ranges".into(),
        ));
    }
    let same_system = source_layout.image_len == output_layout.image_len
        && source_layout.system == output_layout.system;
    let same_paths = source_disc.files().len() == output_disc.files().len()
        && source_disc
            .files()
            .iter()
            .zip(output_disc.files())
            .all(|(a, b)| a.raw_path == b.raw_path);
    if !same_system || !same_paths {
        return Err(Error::Disc(
            "patched image layout or FST differs from source".into(),
        ));
    }
    if output_layout == source_layout && output_disc.files() == source_disc.files() {
        let mut counts = BTreeMap::new();
        for_each_difference(source, output, |offset| {
            let next = source_layout
                .files
                .partition_point(|(_, range)| range.start <= offset);
            match next.checked_sub(1).map(|index| &source_layout.files[index]) {
                Some((entry, range)) if range.contains(&offset) => {
                    *counts.entry(*entry).or_insert(0u64) += 1;
                    Ok(())
                }
                _ => Err(Error::Disc(format!(
                    "patched image differs outside every FST file at {offset:#x}"
                ))),
            }
        })?;
        return Ok(counts
            .into_iter()
            .map(|(entry, differing_bytes)| {
                let file = &source_disc.files()[entry];
                ChangedFile {
                    raw_path: file.raw_path.clone(),
                    path: file.path.clone(),
                    differing_bytes,
                }
            })
            .collect());
    }
    // Relocated / resized FST entries: collect allowed diff ranges (FST +
    // every output file range) and attribute every differing byte to an FST
    // file (or to the FST table itself for relocated entries).
    let fst_range = source_layout
        .system
        .iter()
        .find(|r| r.kind == crate::disc_layout::SystemRegionKind::Fst)
        .map(|r| r.range.clone())
        .ok_or_else(|| Error::Disc("source layout missing FST region".into()))?;
    let mut relocated = BTreeMap::new();
    for (entry, (s, o)) in source_disc.files().iter().zip(output_disc.files()).enumerate() {
        if s.offset != o.offset || s.size != o.size {
            relocated.insert(entry, u64::from(o.size));
        }
    }
    let mut counts: BTreeMap<usize, u64> = BTreeMap::new();
    for_each_difference(source, output, |offset| {
        if fst_range.contains(&offset) {
            return Ok(());
        }
        let next = output_layout
            .files
            .partition_point(|(_, range)| range.start <= offset);
        if let Some((entry, range)) = next.checked_sub(1).map(|index| &output_layout.files[index])
            && range.contains(&offset)
        {
            *counts.entry(*entry).or_insert(0) += 1;
            return Ok(());
        }
        Err(Error::Disc(format!(
            "patched image differs outside every FST file at {offset:#x}"
        )))
    })?;
    for (entry, size) in relocated {
        counts.entry(entry).or_insert(size);
    }
    Ok(counts
        .into_iter()
        .map(|(entry, differing_bytes)| {
            let file = &output_disc.files()[entry];
            ChangedFile {
                raw_path: file.raw_path.clone(),
                path: file.path.clone(),
                differing_bytes,
            }
        })
        .collect())
}

/// Stream two equal-length images, calling `on_difference` for each differing
/// byte offset in increasing order.
fn for_each_difference(
    source: &Path,
    output: &Path,
    mut on_difference: impl FnMut(u64) -> Result<()>,
) -> Result<()> {
    let mut source_file = File::open(source)?;
    let mut output_file = File::open(output)?;
    let len = source_file.metadata()?.len();
    if output_file.metadata()?.len() != len {
        return Err(Error::Disc(
            "patched image length differs from source".into(),
        ));
    }
    let mut expected = vec![0u8; COMPARE_CHUNK];
    let mut actual = vec![0u8; COMPARE_CHUNK];
    let mut position = 0u64;
    while position < len {
        let chunk = usize::try_from((len - position).min(COMPARE_CHUNK as u64))
            .map_err(|_| Error::Disc("compare chunk exceeds usize".into()))?;
        source_file.read_exact(&mut expected[..chunk])?;
        output_file.read_exact(&mut actual[..chunk])?;
        if expected[..chunk] != actual[..chunk] {
            for (index, (a, b)) in expected[..chunk].iter().zip(&actual[..chunk]).enumerate() {
                if a != b {
                    on_difference(position + index as u64)?;
                }
            }
        }
        position += chunk as u64;
    }
    Ok(())
}

fn emit(node: &Node, parent: u32, entries: &mut Vec<Entry>, strings: &mut Vec<u8>) -> Result<()> {
    for (name, child) in &node.children {
        if child.file.is_some() && !child.children.is_empty() {
            return Err(Error::Disc("synthetic file/directory collision".into()));
        }
        let name_offset = u32::try_from(strings.len())
            .map_err(|_| Error::Disc("synthetic name table exceeds u32".into()))?;
        if name_offset > 0x00ff_ffff {
            return Err(Error::Disc("synthetic name offset exceeds 24 bits".into()));
        }
        strings.extend_from_slice(name);
        strings.push(0);
        let index = u32::try_from(entries.len())
            .map_err(|_| Error::Disc("synthetic FST entry count exceeds u32".into()))?;
        let directory = !child.children.is_empty();
        entries.push(Entry {
            directory,
            name_offset,
            parent,
            end_or_size: 0,
            file: child.file,
            data_offset: 0,
        });
        if directory {
            emit(child, index, entries, strings)?;
            entries[index as usize].end_or_size = u32::try_from(entries.len())
                .map_err(|_| Error::Disc("synthetic FST entry count exceeds u32".into()))?;
        }
    }
    Ok(())
}

fn align_up(value: usize, alignment: usize) -> Result<usize> {
    value
        .checked_add(alignment - 1)
        .map(|value| value & !(alignment - 1))
        .ok_or_else(|| Error::Disc("synthetic alignment overflow".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disc::Disc;
    use std::fs;

    fn spaced_iso(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("spaced.iso");
        write_synthetic_iso(
            &[
                DiscFile { raw_path: b"stage/a.lz".to_vec(), bytes: vec![0xaa; 0x100] },
                DiscFile { raw_path: b"stage/b.lz".to_vec(), bytes: vec![0xbb; 0x100] },
            ],
            FstWriterOptions { file_alignment: 0x40000 },
            &path,
        )
        .unwrap();
        path
    }

    #[test]
    fn relocates_a_grown_file_into_unused_zero_space() {
        let dir = tempfile::tempdir().unwrap();
        let source = spaced_iso(dir.path());
        let before = Disc::open(&source).unwrap();
        let grown = vec![0x5a; 0x300];
        let output = dir.path().join("out.iso");
        let placed = write_with_relocations(
            &source,
            &[DiscFile { raw_path: b"stage/b.lz".to_vec(), bytes: vec![0xcc; 0x100] }],
            &[DiscFile { raw_path: b"stage/a.lz".to_vec(), bytes: grown.clone() }],
            &output,
        )
        .unwrap();
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].range.start % RELOCATION_ALIGNMENT, 0);
        let after = Disc::open(&output).unwrap();
        assert_eq!(after.read("stage/a.lz").unwrap(), grown);
        assert_eq!(after.read("stage/b.lz").unwrap(), vec![0xcc; 0x100]);
        assert_eq!(after.len(), before.len());
        // The old extent is untouched; only the FST entry moved.
        let old = before.find_raw(b"stage/a.lz").unwrap();
        assert_eq!(after.read_range(u64::from(old.offset), 0x100).unwrap(), vec![0xaa; 0x100]);
    }

    #[test]
    fn relocation_rejects_missing_paths_duplicates_and_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let source = spaced_iso(dir.path());
        let file = |path: &[u8], len| DiscFile { raw_path: path.to_vec(), bytes: vec![1; len] };
        let cases: [(&[DiscFile], &[DiscFile]); 4] = [
            (&[], &[file(b"stage/missing.lz", 4)]),
            (&[file(b"stage/a.lz", 0x100)], &[file(b"stage/a.lz", 8)]),
            (&[], &[file(b"stage/a.lz", 0)]),
            (&[], &[file(b"stage/a.lz", 0x1000000)]),
        ];
        for (index, (same, moved)) in cases.iter().enumerate() {
            let output = dir.path().join(format!("bad{index}.iso"));
            assert!(write_with_relocations(&source, same, moved, &output).is_err(), "case {index}");
            assert!(!output.exists(), "case {index}");
        }
    }

    #[test]
    fn builds_nested_and_raw_name_image() {
        let image = build_synthetic_iso(
            &[
                DiscFile {
                    raw_path: b"root.bin".to_vec(),
                    bytes: vec![1, 2],
                },
                DiscFile {
                    raw_path: b"dir/child.bin".to_vec(),
                    bytes: vec![3, 4, 5],
                },
                DiscFile {
                    raw_path: vec![b'r', b'a', b'w', b'/', 0xff, b'.', b'b', b'i', b'n'],
                    bytes: vec![6],
                },
            ],
            FstWriterOptions::default(),
        )
        .unwrap();
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), image).unwrap();
        let disc = Disc::open(file.path()).unwrap();
        assert_eq!(disc.files().len(), 3);
        assert_eq!(disc.read_raw(b"raw/\xff.bin").unwrap(), [6]);
    }

    #[test]
    fn rejects_unsafe_duplicate_and_invalid_alignment_inputs() {
        let one = |path| DiscFile {
            raw_path: path,
            bytes: vec![1],
        };
        assert!(
            build_synthetic_iso(&[one(b"a/../b".to_vec())], FstWriterOptions::default()).is_err()
        );
        assert!(
            build_synthetic_iso(
                &[one(b"a".to_vec()), one(b"a".to_vec())],
                FstWriterOptions::default()
            )
            .is_err()
        );
        assert!(
            build_synthetic_iso(
                &[one(b"a".to_vec())],
                FstWriterOptions { file_alignment: 3 }
            )
            .is_err()
        );
    }

    #[test]
    fn writes_atomically_and_preserves_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("synthetic.iso");
        write_synthetic_iso(
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![7, 8],
            }],
            FstWriterOptions::default(),
            &destination,
        )
        .unwrap();
        let first = fs::read(&destination).unwrap();
        let error = write_synthetic_iso(
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![9],
            }],
            FstWriterOptions::default(),
            &destination,
        )
        .unwrap_err();
        assert!(error.to_string().contains("already exists"));
        assert_eq!(fs::read(destination).unwrap(), first);
    }

    #[test]
    fn captured_snapshot_survives_source_path_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.iso");
        let destination = dir.path().join("patched.iso");
        write_synthetic_iso(
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![1, 2],
            }, DiscFile {
                raw_path: b"untouched.bin".to_vec(),
                bytes: vec![3, 4],
            }],
            FstWriterOptions::default(),
            &source,
        )
        .unwrap();
        let snapshot = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        std::fs::copy(&source, snapshot.path()).unwrap();
        let replacement = dir.path().join("replacement.iso");
        write_synthetic_iso(
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![7, 7],
            }, DiscFile {
                raw_path: b"untouched.bin".to_vec(),
                bytes: vec![6, 6],
            }],
            FstWriterOptions::default(),
            &replacement,
        )
        .unwrap();
        fs::remove_file(&source).unwrap();
        fs::rename(replacement, &source).unwrap();
        write_same_size_replacements_from_snapshot(
            snapshot.path(),
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![9, 8],
            }],
            &destination,
        )
        .unwrap();
        assert_eq!(
            Disc::open(&destination)
                .unwrap()
                .read_raw(b"a.bin")
                .unwrap(),
            [9, 8]
        );
        assert_eq!(Disc::open(&destination).unwrap().read_raw(b"untouched.bin").unwrap(), [3, 4]);
        assert_eq!(Disc::open(&source).unwrap().read_raw(b"untouched.bin").unwrap(), [6, 6]);
    }

    #[test]
    fn replaces_existing_same_size_file_without_mutating_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.iso");
        let destination = dir.path().join("patched.iso");
        write_synthetic_iso(
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![1, 2],
            }],
            FstWriterOptions::default(),
            &source,
        )
        .unwrap();
        let before = fs::read(&source).unwrap();
        write_same_size_replacements(
            &source,
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes: vec![9, 8],
            }],
            &destination,
        )
        .unwrap();
        assert_eq!(fs::read(&source).unwrap(), before);
        let patched = crate::disc::Disc::open(&destination).unwrap();
        assert_eq!(patched.read_raw(b"a.bin").unwrap(), [9, 8]);
        assert!(
            write_same_size_replacements(
                &source,
                &[DiscFile {
                    raw_path: b"a.bin".to_vec(),
                    bytes: vec![1],
                }],
                &dir.path().join("wrong-size.iso")
            )
            .is_err()
        );
    }

    fn two_file_source(dir: &Path) -> std::path::PathBuf {
        let source = dir.join("source.iso");
        write_synthetic_iso(
            &[
                DiscFile {
                    raw_path: b"a.bin".to_vec(),
                    bytes: vec![1, 2, 3, 4],
                },
                DiscFile {
                    raw_path: b"b.bin".to_vec(),
                    bytes: vec![5, 6, 7, 8],
                },
            ],
            FstWriterOptions::default(),
            &source,
        )
        .unwrap();
        source
    }

    /// Overwrite the (offset, size) words of FST file entry `index` (1-based).
    fn set_entry(path: &Path, index: usize, offset: u32, size: u32) {
        let mut image = fs::read(path).unwrap();
        let at = FST_OFFSET + index * 12;
        image[at + 4..at + 8].copy_from_slice(&offset.to_be_bytes());
        image[at + 8..at + 12].copy_from_slice(&size.to_be_bytes());
        fs::write(path, image).unwrap();
    }

    fn patch_a(dir: &Path, source: &Path, bytes: Vec<u8>) -> Result<()> {
        write_same_size_replacements(
            source,
            &[DiscFile {
                raw_path: b"a.bin".to_vec(),
                bytes,
            }],
            &dir.join("out.iso"),
        )
    }

    #[test]
    fn synthetic_image_has_valid_system_layout() {
        let dir = tempfile::tempdir().unwrap();
        let source = two_file_source(dir.path());
        let disc = Disc::open(&source).unwrap();
        let layout = DiscLayout::from_disc(&disc).unwrap();
        let kinds: Vec<_> = layout.system.iter().map(|region| region.kind).collect();
        use crate::disc_layout::SystemRegionKind::*;
        assert_eq!(kinds, [BootHeader, Bi2, Apploader, Dol, Fst]);
        assert_eq!(layout.files.len(), 2);
    }

    #[test]
    fn rejects_file_overlapping_system_region_and_leaves_no_output() {
        let dir = tempfile::tempdir().unwrap();
        let source = two_file_source(dir.path());
        set_entry(&source, 1, DOL_OFFSET as u32, 4);
        let error = patch_a(dir.path(), &source, vec![0; 4]).unwrap_err();
        assert!(error.to_string().contains("Dol"), "{error}");
        assert!(!dir.path().join("out.iso").exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn rejects_aliased_and_empty_targets() {
        let dir = tempfile::tempdir().unwrap();
        let source = two_file_source(dir.path());
        let disc = Disc::open(&source).unwrap();
        let a = disc.find_raw(b"a.bin").unwrap().clone();
        drop(disc);
        set_entry(&source, 2, a.offset, a.size);
        let error = patch_a(dir.path(), &source, vec![0; 4]).unwrap_err();
        assert!(error.to_string().contains("shares bytes"), "{error}");

        let empty_dir = dir.path().join("empty");
        fs::create_dir(&empty_dir).unwrap();
        let source = two_file_source(&empty_dir);
        set_entry(&source, 1, a.offset, 0);
        let error = patch_a(dir.path(), &source, Vec::new()).unwrap_err();
        assert!(error.to_string().contains("empty"), "{error}");
    }

    #[test]
    fn untouched_verification_rejects_differences_outside_patched_ranges() {
        let dir = tempfile::tempdir().unwrap();
        let source = two_file_source(dir.path());
        let disc = Disc::open(&source).unwrap();
        let a = disc.find_raw(b"a.bin").unwrap().clone();
        let range = u64::from(a.offset)..u64::from(a.offset + a.size);
        let output = dir.path().join("copy.iso");
        let mut image = fs::read(&source).unwrap();
        image[a.offset as usize] ^= 0xff;
        fs::write(&output, &image).unwrap();
        assert_eq!(
            verify_untouched_bytes(&source, &output, std::slice::from_ref(&range)).unwrap(),
            1
        );
        image[0x2440] ^= 0xff;
        fs::write(&output, &image).unwrap();
        assert!(verify_untouched_bytes(&source, &output, std::slice::from_ref(&range)).is_err());
        image.push(0);
        fs::write(&output, &image).unwrap();
        assert!(verify_untouched_bytes(&source, &output, &[range]).is_err());
    }

    #[test]
    fn diff_images_attributes_changes_to_files_and_rejects_system_changes() {
        let dir = tempfile::tempdir().unwrap();
        let source = two_file_source(dir.path());
        let patched = dir.path().join("patched.iso");
        write_same_size_replacements(
            &source,
            &[DiscFile {
                raw_path: b"b.bin".to_vec(),
                bytes: vec![5, 0, 0, 8],
            }],
            &patched,
        )
        .unwrap();
        let changed = diff_images(&source, &patched).unwrap();
        assert_eq!(
            changed,
            [ChangedFile {
                raw_path: b"b.bin".to_vec(),
                path: "b.bin".into(),
                differing_bytes: 2,
            }]
        );
        assert!(diff_images(&source, &source).unwrap().is_empty());

        let mut image = fs::read(&patched).unwrap();
        image[APPLOADER_OFFSET + 1] ^= 0xff;
        let system = dir.path().join("system.iso");
        fs::write(&system, image).unwrap();
        let error = diff_images(&source, &system).unwrap_err();
        assert!(
            error.to_string().contains("outside every FST file"),
            "{error}"
        );
    }

    #[test]
    fn diff_images_rejects_same_paths_and_sizes_with_relocated_file_extent() {
        let dir = tempfile::tempdir().unwrap();
        let source = two_file_source(dir.path());
        let relocated = dir.path().join("relocated.iso");
        let mut image = fs::read(&source).unwrap();
        let source_disc = Disc::open(&source).unwrap();
        let file = source_disc.find_raw(b"a.bin").unwrap().clone();
        let new_offset = image.len() - 0x20;
        let old_range = file.offset as usize..(file.offset + file.size) as usize;
        image.copy_within(old_range, new_offset);
        // Keep the FST name, order, and size unchanged, but move the payload
        // extent. This is the smallest synthetic proof that same topology is
        // not enough: every offset-bearing consumer must be audited first.
        let entry_at = FST_OFFSET + 12;
        image[entry_at + 4..entry_at + 8].copy_from_slice(&(new_offset as u32).to_be_bytes());
        fs::write(&relocated, image).unwrap();

        let relocated_disc = Disc::open(&relocated).unwrap();
        assert_eq!(
            relocated_disc
                .files()
                .iter()
                .map(|entry| (&entry.raw_path, entry.size))
                .collect::<Vec<_>>(),
            source_disc
                .files()
                .iter()
                .map(|entry| (&entry.raw_path, entry.size))
                .collect::<Vec<_>>()
        );
        assert_ne!(
            DiscLayout::from_disc(&source_disc).unwrap(),
            DiscLayout::from_disc(&relocated_disc).unwrap()
        );
        assert_ne!(
            source_disc.find_raw(b"a.bin").unwrap().offset,
            relocated_disc.find_raw(b"a.bin").unwrap().offset
        );
        let changed = diff_images(&source, &relocated).unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].raw_path, b"a.bin");
        assert_eq!(changed[0].differing_bytes, 4);
    }
}
