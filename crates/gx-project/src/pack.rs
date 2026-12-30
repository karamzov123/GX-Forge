//! Course packs (`.fzcourse`): a built track as a recipe over the player's
//! own disc, for apps that run the game from a prepared copy of it.
//!
//! A pack holds **no game data**. Each file the track changes is written
//! as parts: a run copied from a file of the player's disc (decompressed),
//! or bytes of the track's own. A player rebuilds the files from their own
//! disc, checks each against its SHA-1, and compresses it (AV LZ). The
//! pack's fingerprint names what the game runs (the course number and every
//! file's path and SHA-1), so every game of an online race can check it
//! holds the same course. Its format is described in
//! `docs/wiki/course-packs.md`; `tools/apply-course-pack.py` is a
//! dependency-free reference reader.

use std::collections::HashMap;

use gx_formats::disc::Disc;
use gx_formats::lz;
use gx_track::CourseSlot;
use serde::{Deserialize, Serialize};

use crate::{ProjectError, ProjectFolder};

/// The format's name in the file, and its version.
pub const FORMAT: &str = "fzcourse";
pub const VERSION: u32 = 1;
/// The disc a pack is made against (F-Zero GX, USA).
pub const GAME: &str = "GFZE01";

/// Runs shorter than this are written as the track's own bytes.
const BLOCK: usize = 64;
/// A pack file larger than this is refused when read.
pub const MAX_PACK: usize = 256 << 20;
/// A rebuilt file larger than this is refused.
const MAX_FILE: usize = 64 << 20;

/// One disc file a pack copies from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseFile {
    pub path: String,
    /// SHA-1 of the file as it is on the disc.
    pub sha1: String,
}

/// One part of a rebuilt file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Part {
    /// `len` bytes from offset `at` of base file `copy` (decompressed when
    /// its path ends in `.lz`).
    Copy { copy: usize, at: usize, len: usize },
    /// The track's own bytes, base64.
    Data { data: String },
}

/// One file the course replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFile {
    /// Its path on the disc (under `files/`).
    pub path: String,
    /// Its length and SHA-1 once rebuilt (decompressed).
    pub size: usize,
    pub sha1: String,
    /// The path ends in `.lz`: the rebuilt bytes are compressed (AV LZ)
    /// before the game reads them.
    pub lz: bool,
    /// SHA-1 of the compressed file gx-forge writes (any valid AV LZ
    /// stream of the same bytes races the same).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lz_sha1: Option<String>,
    pub parts: Vec<Part>,
}

/// The track at a glance, for a launcher's course list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    /// Lap length in world units.
    pub lap: f32,
    pub width: f32,
    /// The lap road's centre seen from above, about every 50 units: [x, z].
    pub outline: Vec<[f32; 2]>,
    /// Lowest and highest point of the road.
    pub height: [f32; 2],
}

/// A course pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoursePack {
    pub format: String,
    pub version: u32,
    pub game: String,
    /// What the course is called (at most 31 characters: letters, digits,
    /// space, - ' . &, which the game's font writes).
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// The game's course number (1…50) whose files the pack replaces.
    pub course: u8,
    /// SHA-1 (hex) of the fingerprint text: `fzcourse 1\ncourse N\n`
    /// then `PATH SHA1\n` for each file in order.
    pub fingerprint: String,
    pub made_with: String,
    pub base: Vec<BaseFile>,
    pub files: Vec<PackFile>,
    pub track: TrackInfo,
    /// The gx-forge layout it was built from (to open it again in the
    /// editor; textures and models it names are not in the pack).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<serde_json::Value>,
}

/// Who made a pack and what it is called.
#[derive(Debug, Clone, Default)]
pub struct PackInfo {
    pub name: String,
    pub author: String,
    pub about: String,
}

fn sha1_hex(bytes: &[u8]) -> String {
    sha1_smol::Sha1::from(bytes).digest().to_string()
}

fn bad(message: impl Into<String>) -> ProjectError {
    ProjectError::Verification(message.into())
}

