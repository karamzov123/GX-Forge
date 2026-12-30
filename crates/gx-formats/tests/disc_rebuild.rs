//! `disc_rebuild`: a made-up disc changed in every way, and the retail disc.

use gx_formats::disc::Disc;
use gx_formats::disc_rebuild::{DISC_CAPACITY, rebuild};
use gx_formats::disc_writer::{DiscFile, FstWriterOptions, build_synthetic_iso};
use std::fs;
use std::path::{Path, PathBuf};

fn unpack(iso: &Path, folder: &Path) {
    let disc = Disc::open(iso).unwrap();
    for file in disc.files() {
        let to = folder.join(&file.path);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, disc.read_entry(file).unwrap()).unwrap();
    }
}

fn made_up(dir: &Path) -> (PathBuf, PathBuf) {
    let file = |path: &str, fill: u8, size: usize| DiscFile { raw_path: path.as_bytes().to_vec(), bytes: vec![fill; size] };
    let image = build_synthetic_iso(&[file("a.bin", 1, 100), file("sub/b.bin", 2, 5000), file("sub/c.bin", 3, 40), file("sub/deep/d.bin", 4, 7), file("z.bin", 5, 300)], FstWriterOptions::default()).unwrap();
    let (iso, folder) = (dir.join("game.iso"), dir.join("files"));
    fs::write(&iso, image).unwrap();
    unpack(&iso, &folder);
    (iso, folder)
}

fn holds(iso: &Path, folder: &Path) -> Vec<String> {
    let disc = Disc::open(iso).unwrap();
    for file in disc.files() {
        assert_eq!(disc.read_entry(file).unwrap(), fs::read(folder.join(&file.path)).unwrap(), "{}", file.path);
    }
    assert!(disc.len() <= DISC_CAPACITY);
    disc.files().iter().map(|f| f.path.clone()).collect()
}

#[test]
fn a_disc_is_made_again_with_files_changed_grown_added_and_gone() {
    let dir = tempfile::tempdir().unwrap();
    let (iso, folder) = made_up(dir.path());
    let before = fs::read(&iso).unwrap();

    // Untouched: to the last byte.
    let same = dir.path().join("same.iso");
    let done = rebuild(&iso, &folder, &same).unwrap();
    assert_eq!((done.unchanged, fs::read(&same).unwrap() == before), (5, true));
    assert!(rebuild(&iso, &folder, &same).is_err(), "never over a file");

    fs::write(folder.join("a.bin"), [9; 60]).unwrap(); // smaller
    fs::write(folder.join("sub/c.bin"), [8; 9000]).unwrap(); // bigger than any gap
    fs::remove_file(folder.join("sub/deep/d.bin")).unwrap();
    fs::create_dir_all(folder.join("new/er")).unwrap();
    fs::write(folder.join("new/er/e.bin"), [7; 33]).unwrap();
    fs::write(folder.join("sub/empty.bin"), []).unwrap();
    let changed = dir.path().join("changed.iso");
    let done = rebuild(&iso, &folder, &changed).unwrap();
    assert_eq!((done.unchanged, done.in_place, done.moved), (2, vec!["a.bin".into()], vec!["sub/c.bin".into()]));
    assert_eq!((done.added, done.removed), (vec!["new/er/e.bin".into(), "sub/empty.bin".into()], vec!["sub/deep/d.bin".into()]));
    // Those that were there keep their order.
    assert_eq!(holds(&changed, &folder), ["a.bin", "sub/b.bin", "sub/c.bin", "sub/empty.bin", "z.bin", "new/er/e.bin"]);
    assert_eq!(fs::read(&iso).unwrap(), before, "the source is only read");

    // And from the rebuilt one back again.
    let again = dir.path().join("again.iso");
    fs::write(folder.join("z.bin"), [6; 70000]).unwrap();
    rebuild(&changed, &folder, &again).unwrap();
    assert_eq!(holds(&again, &folder).len(), 6);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 5, "nothing is left behind");
}

#[test]
fn what_cannot_be_on_a_disc_is_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (iso, folder) = made_up(dir.path());
    let to = dir.path().join("out.iso");
    let refused = |what: &str| {
        let error = rebuild(&iso, &folder, &to).unwrap_err().to_string();
        assert!(error.contains(what), "{error}");
        assert!(!to.exists());
    };
    for (name, what) in [(".DS_Store", "hidden"), ("A.BIN", "capitals"), ("ü.bin", "plain letters")] {
        // Where capitals make no other name (Windows), the two cannot both be there.
        if folder.join(name).exists() {
            continue;
        }
        fs::write(folder.join(name), b"x").unwrap();
        refused(what);
        fs::remove_file(folder.join(name)).unwrap();
    }
    // Bigger than what a disc has left (a file with a hole in it: no space used).
    fs::File::create(folder.join("huge.bin")).unwrap().set_len(DISC_CAPACITY - 0x1000).unwrap();
    refused("full");
}

/// Something in a gap that belongs to no file stays, and nothing goes over it.
#[test]
fn bytes_nobody_knows_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (iso, folder) = made_up(dir.path());
    let mut image = fs::read(&iso).unwrap();
    let end = image.len();
    image[end - 1] = 0xee;
    fs::write(&iso, &image).unwrap();
    fs::write(folder.join("z.bin"), [6; 400]).unwrap();
    let to = dir.path().join("out.iso");
    rebuild(&iso, &folder, &to).unwrap();
    assert_eq!(fs::read(&to).unwrap()[end - 1], 0xee);
    holds(&to, &folder);
}

#[test]
fn the_retail_disc_is_made_again() {
    let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").as_deref(), Ok("1"), "GX_RETAIL_ISO is required");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("files");
    unpack(&iso, &folder);
    let to = dir.path().join("out.iso");
    let done = rebuild(&iso, &folder, &to).unwrap();
    assert_eq!(done.unchanged, Disc::open(&iso).unwrap().files().len());
    assert_eq!(gx_formats::disc_writer::verify_untouched_bytes(&iso, &to, &[]).unwrap(), 0);
    fs::remove_file(&to).unwrap();
    // One stage grows by a megabyte, one file goes, two hundred come.
    let stage = folder.join("stage/st01.gma.lz");
    let mut bytes = fs::read(&stage).unwrap();
    bytes.resize(bytes.len() + (1 << 20), 0);
    fs::write(&stage, bytes).unwrap();
    fs::remove_file(folder.join("stage/st50.gma.lz")).unwrap();
    for k in 0..200 {
        fs::write(folder.join(format!("stage/new_{k}.bin")), vec![k as u8 + 1; 1000 + k]).unwrap();
    }
    let done = rebuild(&iso, &folder, &to).unwrap();
    assert_eq!((done.moved.len(), done.removed.len(), done.added.len()), (1, 1, 200));
    assert!(done.free > 20 << 20);
    holds(&to, &folder);
}
