use gx_formats::{coli::ColiFile, disc::Disc, lz};
use gx_project::ProjectFolder;
use std::fs;
use std::path::{Path, PathBuf};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const COURSE_IDS: &[u8] = &[
    1, 3, 5, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 21, 24, 25, 26, 27, 28, 29, 31, 32, 33, 34, 35,
    36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 49, 50,
];

fn required_retail() -> Option<(PathBuf, PathBuf)> {
    let files = std::env::var_os("GX_RETAIL_FILES");
    let iso = std::env::var_os("GX_RETAIL_ISO");
    match (files, iso) {
        (Some(files), Some(iso)) => Some((PathBuf::from(files), PathBuf::from(iso))),
        _ if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") => {
            panic!("GX_RETAIL_FILES and GX_RETAIL_ISO are required")
        }
        _ => None,
    }
}

fn read(root: &Path, relative: &str) -> Vec<u8> {
    fs::read(root.join(relative)).unwrap_or_else(|error| panic!("{relative}: {error}"))
}

#[test]
fn imports_every_retail_course_from_iso_without_changing_opaque_assets() -> TestResult {
    let Some((retail_files, iso)) = required_retail() else {
        return Ok(());
    };
    assert_eq!(COURSE_IDS.len(), 37);
    let temporary = tempfile::tempdir()?;

    for &slot in COURSE_IDS {
        let project_path = temporary.path().join(format!("course-{slot:02}"));
        ProjectFolder::import_iso(&iso, &project_path, slot)?;
        let project = ProjectFolder::load(&project_path)?;
        let prefix = format!("{slot:02}");
        let expected_coli = lz::decompress(&read(
            &retail_files,
            &format!("stage/COLI_COURSE{prefix}.lz"),
        ))?;
        assert_eq!(project.export_coli_bytes(), expected_coli, "slot {slot}");

        let mut expected = vec![
            format!("stage/COLI_COURSE{prefix}.lz"),
            format!("stage/st{prefix}.gma.lz"),
            format!("stage/st{prefix}.tpl.lz"),
        ];
        for selst in [format!("stage/selst{prefix}.gma.lz"), format!("stage/selst{prefix}.tpl.lz")] {
            if retail_files.join(&selst).is_file() {
                expected.push(selst);
            }
        }
        let line = retail_files.join("enemy_line/line__.bin");
        if line.is_file() {
            expected.push("enemy_line/line__.bin".to_owned());
        }
        expected.sort();
        let actual = project
            .assets
            .iter()
            .map(|asset| asset.name.clone())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "slot {slot}");
        for name in expected {
            assert_eq!(
                project
                    .assets
                    .iter()
                    .find(|asset| asset.name == name)
                    .expect("expected asset")
                    .bytes,
                read(&retail_files, &name),
                "slot {slot} asset {name}"
            );
        }
    }
    Ok(())
}

#[test]
fn patches_edited_retail_coli_into_its_original_extent() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let original = project.export_coli_bytes();

    // Edit the last byte of the course: it lies in preserved trailing data, so
    // the COLI stays valid while its compressed stream necessarily changes.
    let mut edited = original.clone();
    let last = edited.len() - 1;
    edited[last] ^= 0x5a;
    project.coli = ColiFile::from_bytes(&edited)?;

    let patched = temporary.path().join("patched.iso");
    project.patch_iso(&iso, &patched)?;

    let source = Disc::open(&iso)?;
    let output = Disc::open(&patched)?;
    let path = b"stage/COLI_COURSE01.lz";
    assert_eq!(output.files(), source.files());
    let written = output.read_raw(path)?;
    assert_eq!(written.len(), source.read_raw(path)?.len());
    assert_eq!(lz::decompress(&written)?, edited);
    assert_ne!(edited, original);
    let changed = gx_formats::disc_writer::diff_images(&iso, &patched)?;
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].raw_path, path);
    Ok(())
}

#[test]
fn patches_recompressed_retail_stage_assets_into_their_extents() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let names = ["stage/st01.gma.lz", "stage/st01.tpl.lz"];
    let mut payloads = Vec::new();
    for asset in project
        .assets
        .iter_mut()
        .filter(|asset| names.contains(&asset.name.as_str()))
    {
        let payload = lz::decompress(&asset.bytes)?;
        asset.bytes = lz::compress(&payload);
        payloads.push((asset.name.clone(), payload));
    }
    assert_eq!(payloads.len(), 2);

    let patched = temporary.path().join("patched.iso");
    project.patch_iso(&iso, &patched)?;
    let source = Disc::open(&iso)?;
    let output = Disc::open(&patched)?;
    for (name, payload) in &payloads {
        let written = output.read_raw(name.as_bytes())?;
        assert_eq!(written.len(), source.read_raw(name.as_bytes())?.len());
        assert_eq!(&lz::decompress(&written)?, payload);
    }
    let changed = gx_formats::disc_writer::diff_images(&iso, &patched)?;
    let mut changed_names: Vec<_> = changed.iter().map(|file| file.path.as_str()).collect();
    changed_names.sort();
    assert_eq!(changed_names, names);
    Ok(())
}