/// Whether `name` is one the game's course-name font can write.
pub fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("the course needs a name".into());
    }
    if name.chars().count() > 31 {
        return Err("a course name is at most 31 characters".into());
    }
    if let Some(c) = name.chars().find(|c| !(c.is_ascii_alphanumeric() || " -'.&".contains(*c))) {
        return Err(format!("the game's font has no \"{c}\": use letters, digits, space and - ' . &"));
    }
    Ok(())
}

/// Whether `path` is one a pack may write: `stage/`, `enemy_line/` or `bg/`, then segments of
/// letters, digits, `_`, `.` and `-` (no empty, `.` or `..` segment), so a
/// rebuilt file always lands inside the folder it is written to.
pub fn safe_path(path: &str) -> bool {
    let Some(rest) = path
        .strip_prefix("stage/")
        .or_else(|| path.strip_prefix("enemy_line/"))
        .or_else(|| path.strip_prefix("bg/"))
    else {
        return false;
    };
    rest.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != ".." && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)))
}

/// Whether every file a stranger's layout names lies in its own track folder:
/// no absolute path, network share, drive letter or `..` anywhere in it.
/// (Looking at a share on Windows would send that computer the person's login.)
pub fn names_only_own_files(layout: &serde_json::Value) -> bool {
    match layout {
        serde_json::Value::String(text) => {
            let text = text.trim();
            !text.starts_with(['/', '\\', '~']) && !(text.as_bytes().get(1) == Some(&b':') && text.as_bytes().get(2) != Some(&b' ')) && !text.split(['/', '\\']).any(|part| part == "..")
        }
        serde_json::Value::Array(list) => list.iter().all(names_only_own_files),
        serde_json::Value::Object(map) => map.values().all(names_only_own_files),
        _ => true,
    }
}

/// The fingerprint of `course` with `files`.
pub fn fingerprint(course: u8, files: &[PackFile]) -> String {
    let mut text = format!("{FORMAT} {VERSION}\ncourse {course}\n");
    for f in files {
        text.push_str(&format!("{} {}\n", f.path, f.sha1));
    }
    sha1_hex(text.as_bytes())
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn unbase64(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|&b| b == c).ok_or("a part's data is not base64")? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

/// Collect stage numbers referenced anywhere inside a layout JSON value
/// (`"stage": N`) so the pack corpus only decompresses relevant stages.
fn collect_layout_stages(val: &serde_json::Value, out: &mut std::collections::BTreeSet<u8>) {
    match val {
        serde_json::Value::Object(map) => {
            if let Some(n) = map.get("stage").and_then(|v| v.as_u64())
                && let Ok(s) = u8::try_from(n)
            {
                out.insert(s);
            }
            for v in map.values() {
                collect_layout_stages(v, out);
            }
        }
        serde_json::Value::Array(items) => {
            for v in items {
                collect_layout_stages(v, out);
            }
        }
        _ => {}
    }
}

/// Extract the 2-digit stage number from a `stage/` path (`COLI_COURSE01.lz`,
/// `st25.gma.lz`, `selst09.tpl.lz`, etc.).
fn stage_number_of(path: &str) -> Option<u8> {
    let file = path.strip_prefix("stage/")?;
    let digits = file
        .strip_prefix("COLI_COURSE")
        .or_else(|| file.strip_prefix("selst"))
        .or_else(|| file.strip_prefix("st"))?;
    digits.get(..2)?.parse().ok()
}

/// The disc files a pack may copy from: only the relevant stages (template,
/// target course, surface art stages, and any stages referenced by `layout`),
/// decompressed. Avoids scanning all 50 stages and creating spurious
/// dependencies on unrelated retail courses.
fn corpus(
    disc: &Disc,
    course: CourseSlot,
    layout: Option<&serde_json::Value>,
) -> Result<Vec<(BaseFile, Vec<u8>)>, ProjectError> {
    let mut stages = std::collections::BTreeSet::from([1u8, course.get(), 27, 39, 44]);
    if let Some(layout) = layout {
        collect_layout_stages(layout, &mut stages);
    }
    // The sky's course and its venue's archive ([`crate::sky`]): named by the
    // layout, or the slot's own.
    let atmosphere: gx_track::atmosphere::VenueAtmosphere =
        layout.and_then(|l| l.get("atmosphere")).and_then(|a| serde_json::from_value(a.clone()).ok()).unwrap_or_default();
    let skies: std::collections::BTreeSet<u8> = atmosphere.layers(course.get()).iter().filter_map(|l| l.retail_course()).collect();
    // (A placed model may be the venue's too.)
    let placed = layout.and_then(|l| l.get("retail_scenery")).and_then(|s| s.as_array()).into_iter().flatten().filter_map(|m| m.get("stage")?.as_u64()?.try_into().ok());
    let venues: std::collections::BTreeSet<u8> = placed.chain(skies.iter().copied()).collect();
    let archives: Vec<String> = venues.iter().filter_map(|&c| gx_track::atmosphere::bg_archive_for_slot(c)).map(|stem| format!("bg/{stem}.")).collect();
    stages.extend(&skies);
    let mut out = Vec::new();
    for entry in disc.files() {
        if !entry.path.starts_with("stage/") && !archives.iter().any(|a| entry.path.starts_with(a.as_str())) {
            continue;
        }
        if let Some(stage) = stage_number_of(&entry.path)
            && !stages.contains(&stage)
        {
            continue;
        }
        let raw = disc.read_entry(entry)?;
        let sha1 = sha1_hex(&raw);
        let bytes = if entry.path.ends_with(".lz") { lz::decompress(&raw)? } else { raw };
        out.push((BaseFile { path: entry.path.clone(), sha1 }, bytes));
    }
    Ok(out)
}

fn block_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0x9E37_79B9_7F4A_7C15;
    for chunk in bytes.as_chunks::<8>().0 {
        h = (h ^ u64::from_le_bytes(*chunk)).wrapping_mul(0x100_0000_01B3).rotate_left(29);
    }
    h
}

