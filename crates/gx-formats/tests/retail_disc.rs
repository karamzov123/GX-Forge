mod common;

use gx_formats::disc::Disc;

#[test]
fn iso_files_match_the_extracted_tree() {
    let (Some(iso), Some(files)) = (common::retail_iso(), common::retail_files()) else { return };
    let disc = Disc::open(&iso).unwrap();
    let stage = disc.files().iter().filter(|f| f.path.starts_with("stage/")).count();
    assert_eq!(stage, 183);
    for path in ["stage/COLI_COURSE01.lz", "stage/st01.gma.lz", "enemy_line/line__.bin"] {
        assert_eq!(disc.read(path).unwrap(), std::fs::read(files.join(path)).unwrap(), "{path}");
    }
    assert!(disc.read("stage/does_not_exist.lz").is_err());
}