#[test]
fn transplants_retail_course_36_into_slot_1() -> TestResult {
    let Some((retail_files, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-36");
    ProjectFolder::import_iso(&iso, &project_path, 36)?;
    let project = ProjectFolder::load(&project_path)?;
    let patched = temporary.path().join("slot1.iso");
    project.patch_iso_into_slot(&iso, &patched, gx_track::CourseSlot::new(1)?)?;

    let output = Disc::open(&patched)?;
    for (slot1, slot36) in [
        ("stage/COLI_COURSE01.lz", "stage/COLI_COURSE36.lz"),
        ("stage/st01.gma.lz", "stage/st36.gma.lz"),
        ("stage/st01.tpl.lz", "stage/st36.tpl.lz"),
    ] {
        let written = output.read_raw(slot1.as_bytes())?;
        assert_eq!(written.len(), read(&retail_files, slot1).len(), "{slot1}");
        assert_eq!(
            lz::decompress(&written)?,
            lz::decompress(&read(&retail_files, slot36))?,
            "{slot1}"
        );
    }
    let mut changed: Vec<_> = gx_formats::disc_writer::diff_images(&iso, &patched)?
        .into_iter()
        .map(|file| file.path)
        .collect();
    changed.sort();
    assert_eq!(
        changed,
        [
            "stage/COLI_COURSE01.lz",
            "stage/st01.gma.lz",
            "stage/st01.tpl.lz"
        ]
    );
    Ok(())
}

#[test]
fn replaces_one_retail_checkpoint_grid_list_in_place() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let original = project.export_coli_bytes();
    let before: Vec<u16> = project.coli.checkpoint_grid()?.get(3).unwrap().indices().collect();

    // Remove nodes 5..=7 from cell 3 and refill the tail between the 31/92 runs.
    let mut edited: Vec<u16> = before.iter().copied().filter(|n| !(5..=7).contains(n)).collect();
    let tail = edited.iter().position(|&n| n == 92).unwrap();
    edited.splice(tail..tail, [50, 51, 52]);
    assert_eq!(edited.len(), before.len());
    project.set_checkpoint_grid_list(3, &edited)?;

    let after: Vec<u16> = project.coli.checkpoint_grid()?.get(3).unwrap().indices().collect();
    assert_eq!(after, edited);
    let changed = project.export_coli_bytes();
    assert_eq!(changed.len(), original.len());
    let differing = original.iter().zip(&changed).filter(|(a, b)| a != b).count();
    assert!(differing > 0 && differing <= before.len() * 2);

    // Length changes, unsorted lists, out-of-range nodes, and null cells are
    // rejected without touching the committed document.
    assert!(project.set_checkpoint_grid_list(3, &edited[1..]).is_err());
    let mut unsorted = edited.clone();
    unsorted.swap(0, 1);
    assert!(project.set_checkpoint_grid_list(3, &unsorted).is_err());
    let mut out_of_range = edited.clone();
    *out_of_range.last_mut().unwrap() = 0x7fff;
    assert!(project.set_checkpoint_grid_list(3, &out_of_range).is_err());
    assert!(project.set_checkpoint_grid_list(38, &edited).is_err());
    assert_eq!(project.export_coli_bytes(), changed);
    Ok(())
}

#[test]
fn patches_a_header_gapped_retail_coli_of_a_different_length() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let original = project.export_coli_bytes();
    project.insert_coli_gap(0x1000)?;
    let gapped = project.export_coli_bytes();
    assert_eq!(gapped.len(), original.len() + 0x1000);

    let patched = temporary.path().join("gapped.iso");
    project.patch_iso(&iso, &patched)?;
    let source = Disc::open(&iso)?;
    let output = Disc::open(&patched)?;
    let path = b"stage/COLI_COURSE01.lz";
    assert_eq!(output.files(), source.files());
    let written = output.read_raw(path)?;
    assert_eq!(written.len(), source.read_raw(path)?.len());
    assert_eq!(lz::decompress(&written)?, gapped);
    let changed = gx_formats::disc_writer::diff_images(&iso, &patched)?;
    assert_eq!(changed.len(), 1);

    // A resize that breaks the budget (here: past the retail COLI maximum) is
    // rejected before anything is written.
    project.insert_coli_gap(gx_track::budget::RETAIL_LIMITS.coli_decompressed & !31)?;
    let rejected = temporary.path().join("rejected.iso");
    assert!(matches!(
        project.patch_iso(&iso, &rejected),
        Err(gx_project::ProjectError::Budget(_))
    ));
    assert!(!rejected.exists());
    Ok(())
}

#[test]
fn relocates_an_outgrown_appended_track_coli_into_unused_disc_space() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    project.append_track_graph(false)?;
    let appended = project.export_coli_bytes();

    let patched = temporary.path().join("appended.iso");
    project.patch_iso(&iso, &patched)?;
    let source = Disc::open(&iso)?;
    let output = Disc::open(&patched)?;
    let path = b"stage/COLI_COURSE01.lz";
    let old = source.find_raw(path).unwrap();
    let new = output.find_raw(path).unwrap();
    assert!(new.size > old.size, "the unscrubbed copy must outgrow the extent");
    assert_ne!(new.offset, old.offset);
    assert_eq!(lz::decompress(&output.read_raw(path)?)?, appended);
    // Every other FST entry is unchanged.
    for (before, after) in source.files().iter().zip(output.files()) {
        if before.raw_path != path {
            assert_eq!(before, after);
        }
    }
    Ok(())
}

