//! Milestone 5 custom assets: PNG road/barrier textures and `.glb` scenery
//! through the whole build, verified by decoding the written stage GMA and
//! TPL back. Retail bytes come from `GX_RETAIL_ISO`; nothing here was raced.

use gx_formats::{gcmf, glb, gma, lz, stage_tpl, texture, tpl};
use gx_project::{CustomAssets, ProjectFolder, SceneryModel, TrackVisuals};
use gx_track::generate::LoopParams;
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn retail_iso() -> Option<PathBuf> {
    match (std::env::var_os("GX_RETAIL_FILES"), std::env::var_os("GX_RETAIL_ISO")) {
        (Some(_), Some(iso)) => Some(PathBuf::from(iso)),
        _ if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") => panic!("GX_RETAIL_FILES and GX_RETAIL_ISO are required"),
        _ => None,
    }
}

fn png_bytes(width: u32, height: u32, rgb: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let mut data = Vec::new();
    for y in 0..height {
        for x in 0..width {
            data.extend(rgb(x, y));
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&data).unwrap();
    out
}

/// A road-like picture: grey asphalt with a red centre stripe and a gradient.
fn road_png(width: u32, height: u32) -> Vec<u8> {
    png_bytes(width, height, |x, y| {
        let centre = (x as i32 - width as i32 / 2).unsigned_abs() < width / 16;
        if centre { [200, 30, 30] } else { [(70 + 60 * y / height) as u8, (75 + 50 * x / width) as u8, 90] }
    })
}

fn pad(mut v: Vec<u8>, byte: u8) -> Vec<u8> {
    while !v.len().is_multiple_of(4) {
        v.push(byte);
    }
    v
}

/// A `.glb` from a triangle list with one flat normal per vertex and a PNG.
fn glb_from(triangles: &[[[f32; 3]; 3]], png: &[u8]) -> Vec<u8> {
    let mut bin = Vec::new();
    let (mut p, mut n, mut uv) = (Vec::new(), Vec::new(), Vec::new());
    for tri in triangles {
        let (a, b, c) = (tri[0], tri[1], tri[2]);
        let (e1, e2) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let g = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let len = g.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        for (k, v) in tri.iter().enumerate() {
            p.extend(v.iter().flat_map(|f| f.to_le_bytes()));
            n.extend(g.iter().flat_map(|f| (f / len).to_le_bytes()));
            uv.extend([(k as f32) * 0.5, (k % 2) as f32].iter().flat_map(|f| f.to_le_bytes()));
        }
    }
    let (n_at, uv_at, png_at) = (p.len(), p.len() + n.len(), p.len() + n.len() + uv.len());
    bin.extend(&p);
    bin.extend(&n);
    bin.extend(&uv);
    bin.extend(png);
    let count = triangles.len() * 3;
    let doc = serde_json::json!({
        "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "material": 0}]}],
        "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}],
        "textures": [{"source": 0}], "images": [{"bufferView": 3, "mimeType": "image/png"}],
        "buffers": [{"byteLength": bin.len()}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": n_at},
            {"buffer": 0, "byteOffset": n_at, "byteLength": uv_at - n_at},
            {"buffer": 0, "byteOffset": uv_at, "byteLength": png_at - uv_at},
            {"buffer": 0, "byteOffset": png_at, "byteLength": png.len()},
        ],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": count, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5126, "count": count, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5126, "count": count, "type": "VEC2"},
        ],
    });
    let json = pad(serde_json::to_vec(&doc).unwrap(), b' ');
    let bin = pad(bin, 0);
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(0x4E4F_534Au32.to_le_bytes());
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(0x004E_4942u32.to_le_bytes());
    out.extend(bin);
    out
}

/// A 2 x 2 x 2 box's upward-facing roof and four walls as triangles.
fn box_triangles() -> Vec<[[f32; 3]; 3]> {
    let (lo, hi) = (-1.0f32, 1.0f32);
    let corner = |x: bool, y: bool, z: bool| [if x { hi } else { lo }, if y { hi } else { lo }, if z { hi } else { lo }];
    let mut t = Vec::new();
    // Roof (+y), counter-clockwise seen from above.
    t.push([corner(false, true, false), corner(false, true, true), corner(true, true, true)]);
    t.push([corner(false, true, false), corner(true, true, true), corner(true, true, false)]);
    // Walls: quad (a, b, c, d) outward.
    for (a, b, c, d) in [
        (corner(false, false, true), corner(true, false, true), corner(true, true, true), corner(false, true, true)),
        (corner(true, false, false), corner(false, false, false), corner(false, true, false), corner(true, true, false)),
        (corner(true, false, true), corner(true, false, false), corner(true, true, false), corner(true, true, true)),
        (corner(false, false, false), corner(false, false, true), corner(false, true, true), corner(false, true, false)),
    ] {
        t.push([a, b, c]);
        t.push([a, c, d]);
    }
    t
}

fn stage(project: &ProjectFolder, ext: &str) -> Vec<u8> {
    let name = format!("stage/st{:02}.{ext}.lz", project.target_slot.get());
    lz::decompress(&project.assets.iter().find(|a| a.name == name).expect("stage asset").bytes).unwrap()
}

fn model(gma_bytes: &[u8], name: &str) -> Vec<u8> {
    let (_, start, end) = gma::named_models(gma_bytes).unwrap().into_iter().find(|m| m.0 == name).unwrap_or_else(|| panic!("no model {name}"));
    gma_bytes[start..end].to_vec()
}

fn scenery(name: &str, position: [f32; 3], yaw: f32, scale: f32, glb: Vec<u8>) -> SceneryModel {
    SceneryModel { name: name.into(), glb, position, yaw_degrees: yaw, scale }
}

fn fresh(iso: &std::path::Path, dir: &std::path::Path, name: &str) -> ProjectFolder {
    let path = dir.join(name);
    ProjectFolder::import_iso(iso, &path, 1).unwrap();
    ProjectFolder::load(&path).unwrap()
}