/// `target` as parts over `corpus` (pairs of base index and bytes). Every
/// run of the target found in the corpus (at least about a block long) is
/// a copy; the rest is data. `used` collects the base files copied from.
fn diff(target: &[u8], corpus: &[(BaseFile, Vec<u8>)], index: &HashMap<u64, (u32, u32)>, used: &mut Vec<usize>) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut literal = 0;
    let mut i = 0;
    let push_data = |parts: &mut Vec<Part>, bytes: &[u8]| {
        if !bytes.is_empty() {
            parts.push(Part::Data { data: base64(bytes) });
        }
    };
    while i + BLOCK <= target.len() {
        let found = index.get(&block_hash(&target[i..i + BLOCK])).copied().filter(|&(f, o)| {
            let src = &corpus[f as usize].1;
            src.get(o as usize..o as usize + BLOCK) == Some(&target[i..i + BLOCK])
        });
        let Some((f, o)) = found else {
            i += 1;
            continue;
        };
        let (f, o) = (f as usize, o as usize);
        let src = &corpus[f].1;
        let mut back = 0;
        while back < i - literal && back < o && src[o - back - 1] == target[i - back - 1] {
            back += 1;
        }
        let mut len = BLOCK;
        while i + len < target.len() && o + len < src.len() && src[o + len] == target[i + len] {
            len += 1;
        }
        push_data(&mut parts, &target[literal..i - back]);
        let slot = match used.iter().position(|&u| u == f) {
            Some(k) => k,
            None => {
                used.push(f);
                used.len() - 1
            }
        };
        // Joined to the copy before when it carries straight on.
        match parts.last_mut() {
            Some(Part::Copy { copy, at, len: before }) if *copy == slot && *at + *before == o - back => *before += back + len,
            _ => parts.push(Part::Copy { copy: slot, at: o - back, len: back + len }),
        }
        i += len;
        literal = i;
    }
    push_data(&mut parts, &target[literal..]);
    parts
}

/// The index of every `BLOCK`-aligned block of the corpus.
fn index_of(corpus: &[(BaseFile, Vec<u8>)]) -> HashMap<u64, (u32, u32)> {
    let mut index = HashMap::new();
    for (f, (_, bytes)) in corpus.iter().enumerate() {
        for o in (0..bytes.len().saturating_sub(BLOCK - 1)).step_by(BLOCK) {
            index.entry(block_hash(&bytes[o..o + BLOCK])).or_insert((f as u32, o as u32));
        }
    }
    index
}

