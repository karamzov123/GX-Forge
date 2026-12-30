//! A plain GameCube image made again from the files `gx unpack` took out of it.
//!
//! The image is a copy of the one the files came from. What lies in it stays
//! where it is, but for the files that changed: one that still fits stays at
//! its place, others get a new one in space nothing uses. The file table is
//! made anew, so files can be added and taken away.
//!
//! Boot header, bi2, apploader and DOL are the source's own. Of the header only
//! the table's place and two sizes (0x424 to 0x42F) change. The apploader puts the table at
//! the top of memory by the second one, so a longer table costs the game that
//! much of its memory ([`TABLE_GROWTH`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;

use crate::disc::{Disc, FileEntry};
use crate::disc_layout::{DiscLayout, SystemRegionKind};
use crate::disc_writer::{RELOCATION_ALIGNMENT, destination_parent, publish_file_noreplace, settle, zero_runs};
use crate::{Error, Result};

/// The bytes a GameCube disc holds.
pub const DISC_CAPACITY: u64 = 0x5705_8000;
/// How much longer than its source's a file table may be: as much memory goes
/// from the game.
const TABLE_GROWTH: usize = 0x1_0000;
const CHUNK: usize = 1 << 20;
/// A moved file keeps its place's alignment, up to this.
const MOST_ALIGNED: u64 = 0x8000;
const NEW_FILE_ALIGNED: u64 = 0x20;

/// What [`rebuild`] did, by path.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rebuilt {
    pub unchanged: usize,
    /// Other contents, where the file was.
    pub in_place: Vec<String>,
    /// Too big for where it was.
    pub moved: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Unused bytes left on a disc.
    pub free: u64,
}

fn wrong(what: impl Into<String>) -> Error {
    Error::Disc(what.into())
}

/// A file table as a tree; names stay where they are in its string table.
enum Entry {
    File { name: Vec<u8>, name_at: Option<u32>, offset: u32, size: u32 },
    Folder { name: Vec<u8>, name_at: Option<u32>, inside: Vec<Entry> },
}

impl Entry {
    fn name(&self) -> &[u8] {
        match self {
            Self::File { name, .. } | Self::Folder { name, .. } => name,
        }
    }
}

/// The tree of a table [`crate::disc::parse_fst`] has read, and its strings.
fn read_table(table: &[u8]) -> Result<(Vec<Entry>, Vec<u8>)> {
    let word = |at: usize| table.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| wrong("the file table ends early"));
    let count = word(8)? as usize;
    let strings = count.checked_mul(12).and_then(|at| table.get(at..)).ok_or_else(|| wrong("the file table ends early"))?.to_vec();
    // The folders being read: where each ends.
    let mut open: Vec<(usize, Vec<u8>, u32, Vec<Entry>)> = vec![(count, Vec::new(), 0, Vec::new())];
    let close = |open: &mut Vec<(usize, Vec<u8>, u32, Vec<Entry>)>| {
        if let Some((_, name, name_at, inside)) = open.pop()
            && let Some(parent) = open.last_mut()
        {
            parent.3.push(Entry::Folder { name, name_at: Some(name_at), inside });
        }
    };
    for i in 1..count {
        while open.len() > 1 && open.last().is_some_and(|folder| i >= folder.0) {
            close(&mut open);
        }
        let (head, a, b) = (word(i * 12)?, word(i * 12 + 4)?, word(i * 12 + 8)?);
        let name_at = head & 0xff_ffff;
        let name: Vec<u8> = strings.get(name_at as usize..).unwrap_or_default().iter().copied().take_while(|c| *c != 0).collect();
        if head >> 24 & 1 == 1 {
            open.push((b as usize, name, name_at, Vec::new()));
        } else if let Some(folder) = open.last_mut() {
            folder.3.push(Entry::File { name, name_at: Some(name_at), offset: a, size: b });
        }
    }
    while open.len() > 1 {
        close(&mut open);
    }
    Ok((open.pop().map(|root| root.3).unwrap_or_default(), strings))
}

