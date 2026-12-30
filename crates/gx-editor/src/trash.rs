//! Deleting a track's folder: into the system's trash where there is one,
//! else for good, and nothing but a track's folder.

use std::path::{Path, PathBuf};

/// What a track's folder holds that the editor made.
const OWN: [&str; 11] = ["layout.json", "layout.autosave.json", "editor.json", "template", "traces", "builds", "assets", "textures", "models", ".editor.json.tmp", ".directory"];

/// What is in a track's folder, for the question before it goes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Contents {
    pub files: usize,
    pub bytes: u64,
    /// Names in it that no track has of itself.
    pub other: Vec<String>,
}

/// `folder` as the folder of a track that may be deleted.
fn track_folder(folder: &Path) -> Result<PathBuf, String> {
    let not = |why: &str| format!("{} {why}", folder.display());
    let meta = std::fs::symlink_metadata(folder).map_err(|e| not(&format!("cannot be read: {e}")))?;
    if !meta.is_dir() {
        return Err(not("is a link or a file, not a folder"));
    }
    if !(folder.join("layout.json").is_file() && folder.join("template/project.json").is_file()) {
        return Err(not("is not a track made by this editor: it is left alone"));
    }
    folder.canonicalize().map_err(|e| not(&e.to_string()))
}

/// What deleting `folder` would take away.
pub fn contents(folder: &Path) -> Result<Contents, String> {
    let folder = track_folder(folder)?;
    let mut out = Contents::default();
    let mut left = vec![folder.clone()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|e| e.to_string())?.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                left.push(entry.path());
            } else {
                out.files += 1;
                out.bytes += meta.len();
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if dir == folder && !OWN.contains(&name.as_str()) {
                out.other.push(name);
            }
        }
    }
    out.other.sort();
    Ok(out)
}

/// The user's trash, where the system keeps one in the home folder.
pub fn home_trash() -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)?;
    if cfg!(target_os = "macos") {
        return Some(home.join(".Trash"));
    }
    Some(std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map_or_else(|| home.join(".local/share"), PathBuf::from).join("Trash"))
}

/// `2026-12-28T17:05:09` of a time in seconds since 1970 (UTC).
fn date(secs: u64) -> String {
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Days to a date (H. Hinnant's civil_from_days).
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

/// Put the track `folder` into `trash` (freedesktop.org's layout; on macOS a
/// plain folder). An error leaves it where it was.
pub fn to_trash(folder: &Path, trash: &Path) -> Result<(), String> {
    let folder = track_folder(folder)?;
    let name = folder.file_name().ok_or("the folder has no name")?.to_string_lossy().into_owned();
    let failed = |e: std::io::Error| format!("the trash cannot take it: {e}");
    let plain = cfg!(target_os = "macos");
    let files = if plain { trash.to_owned() } else { trash.join("files") };
    std::fs::create_dir_all(&files).map_err(failed)?;
    if !plain {
        std::fs::create_dir_all(trash.join("info")).map_err(failed)?;
    }
    for n in 1..10_000 {
        let name = if n == 1 { name.clone() } else { format!("{name} {n}") };
        let to = files.join(&name);
        if to.symlink_metadata().is_ok() {
            continue;
        }
        let info = trash.join("info").join(format!("{name}.trashinfo"));
        if !plain {
            use std::io::Write;
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let path: String = folder.to_string_lossy().bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&info) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                made => made.and_then(|mut f| write!(f, "[Trash Info]\nPath={path}\nDeletionDate={}\n", date(secs))).map_err(failed)?,
            }
        }
        return std::fs::rename(&folder, &to).map_err(|e| {
            if !plain {
                let _ = std::fs::remove_file(&info);
            }
            failed(e)
        });
    }
    Err("the trash is full of tracks of this name".into())
}

/// Delete the track `folder` for good.
pub fn for_good(folder: &Path) -> Result<(), String> {
    let folder = track_folder(folder)?;
    std::fs::remove_dir_all(&folder).map_err(|e| format!("{} could not be deleted whole: {e}", folder.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(at: &Path) -> PathBuf {
        let folder = at.join("My track ä");
        std::fs::create_dir_all(folder.join("template")).unwrap();
        std::fs::write(folder.join("template/project.json"), "{}").unwrap();
        std::fs::write(folder.join("layout.json"), "{}").unwrap();
        folder
    }

    #[test]
    fn only_a_tracks_folder_goes() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("photos");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("layout.json"), "{}").unwrap();
        assert!(to_trash(&other, &dir.path().join("Trash")).is_err() && for_good(&other).is_err() && contents(&other).is_err());
        assert!(other.join("layout.json").is_file());
        #[cfg(unix)]
        {
            let real = track(dir.path());
            std::os::unix::fs::symlink(&real, dir.path().join("link")).unwrap();
            assert!(for_good(&dir.path().join("link")).unwrap_err().contains("link"));
            assert!(real.join("layout.json").is_file());
        }
    }

    #[test]
    fn a_track_goes_into_the_trash_and_what_else_is_in_it_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let trash = dir.path().join("Trash");
        for n in 0..2 {
            let folder = track(dir.path());
            std::fs::write(folder.join("notes.txt"), "abc").unwrap();
            assert_eq!(contents(&folder).unwrap(), Contents { files: 3, bytes: 7, other: vec!["notes.txt".into()] });
            to_trash(&folder, &trash).unwrap();
            assert!(!folder.exists());
            let name = if n == 0 { "My track ä" } else { "My track ä 2" };
            let files = if cfg!(target_os = "macos") { trash.clone() } else { trash.join("files") };
            assert!(files.join(name).join("notes.txt").is_file(), "{name}");
            if !cfg!(target_os = "macos") {
                let info = std::fs::read_to_string(trash.join("info").join(format!("{name}.trashinfo"))).unwrap();
                // Windows has no such trash, and its paths begin with a drive.
                let start = if cfg!(windows) { "[Trash Info]\nPath=" } else { "[Trash Info]\nPath=/" };
                assert!(info.starts_with(start) && info.contains("My%20track%20%C3%A4\nDeletionDate=20"), "{info}");
            }
        }
        let folder = track(dir.path());
        for_good(&folder).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn dates_are_right() {
        assert_eq!(date(0), "1970-01-01T00:00:00");
        assert_eq!(date(951_827_696), "2000-02-29T12:34:56");
        assert_eq!(date(1_798_477_509), "2026-12-28T17:05:09");
    }
}
