//! The Assets tab's Places: folders on this computer listed lazily (the
//! track folder and the user's own), and copying a file into the track.

use eframe::egui;
use std::path::{Path, PathBuf};

pub const PLACES_ID: &str = "gx_asset_places";
const PLACES: crate::settings::Pref = crate::settings::Pref { name: "asset_places", legacy: PLACES_ID };
const MAX_ENTRIES: usize = 2000;
/// Largest PNG decoded for a thumbnail (as a build accepts).
pub const MAX_PNG_BYTES: u64 = gx_project::MAX_PNG_BYTES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind { Dir, Png, Glb }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    /// Modified time, seconds since the epoch (0 when unknown).
    pub modified: u64,
}

/// `dir`'s subfolders, `.png` and `.glb` files (dirs first, each sorted
/// ignoring case), and how many more were left out.
pub fn list_dir(dir: &Path) -> Result<(Vec<Entry>, usize), String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut entries = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "target" {
            continue;
        }
        let Ok(kind) = entry.file_type() else { continue };
        let kind = if kind.is_dir() {
            EntryKind::Dir
        } else {
            match Path::new(&name).extension().map(|e| e.to_ascii_lowercase()) {
                Some(e) if e == "png" => EntryKind::Png,
                Some(e) if e == "glb" => EntryKind::Glb,
                _ => continue,
            }
        };
        let modified = entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
        entries.push(Entry { name, path: entry.path(), kind, modified });
    }
    entries.sort_by(|a, b| (a.kind != EntryKind::Dir).cmp(&(b.kind != EntryKind::Dir)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    let more = entries.len().saturating_sub(MAX_ENTRIES);
    entries.truncate(MAX_ENTRIES);
    Ok((entries, more))
}

/// The path (relative to `root`, `/`-separated) a layout uses for `file`:
/// where it is when inside `root`, else a copy in `root/assets/`.
pub fn copy_in(root: &Path, file: &Path) -> Result<String, String> {
    let relative = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    // Something in the track folder that leads out of it is not the track's.
    let (root_full, file_full) = (std::path::absolute(root).map_err(|e| e.to_string())?, std::path::absolute(file).map_err(|e| e.to_string())?);
    if file_full.starts_with(&root_full) {
        gx_project::no_links(&root_full, &file_full)?;
    }
    let root_abs = root.canonicalize().map_err(|e| e.to_string())?;
    let file_abs = file.canonicalize().map_err(|e| format!("{}: {e}", file.display()))?;
    if let Ok(inside) = file_abs.strip_prefix(&root_abs) {
        return Ok(relative(inside));
    }
    let bytes = std::fs::read(&file_abs).map_err(|e| format!("{}: {e}", file.display()))?;
    store(root, &file_abs.file_name().ok_or("the file has no name")?.to_string_lossy(), &bytes)
}

/// Keep `bytes` in `root/assets/` as `name`, or as another when that name
/// holds something else; the path a layout uses for it.
pub fn store(root: &Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).map_err(|e| e.to_string())?;
    let name = name.to_owned();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_owned(), format!(".{e}")),
        None => (name.clone(), String::new()),
    };
    for n in 1..10_000 {
        let candidate = if n == 1 { name.clone() } else { format!("{stem}-{n}{ext}") };
        let target = assets.join(&candidate);
        // Only a name nobody holds is written (never an existing file, even
        // one this program cannot read).
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut out) => {
                use std::io::Write;
                out.write_all(bytes).map_err(|e| format!("{}: {e}", target.display()))?;
                return Ok(format!("assets/{candidate}"));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if std::fs::read(&target).is_ok_and(|existing| existing == bytes) {
                    return Ok(format!("assets/{candidate}"));
                }
            }
            Err(e) => return Err(format!("{}: {e}", target.display())),
        }
    }
    Err("too many files with that name in assets/".into())
}

/// The user's places (absolute folders; anything else stored is ignored).
pub fn places(ctx: &egui::Context) -> Vec<PathBuf> {
    crate::settings::get::<Vec<String>>(ctx, PLACES)
        .unwrap_or_default()
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .collect()
}

/// A typed folder as a place: `~` expanded, made absolute, and only when it
/// is a folder.
pub fn normalize_place(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let path = std::path::absolute(crate::paths::expand(text)).ok()?;
    path.is_dir().then_some(path)
}

