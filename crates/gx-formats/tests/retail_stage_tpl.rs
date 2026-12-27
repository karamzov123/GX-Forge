use gx_formats::{lz, stage_tpl};
use std::fs;
use std::path::{Path, PathBuf};

fn stage_tpl_files(root: &Path) -> Vec<PathBuf> {
    let mut paths = fs::read_dir(root)
        .expect("retail stage directory")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.to_string_lossy();
                name.starts_with("st") && name.ends_with(".tpl.lz")
            })
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

#[test]
fn every_retail_stage_tpl_has_a_lossless_validated_shell() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let paths = stage_tpl_files(&PathBuf::from(root).join("stage"));
    assert_eq!(paths.len(), 38);
    for path in paths {
        let compressed = fs::read(&path).unwrap();
        let bytes = lz::decompress(&compressed).unwrap();
        let file = stage_tpl::File::parse(&bytes)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(!file.descriptors().is_empty(), "{}", path.display());
        assert!(
            matches!(file.metadata().len(), 12 | 28),
            "{}",
            path.display()
        );
        assert_eq!(file.to_bytes(), bytes, "{}", path.display());
    }
}

/// Every texture of a retail stage TPL in the formats models use (I4, I8,
/// RGB565, RGB5A3, CMPR) holds its mip chain: the data up to the next
/// texture is the chain plus less than one 32-byte block of padding, or,
/// for a few narrow textures, whole blocks of a shorter chain. So
/// [`stage_tpl::import_textures`] copies the data up to the chain's end.
#[test]
fn every_retail_texture_holds_its_mip_chain() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let (mut checked, mut short) = (0, 0);
    for path in stage_tpl_files(&PathBuf::from(root).join("stage")) {
        let bytes = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        let file = stage_tpl::File::parse(&bytes).unwrap();
        for (index, d) in file.descriptors().iter().enumerate() {
            let Some(len) = stage_tpl::chain_len(d.format, d.width, d.height, d.auxiliary) else {
                continue;
            };
            let Some(data) = file.descriptor_data(index) else { continue };
            let last = index + 1 == file.descriptors().len();
            if data.len() < len {
                // Narrow textures store fewer levels than `auxiliary`
                // says (a 16x128 CMPR with 5 stores 3): whole blocks.
                assert!(data.len() % 32 == 0 && data.len() >= 32, "{} texture {index}", path.display());
                short += 1;
            } else {
                assert!(data.len() < len + 32 || last, "{} texture {index}: chain {len}, data {}", path.display(), data.len());
            }
            checked += 1;
        }
    }
    eprintln!("{checked} textures, {short} store fewer levels than their descriptor says");
    assert!(checked > 2000, "{checked}");
}

#[test]
fn every_retail_stage_texture_decodes_for_display() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let mut count = 0;
    for path in stage_tpl_files(&PathBuf::from(root).join("stage")) {
        let bytes = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        let file = stage_tpl::File::parse(&bytes).unwrap();
        for (index, d) in file.descriptors().iter().enumerate() {
            if ![0, 1, 4, 5, stage_tpl::CMPR].contains(&d.format) || d.width == 0 || file.descriptor_data(index).is_none_or(|b| b.is_empty()) {
                continue;
            }
            let image = stage_tpl::decode_rgba(&file, index).unwrap_or_else(|| panic!("{} #{index} format {}", path.display(), d.format));
            assert_eq!(image.rgba.len(), usize::from(d.width) * usize::from(d.height) * 4, "{} #{index}", path.display());
            if d.format == stage_tpl::CMPR {
                let n = stage_tpl::chain_len(d.format, d.width, d.height, 1).unwrap();
                let cmpr = gx_formats::tpl::decode_cmpr(d.width, d.height, &file.descriptor_data(index).unwrap()[..n]).unwrap();
                assert_eq!(image.rgba, cmpr, "{} #{index}", path.display());
            }
            count += 1;
        }
    }
    println!("{count} retail stage textures decode");
    assert!(count > 2000, "{count}");
}
