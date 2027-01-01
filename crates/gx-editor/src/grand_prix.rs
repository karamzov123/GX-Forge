//! Several tracks in one game: a Grand Prix as a mod folder of FZGX-Native
//! or as one GameCube disc image. (The page itself is in `start_page`.)

use gx_project::{TrackVisuals, TrackWorkspace, replace};
use gx_track::CourseSlot;
use std::path::{Path, PathBuf};

/// The file that marks a mod folder as made here.
pub const MARK: &str = ".gx-forge";

/// The track folder for each course slot.
pub type Assignments = Vec<(u8, PathBuf)>;

fn visuals(iso: &Path) -> TrackVisuals {
    TrackVisuals { surface_art: Some(iso.to_path_buf()), allow_over_budget: true, ..TrackVisuals::course01_default() }
}

fn track(slot: u8, dir: &Path) -> Result<(CourseSlot, TrackWorkspace, gx_track::layout::Layout), String> {
    let at = |e: &dyn std::fmt::Display| format!("Slot {slot:02} ({}): {e}", dir.display());
    let course = CourseSlot::new(u16::from(slot)).map_err(|e| at(&e))?;
    let workspace = TrackWorkspace::open(dir).map_err(|e| at(&e))?;
    let layout = workspace.load_layout().map_err(|e| at(&e))?;
    Ok((course, workspace, layout))
}

/// `name` as the name of a folder.
fn folder_name(name: &str) -> Result<String, String> {
    let clean: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
    if clean.is_empty() { Err("Give the mod a name first".into()) } else { Ok(clean) }
}

/// The folder of the mod `name` in `mods`. One that is switched off (a dot
/// before its name) is switched on, or the mod would be there twice.
pub fn place_for(mods: &Path, name: &str) -> PathBuf {
    let (on, off) = (mods.join(name), mods.join(format!(".{name}")));
    if off.join(MARK).is_file() && !on.exists() {
        let _ = std::fs::rename(&off, &on);
    }
    on
}

/// Install the tracks (and `.adx` music) as the mod `name` in `mods`. A mod
/// of that name made here is replaced once the new one is whole; another
/// one is the player's and is refused.
pub fn install_mod(mods: &Path, name: &str, tracks: &Assignments, music: &[(u8, PathBuf)], iso: &Path) -> Result<String, String> {
    let name = folder_name(name)?;
    if tracks.is_empty() && music.is_empty() {
        return Err("Give at least one course a track first".into());
    }
    let out = place_for(mods, &name);
    replace::replace_folder(&out, MARK, |dir| {
        for (slot, folder) in tracks {
            let (course, workspace, layout) = track(*slot, folder)?;
            workspace.write_slot_to_fzgx_mod_dir(&layout, course, iso, &visuals(iso), dir).map_err(|e| format!("Slot {slot:02} ({}): {e}", folder.display()))?;
        }
        let bgm = dir.join("bgm");
        for (slot, adx) in music {
            std::fs::create_dir_all(&bgm).map_err(|e| format!("{}: {e}", bgm.display()))?;
            std::fs::copy(adx, bgm.join(format!("c{slot:02}.adx"))).map_err(|e| format!("{}: {e}", adx.display()))?;
        }
        Ok(())
    })?;
    Ok(format!("Installed {} course(s) to {}", tracks.len(), out.display()))
}

/// Write a disc image with every track in its slot. The source disc is only
/// read, and a file already at `out` stays until the new one is whole.
pub fn export_iso(out: &Path, tracks: &Assignments, iso: &Path) -> Result<String, String> {
    if tracks.is_empty() {
        return Err("Give at least one course a track first".into());
    }
    replace::replace_file(out, &[iso], |staged| {
        // Each track goes into a copy of the disc with the ones before it.
        let part = |k: usize| staged.with_extension(format!("part{k}"));
        let result = tracks.iter().enumerate().try_for_each(|(k, (slot, folder))| {
            let (course, workspace, layout) = track(*slot, folder)?;
            let from = if k == 0 { iso.to_path_buf() } else { part(k - 1) };
            let to = if k + 1 == tracks.len() { staged.to_path_buf() } else { part(k) };
            let _ = std::fs::remove_file(part(k));
            workspace.build_iso_to(&layout, course, &from, &visuals(iso), &to, true).map_err(|e| format!("Slot {slot:02}: {e}"))?;
            if k > 0 {
                let _ = std::fs::remove_file(from);
            }
            Ok(())
        });
        if result.is_err() {
            (0..tracks.len()).for_each(|k| drop(std::fs::remove_file(part(k))));
        }
        result
    })?;
    Ok(format!("Exported {}-course GameCube ISO to {}", tracks.len(), out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mod_that_is_off_is_switched_on_when_it_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let off = dir.path().join(".Cup");
        std::fs::create_dir(&off).unwrap();
        assert_eq!(place_for(dir.path(), "Cup"), dir.path().join("Cup"));
        assert!(off.is_dir(), "somebody else's stays as it is");
        std::fs::write(off.join(MARK), "").unwrap();
        place_for(dir.path(), "Cup");
        assert!(!off.exists() && dir.path().join("Cup").is_dir());
    }

    #[test]
    fn the_source_disc_and_an_older_export_survive() {
        let dir = tempfile::tempdir().unwrap();
        let (disc, old) = (dir.path().join("disc.iso"), dir.path().join("old.iso"));
        std::fs::write(&disc, "retail").unwrap();
        std::fs::write(&old, "export").unwrap();
        let tracks: Assignments = vec![(9, dir.path().join("no such track"))];
        assert!(export_iso(&disc, &tracks, &disc).unwrap_err().contains("choose another name"));
        assert!(export_iso(&old, &tracks, &disc).unwrap_err().starts_with("Slot 09"));
        assert!(export_iso(&old, &Vec::new(), &disc).is_err());
        assert_eq!((std::fs::read(&disc).unwrap(), std::fs::read(&old).unwrap()), (b"retail".to_vec(), b"export".to_vec()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2, "nothing half made is left");
    }

    #[test]
    fn a_mod_folder_has_a_safe_name() {
        assert_eq!(folder_name(" My/../Cup! ").unwrap(), "My_.._Cup_".replace('.', "_"));
        assert!(folder_name("  ").is_err());
        let dir = tempfile::tempdir().unwrap();
        assert!(install_mod(dir.path(), "Cup", &Vec::new(), &[], Path::new("x.iso")).is_err());
    }

    /// Two tracks on one real disc image, over an older export.
    #[test]
    fn two_tracks_share_one_retail_disc() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else {
            assert!(std::env::var_os("GX_REQUIRE_RETAIL").is_none(), "GX_RETAIL_ISO is not set");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let track = dir.path().join("track");
        let starter = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        TrackWorkspace::create(&iso, &track, &starter).unwrap();
        let out = dir.path().join("cup.iso");
        std::fs::write(&out, "an older export").unwrap();
        let said = export_iso(&out, &vec![(5, track.clone()), (9, track.clone())], &iso).unwrap();
        assert!(said.starts_with("Exported 2-course"), "{said}");
        let (new, old) = (gx_formats::disc::Disc::open(&out).unwrap(), gx_formats::disc::Disc::open(&iso).unwrap());
        for (file, changed) in [("stage/COLI_COURSE05.lz", true), ("stage/COLI_COURSE09.lz", true), ("stage/COLI_COURSE07.lz", false)] {
            assert_eq!(new.read(file).unwrap() != old.read(file).unwrap(), changed, "{file}");
        }
        let mut left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["cup.iso", "track"]);
    }
}