#[test]
fn recompiles_course01_checkpoints_from_curves() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let before = project.coli.checkpoint_plane_positions()?;
    let original = project.export_coli_bytes();
    assert_eq!(project.recompile_checkpoints()?, 136);
    let after = project.coli.checkpoint_plane_positions()?;
    assert_eq!(before.len(), after.len());
    for (a, b) in before.iter().zip(&after) {
        assert!((0..3).all(|i| (a[i] - b[i]).abs() < 0.01), "{a:?} vs {b:?}");
    }
    let compiled = project.export_coli_bytes();
    assert_eq!(compiled.len(), original.len());
    assert_ne!(compiled, original);
    assert_eq!(
        gx_formats::coli_relocation::relocation_sites(&compiled)?,
        gx_formats::coli_relocation::relocation_sites(&original)?
    );
    Ok(())
}

#[test]
fn generates_and_packages_a_stadium_loop_in_slot_1() -> TestResult {
    use gx_track::checkpoints::compile;
    use gx_track::curve::SegmentCurves;
    use gx_track::generate::LoopParams;
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let original = project.export_coli_bytes();
    project.generate_track(&LoopParams::default().stadium().unwrap())?;
    let generated = project.export_coli_bytes();
    assert_eq!(&generated[..original.len()][0xe8..], &original[0xe8..], "old bytes stay in place");

    let coli = &project.coli;
    assert_eq!(coli.header().track_nodes.count, 64);
    let length = coli.track_length_value()?;
    assert!((f64::from(length) - LoopParams::default().lap_length()).abs() < 0.5, "{length}");
    coli.validate_bounds()?;
    // Local grid lists: every node is listed somewhere, node 0 only near the start.
    let grid = coli.checkpoint_grid()?;
    let lists: Vec<Vec<u16>> = (0..64).map(|cell| grid.get(cell).unwrap().indices().collect()).collect();
    for node in 0..64u16 {
        assert!(lists.iter().any(|list| list.contains(&node)), "node {node} unlisted");
    }
    assert!(lists.iter().filter(|list| list.contains(&0)).count() <= 8);
    // Checkpoints recompiled from the written curves are byte-identical.
    let word = |offset: usize| u32::from_be_bytes(generated[offset..offset + 4].try_into().unwrap()) as usize;
    let nodes = word(0x0c);
    let segment = word(nodes + 8);
    let curves = SegmentCurves::read(&generated, segment)?;
    let mut distance = 0.0;
    for node in 0..64 {
        let record = word(nodes + node * 12 + 4);
        let float = |offset: usize| f32::from_bits(word(offset) as u32);
        assert_eq!(word(nodes + node * 12 + 8), segment);
        let compiled = compile(&curves, float(record), float(record + 4), distance);
        assert_eq!(&compiled.to_bytes([1, 1, 0, 0])[..], &generated[record..record + 0x50], "node {node}");
        distance = compiled.distance_end;
    }
    assert_eq!(distance, length);
    let position = curves.translation(0.0);
    assert!((position[1] - 600.0).abs() < 1e-3);

    let patched = temporary.path().join("loop.iso");
    project.patch_iso(&iso, &patched)?;
    let output = Disc::open(&patched)?;
    assert_eq!(lz::decompress(&output.read_raw(b"stage/COLI_COURSE01.lz")?)?, generated);
    Ok(())
}

#[test]
fn builds_generated_road_barriers_and_hides_retail_models() -> TestResult {
    use gx_track::generate::LoopParams;
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let gma_asset = |project: &ProjectFolder| {
        let asset = project.assets.iter().find(|a| a.name == "stage/st01.gma.lz").unwrap();
        lz::decompress(&asset.bytes).unwrap()
    };
    let before = gma_asset(&project);
    let visuals = gx_project::LoopVisuals {
        road: ("C01_ROAD01".into(), 1),
        barrier: Some(("C01_GUARDRAIL01".into(), 0)),
        hide: vec!["C01_ROAD02".into(), "C01_GUARDRAIL02".into()],
        sections: 192,
        pit: None,
        surface: None,
        road_unlit: false,
        undrawn: Vec::new(),
        tube_undrawn: Vec::new(),
        barrier_undrawn: Vec::new(),
        custom: Default::default(),
    };
    let track = LoopParams::default().stadium().unwrap();
    let size = project.generate_visuals(&track, &visuals)?;
    let after = gma_asset(&project);
    assert_eq!(after.len(), size);
    let old = gx_formats::gma::named_models(&before)?;
    let new = gx_formats::gma::named_models(&after)?;
    assert_eq!(old.len(), new.len());
    for ((name, s0, e0), (_, s1, e1)) in old.iter().zip(&new) {
        let (a, b) = (&before[*s0..*e0], &after[*s1..*e1]);
        match name.as_str() {
            "C01_ROAD01" | "C01_GUARDRAIL01" => {
                assert_eq!(gx_formats::gcmf::submesh_ranges(b)?.len(), 1, "{name}");
                // The template's texture configs are kept.
                let header = u32::from_be_bytes(a[0x20..0x24].try_into().unwrap()) as usize;
                assert_eq!(&a[0x40..header], &b[0x40..header], "{name}");
            }
            "C01_ROAD02" | "C01_GUARDRAIL02" => assert_eq!(b.len(), 0x40, "{name}"),
            _ => assert_eq!(a, b, "{name}"),
        }
    }
    let missing = gx_project::LoopVisuals { road: ("NO_SUCH_MODEL".into(), 1), ..visuals };
    assert!(project.generate_visuals(&track, &missing).is_err());

    project.patch_iso(&iso, temporary.path().join("road.iso"))?;
    Ok(())
}

