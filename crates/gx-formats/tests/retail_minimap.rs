mod common;

use gx_formats::line::{self, Region};
use gx_formats::{lz, minimap};

#[test]
fn course01_minimap_camera_and_texture_chains_match_retail() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let rel = line::decode_main_rel(&std::fs::read(files.join("enemy_line/line__.bin")).unwrap(), Region::Int).unwrap();
    let camera = minimap::camera(&rel, 1).unwrap();
    assert_eq!(camera.fov_degrees, 30.0);
    assert!((camera.eye[0] + 1453.1).abs() < 0.1 && (camera.target[2] - 813.575).abs() < 0.01, "{camera:?}");
    // Ids >= 0x2e fall back to course 0.
    assert_eq!(minimap::camera(&rel, 0x30).unwrap(), minimap::camera(&rel, 0).unwrap());

    let tpl = lz::decompress(&std::fs::read(files.join("stage/st01.tpl.lz")).unwrap()).unwrap();
    let (grey, colour) = (minimap::texture_slot(&tpl, 38).unwrap(), minimap::texture_slot(&tpl, 39).unwrap());
    assert_eq!((grey.format, grey.width, grey.height, grey.levels), (0, 128, 128, 8));
    assert_eq!((colour.format, colour.width, colour.height, colour.levels), (14, 128, 128, 8));
    // Each chain fills exactly the gap to the next texture.
    let i4 = minimap::i4_chain(128, 128, &vec![0u8; 128 * 128], 8).unwrap();
    assert_eq!(grey.offset + i4.len(), colour.offset);
    let cmpr = minimap::cmpr_chain(128, 128, &vec![0u8; 128 * 128 * 4], 8).unwrap();
    assert_eq!(cmpr.len(), 0x2b00);
    // Retail level 0 of texture 38 re-encodes identically.
    let level0 = &tpl[grey.offset..grey.offset + 8192];
    let intensity = minimap::decode_i4(128, 128, level0).unwrap();
    assert_eq!(minimap::encode_i4(128, 128, &intensity).unwrap(), level0);

    // CMPR in GameCube order: the retail map decodes to a white road with a
    // yellow start marker, and re-encoding it stays close.
    let rgba = gx_formats::tpl::decode_cmpr(128, 128, &tpl[colour.offset..colour.offset + 8192]).unwrap();
    let count = |f: &dyn Fn(&[u8]) -> bool| rgba.chunks(4).filter(|p| f(p)).count();
    let white = count(&|p| p[0] > 240 && p[1] > 240 && p[2] > 240);
    let yellow = count(&|p| p[0] > 200 && p[1] > 200 && p[2] < 100);
    assert!((2000..3500).contains(&white) && yellow > 10, "white {white}, yellow {yellow}");
    let again = gx_formats::tpl::decode_cmpr(128, 128, &gx_formats::tpl::encode_cmpr(128, 128, &rgba).unwrap()).unwrap();
    let error: u64 = rgba.iter().zip(&again).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
    assert!(error / (rgba.len() as u64) < 6, "mean error {}", error / rgba.len() as u64);
}
