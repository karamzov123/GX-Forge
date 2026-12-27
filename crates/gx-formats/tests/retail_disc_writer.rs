use gx_formats::{
    disc::Disc,
    disc_layout::{DiscLayout, SystemRegionKind},
    disc_writer::{DiscFile, verify_untouched_bytes, write_same_size_replacements},
};
use std::path::PathBuf;

fn retail_iso() -> Option<PathBuf> {
    let path = std::env::var_os("GX_RETAIL_ISO");
    if path.is_none() && std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
        panic!("GX_RETAIL_ISO is required");
    }
    path.map(PathBuf::from)
}

#[test]
fn retail_layout_separates_system_area_from_every_file() {
    let Some(source_path) = retail_iso() else {
        return;
    };
    let source = Disc::open(&source_path).unwrap();
    let layout = DiscLayout::from_disc(&source).unwrap();
    let kinds: Vec<_> = layout.system.iter().map(|region| region.kind).collect();
    use SystemRegionKind::*;
    assert_eq!(kinds, [BootHeader, Bi2, Apploader, Dol, Fst]);
    let non_empty = source.files().iter().filter(|entry| entry.size > 0).count();
    assert_eq!(layout.files.len(), non_empty);
    for entry in source.files().iter().filter(|entry| entry.size > 0) {
        layout.check_patchable(entry).unwrap();
    }
}

#[test]
fn retail_same_size_replacement_preserves_source_and_reopens_output() {
    let Some(source_path) = retail_iso() else {
        return;
    };
    let source = Disc::open(&source_path).unwrap();
    let raw_path = b"stage/COLI_COURSE01.lz";
    let entry = source.find_raw(raw_path).unwrap().clone();
    let original = source.read_entry(&entry).unwrap();
    let mut replacement = original.clone();
    let last = replacement.len() - 1;
    replacement[last] ^= 0xff;
    let temp = tempfile::tempdir().unwrap();
    let destination = temp.path().join("patched.iso");

    write_same_size_replacements(
        &source_path,
        &[DiscFile {
            raw_path: raw_path.to_vec(),
            bytes: replacement.clone(),
        }],
        &destination,
    )
    .unwrap();

    let output = Disc::open(&destination).unwrap();
    assert_eq!(output.read_raw(raw_path).unwrap(), replacement);
    assert_eq!(source.read_raw(raw_path).unwrap(), original);
    assert_eq!(output.files(), source.files());
    assert_eq!(
        DiscLayout::from_disc(&output).unwrap(),
        DiscLayout::from_disc(&source).unwrap()
    );
    let range = u64::from(entry.offset)..u64::from(entry.offset) + u64::from(entry.size);
    assert_eq!(
        verify_untouched_bytes(&source_path, &destination, &[range]).unwrap(),
        1
    );
}