impl ProjectFolder {
    /// The files this project changes when it is put in `slot` of `disc`,
    /// decompressed, by their disc path (with the same checks as patching
    /// an ISO: the slot's node cap and the stage budget).
    pub fn course_files(&self, disc: &Disc, slot: CourseSlot) -> Result<Vec<(String, Vec<u8>)>, ProjectError> {
        self.course_files_with_options(disc, slot, false)
    }

    /// Like [`Self::course_files`], optionally allowing stages that exceed
    /// GameCube retail budgets (used for PC map sets or when the user chooses
    /// to build past GameCube capability indicators).
    pub fn course_files_with_options(
        &self,
        disc: &Disc,
        slot: CourseSlot,
        allow_over_budget: bool,
    ) -> Result<Vec<(String, Vec<u8>)>, ProjectError> {
        self.coli.validate_bounds()?;
        if !allow_over_budget {
            self.check_node_limit(disc, slot)?;
        }
        let mut out = Vec::new();
        for asset in self.assets.iter().filter(|asset| !asset.name.starts_with(crate::CUSTOM_PREFIX)) {
            let name = crate::course_file_name(&asset.name, self.target_slot, slot).unwrap_or_else(|| asset.name.clone());
            let lz = name.ends_with(".lz");
            let bytes = if name.starts_with("stage/COLI_COURSE") {
                self.coli.bytes().to_vec()
            } else if lz {
                lz::decompress(&asset.bytes)?
            } else {
                asset.bytes.clone()
            };
            let Some(entry) = disc.find_raw(name.as_bytes()) else {
                if name.starts_with("enemy_line/line") {
                    continue;
                }
                return Err(ProjectError::MissingIsoAsset(name.clone()));
            };
            let original_raw = disc.read_entry(entry)?;
            let original = if lz { lz::decompress(&original_raw)? } else { original_raw };
            if original == bytes {
                continue;
            }
            if !allow_over_budget && bytes.len() != original.len() {
                let stream = lz::compress(&bytes);
                let fits = if name.starts_with("stage/COLI_COURSE") {
                    self.coli_resize_allowed(disc, &name, &stream).map(|_| ())
                } else if name.starts_with("stage/st") {
                    self.stage_resize_allowed(disc, &name, &stream).map(|_| ())
                } else {
                    Ok(())
                };
                fits?;
            }
            out.push((name, bytes));
        }
        Ok(out)
    }

    /// All course files in on-disc format (AV LZ compressed for `.lz` files,
    /// raw for `enemy_line/line##.bin`) ready to drop into an FZGX-Native disc
    /// folder for `slot`. Does not enforce GameCube ISO extents or retail RAM
    /// limits.
    pub fn course_files_for_pc(&self, slot: CourseSlot) -> Result<Vec<(String, Vec<u8>)>, ProjectError> {
        self.coli.validate_bounds()?;
        let mut out = Vec::new();
        for asset in self.assets.iter().filter(|asset| !asset.name.starts_with(crate::CUSTOM_PREFIX)) {
            let Some(name) = crate::course_file_name(&asset.name, self.target_slot, slot) else {
                continue;
            };
            let bytes = if name.starts_with("stage/COLI_COURSE") {
                lz::compress_fast(self.coli.bytes())
            } else {
                asset.bytes.clone()
            };
            out.push((name, bytes));
        }
        Ok(out)
    }
}

/// Make a pack of `files` (disc path, decompressed bytes) for `course`
/// against `disc`.
pub fn make_pack(disc: &Disc, course: CourseSlot, files: &[(String, Vec<u8>)], info: &PackInfo, track: TrackInfo, layout: Option<serde_json::Value>) -> Result<CoursePack, ProjectError> {
    check_name(&info.name).map_err(bad)?;
    if info.author.chars().count() > 40 {
        return Err(bad("an author is at most 40 characters"));
    }
    let corpus = corpus(disc, course, layout.as_ref())?;
    let index = index_of(&corpus);
    let mut used = Vec::new();
    let mut out = Vec::new();
    for (path, bytes) in files {
        let parts = diff(bytes, &corpus, &index, &mut used);
        let lz = path.ends_with(".lz");
        out.push(PackFile { path: path.clone(), size: bytes.len(), sha1: sha1_hex(bytes), lz, lz_sha1: lz.then(|| sha1_hex(&lz::compress(bytes))), parts });
    }
    let base = used.iter().map(|&f| corpus[f].0.clone()).collect();
    Ok(CoursePack {
        format: FORMAT.into(),
        version: VERSION,
        game: GAME.into(),
        name: info.name.trim().to_string(),
        author: info.author.trim().to_string(),
        about: info.about.trim().to_string(),
        course: course.get(),
        fingerprint: fingerprint(course.get(), &out),
        made_with: format!("gx-forge {}", env!("CARGO_PKG_VERSION")),
        base,
        files: out,
        track,
        layout,
    })
}