#[test]
fn road_barrier_textures_and_scenery_land_in_the_stage_files() -> TestResult {
    let Some(iso) = retail_iso() else { return Ok(()) };
    let temp = tempfile::tempdir()?;
    let mut project = fresh(&iso, temp.path(), "custom");
    let original_textures = stage_tpl::File::parse(&stage(&project, "tpl"))?.descriptors().len();
    let original_gma = stage(&project, "gma");
    let road = road_png(100, 60); // not a power of two: fits to 128 x 64
    let barrier = png_bytes(64, 64, |x, y| [(x * 4) as u8, (y * 4) as u8, 200]);
    let scenery_png = png_bytes(16, 16, |x, y| [(x * 16) as u8, 90, (y * 16) as u8]);
    let box_glb = glb_from(&box_triangles(), &scenery_png);
    let custom = CustomAssets {
        road_texture: Some(gx_project::TextureSource::Png(road.clone())),
        road_tile: Some([48.0, 96.0]),
        barrier_texture: Some(gx_project::TextureSource::Png(barrier.clone())),
        barrier_tile: Some(32.0),
        scenery: vec![
            scenery("box.glb", [150.0, 4.0, -300.0], 90.0, 5.0, box_glb.clone()),
            scenery("box.glb", [-150.0, 4.0, -300.0], 0.0, 2.0, box_glb.clone()),
        ],
        retail_scenery: Vec::new(),
        paint: Vec::new(),
        route_paint: Vec::new(),
        looks: Vec::new(),
        ground_looks: Vec::new(),
        designs: Vec::new(),
        design_uses: Vec::new(),
        design_textures: Vec::new(),
    };
    let visuals = TrackVisuals { custom: custom.clone(), ..TrackVisuals::course01_default() };
    let track = LoopParams::default().stadium()?;
    let report = project.build_generated_track(&track, &Default::default(), &visuals, None)?;
    let summary = report.custom.expect("a custom report");
    assert_eq!(summary.scenery_models, 2);
    assert_eq!(summary.scenery_triangles, 20);

    // Sources are kept as opaque assets, byte for byte.
    let asset = |name: &str| project.assets.iter().find(|a| a.name == name).map(|a| a.bytes.clone());
    assert_eq!(asset("custom/road_texture.png"), Some(road.clone()));
    assert_eq!(asset("custom/barrier_texture.png"), Some(barrier.clone()));
    assert_eq!(asset("custom/scenery/01-box.glb"), Some(box_glb.clone()));
    assert_eq!(asset("custom/scenery/02-box.glb"), Some(box_glb.clone()));

    let tpl_bytes = stage(&project, "tpl");
    let tpl_file = stage_tpl::File::parse(&tpl_bytes)?;
    let gma_bytes = stage(&project, "gma");
    // Everything before the imports keeps its number and data, or is empty when no model draws it.
    let original_tpl = lz::decompress(&fresh(&iso, temp.path(), "plain").assets.iter().find(|a| a.name == "stage/st01.tpl.lz").unwrap().bytes)?;
    let original_file = stage_tpl::File::parse(&original_tpl)?;
    assert!(tpl_file.descriptors().len() > original_textures);
    let mut pruned = 0;
    for i in 0..original_textures {
        let d = &original_file.descriptors()[i];
        if d.data_offset != 0 && tpl_file.descriptor_data(i).is_none() {
            pruned += 1;
            continue;
        }
        assert_eq!((d.format, d.width, d.height, d.auxiliary), (tpl_file.descriptors()[i].format, tpl_file.descriptors()[i].width, tpl_file.descriptors()[i].height, tpl_file.descriptors()[i].auxiliary));
        assert_eq!(original_file.descriptor_data(i).map(|d| d.len()), tpl_file.descriptor_data(i).map(|d| d.len()), "texture {i}");
    }
    assert!(pruned < original_textures, "{pruned} of {original_textures}");

    // Road: the submesh's base-colour texture resolves to the imported image.
    let fitted_road = texture::fit_power_of_two(&texture::decode_png(&road)?, 256)?;
    assert_eq!((fitted_road.width, fitted_road.height), (128, 64));
    let road_model = model(&gma_bytes, "C01_ROAD01");
    let submeshes = gcmf::submesh_ranges(&road_model)?.len();
    assert!(submeshes >= 1);
    let road_index = usize::from(gcmf::SourceMaterial::from_model(&road_model, 0)?.textures()[0]);
    assert!(road_index >= original_textures, "the road samples an imported texture, not a retail one");
    let d = &tpl_file.descriptors()[road_index];
    assert_eq!((d.format, d.width, d.height), (stage_tpl::CMPR, 128, 64));
    assert_eq!(d.auxiliary, texture::full_levels(128, 64));
    let chain = texture::encode_chain(&fitted_road)?;
    assert_eq!(&tpl_file.descriptor_data(road_index).unwrap()[..chain.data.len()], &chain.data[..], "stored bytes are the encoded, fitted PNG");
    let decoded = texture::RgbaImage { width: 128, height: 64, rgba: tpl::decode_cmpr(128, 64, tpl_file.descriptor_data(road_index).unwrap())? };
    let psnr = texture::psnr(&fitted_road, &decoded)?;
    assert!(psnr >= 30.0, "road PSNR {psnr:.1} dB");
    // The other material bytes are the template's (retail C01_ROAD01 submesh 1's form).
    let template_road = model(&original_gma, "C01_ROAD01");
    let template_material = gcmf::SourceMaterial::from_model(&template_road, 1)?;
    let ours = gcmf::SourceMaterial::from_model(&road_model, 0)?;
    assert_eq!(ours.header[0x1c..0x20], template_material.header[0x1c..0x20], "vertex form");
    assert_eq!(ours.configs.len(), template_material.configs.len());
    for (a, b) in ours.configs.iter().zip(&template_material.configs) {
        assert_eq!(a[..4], b[..4], "wrap flags kept");
        assert_eq!(a[6..0x0e], b[6..0x0e]);
    }
    // Tiling: u across the road follows road_tile (48 units per repeat).
    let strips = gcmf::decode_strips(&road_model, 0)?;
    let first = &strips[0];
    let across_u = (first[0][6] - first[1][6]).abs();
    let width = 2.0 * track.road_samples()[0].half_width;
    assert!((across_u - width / 48.0).abs() < 1e-3, "u spans {across_u}, expected {}", width / 48.0);

    // Barrier: base layer retextured, the rest of the material as the template.
    let barrier_model = model(&gma_bytes, "C01_GUARDRAIL01");
    let barrier_index = usize::from(gcmf::SourceMaterial::from_model(&barrier_model, 0)?.textures()[0]);
    let d = &tpl_file.descriptors()[barrier_index];
    assert_eq!((d.format, d.width, d.height), (stage_tpl::CMPR, 64, 64));
    let barrier_chain = texture::encode_chain(&texture::decode_png(&barrier)?)?;
    assert_eq!(&tpl_file.descriptor_data(barrier_index).unwrap()[..barrier_chain.data.len()], &barrier_chain.data[..]);
    assert_ne!(barrier_index, road_index);

    // Scenery: appended submeshes of the surface carrier, textured with the
    // imported PNG, geometry equal to the placed model.
    let carrier = model(&gma_bytes, "C01_ROAD07");
    let ranges = gcmf::submesh_ranges(&carrier)?;
    assert_eq!(ranges.len(), 2, "no surface patches: one submesh per placed model");
    let mesh = glb::parse_glb(&box_glb)?;
    let expected = [mesh.placed_strips([150.0, 4.0, -300.0], 90.0, 5.0)?, mesh.placed_strips([-150.0, 4.0, -300.0], 0.0, 2.0)?];
    let scenery_chain = texture::encode_chain(&texture::decode_png(&scenery_png)?)?;
    for (submesh, want) in expected.iter().enumerate() {
        let material = gcmf::SourceMaterial::from_model(&carrier, submesh)?;
        let index = usize::from(material.textures()[0]);
        let d = &tpl_file.descriptors()[index];
        assert_eq!((d.format, d.width, d.height), (stage_tpl::CMPR, 16, 16));
        assert_eq!(&tpl_file.descriptor_data(index).unwrap()[..scenery_chain.data.len()], &scenery_chain.data[..]);
        let got = gcmf::decode_strips(&carrier, submesh)?;
        assert_eq!(&got, want, "decoded GCMF strips equal the placed glb");
        // Facing: every triangle winds along its normal (retail rule).
        for strip in &got {
            for i in 0..strip.len() - 2 {
                let (a, b, c) = if i % 2 == 0 { (&strip[i], &strip[i + 1], &strip[i + 2]) } else { (&strip[i + 1], &strip[i], &strip[i + 2]) };
                let (e1, e2): (Vec<f32>, Vec<f32>) = ((0..3).map(|k| b[k] - a[k]).collect(), (0..3).map(|k| c[k] - a[k]).collect());
                let g = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                assert!((0..3).map(|k| g[k] * a[3 + k]).sum::<f32>() > 0.0);
            }
        }
    }
    // Both boxes share one imported texture.
    let t0 = gcmf::SourceMaterial::from_model(&carrier, 0)?.textures();
    let t1 = gcmf::SourceMaterial::from_model(&carrier, 1)?.textures();
    assert_eq!(t0, t1);

    // Budget: within the retail maxima.
    project.check_stage_budget()?;

    // Save, reload, patch: `custom/` sources stay in the project and out of the disc.
    let saved = temp.path().join("saved");
    project.save(&saved)?;
    let reloaded = ProjectFolder::load(&saved)?;
    assert_eq!(reloaded.export_coli_bytes(), project.export_coli_bytes());
    let by_name = |p: &ProjectFolder| p.assets.iter().map(|a| (a.name.clone(), a.bytes.clone())).collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(by_name(&reloaded), by_name(&project), "custom sources survive a save and load");
    let patched = temp.path().join("custom.iso");
    project.patch_iso(&iso, &patched)?;
    let disc = gx_formats::disc::Disc::open(&patched)?;
    assert!(disc.files().iter().all(|f| !f.path.starts_with("custom")), "custom sources are not written to the disc");
    let back = temp.path().join("back");
    ProjectFolder::import_iso(&patched, &back, 1)?;
    let back = ProjectFolder::load(&back)?;
    assert_eq!(stage(&back, "tpl"), tpl_bytes, "the patched disc carries the same TPL");
    assert_eq!(stage(&back, "gma"), gma_bytes, "and the same GMA");
    Ok(())
}

