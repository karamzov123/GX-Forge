//! GameCube disc images: file system table (FST) and file reads.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::bin::Reader;
use crate::{Error, Result};

/// Longest path we will build while walking the FST. A crafted FST with deep
/// nesting and long shared names would otherwise let the accumulated prefix
/// grow without bound (each level clones and extends its parent's prefix).
const MAX_PATH_LEN: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Lossy display path retained for the existing CLI/API.
    pub path: String,
    /// Exact bytes from the FST string table, including path separators.
    pub raw_path: Vec<u8>,
    pub offset: u32,
    pub size: u32,
}

pub fn parse_fst(fst: &[u8]) -> Result<Vec<FileEntry>> {
    Ok(parse_fst_indexed(fst)?
        .into_iter()
        .map(|(_, entry)| entry)
        .collect())
}

/// [`parse_fst`] with each file's FST entry index (its 12-byte record is at
/// `index * 12` in the FST).
pub fn parse_fst_indexed(fst: &[u8]) -> Result<Vec<(usize, FileEntry)>> {
    let count = Reader::at(fst, 8).u32("fst root entry count")? as usize;
    let strings = count
        .checked_mul(12)
        .filter(|&s| s <= fst.len())
        .ok_or_else(|| {
            Error::Disc(format!(
                "{count} FST entries do not fit in {} bytes",
                fst.len()
            ))
        })?;
    let name = |offset: usize| -> Result<Vec<u8>> {
        let tail = fst
            .get(strings + offset..)
            .ok_or_else(|| Error::Disc(format!("name offset {offset:#x} past string table")))?;
        let len = tail
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| Error::Disc(format!("unterminated name at {offset:#x}")))?;
        Ok(tail[..len].to_vec())
    };

    let mut dirs: Vec<(usize, Vec<u8>)> = vec![(count, Vec::new())];
    let mut files = Vec::new();
    for i in 1..count {
        while dirs.last().is_some_and(|(end, _)| i >= *end) {
            dirs.pop();
        }
        // `dirs.last()` always exists: the root entry (end = count) never
        // pops since i < count for every iteration.
        let parent_end = dirs.last().map(|(end, _)| *end).unwrap_or(count);
        let mut r = Reader::at(fst, i * 12);
        let head = r.u32("fst entry flags/name")?;
        let a = r.u32("fst entry offset")?;
        let b = r.u32("fst entry size")?;
        let component = name((head & 0x00FF_FFFF) as usize)?;
        let raw_path = if let Some((_, parent)) = dirs.last() {
            let mut raw = parent.clone();
            raw.extend_from_slice(&component);
            raw
        } else {
            component.clone()
        };
        let path = String::from_utf8_lossy(&raw_path).into_owned();
        if path.len() > MAX_PATH_LEN {
            return Err(Error::Disc(format!(
                "FST path exceeds {MAX_PATH_LEN} bytes ({} bytes) at entry {i}",
                path.len()
            )));
        }
        if (head >> 24) & 1 == 1 {
            let end = b as usize;
            if !(i < end && end <= parent_end) {
                return Err(Error::Disc(format!(
                    "directory entry {i} has invalid end {end} (must be > {i} and <= {parent_end})"
                )));
            }
            let mut dir_path = raw_path;
            dir_path.push(b'/');
            dirs.push((end, dir_path));
        } else {
            files.push((
                i,
                FileEntry {
                    path,
                    raw_path,
                    offset: a,
                    size: b,
                },
            ));
        }
    }
    Ok(files)
}

/// Big-endian u32 at offset 0x1C of a plain GameCube disc image.
const DISC_MAGIC: u32 = 0xC233_9F3D;
const DISC_MAGIC_OFFSET: u64 = 0x1C;

#[derive(Debug)]
pub struct Disc {
    file: File,
    len: u64,
    files: Vec<FileEntry>,
}

impl Disc {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();