#[test]
fn a_pipe_track_draws_a_tube_without_barriers_and_still_patches() -> TestResult {
    use gx_track::generate::{LoopParams, Shape};
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let model = |project: &ProjectFolder, name: &str| {
        let asset = project.assets.iter().find(|a| a.name == "stage/st01.gma.lz").unwrap();
        let gma = lz::decompress(&asset.bytes).unwrap();
        let (_, start, end) = gx_formats::gma::named_models(&gma).unwrap().into_iter().find(|m| m.0 == name).unwrap();
        gma[start..end].to_vec()
    };
    let visuals = gx_project::LoopVisuals {
        road: ("C01_ROAD01".into(), 1),
        barrier: Some(("C01_GUARDRAIL01".into(), 0)),
        hide: vec![],
        sections: 192,
        pit: None,
        surface: None,
        road_unlit: false,
        undrawn: Vec::new(),
        tube_undrawn: Vec::new(),
        barrier_undrawn: Vec::new(),
        custom: Default::default(),
    };
    let mut sizes = Vec::new();
    for (name, shape) in [("road", Shape::Road), ("pipe", Shape::Pipe { radius: gx_track::generate::PIPE_RADIUS })] {
        let path = temporary.path().join(name);
        ProjectFolder::import_iso(&iso, &path, 1)?;
        let mut project = ProjectFolder::load(&path)?;
        let guardrail = model(&project, "C01_GUARDRAIL01");
        let track = LoopParams::default().stadium().unwrap().with_shape(shape)?;
        project.generate_track(&track)?;
        project.generate_visuals(&track, &visuals)?;
        let barrier = model(&project, "C01_GUARDRAIL01");
        if shape == Shape::Road {
            assert!(barrier != guardrail && barrier.len() > 0x40, "road gets generated barriers");
        } else {
            assert_eq!(barrier.len(), 0x40, "{name}: tubes have no barriers, and the retail one is hidden");
        }
        sizes.push(model(&project, "C01_ROAD01").len());
        project.patch_iso(&iso, temporary.path().join(format!("{name}.iso")))?;
    }
    assert!(sizes[1] > 8 * sizes[0], "the tube has 16 sides where road has one: {sizes:?}");
    // Pads follow a whole-lap tube's wall: a dash plate on it builds and patches.
    let path = temporary.path().join("effects");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let track = LoopParams::default().stadium().unwrap().with_shape(Shape::Pipe { radius: gx_track::generate::PIPE_RADIUS })?;
    let effects = gx_track::generate::Effects {
        dash: vec![gx_track::generate::DashPlate { at: 500.0, lateral: 0.5, length: 20.0, width: 20.0, hidden: false }],
        recover: vec![],
        ..Default::default()
    };
    let report = project.build_generated_track(&track, &effects, &gx_project::TrackVisuals::course01_default(), None)?;
    assert_eq!(report.dash, 1);
    project.patch_iso(&iso, temporary.path().join("effects.iso"))?;
    Ok(())
}

#[test]
fn surface_patches_draw_retail_art_imported_from_other_stages() -> TestResult {
    use gx_formats::{coli_layout, gcmf, gma, stage_tpl};
    use gx_track::generate::{Effects, LoopParams, SurfacePatch};
    let Some((_, iso)) = required_retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("surface-art");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let stage = |project: &ProjectFolder, ext: &str| lz::decompress(&project.assets.iter().find(|a| a.name == format!("stage/st01.{ext}.lz")).unwrap().bytes).unwrap();
    let original_textures = stage_tpl::File::parse(&stage(&project, "tpl"))?.descriptors().len();
    let track = LoopParams::default().stadium()?;
    let patch = |layer, from: f32| SurfacePatch { layer, from, to: from + 60.0, lateral: 0.0, width: 24.0, hidden: false };
    let effects = Effects {
        surfaces: vec![
            patch(coli_layout::SURFACE_JUMP, 400.0),
            patch(coli_layout::SURFACE_SLIP, 600.0),
            patch(coli_layout::SURFACE_DIRT, 800.0),
            patch(coli_layout::SURFACE_DAMAGE, 1000.0),
            patch(9, 1200.0),
        ],
        ..Effects::default()
    };
    let visuals = gx_project::TrackVisuals { surface_art: Some(iso.clone()), ..gx_project::TrackVisuals::course01_default() };
    let report = project.build_generated_track(&track, &effects, &visuals, None)?;
    assert!(report.surface_polygons >= 10);

    let tpl = stage(&project, "tpl");
    let file = stage_tpl::File::parse(&tpl)?;
    let gma_bytes = stage(&project, "gma");
    let models = gma::named_models(&gma_bytes)?;
    let (_, start, end) = models.iter().find(|m| m.0 == "C01_ROAD07").unwrap();
    let carrier = &gma_bytes[*start..*end];
    let disc = Disc::open(&iso)?;
    // One submesh per art layer (layer 9 has none), each sampling textures
    // imported after the original ones, byte-identical to the source chain.
    for (submesh, art) in gx_project::SURFACE_ART.iter().enumerate() {
        let ours = gcmf::SourceMaterial::from_model(carrier, submesh)?;
        let source_gma = lz::decompress(&disc.read_raw(format!("stage/st{:02}.gma.lz", art.stage).as_bytes())?)?;
        let source_tpl = lz::decompress(&disc.read_raw(format!("stage/st{:02}.tpl.lz", art.stage).as_bytes())?)?;
        let source_file = stage_tpl::File::parse(&source_tpl)?;
        let (_, s, e) = gma::named_models(&source_gma)?.into_iter().find(|m| m.0 == art.model).unwrap();
        let theirs = gcmf::SourceMaterial::from_model(&source_gma[s..e], art.submesh)?;
        assert_eq!(&ours.header[0x1c..0x20], &theirs.header[0x1c..0x20], "{}: vertex form", art.model);
        for (a, b) in ours.textures().into_iter().zip(theirs.textures()) {
            assert!(usize::from(a) >= original_textures, "{}: texture {a} was imported", art.model);
            let d = &source_file.descriptors()[usize::from(b)];
            let len = stage_tpl::cmpr_chain_len(d.width, d.height, d.auxiliary).unwrap();
            assert_eq!(&file.descriptor_data(usize::from(a)).unwrap()[..len], &source_file.descriptor_data(usize::from(b)).unwrap()[..len]);
        }
    }
    assert_eq!(gcmf::submesh_ranges(carrier)?.len(), gx_project::SURFACE_ART.len());
    let (_, start, end) = models.iter().find(|m| m.0 == "C01_ROAD02").unwrap();
    assert_eq!(end - start, 0x40, "no recover lanes: the pit carrier stays empty");

    // The grown TPL patches into its own slot within the retail budget.
    let patched = temporary.path().join("surface-art.iso");
    project.patch_iso(&iso, &patched)?;
    let reimported = temporary.path().join("reimported");
    ProjectFolder::import_iso(&patched, &reimported, 1)?;
    assert_eq!(stage(&ProjectFolder::load(&reimported)?, "tpl"), tpl);

    // Without an art source the carrier is emptied.
    let mut plain = ProjectFolder::load(&path)?;
    plain.build_generated_track(&track, &effects, &gx_project::TrackVisuals::course01_default(), None)?;
    let gma_bytes = stage(&plain, "gma");
    let (_, start, end) = gma::named_models(&gma_bytes)?.into_iter().find(|m| m.0 == "C01_ROAD07").unwrap();
    assert_eq!(end - start, 0x40);
    Ok(())
}