#[test]
fn builds_are_deterministic_and_leave_plain_builds_alone() -> TestResult {
    let Some(iso) = retail_iso() else { return Ok(()) };
    let temp = tempfile::tempdir()?;
    let track = LoopParams::default().stadium()?;
    let custom = CustomAssets { road_texture: Some(gx_project::TextureSource::Png(road_png(64, 64))), ..Default::default() };
    let build = |name: &str, custom: CustomAssets| -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
        let mut project = fresh(&iso, temp.path(), name);
        project.build_generated_track(&track, &Default::default(), &TrackVisuals { custom, ..TrackVisuals::course01_default() }, None)?;
        Ok((stage(&project, "gma"), stage(&project, "tpl")))
    };
    assert_eq!(build("a", custom.clone())?, build("b", custom)?);
    // Without custom assets no texture is imported (the minimap still
    // rewrites its own two, in place) and no `custom/` asset exists.
    let (plain_gma, plain_tpl) = build("c", CustomAssets::default())?;
    let retail_tpl = stage(&fresh(&iso, temp.path(), "d"), "tpl");
    assert_eq!(stage_tpl::File::parse(&plain_tpl)?.descriptors().len(), stage_tpl::File::parse(&retail_tpl)?.descriptors().len());
    assert!(plain_tpl.len() <= retail_tpl.len(), "pictures no model draws are left out");
    let with_texture = build("e", CustomAssets { road_texture: Some(gx_project::TextureSource::Png(road_png(64, 64))), ..Default::default() })?;
    assert_ne!(with_texture.0, plain_gma);
    Ok(())
}

#[test]
fn bad_or_oversized_custom_assets_are_refused_with_a_reason() -> TestResult {
    let Some(iso) = retail_iso() else { return Ok(()) };
    let temp = tempfile::tempdir()?;
    let track = LoopParams::default().stadium()?;
    let try_build = |name: &str, visuals: TrackVisuals| {
        let mut project = fresh(&iso, temp.path(), name);
        project.build_generated_track(&track, &Default::default(), &visuals, None).map(|_| ()).map_err(|e| e.to_string())
    };
    let base = TrackVisuals::course01_default;
    let with = |custom: CustomAssets| TrackVisuals { custom, ..base() };
    let good_png = road_png(32, 32);

    let error = try_build("bad-png", with(CustomAssets { road_texture: Some(gx_project::TextureSource::Png(b"definitely not a png".to_vec())), ..Default::default() })).unwrap_err();
    assert!(error.contains("road texture") && error.contains("PNG"), "{error}");
    let mut truncated = good_png.clone();
    truncated.truncate(40);
    assert!(try_build("cut-png", with(CustomAssets { barrier_texture: Some(gx_project::TextureSource::Png(truncated)), ..Default::default() })).unwrap_err().contains("barrier texture"));
    let error = try_build("no-road", TrackVisuals { road_model: None, custom: CustomAssets { road_texture: Some(gx_project::TextureSource::Png(good_png.clone())), ..Default::default() }, ..base() }).unwrap_err();
    assert!(error.contains("road model"), "{error}");
    let error = try_build("no-barrier", TrackVisuals { barrier_model: None, hide_prefix: vec![], custom: CustomAssets { barrier_texture: Some(gx_project::TextureSource::Png(good_png.clone())), ..Default::default() }, ..base() }).unwrap_err();
    assert!(error.contains("barrier model"), "{error}");
    let box_glb = glb_from(&box_triangles(), &good_png);
    let error = try_build("no-carrier", TrackVisuals { surface_model: None, custom: CustomAssets { scenery: vec![scenery("b.glb", [0.0; 3], 0.0, 1.0, box_glb.clone())], ..Default::default() }, ..base() }).unwrap_err();
    assert!(error.contains("surface"), "{error}");
    let error = try_build("bad-glb", with(CustomAssets { scenery: vec![scenery("broken.glb", [0.0; 3], 0.0, 1.0, b"glTF junk".to_vec())], ..Default::default() })).unwrap_err();
    assert!(error.contains("broken.glb"), "{error}");
    let error = try_build("bad-scale", with(CustomAssets { scenery: vec![scenery("b.glb", [0.0; 3], 0.0, 0.0, box_glb.clone())], ..Default::default() })).unwrap_err();
    assert!(error.contains("scale") || error.contains("positive"), "{error}");

    // Over budget: a soup of 30,000 unconnected triangles, placed twice,
    // overruns the retail GMA maximum and is refused with a clear message.
    let soup: Vec<[[f32; 3]; 3]> = (0..30_000)
        .map(|i| {
            let (x, z) = ((i % 200) as f32, (i / 200) as f32);
            [[x, 0.0, z], [x, 0.0, z + 0.5], [x + 0.5, 0.0, z]]
        })
        .collect();
    let soup_glb = glb_from(&soup, &good_png);
    let placements: Vec<SceneryModel> = (0..2).map(|i| scenery("soup.glb", [i as f32 * 300.0, 0.0, 0.0], 0.0, 1.0, soup_glb.clone())).collect();
    let error = try_build("over-budget", with(CustomAssets { scenery: placements, ..Default::default() })).unwrap_err();
    assert!(error.contains("stage budget") && error.contains("GMA"), "{error}");
    Ok(())
}