/// A rebuilt file: its path, its bytes, and the file to write (compressed
/// when the path ends in `.lz`).
pub type Rebuilt = (String, Vec<u8>, Vec<u8>);

impl CoursePack {
    /// Read a pack and check its form (not yet against a disc).
    pub fn read(text: &[u8]) -> Result<CoursePack, ProjectError> {
        if text.len() > MAX_PACK {
            return Err(bad("the pack is larger than 256 MiB"));
        }
        let pack: CoursePack = serde_json::from_slice(text)?;
        if pack.format != FORMAT || pack.version != VERSION {
            return Err(bad(format!("not a {FORMAT} {VERSION} pack ({} {})", pack.format, pack.version)));
        }
        if pack.game != GAME {
            return Err(bad(format!("the pack is for {}, not {GAME}", pack.game)));
        }
        CourseSlot::new(u16::from(pack.course)).map_err(|e| bad(e.to_string()))?;
        if let Some(file) = pack.files.iter().find(|f| !safe_path(&f.path)) {
            return Err(bad(format!("{}: not a file a pack may write (only files of the disc's stage, enemy_line and bg folders)", file.path)));
        }
        if pack.fingerprint != fingerprint(pack.course, &pack.files) {
            return Err(bad("the pack's fingerprint does not match its files"));
        }
        Ok(pack)
    }

    /// Rebuild every file from `disc`: (path, decompressed bytes, the file
    /// to write — compressed when `lz`). Each is checked against its SHA-1.
    pub fn apply(&self, disc: &Disc) -> Result<Vec<Rebuilt>, ProjectError> {
        let mut bases = Vec::new();
        for base in &self.base {
            let entry = disc.find_raw(base.path.as_bytes()).ok_or_else(|| bad(format!("the disc has no {}", base.path)))?;
            let raw = disc.read_entry(entry)?;
            if sha1_hex(&raw) != base.sha1 {
                return Err(bad(format!("{} on this disc is not the one the pack was made from (is it F-Zero GX USA, unchanged?)", base.path)));
            }
            bases.push(if base.path.ends_with(".lz") { lz::decompress(&raw)? } else { raw });
        }
        let mut out = Vec::new();
        for file in &self.files {
            if file.size > MAX_FILE || !safe_path(&file.path) || disc.find_raw(file.path.as_bytes()).is_none() {
                return Err(bad(format!("{}: not a file a pack may write (only files of the disc's stage, enemy_line and bg folders)", file.path)));
            }
            let mut bytes = Vec::with_capacity(file.size);
            for part in &file.parts {
                match part {
                    Part::Copy { copy, at, len } => {
                        let src = bases.get(*copy).ok_or_else(|| bad(format!("{}: a part copies from base {copy}, which is not listed", file.path)))?;
                        let run = at.checked_add(*len).and_then(|end| src.get(*at..end)).ok_or_else(|| bad(format!("{}: a part reads past the end of {}", file.path, self.base[*copy].path)))?;
                        bytes.extend_from_slice(run);
                    }
                    Part::Data { data } => bytes.extend(unbase64(data).map_err(|e| bad(format!("{}: {e}", file.path)))?),
                }
                if bytes.len() > file.size {
                    return Err(bad(format!("{}: longer than its size", file.path)));
                }
            }
            if bytes.len() != file.size || sha1_hex(&bytes) != file.sha1 {
                return Err(bad(format!("{} did not rebuild to its SHA-1", file.path)));
            }
            let written = if file.lz { lz::compress(&bytes) } else { bytes.clone() };
            out.push((file.path.clone(), bytes, written));
        }
        Ok(out)
    }
}

