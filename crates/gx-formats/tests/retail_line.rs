mod common;

use gx_formats::line::{self, Region};

const MAIN_REL_SHA1: &str = "df989873851d161218ae283f71ed89ce0a979955";

#[test]
fn retail_line_bin_decodes_to_the_known_main_rel() {
    let Some(files) = common::retail_files() else { return };
    let line_bin = std::fs::read(files.join("enemy_line/line__.bin")).unwrap();
    let rel = line::decode_main_rel(&line_bin, Region::Int).unwrap();
    assert_eq!(rel.len(), 2_221_812);
    assert_eq!(sha1_smol::Sha1::from(&rel).digest().to_string(), MAIN_REL_SHA1);

    let reencoded = line::encode_main_rel(&rel, Region::Int);
    assert_eq!(line::decode_main_rel(&reencoded, Region::Int).unwrap(), rel);
}
