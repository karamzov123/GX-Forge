//! Milestone 4: retail scenery follows track-graph edits
//! (`gx_project::follow`), against retail bytes (skipped without
//! `GX_RETAIL_FILES` / `GX_RETAIL_ISO`).

use gx_formats::coli_layout::{dynamic_objects, read_track_graph, static_polygons};
use gx_formats::{gcmf, gma, lz};
use gx_project::ProjectFolder;
use gx_project::follow::{RADIUS, follow_track_edit, on_road};
use gx_track::edit::{EditOp, EditOptions, edit_track};
use gx_track::warp::TrackWarp;
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn retail() -> Option<(PathBuf, PathBuf)> {
    match (std::env::var_os("GX_RETAIL_FILES"), std::env::var_os("GX_RETAIL_ISO")) {
        (Some(files), Some(iso)) => Some((PathBuf::from(files), PathBuf::from(iso))),
        _ if std::env::var("GX_REQUIRE_RETAIL").as_deref() == Ok("1") => panic!("GX_RETAIL_FILES and GX_RETAIL_ISO are required"),
        _ => None,
    }
}

fn raise_all(roots: usize, dy: f32) -> Vec<EditOp> {
    let ops: Vec<String> = (0..roots).map(|r| format!(r#"{{"op":"translate_root","root":{r},"delta":[0,{dy},0]}}"#)).collect();
    serde_json::from_str(&format!("[{}]", ops.join(","))).unwrap()
}

fn stage_gma(project: &ProjectFolder) -> Vec<u8> {
    let name = format!("stage/st{:02}.gma.lz", project.target_slot.get());
    lz::decompress(&project.assets.iter().find(|a| a.name == name).expect("stage gma").bytes).unwrap()
}

fn model<'a>(gma_bytes: &'a [u8], name: &str) -> &'a [u8] {
    let (_, start, end) = gma::named_models(gma_bytes).unwrap().into_iter().find(|m| m.0 == name).unwrap();
    &gma_bytes[start..end]
}

/// Raising every root lifts everything that follows by exactly the same
/// amount, on every retail course; nothing else changes.
#[test]
fn raising_every_root_lifts_the_road_scenery_of_every_retail_course() -> TestResult {
    let Some((files, _)) = retail() else { return Ok(()) };
    let stage = files.join("stage");
    let mut courses = 0;
    let (mut models, mut objects, mut polygons) = (0, 0, 0);
    for n in 0..60u32 {
        let path = stage.join(format!("COLI_COURSE{n:02}.lz"));
        if !path.exists() {
            continue;
        }
        courses += 1;
        let coli = lz::decompress(&std::fs::read(&path)?)?;
        let gma_bytes = lz::decompress(&std::fs::read(stage.join(format!("st{n:02}.gma.lz")))?)?;
        let before = read_track_graph(&coli)?;
        let (edited, _) = edit_track(&coli, &raise_all(before.roots.len(), 30.0), EditOptions { allow_stale: true })?;
        let after = read_track_graph(&edited)?;
        let followed = follow_track_edit(&before, &after, &edited, Some(&gma_bytes))?;
        let (out, moved_gma, report) = (followed.coli, followed.gma, followed.report);
        assert_eq!(out.len(), edited.len(), "course {n}: same length unless grids were rebuilt");
        assert!(!report.static_rebuilt, "course {n}: a lift stays in its cells");
        let moved_gma = moved_gma.unwrap_or_else(|| gma_bytes.clone());
        assert_eq!(moved_gma.len(), gma_bytes.len());
        for (name, start, end) in gma::named_models(&gma_bytes)? {
            let (old, new) = (&gma_bytes[start..end], &moved_gma[start..end]);
            if !report.models.contains(&name) {
                assert_eq!(old, new, "course {n}: {name} did not follow and must keep its bytes");
                continue;
            }
            for (a, b) in gcmf::vertex_positions(old)?.iter().zip(gcmf::vertex_positions(new)?) {
                let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                assert!(d[0].abs() < 0.02 && (d[1] - 30.0).abs() < 0.02 && d[2].abs() < 0.02, "course {n} {name}: {a:?} -> {b:?}");
            }
        }
        for (a, b) in dynamic_objects(&edited)?.iter().zip(dynamic_objects(&out)?) {
            if report.objects.contains(&a.index) {
                assert!((b.translation[1] - a.translation[1] - 30.0).abs() < 0.02, "course {n} object {}", a.index);
                assert!((b.translation[0] - a.translation[0]).abs() < 0.02 && (b.translation[2] - a.translation[2]).abs() < 0.02);
            } else {
                assert_eq!(a.translation, b.translation);
            }
        }
        let (_, old_polygons) = static_polygons(&edited)?;
        let (_, new_polygons) = static_polygons(&out)?;
        let mut lifted = 0;
        for (a, b) in old_polygons.iter().zip(&new_polygons) {
            if a.vertices != b.vertices {
                lifted += 1;
                for (p, q) in a.vertices.iter().zip(&b.vertices) {
                    assert!((q[1] - p[1] - 30.0).abs() < 0.02 && (q[0] - p[0]).abs() < 0.02, "course {n} polygon {}", a.index);
                }
            }
        }
        assert_eq!(lifted, report.polygons, "course {n}");
        models += report.models.len();
        objects += report.objects.len();
        polygons += report.polygons;
        println!("course {n:02}: {} models, {} objects, {} polygons, {} left in place", report.models.len(), report.objects.len(), report.polygons, report.skipped.len());
    }
    assert_eq!(courses, 37);
    println!("{models} models, {objects} objects, {polygons} polygons followed");
    assert!(models > 300 && objects > 50 && polygons > 500);
    Ok(())
}