fn write_table(root: &[Entry], root_name: u32, mut strings: Vec<u8>) -> Result<Vec<u8>> {
    fn put(folder: &[Entry], parent: u32, records: &mut Vec<[u32; 3]>, strings: &mut Vec<u8>) -> Result<()> {
        for entry in folder {
            let (Entry::File { name, name_at, .. } | Entry::Folder { name, name_at, .. }) = entry;
            let name_at = match name_at {
                Some(at) => *at,
                None => {
                    if strings.last().is_some_and(|last| *last != 0) {
                        strings.push(0);
                    }
                    let at = strings.len() as u32;
                    strings.extend_from_slice(name);
                    strings.push(0);
                    at
                }
            };
            if name_at > 0xff_ffff {
                return Err(wrong("the names of the files take too much room"));
            }
            let here = records.len();
            match entry {
                Entry::File { offset, size, .. } => records.push([name_at, *offset, *size]),
                Entry::Folder { inside, .. } => {
                    records.push([1 << 24 | name_at, parent, 0]);
                    put(inside, here as u32, records, strings)?;
                    records[here][2] = records.len() as u32;
                }
            }
        }
        Ok(())
    }
    let mut records = vec![[1 << 24 | root_name, 0, 0]];
    put(root, 0, &mut records, &mut strings)?;
    records[0][2] = records.len() as u32;
    let mut out: Vec<u8> = records.into_iter().flatten().flat_map(u32::to_be_bytes).collect();
    out.append(&mut strings);
    Ok(out)
}

/// The files below `folder` and their sizes, by path as on a disc.
fn files_in(folder: &Path) -> Result<BTreeMap<Vec<u8>, u32>> {
    fn walk(folder: &Path, below: &str, out: &mut BTreeMap<Vec<u8>, u32>) -> Result<()> {
        // The game looks names up without regard to case.
        let mut seen = BTreeSet::new();
        for item in fs::read_dir(folder)? {
            let item = item?;
            let shown = item.path().display().to_string();
            let name = item.file_name().into_string().map_err(|_| wrong(format!("{shown}: a disc's names are plain letters")))?;
            if name.starts_with('.') {
                return Err(wrong(format!("{shown}: a hidden file; take it out of the folder first")));
            }
            if !name.bytes().all(|c| (0x20..0x7f).contains(&c) && c != b'\\') {
                return Err(wrong(format!("{shown}: a disc's names are plain letters")));
            }
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(wrong(format!("{shown}: another file has this name but for capitals")));
            }
            let path = format!("{below}{name}");
            if path.len() > 512 {
                return Err(wrong(format!("{shown}: the path is too long for a disc")));
            }
            let kind = item.file_type()?;
            if kind.is_dir() {
                walk(&item.path(), &format!("{path}/"), out)?;
            } else if kind.is_file() {
                let size = u32::try_from(item.metadata()?.len()).ok().filter(|size| u64::from(*size) <= DISC_CAPACITY).ok_or_else(|| wrong(format!("{shown}: bigger than a disc")))?;
                out.insert(path.into_bytes(), size);
            } else {
                return Err(wrong(format!("{shown}: neither a file nor a folder")));
            }
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    walk(folder, "", &mut out)?;
    Ok(out)
}

fn text(path: &[u8]) -> Result<&str> {
    std::str::from_utf8(path).map_err(|_| wrong("a path on the disc is not text"))
}

/// Whether `length` bytes of `a` from `a_at` are those of `b` from `b_at`.
fn same(a: &File, a_at: u64, b: &File, b_at: u64, length: u64) -> Result<bool> {
    let (mut a, mut b) = (a, b);
    a.seek(SeekFrom::Start(a_at))?;
    b.seek(SeekFrom::Start(b_at))?;
    let (mut one, mut two) = (vec![0; CHUNK], vec![0; CHUNK]);
    let mut left = length;
    while left > 0 {
        let now = left.min(CHUNK as u64) as usize;
        a.read_exact(&mut one[..now])?;
        b.read_exact(&mut two[..now])?;
        if one[..now] != two[..now] {
            return Ok(false);
        }
        left -= now as u64;
    }
    Ok(true)
}

fn is_zero(file: &File, range: &Range<u64>) -> Result<bool> {
    let mut file = file;
    file.seek(SeekFrom::Start(range.start))?;
    let mut bytes = vec![0; CHUNK];
    let mut left = range.end - range.start;
    while left > 0 {
        let now = left.min(CHUNK as u64) as usize;
        file.read_exact(&mut bytes[..now])?;
        if bytes[..now].iter().any(|b| *b != 0) {
            return Ok(false);
        }
        left -= now as u64;
    }
    Ok(true)
}

/// `ranges` in order, those that touch as one.
fn joined(mut ranges: Vec<Range<u64>>) -> Vec<Range<u64>> {
    ranges.retain(|r| r.start < r.end);
    ranges.sort_by_key(|r| r.start);
    let mut out: Vec<Range<u64>> = Vec::new();
    for range in ranges {
        match out.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// What of `whole` is in none of `taken` ([`joined`]).
fn without(whole: Range<u64>, taken: &[Range<u64>]) -> Vec<Range<u64>> {
    let mut out = Vec::new();
    let mut at = whole.start;
    for range in taken {
        if range.end <= at {
            continue;
        }
        if range.start >= whole.end {
            break;
        }
        if range.start > at {
            out.push(at..range.start);
        }
        at = range.end;
    }
    if at < whole.end {
        out.push(at..whole.end);
    }
    out
}

/// Room for `size` bytes in the smallest of `free` that has it.
fn take(free: &mut Vec<Range<u64>>, size: u64, aligned: u64) -> Option<u64> {
    let fits = |r: &Range<u64>| Some(r.start.next_multiple_of(aligned)).filter(|at| at + size <= r.end);
    let (k, at) = free.iter().enumerate().filter_map(|(k, r)| Some((k, fits(r)?))).min_by_key(|(k, _)| free[*k].end - free[*k].start)?;
    let was = free.swap_remove(k);
    free.extend([was.start..at, at + size..was.end].into_iter().filter(|r| r.start < r.end));
    Some(at)
}

/// Put `folder` in place of the files of a copy of `source` and write the
/// image to `destination`, which must not exist. With nothing changed it is
/// `source` to the last byte. Everything is read back before it is there.
pub fn rebuild(source: &Path, folder: &Path, destination: &Path) -> Result<Rebuilt> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(wrong(format!("{} exists already", destination.display())));
    }
    let wanted = files_in(folder)?;
    if wanted.is_empty() {
        return Err(wrong(format!("{} has no files", folder.display())));
    }
    let scratch = tempfile::tempdir_in(destination_parent(destination))?;
    let image = scratch.path().join("image.iso");
    fs::copy(source, &image)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&image, fs::Permissions::from_mode(0o644))?;
    }
    let out = rebuild_copy(source, &image, folder, &wanted)?;
    publish_file_noreplace(&image, destination)?;
    settle(destination)?;
    Ok(out)
}