/// The track's outline and size for [`TrackInfo`].
pub fn track_info(track: &gx_track::generate::GeneratedTrack, width: f32, raced: &gx_track::layout::Layout) -> TrackInfo {
    let mut samples = track.road_samples();
    if let Some(way) = &raced.way {
        samples.retain(|s| s.distance <= way.lap);
    }
    let lap = samples.last().map_or(0.0, |s| s.distance);
    let mut outline = Vec::new();
    let mut next = 0.0;
    let mut height = [f32::MAX, f32::MIN];
    for s in &samples {
        height = [height[0].min(s.centre[1]), height[1].max(s.centre[1])];
        if s.distance >= next {
            outline.push([s.centre[0].round(), s.centre[2].round()]);
            next = s.distance + 50.0;
        }
    }
    TrackInfo { lap, width, outline, height }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for n in 0..10 {
            let bytes: Vec<u8> = (0..n).map(|k| (k * 37 + 5) as u8).collect();
            assert_eq!(unbase64(&base64(&bytes)).unwrap(), bytes);
        }
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert!(unbase64("T!==").is_err());
    }

    #[test]
    fn a_target_is_copies_from_the_corpus_and_its_own_bytes() {
        let a: Vec<u8> = (0..4000u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let b: Vec<u8> = (0..3000u32).map(|k| (k.wrapping_mul(40503) >> 7) as u8).collect();
        let corpus = vec![(BaseFile { path: "a".into(), sha1: String::new() }, a.clone()), (BaseFile { path: "b".into(), sha1: String::new() }, b.clone())];
        let index = index_of(&corpus);
        // Own bytes, a run of b (not on a block edge), own bytes, a run of a.
        let mut target = b"the track's own".to_vec();
        target.extend_from_slice(&b[1001..2500]);
        target.extend_from_slice(b"more of its own");
        target.extend_from_slice(&a[10..3999]);
        let mut used = Vec::new();
        let parts = diff(&target, &corpus, &index, &mut used);
        assert_eq!(used, vec![1, 0]);
        let copies: Vec<&Part> = parts.iter().filter(|p| matches!(p, Part::Copy { .. })).collect();
        assert_eq!(copies, vec![&Part::Copy { copy: 0, at: 1001, len: 1499 }, &Part::Copy { copy: 1, at: 10, len: 3989 }]);
        let own: usize = parts.iter().map(|p| if let Part::Data { data } = p { unbase64(data).unwrap().len() } else { 0 }).sum();
        assert_eq!(own, 30, "only the track's own bytes are data");
    }

    #[test]
    fn packs_write_only_plain_stage_paths() {
        assert!(safe_path("stage/COLI_COURSE09.lz"));
        for bad in ["stage/../x", "stage/", "/etc/passwd", "stage//a", "stage\\..\\x", "stage/C:x", "x/stage/a", "stage/./a", "../stage/a"] {
            assert!(!safe_path(bad), "{bad}");
        }
    }

    #[test]
    fn a_foreign_layout_names_only_files_of_its_own_folder() {
        let named = |path: &str| serde_json::json!({ "name": "A: B", "width": 90, "scenery": [{ "model": path }] });
        for good in ["assets/rock.glb", "rock..2.glb", "a b/c.png"] {
            assert!(names_only_own_files(&serde_json::json!({ "scenery": [{ "model": good }] })), "{good}");
        }
        for bad in ["/etc/passwd", "\\\\host\\share\\x.png", "//host/share/x.png", "C:\\x.png", "c:x.png", "assets/../../x.png", "..\\x.png", "~/x.png"] {
            assert!(!names_only_own_files(&named(bad)), "{bad}");
        }
    }

    #[test]
    fn names_are_what_the_game_can_write() {
        assert!(check_name("Big Blue Spiral 2").is_ok());
        assert!(check_name("").is_err());
        assert!(check_name("Ünder").is_err());
        assert!(check_name(&"x".repeat(32)).is_err());
    }
}