pub fn set_places(ctx: &egui::Context, places: &[PathBuf]) {
    let list: Vec<String> = places.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let _ = crate::settings::set(ctx, PLACES, list);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_dirs_then_assets_and_skips_hidden_and_target() {
        let dir = tempfile::tempdir().unwrap();
        for path in ["b.png", "A.glb", "notes.txt", ".hidden.png", "sub/x.png", "target/y.glb", ".git/z.glb"] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        let (entries, more) = list_dir(dir.path()).unwrap();
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["sub", "A.glb", "b.png"]);
        assert_eq!(more, 0);
        assert!(list_dir(&dir.path().join("gone")).is_err(), "a missing folder is an error, not a panic");
    }

    #[test]
    fn copy_in_keeps_inside_files_reuses_identical_and_numbers_clashes() {
        let track = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(track.path().join("inside.png"), b"in").unwrap();
        assert_eq!(copy_in(track.path(), &track.path().join("inside.png")).unwrap(), "inside.png");
        let a = outside.path().join("rock.glb");
        std::fs::write(&a, b"one").unwrap();
        assert_eq!(copy_in(track.path(), &a).unwrap(), "assets/rock.glb");
        assert_eq!(copy_in(track.path(), &a).unwrap(), "assets/rock.glb", "identical bytes: reused");
        let other = outside.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let b = other.join("rock.glb");
        std::fs::write(&b, b"two").unwrap();
        assert_eq!(copy_in(track.path(), &b).unwrap(), "assets/rock-2.glb");
        assert_eq!(std::fs::read(track.path().join("assets/rock.glb")).unwrap(), b"one", "never overwritten");
    }

    /// A full path on every system.
    fn full(path: &str) -> PathBuf {
        PathBuf::from(if cfg!(windows) { format!("C:{path}") } else { path.to_owned() })
    }

    #[test]
    fn places_persist_in_egui_memory() {
        let ctx = egui::Context::default();
        assert!(places(&ctx).is_empty());
        set_places(&ctx, &[full("/music/samples"), full("/art")]);
        assert_eq!(places(&ctx), vec![full("/music/samples"), full("/art")]);
    }

    #[test]
    fn places_survive_a_save_and_restore_of_egui_memory() {
        let ctx = egui::Context::default();
        set_places(&ctx, &[full("/music/samples")]);
        let saved = ctx.memory(serde_json::to_string).unwrap();
        let restored = egui::Context::default();
        restored.memory_mut(|m| *m = serde_json::from_str(&saved).unwrap());
        assert_eq!(places(&restored), vec![full("/music/samples")]);
    }

    #[test]
    fn a_typed_place_becomes_absolute_and_relative_stored_ones_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = std::env::current_dir().unwrap();
        let place = normalize_place(&dir.path().display().to_string()).unwrap();
        assert!(place.is_absolute());
        assert!(normalize_place("  ").is_none());
        assert!(normalize_place("/definitely/not/here").is_none(), "not a folder");
        if let Some(home) = std::env::var_os("HOME") {
            assert_eq!(normalize_place("~"), Some(PathBuf::from(home)));
        }
        assert_eq!(normalize_place("."), Some(std::path::absolute(&cwd).unwrap()));
        let ctx = egui::Context::default();
        ctx.data_mut(|d| d.insert_persisted(egui::Id::new(PLACES_ID), vec!["relative/art".to_string(), full("/abs").display().to_string()]));
        assert_eq!(places(&ctx), vec![full("/abs")], "a relative stored place is ignored");
    }

    #[test]
    #[cfg(unix)]
    fn copy_in_never_overwrites_a_file_it_cannot_read() {
        use std::os::unix::fs::PermissionsExt;
        let track = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(track.path().join("assets")).unwrap();
        let locked = track.path().join("assets/rock.glb");
        std::fs::write(&locked, b"precious").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o200)).unwrap();
        let file = outside.path().join("rock.glb");
        std::fs::write(&file, b"new").unwrap();
        let copied = copy_in(track.path(), &file).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(copied, "assets/rock-2.glb");
        assert_eq!(std::fs::read(&locked).unwrap(), b"precious");
    }

    #[test]
    #[cfg(unix)]
    fn a_link_in_the_track_folder_is_not_copied_in() {
        let (track, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(other.path().join("b.png"), b"1").unwrap();
        std::os::unix::fs::symlink(other.path().join("b.png"), track.path().join("b.png")).unwrap();
        assert!(copy_in(track.path(), &track.path().join("b.png")).unwrap_err().contains("is a link"));
        assert!(copy_in(&track.path().join("."), &track.path().join("b.png")).unwrap_err().contains("is a link"));
        assert_eq!(copy_in(track.path(), &other.path().join("b.png")).unwrap(), "assets/b.png");
    }
}