fn rebuild_copy(source: &Path, image: &Path, folder: &Path, wanted: &BTreeMap<Vec<u8>, u32>) -> Result<Rebuilt> {
    let disc = Disc::open(image)?;
    let layout = DiscLayout::from_disc(&disc)?;
    let original = File::open(source)?;
    if original.metadata()?.len() != layout.image_len {
        return Err(wrong("the disc image changed while it was read"));
    }
    let table_at = layout.system.iter().find(|r| r.kind == SystemRegionKind::Fst).map(|r| r.range.clone()).ok_or_else(|| wrong("no file table"))?;
    let old_table = disc.read_range(table_at.start, table_at.end - table_at.start)?;
    let (tree, strings) = read_table(&old_table)?;
    let root_name = u32::from_be_bytes([0, old_table[1], old_table[2], old_table[3]]);
    if write_table(&tree, root_name, strings.clone())? != old_table {
        return Err(wrong("the disc's file table is not laid out in the usual way"));
    }
    let known: BTreeMap<&[u8], &FileEntry> = disc.files().iter().map(|f| (f.raw_path.as_slice(), f)).collect();
    if known.len() != disc.files().len() {
        return Err(wrong("two files of the disc have the same path"));
    }

    // What stays, what fits where it was, and what needs a place.
    let mut out = Rebuilt::default();
    let mut places: BTreeMap<&[u8], u32> = BTreeMap::new();
    let mut taken: Vec<Range<u64>> = layout.system.iter().filter(|r| r.kind != SystemRegionKind::Fst).map(|r| r.range.clone()).collect();
    let mut freed = Vec::new();
    let mut homeless: Vec<(&[u8], u32, u64)> = Vec::new();
    for (path, size) in wanted {
        let Some(entry) = known.get(path.as_slice()) else {
            out.added.push(text(path)?.into());
            if *size == 0 { places.insert(path, 0); } else { homeless.push((path, *size, NEW_FILE_ALIGNED)); }
            continue;
        };
        let at = u64::from(entry.offset);
        let file = File::open(folder.join(text(path)?))?;
        let end = at + u64::from(*size);
        if *size == entry.size && same(&file, 0, &original, at, u64::from(*size))? {
            out.unchanged += 1;
            places.insert(path, entry.offset);
            taken.push(at..end);
            continue;
        }
        if entry.size > 0 {
            freed.push(layout.check_patchable(entry)?);
        }
        if *size <= entry.size {
            out.in_place.push(entry.path.clone());
            places.insert(path, entry.offset);
            taken.push(at..end);
        } else {
            out.moved.push(entry.path.clone());
            homeless.push((path, *size, (1 << at.trailing_zeros().min(63)).clamp(4, MOST_ALIGNED)));
        }
    }
    for entry in disc.files().iter().filter(|entry| !wanted.contains_key(&entry.raw_path)) {
        out.removed.push(entry.path.clone());
        freed.push(u64::from(entry.offset)..u64::from(entry.offset) + u64::from(entry.size));
    }

    // Room: what the changed files leave, gaps with nothing in them, and what
    // the image is short of a disc. Bytes nobody knows stay, with much around
    // them (the mastering's filling, on the retail disc).
    let limit = layout.image_len.max(DISC_CAPACITY);
    let before = joined(layout.system.iter().map(|r| r.range.clone()).chain(layout.files.iter().map(|f| f.1.clone())).collect());
    let mut room = freed.clone();
    for gap in without(0..layout.image_len, &before) {
        if is_zero(&original, &gap)? {
            room.push(gap);
        } else {
            room.extend(zero_runs(&disc, gap)?.into_iter().map(|r| r.start + RELOCATION_ALIGNMENT..r.end.saturating_sub(RELOCATION_ALIGNMENT)).filter(|r| r.start < r.end));
        }
    }
    room.push(layout.image_len..limit);
    let mut tree = tree;
    prune(&mut tree, "", wanted);
    for path in wanted.keys().filter(|path| !known.contains_key(path.as_slice())) {
        graft(&mut tree, path)?;
    }
    // (Places do not change how long the table is.)
    let table_len = write_table(&tree, root_name, strings.clone())?.len();
    let header = disc.read_range(0x428, 8)?;
    let most = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if table_len > most.max(old_table.len()) + TABLE_GROWTH {
        return Err(wrong("so many new files that their table takes too much of the game's memory"));
    }
    let table_len = table_len as u64;
    let old_len = table_at.end - table_at.start;
    if table_len <= old_len {
        taken.push(table_at.clone());
    } else {
        room.push(table_at.clone());
    }
    let taken = joined(taken);
    let mut free: Vec<Range<u64>> = joined(room).into_iter().flat_map(|r| without(r, &taken)).collect();
    let new_table_at = if table_len <= old_len {
        table_at.start
    } else {
        take(&mut free, table_len, 0x100).ok_or_else(|| wrong("no room for a longer file table"))?
    };
    let new_table_at = new_table_at..new_table_at + table_len;
    homeless.sort_by_key(|file| std::cmp::Reverse(file.1));
    let needed: u64 = homeless.iter().map(|file| u64::from(file.1)).sum();
    let there: u64 = free.iter().map(|r| r.end - r.start).sum();
    for (path, size, aligned) in &homeless {
        let at = take(&mut free, u64::from(*size), *aligned).ok_or_else(|| wrong(format!("the disc is full at {}: {needed} bytes need a place, {there} are free", String::from_utf8_lossy(path))))?;
        places.insert(path, u32::try_from(at).map_err(|_| wrong("past the end of a disc"))?);
    }
    out.free = free.iter().map(|r| r.end - r.start).sum();
    settle_places(&mut tree, "", wanted, &places);
    let table = write_table(&tree, root_name, strings)?;

    // Write: first nothing where files were, then what is new.
    let mut patched: Vec<Range<u64>> = Vec::new();
    {
        let mut to = OpenOptions::new().write(true).open(image)?;
        let changed: Vec<&[u8]> = wanted.keys().map(Vec::as_slice).filter(|path| known.get(path).is_none_or(|e| places[path] != e.offset || wanted[*path] != e.size) || out.in_place.iter().any(|p| p.as_bytes() == *path)).collect();
        let kept = joined(wanted.iter().filter(|(path, _)| !changed.contains(&path.as_slice())).map(|(path, size)| u64::from(places[path.as_slice()])..u64::from(places[path.as_slice()]) + u64::from(*size)).collect());
        for range in joined(freed).into_iter().flat_map(|r| without(r, &kept)) {
            to.seek(SeekFrom::Start(range.start))?;
            std::io::copy(&mut std::io::repeat(0).take(range.end - range.start), &mut to)?;
            patched.push(range);
        }
        if table != old_table {
            to.seek(SeekFrom::Start(table_at.start))?;
            std::io::copy(&mut std::io::repeat(0).take(old_len), &mut to)?;
            patched.push(table_at.clone());
        }
        for path in changed {
            let (at, size) = (u64::from(places[path]), u64::from(wanted[path]));
            let mut from = File::open(folder.join(text(path)?))?;
            to.seek(SeekFrom::Start(at))?;
            if std::io::copy(&mut (&mut from).take(size), &mut to)? != size {
                return Err(wrong(format!("{} changed while it was read", String::from_utf8_lossy(path))));
            }
            patched.push(at..at + size);
        }
        if table != old_table {
            to.seek(SeekFrom::Start(new_table_at.start))?;
            to.write_all(&table)?;
            patched.push(new_table_at.clone());
            for word in [new_table_at.start as usize, table.len(), most.max(table.len())].into_iter().enumerate() {
                to.seek(SeekFrom::Start(0x424 + 4 * word.0 as u64))?;
                to.write_all(&u32::try_from(word.1).map_err(|_| wrong("past the end of a disc"))?.to_be_bytes())?;
            }
            patched.push(0x424..0x430);
        }
        let end = to.metadata()?.len();
        to.set_len(end.max(layout.image_len).next_multiple_of(0x800).min(limit.max(end)))?;
        to.sync_all()?;
    }

    // Read it all back: the files by the new table, and that nothing else moved.
    let written = Disc::open(image)?;
    let after = DiscLayout::from_disc(&written)?;
    if after.files.windows(2).any(|pair| pair[1].1.start < pair[0].1.end) && !layout.files.windows(2).any(|pair| pair[1].1.start < pair[0].1.end) {
        return Err(wrong("two files of the new image lie on each other"));
    }
    let new_image = File::open(image)?;
    let there: BTreeMap<&[u8], &FileEntry> = written.files().iter().map(|f| (f.raw_path.as_slice(), f)).collect();
    if there.len() != wanted.len() || written.files().len() != wanted.len() {
        return Err(wrong("the new image does not have the folder's files"));
    }
    for (path, size) in wanted {
        let file = File::open(folder.join(text(path)?))?;
        let entry = there.get(path.as_slice()).filter(|entry| entry.size == *size);
        let whole = match entry {
            Some(entry) => file.metadata()?.len() == u64::from(*size) && same(&file, 0, &new_image, u64::from(entry.offset), u64::from(*size))?,
            None => false,
        };
        if !whole {
            return Err(wrong(format!("{} does not read back", String::from_utf8_lossy(path))));
        }
    }
    for range in without(0..layout.image_len, &joined(patched)) {
        if !same(&original, range.start, &new_image, range.start, range.end - range.start)? {
            return Err(wrong("the new image differs where nothing was changed"));
        }
    }
    Ok(out)
}

