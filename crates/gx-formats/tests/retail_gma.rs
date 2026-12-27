mod common;

use gx_formats::{gma, lz};
use std::fs;
use std::path::{Path, PathBuf};

fn stage_files(root: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return paths;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path.file_name().is_some_and(|name| {
                name.to_string_lossy().starts_with("st")
                    && name.to_string_lossy().ends_with(".gma.lz")
            })
        {
            paths.push(path);
        }
    }
    paths.sort();
    paths
}

#[test]
fn every_retail_stage_gma_has_a_lossless_validated_shell() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let paths = stage_files(&PathBuf::from(root).join("stage"));
    assert_eq!(paths.len(), 38);
    for path in paths {
        let compressed = fs::read(&path).unwrap();
        let bytes = lz::decompress(&compressed).unwrap();
        let file =
            gma::File::parse(&bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!(file.to_bytes(), bytes, "{}", path.display());
        assert_eq!(file.header_size() as usize % 32, 0, "{}", path.display());
        assert!(
            file.records().iter().any(|record| !record.is_sentinel())
                || path.file_name().is_some_and(|name| name == "st49.gma.lz")
        );
    }
}

#[test]
fn every_retail_stage_gma_model_is_a_valid_gcmf_container() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let paths = stage_files(&PathBuf::from(root).join("stage"));
    assert_eq!(paths.len(), 38);
    let mut total_models = 0;
    for path in paths {
        let compressed = fs::read(&path).unwrap();
        let bytes = lz::decompress(&compressed).unwrap();
        let file = gma::File::parse(&bytes).unwrap();
        for (i, slice) in file.model_slices().iter().enumerate() {
            let model = gx_formats::gcmf::GcmfModel::parse(slice).unwrap_or_else(|error| {
                panic!("{}: model {i}: {error}", path.display())
            });
            assert!(model.bounding_sphere.radius >= 0.0);
            total_models += 1;
        }
    }
    assert_eq!(total_models, 1729);
}


/// The corrected GCMF layout (texture configs, then 0x60-byte submesh headers
/// each followed by their display lists) accounts for every retail model:
/// the last submesh ends where the model's span ends, up to zero padding.
/// Models with a matrix table (header `+0x1e` non-zero) are skipped.
#[test]
fn every_retail_gcmf_submesh_chain_ends_at_its_model_span() {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let (mut checked, mut skipped) = (0, 0);
    for path in stage_files(&PathBuf::from(root).join("stage")) {
        let bytes = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        let models = gma::named_models(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let shell: Vec<usize> = gma::File::parse(&bytes).unwrap().model_offsets();
        for (name, start, end) in models {
            assert!(shell.contains(&start), "{}: {name}", path.display());
            let model = &bytes[start..end];
            if model[0x1e] != 0 {
                skipped += 1;
                continue;
            }
            let ranges = gx_formats::gcmf::submesh_ranges(model)
                .unwrap_or_else(|e| panic!("{}: {name}: {e}", path.display()));
            let header = u32::from_be_bytes(model[0x20..0x24].try_into().unwrap()) as usize;
            let last = ranges.last().map_or(header, |range| range.end);
            assert!(model[last..].iter().all(|&byte| byte == 0), "{}: {name} ends at {last:#x} of {:#x}", path.display(), model.len());
            checked += 1;
        }
    }
    eprintln!("checked {checked} GCMF models, skipped {skipped} with matrix tables");
    assert!(checked > 1000, "{checked}");
}

#[test]
fn every_direct_retail_model_walks_and_maps_its_vertices_in_place() {
    use gx_formats::gcmf;
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") {
            panic!("GX_RETAIL_FILES is required");
        }
        return;
    };
    let (mut walked, mut refused, mut vertices) = (0usize, Vec::new(), 0usize);
    for path in stage_files(&PathBuf::from(root).join("stage")) {
        let bytes = lz::decompress(&fs::read(&path).unwrap()).unwrap();
        for (name, start, end) in gma::named_models(&bytes).unwrap() {
            let model = &bytes[start..end];
            if model.get(0..4) != Some(b"GCMF") {
                continue;
            }
            // (`vertex_positions` also reads packed models, which are not rewritten in place.)
            let positions = match gcmf::map_vertices(model, |p, _| p) {
                Ok(_) => gcmf::vertex_positions(model).unwrap(),
                Err(_) => {
                    refused.push((name, u32::from_be_bytes(model[4..8].try_into().unwrap())));
                    continue;
                }
            };
            walked += 1;
            vertices += positions.len();
            assert_eq!(gcmf::map_vertices(model, |p, _| p).unwrap(), None, "{name}: identity must not change bytes");
            let Some(moved) = gcmf::map_vertices(model, |p, _| [p[0] + 1.0, p[1] - 2.0, p[2] + 3.0]).unwrap() else {
                assert!(positions.is_empty(), "{name}");
                continue;
            };
            assert_eq!(moved.len(), model.len(), "{name}");
            let after = gcmf::vertex_positions(&moved).unwrap();
            for (a, b) in positions.iter().zip(&after) {
                assert_eq!(*b, [a[0] + 1.0, a[1] - 2.0, a[2] + 3.0], "{name}");
            }
            // Only positions, bounds and origins may differ.
            assert_eq!(moved[..8], model[..8], "{name}");
            assert_eq!(moved[0x18..0x40], model[0x18..0x40], "{name}");
        }
    }
    // Retail models not in the direct f32 form: flags 1 (3 models) and 8 (1).
    assert!(refused.iter().all(|(_, flags)| *flags == 1 || *flags == 8), "{refused:?}");
    assert_eq!(refused.len(), 4, "{refused:?}");
    assert!(walked > 1700 && vertices > 100_000, "{walked} models, {vertices} vertices");
}

