mod common;

use gx_formats::lz;

#[test]
fn every_retail_lz_decompresses_to_its_header_size() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths = common::walk(&files, ".lz");
    assert_eq!(paths.len(), 605, "GFZE01 has 605 .lz files");
    for path in &paths {
        let data = std::fs::read(path).unwrap();
        let out = lz::decompress(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let header = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        assert_eq!(out.len(), header, "{}", path.display());
    }
}

#[test]
fn stage_lz_payloads_survive_our_compressor() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths = common::walk(&files.join("stage"), ".lz");
    assert_eq!(paths.len(), 183);
    let mut exact = 0;
    for path in &paths {
        let original = std::fs::read(path).unwrap();
        let payload = lz::decompress(&original).unwrap();
        let ours = lz::compress(&payload);
        assert_eq!(
            lz::decompress(&ours).unwrap(),
            payload,
            "{}",
            path.display()
        );
        exact += usize::from(ours == original);
    }
    eprintln!(
        "compressor reproduced {exact}/{} retail stage .lz files byte-exact",
        paths.len()
    );
}

#[test]
fn every_retail_coli_reencodes_within_its_original_extent() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("COLI_COURSE")
        })
        .collect();
    assert_eq!(paths.len(), 37);
    for path in &paths {
        let original = std::fs::read(path).unwrap();
        let header_payload = u32::from_le_bytes(original[0..4].try_into().unwrap()) as usize;
        assert_eq!(header_payload + 8, original.len(), "{}", path.display());
        let ours = lz::compress(&lz::decompress(&original).unwrap());
        assert!(
            ours.len() < original.len(),
            "{}: {} >= {}",
            path.display(),
            ours.len(),
            original.len()
        );
        let padded = lz::pad_to_extent(ours, original.len()).unwrap();
        assert_eq!(
            lz::decompress(&padded).unwrap(),
            lz::decompress(&original).unwrap()
        );
    }
}

#[test]
fn every_retail_stage_model_and_texture_reencodes_within_its_extent() {
    let Some(files) = common::retail_files() else {
        return;
    };
    let paths: Vec<_> = common::walk(&files.join("stage"), ".lz")
        .into_iter()
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with("st") && (name.ends_with(".gma.lz") || name.ends_with(".tpl.lz"))
        })
        .collect();
    assert_eq!(paths.len(), 76);
    for path in &paths {
        let original = std::fs::read(path).unwrap();
        let header_payload = u32::from_le_bytes(original[0..4].try_into().unwrap()) as usize;
        assert_eq!(header_payload + 8, original.len(), "{}", path.display());
        let payload = lz::decompress(&original).unwrap();
        let ours = lz::compress(&payload);
        assert!(ours.len() < original.len(), "{}", path.display());
        let padded = lz::pad_to_extent(ours, original.len()).unwrap();
        assert_eq!(
            lz::decompress(&padded).unwrap(),
            payload,
            "{}",
            path.display()
        );
    }
}
