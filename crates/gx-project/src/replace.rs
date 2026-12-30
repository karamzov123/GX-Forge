//! Writing over something that may already be there, without ever losing it
//! to a build that then fails, and never over what the build reads.

use std::fs;
use std::path::{Path, PathBuf};

/// Whether both paths lead to the same file or folder (through links too).
fn same(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// The hidden neighbour of `path` a build goes into until it is whole.
fn staging(path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or_else(|| format!("{}: not a file name", path.display()))?;
    Ok(path.with_file_name(format!(".{}.building", name.to_string_lossy())))
}

fn clear(path: &Path) -> Result<(), String> {
    let result = match fs::symlink_metadata(path) {
        Err(_) => return Ok(()),
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    };
    result.map_err(|e| format!("{}: {e}", path.display()))
}

/// Make the file `path` with `build`, which writes to the path it is given.
/// Whatever was at `path` is replaced only once `build` has succeeded, and
/// left as it was otherwise. `reads` are the files the build is made from:
/// writing over one of them is refused.
pub fn replace_file<T>(path: &Path, reads: &[&Path], build: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    if let Some(source) = reads.iter().find(|source| same(path, source)) {
        return Err(format!("{} is the disc this is made from: choose another name", source.display()));
    }
    if path.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    let staged = staging(path)?;
    clear(&staged)?;
    let built = build(&staged).and_then(|built| fs::rename(&staged, path).map(|()| built).map_err(|e| format!("{}: {e}", path.display())));
    if built.is_err() {
        let _ = clear(&staged);
    }
    built
}

/// Make the folder `path` with `build`, as [`replace_file`] does a file. A
/// folder already there is replaced only if it holds the file `mark`, which
/// says that it was made here; the new one gets it too.
pub fn replace_folder<T>(path: &Path, mark: &str, build: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String> {
    if fs::symlink_metadata(path).is_ok() && !path.join(mark).is_file() {
        return Err(format!("There is already a {} that GX Forge did not make: choose another name", path.display()));
    }
    let staged = staging(path)?;
    clear(&staged)?;
    let at = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let built = (|| {
        fs::create_dir_all(&staged).map_err(|e| at(&staged, e))?;
        fs::write(staged.join(mark), "Made by GX Forge, which may replace this folder.\n").map_err(|e| at(&staged, e))?;
        let built = build(&staged)?;
        clear(path)?;
        fs::rename(&staged, path).map_err(|e| at(path, e))?;
        Ok(built)
    })();
    if built.is_err() {
        let _ = clear(&staged);
    }
    built
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_file_a_build_reads_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let disc = dir.path().join("disc.iso");
        fs::write(&disc, "retail").unwrap();
        let roundabout = dir.path().join(".").join("disc.iso");
        for path in [&disc, &roundabout] {
            assert!(replace_file(path, &[&disc], |_| -> Result<(), String> { panic!("must not build") }).is_err());
        }
        assert_eq!(fs::read_to_string(&disc).unwrap(), "retail");
    }

    #[test]
    fn a_failed_build_leaves_what_was_there() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.iso");
        fs::write(&out, "old").unwrap();
        let failed = replace_file(&out, &[], |staged| {
            fs::write(staged, "half").unwrap();
            Err::<(), _>("no room".to_string())
        });
        assert_eq!(failed, Err("no room".into()));
        assert_eq!(fs::read_to_string(&out).unwrap(), "old");
        replace_file(&out, &[], |staged| fs::write(staged, "new").map_err(|e| e.to_string())).unwrap();
        assert_eq!(fs::read_to_string(&out).unwrap(), "new");
        assert_eq!(names(dir.path()), ["out.iso"]);
    }

    #[test]
    fn only_a_folder_made_here_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("My mod");
        fs::create_dir(&out).unwrap();
        fs::write(out.join("theirs"), "").unwrap();
        let make = |file: &'static str| move |staged: &Path| fs::write(staged.join(file), "").map_err(|e| e.to_string());
        assert!(replace_folder(&out, ".mark", make("a")).is_err());
        assert_eq!(names(&out), ["theirs"]);
        fs::remove_dir_all(&out).unwrap();
        replace_folder(&out, ".mark", make("a")).unwrap();
        assert!(replace_folder(&out, ".mark", |_| Err::<(), _>("broken track".to_string())).is_err());
        assert_eq!(names(&out), [".mark", "a"], "the one that worked is still installed");
        replace_folder(&out, ".mark", make("b")).unwrap();
        assert_eq!((names(&out), names(dir.path())), (vec![".mark".to_string(), "b".into()], vec!["My mod".to_string()]));
    }
}