#[test]
fn a_workspace_build_resolves_the_layouts_assets_and_patches_them_into_another_slot() -> TestResult {
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    std::fs::write(root.join("road.png"), road_png(256, 256))?;
    std::fs::create_dir(root.join("scenery"))?;
    std::fs::write(root.join("scenery/box.glb"), glb_from(&box_triangles(), &png_bytes(16, 16, |x, y| [(x * 16) as u8, 40, (y * 16) as u8])))?;
    layout.road_texture = Some(gx_track::layout::TextureRef::Png("road.png".into()));
    layout.scenery = vec![gx_track::layout::Scenery { model: "scenery/box.glb".into(), position: [200.0, 3.0, -400.0], yaw: 10.0, pitch: 0.0, roll: 0.0, scale: 4.0, scale_xyz: None, bake_collision: false, behavior: Default::default() }];
    let visuals = TrackVisuals::course01_default();
    let slot = gx_track::CourseSlot::new(9)?;
    let built = workspace.build(&layout, slot, &iso, &visuals, "assets")?;
    let summary = built.report.custom.clone().expect("custom assets were built");
    assert_eq!((summary.textures.len(), summary.scenery_models), (2, 1));
    assert_eq!(summary.textures[0].1, 256);
    // Read the patched disc back: slot 9's TPL and GMA carry the assets.
    let disc = gx_formats::disc::Disc::open(&built.iso)?;
    let tpl_bytes = lz::decompress(&disc.read("stage/st09.tpl.lz")?)?;
    let gma_bytes = lz::decompress(&disc.read("stage/st09.gma.lz")?)?;
    let tpl_file = stage_tpl::File::parse(&tpl_bytes)?;
    let road_index = usize::from(gcmf::SourceMaterial::from_model(&model(&gma_bytes, "C01_ROAD01"), 0)?.textures()[0]);
    let d = &tpl_file.descriptors()[road_index];
    assert_eq!((d.format, d.width, d.height, d.auxiliary), (stage_tpl::CMPR, 256, 256, 9));
    let carrier = model(&gma_bytes, "C01_ROAD07");
    assert_eq!(gcmf::submesh_ranges(&carrier)?.len(), 1);
    assert_eq!(gcmf::decode_strips(&carrier, 0)?.iter().map(|s| s.len() - 2).sum::<usize>(), 10, "the box's 10 triangles");
    // A slot whose own files are smaller (slot 42's TPL has 165,248 bytes)
    // takes them too: they move into unused space of the disc.
    let small = gx_track::CourseSlot::new(42)?;
    let other = workspace.build(&layout, small, &iso, &visuals, "small")?;
    let sky = other.report.sky.clone().expect("slot 42's own sky");
    let other = gx_formats::disc::Disc::open(&other.iso)?;
    // The same models, byte for byte; only the sky is each slot's own.
    let small_gma = lz::decompress(&other.read("stage/st42.gma.lz")?)?;
    let own = |bytes: &[u8]| -> Result<Vec<(String, Vec<u8>)>, gx_formats::Error> {
        Ok(gma::named_models(bytes)?.into_iter().filter(|m| !m.0.starts_with("GXF_SKY")).map(|(name, start, end)| (name, bytes[start..end].to_vec())).collect())
    };
    let (there, here) = (own(&small_gma)?, own(&gma_bytes)?);
    let names = |models: &[(String, Vec<u8>)]| models.iter().map(|m| m.0.clone()).collect::<Vec<_>>();
    assert_eq!(names(&there), names(&here));
    assert!(there == here, "a model differs between the two slots");
    let skies = gma::named_models(&small_gma)?.len() - there.len();
    assert!(skies > 0 && skies <= sky.objects, "{skies} sky models for {sky:?}");
    assert!(lz::decompress(&other.read("stage/st42.tpl.lz")?)?.len() > 165_248);
    // A layout with a missing file fails before any output is written.
    layout.road_texture = Some(gx_track::layout::TextureRef::Png("nope.png".into()));
    assert!(workspace.build(&layout, slot, &iso, &visuals, "missing").unwrap_err().to_string().contains("nope.png"));
    assert!(!root.join("builds").join("09-missing.iso").exists());
    Ok(())
}

#[test]
fn a_workspace_build_places_retail_models_from_other_stages() -> TestResult {
    use gx_formats::coli_layout::{dynamic_object_matrix, dynamic_objects};
    use gx_track::layout::PlacedModel;
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let gate = PlacedModel { stage: 25, model: "SAN_BIG_GATE".into(), position: [200.0, 0.0, -400.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false };
    let rock = PlacedModel { stage: 15, model: "FIR_GROCK01".into(), position: [-200.0, 5.0, -300.0], yaw: 45.0, pitch: 0.0, roll: 0.0, scale: 0.5, scale_xyz: None, behavior: Default::default(), hidden: false };
    let hidden = PlacedModel { position: [0.0, 0.0, -900.0], hidden: true, ..gate.clone() };
    layout.retail_scenery = vec![gate.clone(), rock.clone(), hidden];
    let slot = gx_track::CourseSlot::new(1)?;
    let built = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "retail")?;
    let bake = built.report.scenery.clone().expect("retail scenery was baked");
    assert_eq!((bake.objects, bake.models.clone()), (2, vec!["SAN_BIG_GATE".to_string(), "FIR_GROCK01".to_string()]), "the hidden gate is not built");
    // Read the patched disc back.
    let disc = gx_formats::disc::Disc::open(&built.iso)?;
    let gma_bytes = lz::decompress(&disc.read("stage/st01.gma.lz")?)?;
    let coli = lz::decompress(&disc.read("stage/COLI_COURSE01.lz")?)?;
    model(&gma_bytes, "C01_ROAD01");
    let objects = dynamic_objects(&coli)?;
    for item in [&gate, &rock] {
        let placed: Vec<_> = objects.iter().filter(|o| o.models == [item.model.as_str()]).collect();
        assert_eq!(placed.len(), 1, "{}", item.model);
        let pivot = gx_project::scenery::pivot(&model(&gma_bytes, &item.model))?;
        let m = dynamic_object_matrix(&coli, placed[0].index)?.expect("matrix record");
        let world: [f32; 3] = std::array::from_fn(|r| m[r][0] * pivot[0] + m[r][1] * pivot[1] + m[r][2] * pivot[2] + m[r][3]);
        assert!(world.iter().zip(&item.position).all(|(a, b)| (a - b).abs() < 0.05), "{}: {world:?} vs {:?}", item.model, item.position);
    }
    // Outside the editor the models must already be in the project library.
    let mut project = fresh(&iso, dir.path(), "cli");
    let track = layout.active().track()?;
    let custom = CustomAssets { retail_scenery: vec![gate.clone()], ..Default::default() };
    let error = project.build_generated_track(&track, &layout.effects, &TrackVisuals { custom, ..TrackVisuals::course01_default() }, None).unwrap_err().to_string();
    assert!(error.contains("--retail-iso"), "{error}");
    Ok(())
}