/// A width edit squeezes the road scenery across the road only: re-located
/// on the edited road, every moved vertex keeps its road coordinates
/// (lateral in widths, height). Untouched roots keep their bytes.
#[test]
fn narrowing_twist_road_keeps_the_scenery_in_road_coordinates() -> TestResult {
    let Some((_, iso)) = retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let (coli_before, gma_before) = (project.coli.bytes().to_vec(), stage_gma(&project));
    let ops: Vec<EditOp> = serde_json::from_str(r#"[{"op":"scale_width","root":1,"factor":0.5}]"#)?;
    let report = project.edit_track_graph(&ops, EditOptions::default())?;
    let scenery = &report.scenery;
    for expected in ["C01_ROAD01", "C01_GUARDRAIL01"] {
        assert!(scenery.models.iter().any(|m| m == expected), "{scenery:?}");
    }
    assert!(scenery.polygons > 0 && !scenery.objects.is_empty(), "{scenery:?}");

    let (before, after) = (read_track_graph(&coli_before)?, read_track_graph(project.coli.bytes())?);
    let (old_road, new_road) = (TrackWarp::new(&before, &before, RADIUS)?, TrackWarp::new(&after, &after, RADIUS)?);
    let gma_after = stage_gma(&project);
    let (mut checked, mut agreed, mut squeezed) = (0usize, 0usize, 0usize);
    for name in &scenery.models {
        let (old, new) = (gcmf::vertex_positions(model(&gma_before, name))?, gcmf::vertex_positions(model(&gma_after, name))?);
        for (a, b) in old.iter().zip(&new).step_by(3) {
            let (Some(p), Some(q)) = (old_road.locate(a.map(f64::from)), new_road.locate(b.map(f64::from))) else { continue };
            if !on_road(&p) {
                continue;
            }
            checked += 1;
            if (p.lateral - q.lateral).abs() < 2e-3 && (p.height - q.height).abs() < 0.05 {
                agreed += 1;
            }
            let on_root_one = old_road.span_of(&p).is_some_and(|s| s.0 == 1) && (p.t - q.t).abs() < 1e-3;
            if on_root_one && p.lateral.abs() > 0.1 {
                let (da, db) = (a[0] - b[0], a[2] - b[2]);
                squeezed += usize::from(da.abs() + db.abs() > 1.0);
            }
        }
    }
    println!("{checked} vertices checked, {agreed} keep their road coordinates, {squeezed} moved across root 1");
    assert!(checked > 500 && agreed as f64 >= 0.99 * checked as f64, "{agreed}/{checked}");
    assert!(squeezed > 100);
    // Models on other roots keep their bytes.
    for (name, start, end) in gma::named_models(&gma_before)? {
        if !scenery.models.contains(&name) {
            assert_eq!(gma_before[start..end], gma_after[start..end], "{name}");
        }
    }
    Ok(())
}

/// The followed scenery survives patching into the disc and re-import; a
/// no-op edit changes nothing.
#[test]
fn followed_scenery_survives_the_disc_and_no_op_edits_change_nothing() -> TestResult {
    let Some((_, iso)) = retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let untouched = project.clone();
    let none = project.edit_track_graph(&raise_all(6, 0.0), EditOptions::default())?;
    assert_eq!(none.scenery, Default::default());
    assert_eq!(stage_gma(&project), stage_gma(&untouched));

    let report = project.edit_track_graph(&raise_all(6, 30.0), EditOptions::default())?;
    assert_eq!(report.scenery.models.len(), 21, "{:?}", report.scenery);
    let patched = temporary.path().join("raised.iso");
    project.patch_iso_into_slot(&iso, &patched, gx_track::CourseSlot::new(1)?)?;
    let again = temporary.path().join("again");
    ProjectFolder::import_iso(&patched, &again, 1)?;
    let reloaded = ProjectFolder::load(&again)?;
    assert_eq!(reloaded.coli.bytes(), project.coli.bytes());
    assert_eq!(stage_gma(&reloaded), stage_gma(&project));
    Ok(())
}

/// Refit (M4 step 3): an unedited lens leaves the course as imported; an
/// edited one bends the road, the road models follow, the lens is kept in
/// the project, applying again starts from retail, and it all survives the
/// disc.
#[test]
fn a_lens_reshapes_twist_road_from_retail_every_time() -> TestResult {
    let Some((_, iso)) = retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let (coli, gma) = (project.coli.bytes().to_vec(), stage_gma(&project));
    let lens = project.fitted_lens(200.0)?;
    assert_eq!(lens.points.len(), 40);
    let report = project.apply_lens(&lens, EditOptions::default())?;
    assert_eq!(project.coli.bytes(), &coli[..], "an unedited lens changes nothing");
    assert_eq!(stage_gma(&project), gma);
    assert!(report.folds.is_empty() && report.track.scenery.models.is_empty());

    let mut edited = lens.clone();
    for (i, dy) in [(1, 60.0), (2, 120.0), (3, 60.0)] {
        edited.points[i].y += dy;
    }
    for (i, dz) in [(10, 100.0), (11, 160.0), (12, 100.0)] {
        edited.points[i].z += dz;
    }
    let first = project.apply_lens(&edited, EditOptions::default())?;
    assert!(first.folds.is_empty(), "{:?}", first.folds);
    assert!(first.track.scenery.models.iter().any(|m| m == "C01_ROAD01"));
    let (bent_coli, bent_gma) = (project.coli.bytes().to_vec(), stage_gma(&project));
    assert_eq!(project.stored_lens()?, Some(edited.clone()));
    // Again from retail: the same result, not a second bend.
    project.apply_lens(&edited, EditOptions::default())?;
    assert_eq!(project.coli.bytes(), &bent_coli[..]);
    assert_eq!(stage_gma(&project), bent_gma);

    project.save(temporary.path().join("saved"))?;
    let reloaded = ProjectFolder::load(temporary.path().join("saved"))?;
    assert_eq!(reloaded.stored_lens()?, Some(edited));
    let patched = temporary.path().join("refit.iso");
    reloaded.patch_iso_into_slot(&iso, &patched, gx_track::CourseSlot::new(1)?)?;
    let again = temporary.path().join("again");
    ProjectFolder::import_iso(&patched, &again, 1)?;
    let back = ProjectFolder::load(&again)?;
    assert_eq!(back.coli.bytes(), &bent_coli[..]);
    assert_eq!(stage_gma(&back), bent_gma);
    Ok(())
}

fn asset(project: &ProjectFolder, name: &str) -> Vec<u8> {
    lz::decompress(&project.assets.iter().find(|a| a.name == name).expect(name).bytes).unwrap()
}

/// Share of `graph`'s main route (every 20 lap units) that projects onto a
/// road pixel (grey > 60 within one pixel) of `st01.tpl` texture 38.
fn on_map(project: &ProjectFolder, tpl: &[u8]) -> f64 {
    let graph = read_track_graph(project.coli.bytes()).unwrap();
    let map = gx_track::refit::LapMap::new(&graph).unwrap();
    let camera = project.minimap_camera(project.target_slot).unwrap();
    let slot = gx_formats::minimap::texture_slot(tpl, 38).unwrap();
    let grey = gx_formats::minimap::decode_i4(128, 128, &tpl[slot.offset..]).unwrap();
    let steps = (map.length() / 20.0) as usize;
    let hits = (0..steps)
        .filter(|&i| {
            let origin = map.frame(map.length() * i as f64 / steps as f64).unwrap().origin.map(|v| v as f32);
            let Some([x, y]) = camera.project(origin) else { return false };
            let (px, py) = ((64.0 + 64.0 * x) as i32, (64.0 - 64.0 * y) as i32);
            (-1..=1).any(|dy| (-1..=1).any(|dx| {
                let (u, v) = (px + dx, py + dy);
                (0..128).contains(&u) && (0..128).contains(&v) && grey[v as usize * 128 + u as usize] > 60
            }))
        })
        .count();
    hits as f64 / steps as f64
}

/// The in-race minimap (st01.tpl textures 38/39) and the course-select
/// preview (`SEL01_COURSE`) follow a reshape, keep retail art elsewhere, go
/// back to retail bytes with an unedited lens, and survive the disc.
#[test]
fn a_lens_redraws_the_minimap_and_the_course_preview() -> TestResult {
    let Some((_, iso)) = retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let (tpl, selst) = (asset(&project, "stage/st01.tpl.lz"), asset(&project, "stage/selst01.gma.lz"));
    assert!(on_map(&project, &tpl) > 0.97, "the retail map covers the retail road");

    let lens = project.fitted_lens(200.0)?;
    let mut edited = lens.clone();
    // Push the first U-turn 200 units out.
    for (i, dx) in [(5, -120.0), (6, -200.0), (7, -200.0), (8, -120.0)] {
        edited.points[i].x += dx;
    }
    let report = project.apply_lens(&edited, EditOptions::default())?;
    // Owner race r6: this edit squeezes the U-turn exit into a hairpin
    // tighter than half the road (a violent throw at lap ~1750); the fold
    // check must measure turns per unit actually driven to see it.
    assert!(report.folds.iter().any(|&(from, to)| from < 1760.0 && to > 1760.0), "{:?}", report.folds);
    assert_eq!(report.minimap_textures, 2);
    assert!(report.preview_vertices > 100, "{}", report.preview_vertices);
    let new_tpl = asset(&project, "stage/st01.tpl.lz");
    let (old, new) = (on_map(&project, &tpl), on_map(&project, &new_tpl));
    eprintln!("reshaped road on the old map {old:.3}, on the redrawn map {new:.3}");
    assert!(old < 0.97, "the old map misses the reshaped road");
    assert!(new > 0.99, "the redrawn map covers it");
    let preview = asset(&project, "stage/selst01.gma.lz");
    assert_eq!(preview.len(), selst.len());
    assert_ne!(preview, selst);

    project.save(temporary.path().join("saved"))?;
    let saved = ProjectFolder::load(temporary.path().join("saved"))?;
    let patched = temporary.path().join("map.iso");
    saved.patch_iso_into_slot(&iso, &patched, gx_track::CourseSlot::new(1)?)?;
    let again = temporary.path().join("again");
    ProjectFolder::import_iso(&patched, &again, 1)?;
    let back = ProjectFolder::load(&again)?;
    assert_eq!(asset(&back, "stage/st01.tpl.lz"), new_tpl);
    assert_eq!(asset(&back, "stage/selst01.gma.lz"), preview);

    project.apply_lens(&lens, EditOptions::default())?;
    assert_eq!(asset(&project, "stage/st01.tpl.lz"), tpl, "an unedited lens restores the retail map");
    assert_eq!(asset(&project, "stage/selst01.gma.lz"), selst);
    Ok(())
}

/// Adding a control point keeps the course as imported until something is
/// moved, and a raise at an added point bends the road there.
#[test]
fn an_added_lens_point_changes_nothing_until_moved() -> TestResult {
    let Some((_, iso)) = retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let coli = project.coli.bytes().to_vec();
    let lens = project.fitted_lens(200.0)?;
    let retail = read_track_graph(&project.retail_coli()?)?;
    let s = f64::from(lens.anchors[12] + lens.anchors[13]) / 2.0;
    let (fitted, mut edited, i) = gx_track::refit::insert_point(&retail, &lens, &lens, s)?;
    assert_eq!(project.lens_baseline(&edited)?, fitted);
    project.apply_lens(&edited, EditOptions::default())?;
    assert_eq!(project.coli.bytes(), &coli[..], "an added point alone changes nothing");
    edited.points[i].y += 30.0;
    let report = project.apply_lens(&edited, EditOptions::default())?;
    assert!(report.folds.is_empty(), "{:?}", report.folds);
    let bent = read_track_graph(project.coli.bytes())?;
    let (old, new) = (gx_track::refit::LapMap::new(&retail)?, gx_track::refit::LapMap::new(&bent)?);
    let rise = new.frame(s).unwrap().origin[1] - old.frame(s).unwrap().origin[1];
    assert!((rise - 30.0).abs() < 2.0, "rise {rise}");
    Ok(())
}

/// Retail scenery from other stages: a model is added to the stage GMA once
/// (textures imported byte for byte) however many times it is placed, each
/// placement is a COLI object with the home stage's flags, drawn from
/// everywhere, whose pivot lands on the placement; the build survives the
/// disc, and removing the scenery restores the retail stage.
#[test]
fn retail_scenery_from_other_stages_becomes_objects() -> TestResult {
    use gx_project::PlacedModel;
    let Some((_, iso)) = retail() else { return Ok(()) };
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("course-01");
    ProjectFolder::import_iso(&iso, &path, 1)?;
    let mut project = ProjectFolder::load(&path)?;
    let (coli, gma_bytes, tpl) = (project.coli.bytes().to_vec(), stage_gma(&project), asset(&project, "stage/st01.tpl.lz"));
    project.add_library_model(&iso, 25, "SAN_BIG_GATE")?;
    let items = vec![
        PlacedModel { stage: 25, model: "SAN_BIG_GATE".into(), position: [0.0, 0.0, -120.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false },
        PlacedModel { stage: 25, model: "SAN_BIG_GATE".into(), position: [300.0, 10.0, 500.0], yaw: 90.0, pitch: 0.0, roll: 0.0, scale: 0.5, scale_xyz: None, behavior: Default::default(), hidden: false },
    ];
    project.set_scenery(&items)?;
    let report = project.rebuild_stage_art()?;
    assert_eq!((report.scenery.objects, report.scenery.models.clone()), (2, vec!["SAN_BIG_GATE".to_string()]));
    let built = stage_gma(&project);
    assert_eq!(gma::named_models(&built)?.iter().filter(|m| m.0 == "SAN_BIG_GATE").count(), 1);
    let objects = dynamic_objects(project.coli.bytes())?;
    let placed: Vec<_> = objects.iter().filter(|o| o.models == ["SAN_BIG_GATE"]).collect();
    assert_eq!(placed.len(), 2);
    assert!(placed.iter().all(|o| o.flags == 3 && o.field_04 == u32::MAX), "Sand Ocean draws its gates with flags 3: {placed:?}");
    // The model's pivot (bottom centre) lands on each position.
    let model = model(&built, "SAN_BIG_GATE");
    let pivot = gx_project::scenery::pivot(model)?;
    for (object, item) in placed.iter().zip(&items) {
        let m = gx_formats::coli_layout::dynamic_object_matrix(project.coli.bytes(), object.index)?.expect("matrix record");
        let world: [f32; 3] = std::array::from_fn(|r| m[r][0] * pivot[0] + m[r][1] * pivot[1] + m[r][2] * pivot[2] + m[r][3]);
        assert!(world.iter().zip(&item.position).all(|(a, b)| (a - b).abs() < 0.05), "{world:?} vs {:?}", item.position);
    }
    // Its textures came across unchanged.
    let source = gx_formats::lz::decompress(&std::fs::read(std::path::Path::new(&std::env::var_os("GX_RETAIL_FILES").unwrap()).join("stage/st25.tpl.lz"))?)?;
    let source_model = gx_formats::lz::decompress(&std::fs::read(std::path::Path::new(&std::env::var_os("GX_RETAIL_FILES").unwrap()).join("stage/st25.gma.lz"))?)?;
    let (src, dst) = (gx_formats::stage_tpl::File::parse(&source)?, gx_formats::stage_tpl::File::parse(&asset(&project, "stage/st01.tpl.lz"))?);
    let pairs = gcmf::config_textures(self::model(&source_model, "SAN_BIG_GATE"))?.into_iter().zip(gcmf::config_textures(model)?);
    for (a, b) in pairs {
        let (da, db) = (&src.descriptors()[usize::from(a)], &dst.descriptors()[usize::from(b)]);
        assert_eq!((da.format, da.width, da.height), (db.format, db.width, db.height));
        let n = gx_formats::stage_tpl::chain_len(da.format, da.width, da.height, da.auxiliary).unwrap().min(src.descriptor_data(usize::from(a)).unwrap().len());
        assert_eq!(src.descriptor_data(usize::from(a)).unwrap()[..n], dst.descriptor_data(usize::from(b)).unwrap()[..n]);
    }
    // Through the disc and back.
    project.save(temporary.path().join("saved"))?;
    let saved = ProjectFolder::load(temporary.path().join("saved"))?;
    let patched = temporary.path().join("scenery.iso");
    saved.patch_iso_into_slot(&iso, &patched, gx_track::CourseSlot::new(1)?)?;
    let again = temporary.path().join("again");
    ProjectFolder::import_iso(&patched, &again, 1)?;
    let back = ProjectFolder::load(&again)?;
    assert_eq!(back.coli.bytes(), project.coli.bytes());
    assert_eq!(stage_gma(&back), built);
    // No scenery: retail again.
    project.set_scenery(&[])?;
    project.rebuild_stage_art()?;
    assert_eq!(project.coli.bytes(), &coli[..]);
    assert_eq!(stage_gma(&project), gma_bytes);
    assert_eq!(asset(&project, "stage/st01.tpl.lz"), tpl);
    Ok(())
}