fn below(prefix: &str, name: &[u8]) -> String {
    format!("{prefix}{}", String::from_utf8_lossy(name))
}

/// Take the files that are not `wanted` out, and folders that leaves empty.
fn prune(folder: &mut Vec<Entry>, prefix: &str, wanted: &BTreeMap<Vec<u8>, u32>) {
    folder.retain_mut(|entry| match entry {
        Entry::File { name, .. } => wanted.contains_key(below(prefix, name).as_bytes()),
        Entry::Folder { name, inside, .. } => {
            let was_empty = inside.is_empty();
            prune(inside, &format!("{}/", below(prefix, name)), wanted);
            was_empty || !inside.is_empty()
        }
    });
}

/// A new file at the end of its folder.
fn graft(root: &mut Vec<Entry>, path: &[u8]) -> Result<()> {
    let mut parts: Vec<&[u8]> = path.split(|c| *c == b'/').collect();
    let file = parts.pop().ok_or_else(|| wrong("a file without a name"))?;
    let mut folder = root;
    for part in parts {
        let k = match folder.iter().position(|entry| entry.name() == part) {
            Some(k) => k,
            None => {
                folder.push(Entry::Folder { name: part.to_vec(), name_at: None, inside: Vec::new() });
                folder.len() - 1
            }
        };
        let Entry::Folder { inside, .. } = &mut folder[k] else { return Err(wrong(format!("{} is a file and a folder", String::from_utf8_lossy(part)))) };
        folder = inside;
    }
    folder.push(Entry::File { name: file.to_vec(), name_at: None, offset: 0, size: 0 });
    Ok(())
}

fn settle_places(folder: &mut [Entry], prefix: &str, wanted: &BTreeMap<Vec<u8>, u32>, places: &BTreeMap<&[u8], u32>) {
    for entry in folder {
        match entry {
            Entry::File { name, offset, size, .. } => {
                let path = below(prefix, name);
                if let (Some(new_size), Some(at)) = (wanted.get(path.as_bytes()), places.get(path.as_bytes())) {
                    (*offset, *size) = (*at, *new_size);
                }
            }
            Entry::Folder { name, inside, .. } => settle_places(inside, &format!("{}/", below(prefix, name)), wanted, places),
        }
    }
}