/// The light of a dark venue makes a model from another one black or red:
/// there it is drawn in its own colours, as the road is.
#[test]
fn a_model_from_another_venue_keeps_its_colours_in_the_dark() -> TestResult {
    use gx_track::layout::PlacedModel;
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &dir.path().join("track"), &layout)?;
    let placed = |stage: u8, model: &str| PlacedModel { stage, model: model.into(), position: [200.0, 0.0, -400.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false };
    layout.retail_scenery = vec![placed(11, "FOR_TREE01_A_LOD"), placed(9, "LIG_AP01_A_LOD")];
    let disc = gx_formats::disc::Disc::open(&iso)?;
    let flags = |bytes: &[u8]| -> Vec<u32> { gcmf::submesh_ranges(bytes).unwrap().iter().map(|r| u32::from_be_bytes(bytes[r.start..r.start + 4].try_into().unwrap())).collect() };
    for (slot, unlit) in [(9, true), (1, false)] {
        let mods = dir.path().join(format!("mods{slot}"));
        let slot = gx_track::CourseSlot::new(slot)?;
        workspace.write_slot_to_fzgx_mod_dir(&layout, slot, &iso, &TrackVisuals::course01_default(), &mods)?;
        let built = lz::decompress(&std::fs::read(mods.join(format!("stage/st{:02}.gma.lz", slot.get())))?)?;
        for (stage, name, changed) in [(11, "FOR_TREE01_A_LOD", unlit), (9, "LIG_AP01_A_LOD", false)] {
            let own = lz::decompress(&disc.read(&format!("stage/st{stage:02}.gma.lz"))?)?;
            let own = flags(&model(&own, name));
            assert!(own.iter().any(|f| f & gcmf::SUBMESH_UNLIT == 0), "{name} is lit where it comes from");
            let expected: Vec<u32> = own.iter().map(|f| if changed { f | gcmf::SUBMESH_UNLIT } else { *f }).collect();
            assert_eq!(flags(&model(&built, name)), expected, "{name} in slot {}", slot.get());
        }
    }
    Ok(())
}

#[test]
fn a_workspace_build_draws_retail_textures_on_the_road_and_barriers() -> TestResult {
    use gx_track::layout::TextureRef;
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    // Two retail textures of different formats from Sand Ocean.
    let files = std::path::PathBuf::from(std::env::var_os("GX_RETAIL_FILES").unwrap());
    let source = stage_tpl::File::parse(&lz::decompress(&std::fs::read(files.join("stage/st25.tpl.lz"))?)?)?;
    let pick = |format: u32| source.descriptors().iter().position(|d| d.format == format).map(|i| i as u16);
    let road = pick(stage_tpl::CMPR).expect("a CMPR texture");
    let barrier = pick(5).or(pick(4)).expect("an RGB5A3 or RGB565 texture");
    layout.road_texture = Some(TextureRef::Retail { stage: 25, texture: road });
    layout.barrier_texture = Some(TextureRef::Retail { stage: 25, texture: barrier });
    let slot = gx_track::CourseSlot::new(1)?;
    let built = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "retail-tex")?;
    let disc = gx_formats::disc::Disc::open(&built.iso)?;
    let tpl_bytes = lz::decompress(&disc.read("stage/st01.tpl.lz")?)?;
    let gma_bytes = lz::decompress(&disc.read("stage/st01.gma.lz")?)?;
    let tpl_file = stage_tpl::File::parse(&tpl_bytes)?;
    for (model_name, submesh, texture) in [("C01_ROAD01", 0usize, road), ("C01_GUARDRAIL01", 0, barrier)] {
        let index = usize::from(gcmf::SourceMaterial::from_model(&model(&gma_bytes, model_name), submesh)?.textures()[0]);
        let (a, b) = (&source.descriptors()[usize::from(texture)], &tpl_file.descriptors()[index]);
        assert_eq!((a.format, a.width, a.height), (b.format, b.width, b.height), "{model_name}");
        let n = stage_tpl::chain_len(a.format, a.width, a.height, 1).unwrap();
        assert_eq!(source.descriptor_data(usize::from(texture)).unwrap()[..n], tpl_file.descriptor_data(index).unwrap()[..n], "{model_name}: bytes copied as is");
    }
    // Outside the editor the texture must be in the library already.
    let mut project = fresh(&iso, dir.path(), "cli");
    let custom = CustomAssets { road_texture: Some(gx_project::TextureSource::Retail { stage: 25, texture: road }), ..Default::default() };
    let track = layout.active().track()?;
    let error = project.build_generated_track(&track, &layout.effects, &TrackVisuals { custom, ..TrackVisuals::course01_default() }, None).unwrap_err().to_string();
    assert!(error.contains("--retail-iso"), "{error}");
    Ok(())
}