#[test]
fn a_pipe_section_builds_with_pads_on_road_and_on_its_wall() -> TestResult {
    use gx_track::generate::{DashPlate, Effects, LoopParams, Shape, ShapeSection};
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let track = LoopParams::default()
        .stadium()
        .unwrap()
        .with_sections(&[ShapeSection { from: 1000.0, to: 2000.0, shape: Shape::Pipe { radius: 60.0 }, transition: gx_track::generate::DEFAULT_TRANSITION, hidden: false, sizes: Vec::new() }])?;
    let dash = |at: f32| Effects { dash: vec![DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }], recover: vec![], ..Default::default() };
    let path = temporary.path().join("section");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let visuals = gx_project::TrackVisuals::course01_default();
    // A plate on the road and one on the pipe wall both build.
    let report = project.build_generated_track(&track, &dash(500.0), &visuals, None)?;
    assert_eq!(report.dash, 1);
    let inside = Effects { dash: vec![DashPlate { at: 1500.0, lateral: 0.5, length: 20.0, width: 20.0, hidden: false }], recover: vec![], ..Default::default() };
    let wall = temporary.path().join("wall");
    ProjectFolder::import_iso(&iso, &wall, 1)?;
    assert_eq!(ProjectFolder::load(&wall)?.build_generated_track(&track, &inside, &visuals, None)?.dash, 1);
    // Road stays lit; the tube and troughs are a second, unlit submesh with
    // white material, as retail Long Pipe draws its pipe walls (flags 1).
    let gma = lz::decompress(&project.assets.iter().find(|a| a.name == "stage/st01.gma.lz").unwrap().bytes)?;
    let (_, start, end) = gx_formats::gma::named_models(&gma)?.into_iter().find(|m| m.0 == "C01_ROAD01").unwrap();
    let road = &gma[start..end];
    let submeshes = gx_formats::gcmf::submesh_ranges(road)?;
    assert_eq!(submeshes.len(), 2);
    assert_eq!(road[submeshes[0].start + 3] & 1, 0, "road is lit");
    assert_eq!(road[submeshes[1].start + 3] & 1, 1, "tube is unlit");
    assert_eq!(&road[submeshes[1].start + 4..submeshes[1].start + 12], &[0xff; 8]);
    project.patch_iso(&iso, temporary.path().join("section.iso"))?;
    Ok(())
}

#[test]
fn patch_refuses_more_generated_nodes_than_the_destination_slot_allows() -> TestResult {
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let project_path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &project_path, 1)?;
    let mut project = ProjectFolder::load(&project_path)?;
    let layout: gx_track::layout::Layout = serde_json::from_str(&fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/layouts/demo-circuit.json"),
    )?)?;
    project.generate_track(&layout.track()?)?;
    assert_eq!(project.coli.track_nodes_bytes()?.len() / 12, 114);

    let rejected = temporary.path().join("slot1.iso");
    let error = project.patch_iso(&iso, &rejected).unwrap_err().to_string();
    assert!(error.contains("slot 1 allows at most 107"), "{error}");
    assert!(!rejected.exists());
    Ok(())
}

