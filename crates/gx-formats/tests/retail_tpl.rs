use gx_formats::{gx_tpl, lz};
use std::fs;
use std::path::{Path, PathBuf};

fn walk(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() { walk(&path, out); } else if path.extension().is_some_and(|ext| ext == "lz") { out.push(path); }
    }
}

#[test]
fn every_retail_selst_tpl_uses_gx_descriptor_format_and_round_trips() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let mut paths = Vec::new();
    walk(&PathBuf::from(root).join("stage"), &mut paths);
    paths.retain(|path| {
        path.file_name().is_some_and(|name| {
            let name = name.to_string_lossy();
            name.starts_with("selst") && name.ends_with(".tpl.lz")
        })
    });
    paths.sort();
    assert_eq!(paths.len(), 35);
    for path in paths {
        let compressed = fs::read(&path).unwrap();
        let bytes = lz::decompress(&compressed).unwrap();
        let file = gx_tpl::File::parse(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert!(!file.descriptors().is_empty(), "{}", path.display());
        assert_eq!(file.to_bytes(), bytes, "{}", path.display());
    }
}