#[test]
fn a_workspace_build_paints_areas_of_the_road_with_their_own_textures() -> TestResult {
    use gx_track::layout::{Paint, TextureRef};
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let slot = gx_track::CourseSlot::new(1)?;
    let plain = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "plain")?;
    let files = std::path::PathBuf::from(std::env::var_os("GX_RETAIL_FILES").unwrap());
    let source = stage_tpl::File::parse(&lz::decompress(&std::fs::read(files.join("stage/st25.tpl.lz"))?)?)?;
    let retail = source.descriptors().iter().position(|d| d.format == stage_tpl::CMPR).map(|i| i as u16).expect("a CMPR texture");
    std::fs::write(root.join("stripe.png"), png_bytes(32, 32, |x, _| if x < 16 { [250, 220, 40] } else { [20, 20, 20] }))?;
    // A retail texture over the road's right half, a PNG in a patch on the left.
    layout.paint = vec![
        Paint { from: 400.0, to: 700.0, left: 0.0, right: 1.0, texture: TextureRef::Retail { stage: 25, texture: retail }, tile: None, adjust: None, hidden: false },
        Paint { from: 900.0, to: 960.0, left: -0.8, right: -0.2, texture: TextureRef::Png("stripe.png".into()), tile: Some([16.0, 16.0]), adjust: None, hidden: false },
        Paint { from: 1200.0, to: 1300.0, left: -1.0, right: 1.0, texture: TextureRef::Png("stripe.png".into()), tile: None, adjust: None, hidden: true },
    ];
    assert!(layout.asset_problems().is_empty(), "{:?}", layout.asset_problems());
    let built = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "painted")?;
    let read = |iso: &std::path::Path, name: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> { Ok(lz::decompress(&gx_formats::disc::Disc::open(iso)?.read(name)?)?) };
    let (tpl, gma_bytes) = (stage_tpl::File::parse(&read(&built.iso, "stage/st01.tpl.lz")?)?, read(&built.iso, "stage/st01.gma.lz")?);
    let before = stage_tpl::File::parse(&read(&plain.iso, "stage/st01.tpl.lz")?)?;
    // (A retail texture the destination stage already holds is not imported twice.)
    let imported: Vec<usize> = built.report.custom.as_ref().expect("a custom report").textures.iter().map(|t| usize::from(t.0)).collect();
    assert_eq!(imported.len(), 2, "one texture per visible painted area");
    // (Both builds also hold the boost board's textures, imported after these.)
    let retail_count = stage_tpl::File::parse(&lz::decompress(&std::fs::read(files.join("stage/st01.tpl.lz"))?)?)?.descriptors().len();
    assert!(tpl.descriptors().len() > before.descriptors().len() && imported[1] >= retail_count);
    // An area's own colour adjustment: its texture is baked recoloured (the
    // stripe's yellow turned a third round the wheel), the PNG is as it was.
    let mut recoloured = layout.clone();
    recoloured.paint[1].adjust = Some(gx_track::layout::Adjust { hue: 120.0, ..Default::default() });
    assert!(recoloured.asset_problems().is_empty());
    let turned = workspace.build(&recoloured, slot, &iso, &TrackVisuals::course01_default(), "recoloured")?;
    let turned_tpl = stage_tpl::File::parse(&read(&turned.iso, "stage/st01.tpl.lz")?)?;
    let at = usize::from(turned.report.custom.as_ref().expect("a custom report").textures[1].0);
    let (yellow, cyan) = (stage_tpl::average_color(&tpl, imported[1]).unwrap(), stage_tpl::average_color(&turned_tpl, at).unwrap());
    assert!(yellow[0] > yellow[2] + 40 && cyan[1] > cyan[0] + 40 && cyan[2] > cyan[0] + 40, "{yellow:?} -> {cyan:?}");
    recoloured.paint[1].adjust = Some(gx_track::layout::Adjust { hue: 500.0, ..Default::default() });
    assert!(!recoloured.asset_problems().is_empty());
    // The carrier model holds one more submesh per painted area than the
    // plain build's, each sampling its own imported texture; the road model
    // and the course data are as they were.
    let carrier = |bytes: &[u8]| gcmf::submesh_base_textures(&model(bytes, "C01_ROAD07")).unwrap();
    let (painted, plain_parts) = (carrier(&gma_bytes), carrier(&read(&plain.iso, "stage/st01.gma.lz")?));
    assert_eq!(painted.len(), plain_parts.len() + 2);
    let added: Vec<usize> = painted[plain_parts.len()..].iter().map(|t| usize::from(t.unwrap())).collect();
    assert!(added == imported && added[0] != added[1], "{added:?} {imported:?}");
    let (a, b) = (&source.descriptors()[usize::from(retail)], &tpl.descriptors()[added[0]]);
    assert_eq!((a.format, a.width, a.height), (b.format, b.width, b.height), "the retail texture is copied as it is");
    assert_eq!((tpl.descriptors()[added[1]].width, tpl.descriptors()[added[1]].height), (32, 32));
    assert_eq!(model(&gma_bytes, "C01_ROAD01"), model(&read(&plain.iso, "stage/st01.gma.lz")?, "C01_ROAD01"));
    assert_eq!(read(&built.iso, "stage/COLI_COURSE01.lz")?, read(&plain.iso, "stage/COLI_COURSE01.lz")?, "looks only: the course data is untouched");
    // The first area's strips lie over the road's right half, just above it.
    let track = layout.active().track()?;
    let strips = track.paint_strips(&layout.paint[0], gx_track::layout::PAINT_LIFT);
    assert!(strips.len() == 2 && strips[0].iter().all(|v| v.len() == 8));
    let frame = track.surface_frame(550.0, 0.5).unwrap();
    let nearest = strips[0].iter().map(|v| (0..3).map(|k| (v[k] - frame.position[k]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min);
    assert!(nearest < 30.0, "{nearest}");
    // Refused with a reason: off the road's edges, a missing file.
    let mut wide = layout.clone();
    wide.paint[0].right = 1.4;
    assert!(wide.asset_problems().iter().any(|p| p.contains("painted area 1")), "{:?}", wide.asset_problems());
    let mut missing = layout.clone();
    missing.paint[1].texture = TextureRef::Png("nowhere.png".into());
    assert!(workspace.build(&missing, slot, &iso, &TrackVisuals::course01_default(), "missing").is_err());
    Ok(())
}

#[test]
fn a_workspace_build_paints_areas_of_a_branchs_road() -> TestResult {
    use gx_track::layout::{Paint, TextureRef};
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let slot = gx_track::CourseSlot::new(1)?;
    let plain = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "plain")?;
    std::fs::write(root.join("stripe.png"), png_bytes(32, 32, |x, _| if x < 16 { [250, 220, 40] } else { [20, 20, 20] }))?;
    // The later branch in the file order is painted: the build finds it
    // among the track's branches (sorted by their forks).
    let last = (0..layout.branches.len()).max_by(|&a, &b| layout.branches[a].from.total_cmp(&layout.branches[b].from)).unwrap();
    let track = layout.active().track()?;
    let k = track.branch_sections().len() - 1;
    let length = track.route_sampler(k).unwrap().length();
    let area = Paint { from: length * 0.4, to: length * 0.6, left: -0.5, right: 1.0, texture: TextureRef::Png("stripe.png".into()), tile: Some([16.0, 16.0]), adjust: None, hidden: false };
    layout.branches[last].paint = vec![area.clone(), Paint { hidden: true, ..area.clone() }];
    assert!(layout.asset_problems().is_empty(), "{:?}", layout.asset_problems());
    let built = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "painted")?;
    let read = |iso: &std::path::Path, name: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> { Ok(lz::decompress(&gx_formats::disc::Disc::open(iso)?.read(name)?)?) };
    let carrier = |bytes: &[u8]| gcmf::submesh_base_textures(&model(bytes, "C01_ROAD07")).unwrap();
    let (painted, plain_parts) = (carrier(&read(&built.iso, "stage/st01.gma.lz")?), carrier(&read(&plain.iso, "stage/st01.gma.lz")?));
    assert_eq!(painted.len(), plain_parts.len() + 1, "one more submesh: the shown area");
    assert_eq!(read(&built.iso, "stage/COLI_COURSE01.lz")?, read(&plain.iso, "stage/COLI_COURSE01.lz")?, "looks only");
    // Its strips lie on that branch's road, not the lap's.
    let track = layout.active().track()?;
    let strips = track.route_paint_strips(k, &area, gx_track::layout::PAINT_LIFT);
    let frame = track.route_sampler(k).unwrap().frame(length * 0.5, 0.25).unwrap();
    let nearest = strips[0].iter().map(|v| (0..3).map(|i| (v[i] - frame.position[i]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min);
    assert!(strips.len() == 2 && nearest < 30.0, "{nearest}");
    // Refused with a reason: past the end of that road, off its edges.
    let mut long = layout.clone();
    long.branches[last].paint[0].to = length + 500.0;
    assert!(workspace.build(&long, slot, &iso, &TrackVisuals::course01_default(), "long").is_err());
    let mut wide = layout.clone();
    wide.branches[last].paint[0].right = 1.5;
    assert!(wide.asset_problems().iter().any(|p| p.contains("branch")), "{:?}", wide.asset_problems());
    Ok(())
}

#[test]
fn a_workspace_build_draws_a_stretch_of_the_lap_as_a_retail_road() -> TestResult {
    use gx_track::layout::RoadLook;
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let slot = gx_track::CourseSlot::new(1)?;
    let plain = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "plain")?;
    // Sand Ocean's road from 300 to 900 of its lap, laid from 1000 along this one.
    let look = RoadLook { stage: 25, source_from: 300.0, source_to: 900.0, at: 1000.0, reversed: false, hidden: false, laid: None, marks: Vec::new() };
    layout.looks = vec![look.clone(), RoadLook { at: 2500.0, hidden: true, ..look.clone() }];
    assert!(layout.asset_problems().is_empty(), "{:?}", layout.asset_problems());
    let built = workspace.build(&layout, slot, &iso, &TrackVisuals::course01_default(), "look")?;
    let read = |iso: &std::path::Path, name: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> { Ok(lz::decompress(&gx_formats::disc::Disc::open(iso)?.read(name)?)?) };
    let (gma_bytes, plain_gma) = (read(&built.iso, "stage/st01.gma.lz")?, read(&plain.iso, "stage/st01.gma.lz")?);
    let names: Vec<String> = gx_formats::gma::named_models(&gma_bytes)?.into_iter().map(|m| m.0).filter(|n| n.starts_with("GXF_LOOK")).collect();
    assert!(!names.is_empty() && names.iter().all(|n| n.starts_with("GXF_LOOK1_")), "the shown look's models only: {names:?}");
    // Every vertex of the look lies on the lap road between 1000 and 1600:
    // within the stretch along it and near its centre line.
    let track = layout.active().track()?;
    let sampler = track.surface_sampler();
    let centres: Vec<[f32; 3]> = (0..=120).map(|i| sampler.cross_section(1000.0 + 5.0 * i as f32).unwrap().centre).collect();
    let mut vertices = 0;
    for name in &names {
        for p in gcmf::vertex_positions(&model(&gma_bytes, name))? {
            let nearest = centres.iter().map(|c| (0..3).map(|k| (p[k] - c[k]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min);
            assert!(nearest < 400.0, "{name}: a vertex {nearest} from the stretch");
            vertices += 1;
        }
    }
    assert!(vertices > 100, "{vertices} vertices");
    // The generated road is not drawn under it (fewer vertices than the
    // plain build's road), and each look model has an object drawing it.
    let road = |bytes: &[u8]| gcmf::vertex_positions(&model(bytes, "C01_ROAD01")).unwrap().len();
    assert!(road(&gma_bytes) < road(&plain_gma), "{} vs {}", road(&gma_bytes), road(&plain_gma));
    let objects = gx_formats::coli_layout::dynamic_objects(&read(&built.iso, "stage/COLI_COURSE01.lz")?)?;
    for name in &names {
        assert_eq!(objects.iter().filter(|o| o.models.iter().any(|m| m == name)).count(), 1, "{name}");
    }
    // Refused with a reason: past the end of the lap, a stretch with no road, two that overlap.
    let mut long = layout.clone();
    long.looks[0].at = sampler.length() - 100.0;
    assert!(workspace.build(&long, slot, &iso, &TrackVisuals::course01_default(), "long").is_err());
    let mut twice = layout.clone();
    twice.looks[1] = RoadLook { at: 1300.0, hidden: false, ..look.clone() };
    assert!(twice.asset_problems().iter().any(|p| p.contains("overlaps")), "{:?}", twice.asset_problems());
    Ok(())
}

#[test]
fn a_design_captured_from_a_retail_road_is_drawn_along_the_lap() -> TestResult {
    use gx_track::layout::DesignUse;
    let Some(iso) = retail_iso() else { return Ok(()) };
    // Mute City's road 200 round its lap: surface, underside, trim, walls, lines.
    let (design, notes) = gx_project::designs::capture(&iso, 1, 200.0, "Mute City")?;
    assert!(notes.is_empty(), "{notes:?}");
    let spans = |name: &str| design.parts.iter().filter(|p| p.name.starts_with(name)).map(|p| p.points.iter().fold((f32::MAX, f32::MIN), |(l, h), q| (l.min(q.across), h.max(q.across)))).collect::<Vec<_>>();
    let surface = spans("Driving surface");
    let names: Vec<&str> = design.parts.iter().map(|p| p.name.as_str()).collect();
    for expected in ["Underside", "Left edge trim", "Right edge trim", "Left side wall", "Right side wall", "Centre line", "Left lane line", "Right lane line"] {
        assert!(names.contains(&expected), "meshes are named for what they are: {names:?}");
    }
    assert!(surface.len() == 1 && surface[0].0 < -0.4 && surface[0].1 > 0.4, "the driving surface spans the road: {surface:?}");
    // The guardrail models beside the road are its barrier meshes, one side each.
    let barriers: Vec<&gx_track::layout::DesignPart> = design.parts.iter().filter(|p| p.barrier).collect();
    assert!(barriers.iter().any(|p| p.name.starts_with("Left barrier")) && barriers.iter().any(|p| p.name.starts_with("Right barrier")) && design.has_barriers(), "{names:?}");
    assert!(design.parts.len() >= 6 && design.parts.iter().all(|p| p.points.len() >= 2 && p.points.iter().all(|q| q.tail.len() == p.along.len())), "{}", design.parts.len());
    assert!(gx_project::designs::capture(&iso, 1, 1.0e7, "far").is_err());
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let slot = gx_track::CourseSlot::new(1)?;
    let visuals = TrackVisuals { surface_art: Some(iso.clone()), ..TrackVisuals::course01_default() };
    let plain = workspace.build(&layout, slot, &iso, &visuals, "plain")?;
    layout.designs = vec![design.clone()];
    layout.design_uses = vec![DesignUse { design: "Mute City".into(), from: 1000.0, to: 1500.0, adjust: None, hidden: false }, DesignUse { design: "Mute City".into(), from: 2000.0, to: 2500.0, adjust: None, hidden: true }];
    assert!(layout.asset_problems().is_empty(), "{:?}", layout.asset_problems());
    let built = workspace.build(&layout, slot, &iso, &visuals, "design")?;
    let read = |iso: &std::path::Path, name: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> { Ok(lz::decompress(&gx_formats::disc::Disc::open(iso)?.read(name)?)?) };
    let (gma_bytes, plain_gma) = (read(&built.iso, "stage/st01.gma.lz")?, read(&plain.iso, "stage/st01.gma.lz")?);
    // One carrier submesh per mesh of the design; the generated road is not drawn under it.
    let carrier = |bytes: &[u8]| gcmf::submesh_base_textures(&model(bytes, "C01_ROAD07")).unwrap().len();
    assert_eq!(carrier(&gma_bytes), carrier(&plain_gma) + design.parts.len());
    let road = |bytes: &[u8]| gcmf::vertex_positions(&model(bytes, "C01_ROAD01")).unwrap().len();
    assert!(road(&gma_bytes) < road(&plain_gma));
    // Every vertex of the design lies on the lap between 1000 and 1500.
    let track = layout.active().track()?;
    let sampler = track.surface_sampler();
    let centres: Vec<[f32; 3]> = (0..=100).map(|i| sampler.cross_section(1000.0 + 5.0 * i as f32).unwrap().centre).collect();
    let before: std::collections::HashSet<[u32; 3]> = gcmf::vertex_positions(&model(&plain_gma, "C01_ROAD07"))?.into_iter().map(|p| p.map(f32::to_bits)).collect();
    let mut drawn = 0;
    for p in gcmf::vertex_positions(&model(&gma_bytes, "C01_ROAD07"))?.into_iter().filter(|p| !before.contains(&p.map(f32::to_bits))) {
        let nearest = centres.iter().map(|c| (0..3).map(|k| (p[k] - c[k]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min);
        assert!(nearest < 60.0, "a design vertex {nearest} from the stretch");
        drawn += 1;
    }
    assert!(drawn > 200, "{drawn}");
    assert_eq!(read(&built.iso, "stage/COLI_COURSE01.lz")?, read(&plain.iso, "stage/COLI_COURSE01.lz")?, "looks only");
    // A mesh's texture recoloured: a new texture is made for it in the stage
    // TPL and that mesh samples it; the geometry is the same.
    let surface_at = design.parts.iter().position(|p| p.name == "Driving surface").unwrap();
    let mut tinted = layout.clone();
    tinted.designs[0].parts[surface_at].set_adjustment(0, gx_track::layout::Adjust { hue: 120.0, saturation: 1.5, ..Default::default() });
    assert!(tinted.asset_problems().is_empty(), "{:?}", tinted.asset_problems());
    let recoloured = workspace.build(&tinted, slot, &iso, &visuals, "tinted")?;
    let (tinted_gma, textures) = (read(&recoloured.iso, "stage/st01.gma.lz")?, |iso: &std::path::Path| -> Result<usize, Box<dyn std::error::Error>> { Ok(gx_formats::stage_tpl::File::parse(&read(iso, "stage/st01.tpl.lz")?)?.descriptors().len()) });
    assert_eq!(textures(&recoloured.iso)?, textures(&built.iso)? + 1, "one baked texture");
    assert_eq!(gcmf::vertex_positions(&model(&tinted_gma, "C01_ROAD07"))?, gcmf::vertex_positions(&model(&gma_bytes, "C01_ROAD07"))?);
    let sampled = |bytes: &[u8]| gcmf::submesh_base_textures(&model(bytes, "C01_ROAD07")).unwrap();
    let (was, now) = (sampled(&gma_bytes), sampled(&tinted_gma));
    assert_eq!(was.iter().zip(&now).filter(|(a, b)| a != b).count(), 1, "one mesh samples the new texture: {was:?} {now:?}");
    // The design recoloured on one stretch only: every mesh there samples a baked texture.
    let mut stretch = layout.clone();
    stretch.design_uses[0].adjust = Some(gx_track::layout::Adjust { saturation: 0.0, ..Default::default() });
    let grey = workspace.build(&stretch, slot, &iso, &visuals, "grey")?;
    let grey_now = sampled(&read(&grey.iso, "stage/st01.gma.lz")?);
    let shown = design.parts.iter().filter(|p| !p.hidden).count();
    assert_eq!(was.iter().zip(&grey_now).filter(|(a, b)| a != b).count(), shown, "every mesh of the use: {was:?} {grey_now:?}");
    let mut wild = tinted.clone();
    wild.designs[0].parts[surface_at].adjust[0].as_mut().unwrap().hue = 999.0;
    assert!(!wild.asset_problems().is_empty(), "an adjustment out of range is refused");
    // A use of a design that is not there is refused.
    let mut lost = layout.clone();
    lost.designs.clear();
    assert!(lost.asset_problems().iter().any(|p| p.contains("no design")), "{:?}", lost.asset_problems());
    Ok(())
}

#[test]
fn every_boost_pad_has_a_board_of_the_projects_own_in_any_slot() -> TestResult {
    use gx_track::generate::DashPlate;
    let Some(iso) = retail_iso() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    // A filled area: rows of pads across the road, more than COURSE01's four boards.
    layout.effects.dash = (0..12).flat_map(|row| [-0.5f32, 0.5].map(|lateral| DashPlate { at: 1500.0 + 20.0 * row as f32, lateral, length: 20.0, width: 24.0, hidden: false })).collect();
    // Slot 9 is Lightning, whose venue archive has no `DASH01_BOARD`: the
    // board is drawn from the stage's own files there (races b1, b2).
    for slot in [1, 9] {
        let built = workspace.build(&layout, gx_track::CourseSlot::new(slot)?, &iso, &TrackVisuals::course01_default(), &format!("s{slot}"))?;
        let disc = gx_formats::disc::Disc::open(&built.iso)?;
        let coli = lz::decompress(&disc.read(&format!("stage/COLI_COURSE{slot:02}.lz"))?)?;
        let gma = lz::decompress(&disc.read(&format!("stage/st{slot:02}.gma.lz"))?)?;
        assert!(gx_formats::gma::named_models(&gma)?.iter().any(|m| m.0 == gx_project::scenery::BOARD_MODEL), "slot {slot}: the board is a stage model");
        let all = gx_formats::coli_layout::dynamic_objects(&coli)?;
        let boards: Vec<_> = all.iter().filter(|o| o.models.iter().any(|m| m == gx_project::scenery::BOARD_MODEL)).collect();
        assert_eq!(boards.len(), layout.effects.dash.len(), "slot {slot}: one board per pad");
        let track = layout.active().track()?;
        for frame in &track.dash_frames(&layout.effects)? {
            let nearest = boards.iter().map(|b| (0..3).map(|k| (b.translation[k] - frame.position[k]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min);
            assert!(nearest < 0.5, "slot {slot}: a pad at {:?} has no board ({nearest} away)", frame.position);
        }
        // The venue's own boards are put away (no second board where the
        // venue has the model), and each board has the `+0x34` block its
        // flags call for, its own.
        for retail in all.iter().filter(|o| o.models.iter().any(|m| m == "DASH01_BOARD")) {
            assert!(retail.translation[1] < -10_000.0, "slot {slot}: retail board {} still on the course", retail.index);
        }
        let mut blocks = std::collections::HashSet::new();
        for board in &boards {
            assert!(board.flags & 0x2000 == 0 || gx_formats::coli_layout::object_block_34(&coli, board.index)?.is_some(), "board {}", board.index);
            assert!(blocks.insert(coli[board.offset + 0x34..board.offset + 0x38].to_vec()) || board.flags & 0x2000 == 0, "board {} shares a block", board.index);
        }
    }
    Ok(())
}