        let mut magic = [0u8; 4];
        (&file).seek(SeekFrom::Start(DISC_MAGIC_OFFSET))?;
        (&file).read_exact(&mut magic)?;
        if u32::from_be_bytes(magic) != DISC_MAGIC {
            return Err(Error::Disc(
                "not a plain GameCube ISO (missing disc magic at 0x1C)".to_string(),
            ));
        }

        let mut header = [0u8; 8];
        (&file).seek(SeekFrom::Start(0x424))?;
        (&file).read_exact(&mut header)?;
        let mut r = Reader::new(&header);
        let (fst_offset, fst_size) = (r.u32("fst offset")?, r.u32("fst size")?);
        let fst_offset_u64 = fst_offset as u64;
        let fst_size_u64 = fst_size as u64;
        if fst_offset_u64
            .checked_add(fst_size_u64)
            .ok_or_else(|| Error::Disc("FST offset + size overflows u64".to_string()))?
            > len
        {
            return Err(Error::Disc(format!(
                "FST range {fst_offset_u64:#x}..{} exceeds file length {len:#x}",
                fst_offset_u64 + fst_size_u64
            )));
        }
        let mut fst = vec![0u8; fst_size as usize];
        (&file).seek(SeekFrom::Start(fst_offset_u64))?;
        (&file).read_exact(&mut fst)?;
        Ok(Self {
            file,
            len,
            files: parse_fst(&fst)?,
        })
    }

    pub fn files(&self) -> &[FileEntry] {
        &self.files
    }

    /// Image length in bytes, as observed when the disc was opened.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Read `size` bytes at `offset`, rejecting ranges past the image end.
    pub fn read_range(&self, offset: u64, size: u64) -> Result<Vec<u8>> {
        let end = offset
            .checked_add(size)
            .ok_or_else(|| Error::Disc("disc range offset + size overflows u64".into()))?;
        if end > self.len {
            return Err(Error::Disc(format!(
                "disc range {offset:#x}..{end:#x} exceeds disc length {:#x}",
                self.len
            )));
        }
        let size = usize::try_from(size)
            .map_err(|_| Error::Disc("disc range size does not fit usize".into()))?;
        let mut data = Vec::new();
        data.try_reserve_exact(size)
            .map_err(|_| Error::Disc("disc range allocation failed".into()))?;
        data.resize(size, 0);
        (&self.file).seek(SeekFrom::Start(offset))?;
        (&self.file).read_exact(&mut data)?;
        Ok(data)
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let entry = self
            .files
            .iter()
            .find(|f| f.path == path)
            .ok_or_else(|| Error::Disc(format!("no file {path:?} on disc")))?;
        self.read_entry(entry)
    }

    /// Find a file by its exact raw FST path bytes.
    pub fn find_raw(&self, raw_path: &[u8]) -> Option<&FileEntry> {
        self.files.iter().find(|entry| entry.raw_path == raw_path)
    }

    /// Read a file by its exact raw FST path bytes.
    pub fn read_raw(&self, raw_path: &[u8]) -> Result<Vec<u8>> {
        let entry = self
            .find_raw(raw_path)
            .ok_or_else(|| Error::Disc("no file with the requested raw FST path".into()))?;
        self.read_entry(entry)
    }

    /// Read an FST entry by its validated offset and size.
    ///
    /// Unlike [`Self::read`], this does not resolve through the lossy display
    /// path. Callers walking [`Self::files`] should pass the entry directly so
    /// non-UTF-8 FST names remain addressable without normalization.
    pub fn read_entry(&self, entry: &FileEntry) -> Result<Vec<u8>> {
        let entry_offset = entry.offset as u64;
        let entry_size = entry.size as u64;
        if entry_offset.checked_add(entry_size).ok_or_else(|| {
            Error::Disc(format!("file {:?} offset + size overflows u64", entry.path))
        })? > self.len
        {
            return Err(Error::Disc(format!(
                "file {:?} range {entry_offset:#x}..{} exceeds disc length {:#x}",
                entry.path,
                entry_offset + entry_size,
                self.len
            )));
        }
        let size = usize::try_from(entry.size)
            .map_err(|_| Error::Disc("file size does not fit usize".to_string()))?;
        let mut data = Vec::new();
        data.try_reserve_exact(size)
            .map_err(|_| Error::Disc("file data allocation failed".to_string()))?;
        data.resize(size, 0);
        (&self.file).seek(SeekFrom::Start(entry_offset))?;
        (&self.file).read_exact(&mut data)?;
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Big-endian disc magic, as it appears at offset 0x1C of a real image.
    const MAGIC_BYTES: [u8; 4] = DISC_MAGIC.to_be_bytes();

    fn entry(flags: u8, name: u32, a: u32, b: u32) -> Vec<u8> {
        let mut e = (((flags as u32) << 24) | name).to_be_bytes().to_vec();
        e.extend(a.to_be_bytes());
        e.extend(b.to_be_bytes());
        e
    }

    fn sample_fst() -> Vec<u8> {
        let mut fst = Vec::new();
        fst.extend(entry(1, 0, 0, 4)); // root, 4 entries
        fst.extend(entry(1, 1, 0, 3)); // "stage", children end at 3
        fst.extend(entry(0, 7, 0x100, 5)); // "stage/a.lz"
        fst.extend(entry(0, 12, 0x200, 6)); // "b.bin"
        fst.extend(b"\0stage\0a.lz\0b.bin\0");
        fst
    }

    #[test]
    fn parses_nested_paths() {
        let files = parse_fst(&sample_fst()).unwrap();
        let got: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.offset, f.size))
            .collect();
        assert_eq!(got, [("stage/a.lz", 0x100, 5), ("b.bin", 0x200, 6)]);
    }

    #[test]
    fn rejects_entry_count_past_end() {
        let mut fst = sample_fst();
        fst[11] = 200;
        assert!(parse_fst(&fst).is_err());
    }

    #[test]
    fn rejects_name_offset_past_end() {
        let mut fst = sample_fst();
        fst[3 + 24] = 0xFF;
        assert!(parse_fst(&fst).is_err());
    }

    #[test]
    fn rejects_directory_with_end_at_or_before_own_index() {
        let mut fst = sample_fst();
        // "stage" is entry index 1 (bytes 12..24); its size/end field is
        // bytes 20..24. Set it to 1, i.e. equal to its own index.
        fst[20..24].copy_from_slice(&1u32.to_be_bytes());
        assert!(matches!(parse_fst(&fst), Err(Error::Disc(_))));
    }

    #[test]
    fn rejects_deeply_nested_fst_with_long_shared_name() {
        // A crafted FST of nested directories that all share one long name.
        // Every directory's declared end spans "the rest of the tree", which
        // is internally consistent (i < end <= parent_end at every level),
        // so this exercises the MAX_PATH_LEN guard rather than the
        // end-bounds check: the accumulated path must be rejected long
        // before the ~64 KB fixture is fully walked.
        let name = "n".repeat(32);
        let depth = 5_459usize;
        let count = depth + 2; // root + `depth` nested dirs + 1 file

        let mut fst = Vec::new();
        fst.extend(entry(1, 0, 0, count as u32)); // root
        for _ in 0..depth {
            fst.extend(entry(1, 0, 0, count as u32)); // dir spanning to the end
        }
        fst.extend(entry(0, 0, 0x100, 5)); // deepest file
        fst.extend(name.as_bytes());
        fst.push(0);
        assert!(
            fst.len() > 60_000,
            "fixture should be roughly 64 KB, got {}",
            fst.len()
        );

        let start = std::time::Instant::now();
        let result = parse_fst(&fst);
        let elapsed = start.elapsed();

        assert!(
            matches!(result, Err(Error::Disc(_))),
            "expected Disc error, got {result:?}"
        );
        assert!(
            elapsed.as_secs() < 1,
            "parse_fst took too long: {elapsed:?}"
        );
    }

    #[test]
    fn open_rejects_fst_size_exceeding_file_length() {
        use tempfile::NamedTempFile;

        let mut file = NamedTempFile::new().unwrap();
        // Create a 0x430-byte file (header at 0x424) carrying the disc magic.
        let mut data = vec![0u8; 0x430];
        data[0x1C..0x20].copy_from_slice(&MAGIC_BYTES);
        // Header at 0x424: fst_offset=0x400, fst_size=0xFFFF_FFFF
        data[0x424..0x428].copy_from_slice(&0x400u32.to_be_bytes());
        data[0x428..0x42C].copy_from_slice(&0xFFFF_FFFFu32.to_be_bytes());
        file.write_all(&data).unwrap();
        file.flush().unwrap();

        let result = Disc::open(file.path());
        assert!(
            matches!(result, Err(Error::Disc(_))),
            "expected Disc error, got {result:?}"
        );
        let Err(Error::Disc(msg)) = result else {
            unreachable!()
        };
        assert!(msg.contains("exceeds file length") || msg.contains("overflows"));
    }

    #[test]
    fn open_rejects_missing_disc_magic() {
        use tempfile::NamedTempFile;

        let mut file = NamedTempFile::new().unwrap();
        let data = vec![0u8; 0x430]; // all zero: no magic at 0x1C
        file.write_all(&data).unwrap();
        file.flush().unwrap();

        let result = Disc::open(file.path());
        assert!(
            matches!(result, Err(Error::Disc(_))),
            "expected Disc error, got {result:?}"
        );
        let Err(Error::Disc(msg)) = result else {
            unreachable!()
        };
        assert!(msg.contains("disc magic"));
    }

    #[test]
    fn read_rejects_file_entry_exceeding_disc_length() {
        use tempfile::NamedTempFile;

        let mut file = NamedTempFile::new().unwrap();
        // Create a file of size 0x430 bytes carrying the disc magic.
        let mut data = vec![0u8; 0x430];
        data[0x1C..0x20].copy_from_slice(&MAGIC_BYTES);

        // Create a custom FST with a file entry that points past EOF
        let mut fst = Vec::new();
        // Root: 2 entries (root itself + one file)
        fst.extend(entry(1, 0, 0, 2)); // root, 2 entries total
        fst.extend(entry(0, 1, 0x100, 0x400)); // file "a" at offset 0x100, size 0x400
        fst.extend(b"\0a\0"); // null-terminated names

        // Place FST at offset 0x400 within the file
        data[0x400..0x400 + fst.len()].copy_from_slice(&fst);

        // Write header at 0x424
        let fst_offset = 0x400u32;
        let fst_size = fst.len() as u32;
        data[0x424..0x428].copy_from_slice(&fst_offset.to_be_bytes());
        data[0x428..0x42C].copy_from_slice(&fst_size.to_be_bytes());

        file.write_all(&data).unwrap();
        file.flush().unwrap();

        // Open should succeed because FST fits within file
        let disc = Disc::open(file.path()).unwrap();

        // The file "a" is at offset 0x100 with size 0x400
        // The disc file is 0x430 (1072) bytes
        // 0x100 + 0x400 = 0x500 (1280) > 0x430, so read should fail
        let result = disc.read("a");
        assert!(
            matches!(result, Err(Error::Disc(_))),
            "expected Disc error, got {result:?}"
        );
        let Err(Error::Disc(msg)) = result else {
            unreachable!()
        };
        assert!(msg.contains("exceeds disc length") || msg.contains("overflows"));
    }

    #[test]
    fn read_entry_uses_exact_entry_without_display_path_lookup() {
        use tempfile::NamedTempFile;

        let mut file = NamedTempFile::new().unwrap();
        file.write_all(b"prefix\0payload\0suffix").unwrap();
        file.flush().unwrap();
        let disc = Disc {
            file: file.as_file().try_clone().unwrap(),
            len: 20,
            files: vec![FileEntry {
                path: "lossy".into(),
                raw_path: vec![0xff, b'/', b'a'],
                offset: 7,
                size: 8,
            }],
        };

        assert_eq!(disc.read_entry(&disc.files[0]).unwrap(), b"payload\0");
    }
}