/// Every direct-vertex retail stage model survives [`gcmf::append_model`]:
/// appended to an empty copy of its own header it comes back byte for byte
/// (but the recomputed bounding sphere), and appended to another model it
/// keeps its geometry, textures and submesh order after the carrier's.
#[test]
fn every_retail_model_appends_to_a_carrier_unchanged() {
    use gx_formats::gcmf;
    let Some(files) = common::retail_files() else { return };
    let (mut checked, mut pairs) = (0, 0);
    for path in common::walk(&files.join("stage"), ".gma.lz") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("st") {
            continue;
        }
        let gma = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let models: Vec<&[u8]> = gx_formats::gma::named_models(&gma).unwrap().into_iter().map(|(_, s, e)| &gma[s..e]).collect();
        let mut previous: Option<&[u8]> = None;
        for model in models {
            if gcmf::map_vertices(model, |p, _| p).is_err() || gcmf::vertex_positions(model).unwrap().is_empty() {
                continue;
            }
            let alone = gcmf::append_model(&gcmf::empty_model(model).unwrap(), model).unwrap();
            assert_eq!(alone.len(), model.len(), "{name}");
            assert_eq!((&alone[..8], &alone[0x18..]), (&model[..8], &model[0x18..]), "{name}");
            checked += 1;
            if let Some(carrier) = previous {
                let both = gcmf::append_model(carrier, model).unwrap();
                let (a, b) = (gcmf::vertex_positions(carrier).unwrap(), gcmf::vertex_positions(model).unwrap());
                let mut all = gcmf::vertex_positions(&both).unwrap();
                all.sort_by(|x, y| x.partial_cmp(y).unwrap());
                let mut expected: Vec<_> = a.into_iter().chain(b).collect();
                expected.sort_by(|x, y| x.partial_cmp(y).unwrap());
                assert_eq!(all, expected, "{name}");
                let textures = gcmf::config_textures(&both).unwrap();
                let wanted: Vec<u16> = gcmf::config_textures(carrier).unwrap().into_iter().chain(gcmf::config_textures(model).unwrap()).collect();
                assert_eq!(textures, wanted, "{name}");
                pairs += 1;
            }
            previous = Some(model);
        }
    }
    assert!(checked > 1600 && pairs > 1500, "{checked} {pairs}");
}

/// Previews: every direct-vertex retail model yields triangles made of its
/// own vertices, and every texture its submeshes sample has an average
/// colour.
#[test]
fn every_retail_model_has_preview_triangles_and_colours() {
    use gx_formats::{gcmf, stage_tpl};
    let Some(files) = common::retail_files() else { return };
    let (mut models, mut colours) = (0, 0);
    for path in common::walk(&files.join("stage"), ".gma.lz") {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let Some(id) = name.strip_prefix("st").and_then(|s| s.strip_suffix(".gma.lz")) else { continue };
        let gma = lz::decompress(&std::fs::read(&path).unwrap()).unwrap();
        let tpl = lz::decompress(&std::fs::read(files.join(format!("stage/st{id}.tpl.lz"))).unwrap()).unwrap();
        let tpl = stage_tpl::File::parse(&tpl).unwrap();
        for (model_name, start, end) in gx_formats::gma::named_models(&gma).unwrap() {
            let model = &gma[start..end];
            let Ok(points) = gcmf::vertex_positions(model) else { continue };
            if points.is_empty() {
                continue;
            }
            let triangles = gcmf::triangles(model).unwrap();
            assert!(!triangles.is_empty(), "{name} {model_name}");
            assert!(triangles.iter().all(|(_, t)| t.iter().all(|v| points.contains(v))), "{name} {model_name}");
            for texture in gcmf::submesh_base_textures(model).unwrap().into_iter().flatten() {
                assert!(stage_tpl::average_color(&tpl, usize::from(texture)).is_some(), "{name} {model_name} texture {texture}");
                colours += 1;
            }
            models += 1;
        }
    }
    assert!(models > 1600 && colours > 5000, "{models} {colours}");
}