#[test]
fn course_names_match_the_retail_cup_table() -> TestResult {
    let Some((_, iso)) = required_retail() else { return Ok(()) };
    let disc = Disc::open(&iso)?;
    let rel = gx_formats::line::decode_main_rel(&disc.read("enemy_line/line__.bin")?, gx_formats::line::Region::Int)?;
    let be = |at: usize| u32::from_be_bytes(rel[at..at + 4].try_into().unwrap());
    let (table, section) = (be(0x10) as usize, 4usize);
    let data = (be(table + 8 * section) & !1) as usize;
    let cups = &rel[data + 0x8230..data + 0x8230 + 0x84];
    let mut named = 0;
    for (index, cup) in gx_track::courses::CUPS.iter().enumerate() {
        for race in 0..6 {
            let at = (index + 1) * 12 + race * 2;
            let id = i16::from_be_bytes([cups[at], cups[at + 1]]);
            if id < 0 {
                continue;
            }
            let (named_cup, _) = gx_track::courses::course_name(id as u8).unwrap_or_else(|| panic!("slot {id} unnamed"));
            assert_eq!(named_cup, *cup, "slot {id}");
            named += 1;
        }
    }
    assert_eq!(named, 26);
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn build_generated_track_reproduces_the_accepted_slot9_build() -> TestResult {
    let Some((_, iso)) = required_retail() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("course01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let layout: gx_track::layout::Layout =
        serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let slot = gx_track::CourseSlot::new(9)?;
    let track = layout.capped(gx_project::max_generated_nodes(slot)).track()?;
    let report = project.build_generated_track(&track, &layout.effects, &gx_project::TrackVisuals::course01_default(), Some(slot))?;
    assert_eq!((report.nodes, report.dash, report.recover), (114, 2, 1));
    // Since 2026-12-29 the racers' list of pads is this track's own; without
    // it the file is 0b843ce3… as before.
    assert_eq!(sha256_hex(project.coli.bytes()), "bda1978f8d0cd2db138632a3a3df0ad4ebd2f42a9b207d5008d0263cc73ec9f3");
    let asset = |name: &str| sha256_hex(&project.assets.iter().find(|a| a.name == name).unwrap().bytes);
    // The accepted build (2b6e76bf…) with the road submesh drawn unlit, as
    // slot 9's venue draws its roads (flags 1, white): only those 12 header
    // bytes differ; reverting them reproduces 2b6e76bf….
    // Since 2026-12-29 the recover lanes (`C01_ROAD02`) reach exactly to their
    // ends and lie on the road as drawn; every other model is as it was
    // (4c78aeab…).
    assert_eq!(asset("stage/st01.gma.lz"), "5cf2de8d2a3f8b7822764a9d8ae42dfd0f7be67efbac21db79d64c59a9d4ba86");
    // The minimap textures: since 2026-10-06 the band is the road's own
    // width through the map camera (was 8 pixels to each side; 27aeed6a…),
    // accepted in race g8. Since 2026-12-27 pictures no model uses are left
    // out, and ten COLI values differ by rounding (under 1e-14).
    assert_eq!(asset("stage/st01.tpl.lz"), "953b601a1c34b80c8472e363c193eff3b486440173e2e06c1198c4ddf8cddf1b");
    assert_eq!(asset("stage/selst01.gma.lz"), "f1214777d953ec0b63a9f236d5e445ffd9015d812812dad901673a63288f8137");
    Ok(())
}

/// A track too large for its slot's map camera is built with a camera of its
/// own on the disc, one that fits leaves the game's module as it is, and the
/// courses built onto a disc before it keep theirs.
#[test]
fn a_large_track_gets_a_map_camera_of_its_own() -> TestResult {
    use gx_formats::{line, minimap};
    let Some((_, iso)) = required_retail() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let small: gx_track::layout::Layout =
        serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let mut large = small.clone();
    for p in &mut large.points {
        (p.x, p.z) = (p.x * 6.0, p.z * 6.0);
    }
    large.effects = Default::default();
    let workspace = gx_project::TrackWorkspace::create(&iso, &dir.path().join("track"), &small)?;
    let visuals = gx_project::TrackVisuals::course01_default();
    let rel = |path: &std::path::Path| -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
        let file = Disc::open(path)?.read("enemy_line/line__.bin")?;
        let rel = line::decode_main_rel(&file, line::Region::Int)?;
        Ok((file, rel))
    };
    let (file, retail) = rel(&iso)?;
    let [nine, seven] = [9, 7].map(|k| gx_track::CourseSlot::new(k).unwrap());
    let first = workspace.build(&large, nine, &iso, &visuals, "large")?;
    let (own_file, own) = rel(&first.iso)?;
    assert_eq!((own_file.len(), own.len()), (file.len(), retail.len()));
    let camera = minimap::camera(&own, 9)?;
    let line = gx_track::minimap::centreline(&large.track()?);
    assert!(!gx_track::minimap::frames(&line, &minimap::camera(&retail, 9)?));
    assert!(gx_track::minimap::frames(&line, &camera), "{camera:?}");
    assert!(first.report.minimap_extent.iter().all(|v| v.abs() < 1.0), "{:?}", first.report.minimap_extent);
    let changed: Vec<usize> = (0..own.len()).filter(|&i| own[i] != retail[i]).collect();
    assert!(!changed.is_empty() && changed[changed.len() - 1] - changed[0] < 0x1c, "one record only");
    // The next course on that disc keeps the first one's camera.
    let second = workspace.build(&small, seven, &first.iso, &visuals, "second")?;
    let (_, both) = rel(&second.iso)?;
    assert_eq!((minimap::camera(&both, 9)?, minimap::camera(&both, 7)?), (camera, minimap::camera(&retail, 7)?));
    fs::remove_file(&second.iso)?;
    // A small track in the slot again: the game's own camera again.
    let third = workspace.build(&small, nine, &first.iso, &visuals, "third")?;
    assert_eq!(rel(&third.iso)?.1, retail);
    fs::remove_file(&first.iso)?;
    fs::remove_file(&third.iso)?;
    let plain = workspace.build(&small, nine, &iso, &visuals, "plain")?;
    assert_eq!(rel(&plain.iso)?.0, file);
    Ok(())
}

#[test]
fn track_workspace_builds_a_patchable_iso() -> TestResult {
    let Some((_, iso)) = required_retail() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let layout: gx_track::layout::Layout =
        serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let reopened = gx_project::TrackWorkspace::open(&root)?;
    assert_eq!(reopened.load_layout()?, layout);
    let slot = gx_track::CourseSlot::new(9)?;
    let visuals = gx_project::TrackVisuals::course01_default();
    let built = workspace.build(&layout, slot, &iso, &visuals, "t1")?;
    assert_eq!(built.iso, root.join("builds").join("09-t1.iso"));
    assert_eq!(fs::metadata(&built.iso)?.len(), fs::metadata(&iso)?.len());
    let disc = Disc::open(&built.iso)?;
    let coli = lz::decompress(&disc.read("stage/COLI_COURSE09.lz")?)?;
    // Since 2026-10-07 a board object per boost pad draws the project's own
    // board model (was 5890caea…: the venue's `DASH01_BOARD` objects moved,
    // which Lightning, this slot's venue, has no model for). Since 2026-12
    // the height machines fall off at follows the track (one value, 0xfc).
    // Since 2026-12-28 the slot's own sky is built in: two objects more;
    // without them the file is ee6a85e3… as before.
    assert_eq!(built.report.sky.as_ref().map(|sky| (sky.layers, sky.objects)), Some((2, 2)));
    // Since 2026-12-29 the racers' list of pads is this track's own; without
    // it the file is d1747f06… as before.
    assert_eq!(sha256_hex(&coli), "c33e3fac9c04d0cce8746cd426320a161c0db7283ec2c106cf1566c8a8888ae3");
    // build_refuses_existing_output
    assert!(workspace.build(&layout, slot, &iso, &visuals, "t1").is_err());
    // a moved start line is refused before any output is written
    let mut moved = layout.clone();
    moved.points[0].x = 5.0;
    assert!(workspace.build(&moved, slot, &iso, &visuals, "t2").is_err());
    assert!(!root.join("builds").join("09-t2.iso").exists());
    Ok(())
}

#[test]
fn a_course_pack_rebuilds_the_built_files_from_the_disc_and_holds_no_game_data() -> TestResult {
    let Some((_, iso)) = required_retail() else { return Ok(()) };
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("track");
    let layout: gx_track::layout::Layout =
        serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json"))?;
    let workspace = gx_project::TrackWorkspace::create(&iso, &root, &layout)?;
    let slot = gx_track::CourseSlot::new(9)?;
    let visuals = gx_project::TrackVisuals::course01_default();
    let info = gx_project::pack::PackInfo { name: "Demo Loop".into(), author: "gx-forge tests".into(), about: String::new() };
    let pack = workspace.export_pack(&layout, slot, &iso, &visuals, &info)?;
    assert_eq!((pack.course, pack.game.as_str()), (9, "GFZE01"));
    assert!(pack.files.iter().any(|f| f.path == "stage/COLI_COURSE09.lz"), "{:?}", pack.files.iter().map(|f| &f.path).collect::<Vec<_>>());
    // Written and read back, it rebuilds exactly what an ISO build writes.
    let text = serde_json::to_vec(&pack)?;
    let read = gx_project::pack::CoursePack::read(&text)?;
    let disc = Disc::open(&iso)?;
    let rebuilt = read.apply(&disc)?;
    let built = workspace.build(&layout, slot, &iso, &visuals, "pack")?;
    let patched = Disc::open(&built.iso)?;
    for (path, bytes, written) in &rebuilt {
        // (The racing line of the computer's machines is not compressed.)
        let plain = |stored: &[u8]| if path.ends_with(".lz") { lz::decompress(stored) } else { Ok(stored.to_vec()) };
        assert_eq!(&plain(&patched.read(path)?)?, bytes, "{path}: the pack and the ISO build agree");
        assert_eq!(&plain(written)?, bytes);
    }
    // Most of it is copied from the disc: the track's own bytes are a part.
    let total: usize = pack.files.iter().map(|f| f.size).sum();
    let own: usize = pack.files.iter().flat_map(|f| &f.parts).map(|p| match p {
        gx_project::pack::Part::Data { data } => gx_project::pack::unbase64(data).unwrap().len(),
        _ => 0,
    }).sum();
    assert!(own < total / 2, "own {own} of {total}");
    // The same track packs to the same fingerprint; another disc file breaks it.
    assert_eq!(workspace.export_pack(&layout, slot, &iso, &visuals, &info)?.fingerprint, pack.fingerprint);
    let mut tampered = pack.clone();
    tampered.base[0].sha1 = "0".repeat(40);
    assert!(tampered.apply(&disc).is_err());
    assert!(workspace.export_pack(&layout, slot, &iso, &visuals, &gx_project::pack::PackInfo { name: "Ünicode".into(), ..info }).is_err());
    eprintln!("pack: {} files, {} bytes of JSON, {own} own of {total}", pack.files.len(), text.len());
    Ok(())
}

/// Opaque submeshes of every stage model named `*ROAD*`: (lit, unlit).
fn road_lighting(gma: &[u8]) -> (usize, usize) {
    let (mut lit, mut unlit) = (0, 0);
    for (name, start, end) in gx_formats::gma::named_models(gma).unwrap() {
        let model = &gma[start..end];
        if !name.contains("ROAD") || model.len() <= 0x40 {
            continue;
        }
        let opaque = u16::from_be_bytes(model[0x1a..0x1c].try_into().unwrap()) as usize;
        for range in gx_formats::gcmf::submesh_ranges(model).unwrap().into_iter().take(opaque) {
            if model[range.start + 3] & 1 == 1 { unlit += 1 } else { lit += 1 }
        }
    }
    (lit, unlit)
}

#[test]
fn unlit_road_slots_are_the_venues_that_draw_their_roads_unlit() -> TestResult {
    let Some((files, _)) = required_retail() else {
        return Ok(());
    };
    for &slot in gx_track::RETAIL_COURSE_SLOTS {
        let gma = lz::decompress(&read(&files, &format!("stage/st{slot:02}.gma.lz")))?;
        let (lit, unlit) = road_lighting(&gma);
        let slot = gx_track::CourseSlot::new(slot.into())?;
        assert_eq!(gx_project::road_unlit(slot), unlit > lit, "slot {}: {lit} lit, {unlit} unlit road submeshes", slot.get());
    }
    Ok(())
}

#[test]
fn a_generated_road_is_unlit_on_a_slot_whose_venue_draws_roads_unlit() -> TestResult {
    use gx_track::generate::{LoopParams, Shape, ShapeSection};
    let Some((_, iso)) = required_retail() else {
        return Ok(());
    };
    let temporary = tempfile::tempdir()?;
    let track = LoopParams::default().stadium().unwrap();
    let piped = track.clone().with_sections(&[ShapeSection { from: 1000.0, to: 2000.0, shape: Shape::Pipe { radius: 60.0 }, transition: gx_track::generate::DEFAULT_TRANSITION, hidden: false, sizes: Vec::new() }])?;
    // (destination slot, track, expected per-submesh unlit flags of C01_ROAD01)
    for (name, slot, track, expected) in [("mute", 1, &track, vec![0]), ("lightning", 9, &track, vec![1]), ("lightning-pipe", 9, &piped, vec![1])] {
        let path = temporary.path().join(name);
        ProjectFolder::import_iso(&iso, &path, 1)?;
        let mut project = ProjectFolder::load(&path)?;
        project.build_generated_track(track, &Default::default(), &gx_project::TrackVisuals::course01_default(), Some(gx_track::CourseSlot::new(slot)?))?;
        let gma = lz::decompress(&project.assets.iter().find(|a| a.name == "stage/st01.gma.lz").unwrap().bytes)?;
        let (_, start, end) = gx_formats::gma::named_models(&gma)?.into_iter().find(|m| m.0 == "C01_ROAD01").unwrap();
        let road = &gma[start..end];
        let flags: Vec<u8> = gx_formats::gcmf::submesh_ranges(road)?.iter().map(|r| road[r.start + 3] & 1).collect();
        assert_eq!(flags, expected, "{name}");
    }
    Ok(())
}

/// Milestone 4 step 2 end to end: edit the imported course, patch the ISO
/// (the grown COLI is relocated by the disc writer), import the slot from the
/// patched ISO again and read the edited graph back; another course's COLI
/// on the disc is untouched.
#[test]
fn edited_retail_courses_survive_iso_patching_and_reimport() -> TestResult {
    use gx_track::edit::{EditOp, EditOptions};
    let Some((_files, iso)) = required_retail() else {
        return Ok(());
    };
    let ops: Vec<EditOp> = serde_json::from_str(
        r#"[{"op":"translate_root","root":0,"delta":[120,15,-60]},{"op":"scale_width","root":0,"factor":1.2}]"#,
    )?;
    let temporary = tempfile::tempdir()?;
    let original = Disc::open(&iso)?;
    for slot in [5u8, 16] {
        let project_path = temporary.path().join(format!("course-{slot:02}"));
        ProjectFolder::import_iso(&iso, &project_path, slot)?;
        let mut project = ProjectFolder::load(&project_path)?;
        let retail = gx_formats::coli_layout::read_track_graph(project.coli.bytes())?;
        let report = project.edit_track_graph(&ops, EditOptions { allow_stale: true })?;
        assert_eq!(report.edit.roots_touched, [0]);
        let patched = temporary.path().join(format!("edited-{slot:02}.iso"));
        project.patch_iso_into_slot(&iso, &patched, gx_track::CourseSlot::new(u16::from(slot))?)?;

        let again = temporary.path().join(format!("again-{slot:02}"));
        ProjectFolder::import_iso(&patched, &again, slot)?;
        let reloaded = ProjectFolder::load(&again)?;
        assert_eq!(reloaded.coli.bytes(), project.coli.bytes(), "slot {slot}: COLI survives the disc byte for byte");
        let graph = gx_formats::coli_layout::read_track_graph(reloaded.coli.bytes())?;
        assert_eq!(graph.roots.len(), retail.roots.len());
        assert_ne!(graph.nodes[0].checkpoints, retail.nodes[0].checkpoints, "slot {slot}");
        reloaded.coli.validate_bounds()?;

        let output = Disc::open(&patched)?;
        for other in ["stage/COLI_COURSE03.lz", "stage/COLI_COURSE36.lz"] {
            assert_eq!(output.read_raw(other.as_bytes())?, original.read_raw(other.as_bytes())?, "{other}");
        }
    }
    Ok(())
}
