//! Milestone 4 step 3: reshaping retail courses through a fitted lens
//! (`gx_track::refit`), against the bytes of all 37 retail courses (skipped
//! without `GX_RETAIL_FILES`).

use gx_formats::coli_layout::read_track_graph;
use gx_formats::lz;
use gx_track::edit::{EditOptions, recompute_edited, write_edited};
use gx_track::refit::{LapMap, apply, fit};
use std::fs;
use std::path::PathBuf;

fn courses() -> Option<Vec<(String, Vec<u8>)>> {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_FILES is required when GX_REQUIRE_RETAIL=1");
        return None;
    };
    let stage = PathBuf::from(root).join("stage");
    let mut paths: Vec<_> = fs::read_dir(&stage)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 37);
    Some(paths.into_iter().map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), lz::decompress(&fs::read(&p).unwrap()).unwrap())).collect())
}

#[test]
fn every_retail_course_fits_and_bends_where_a_point_moves() {
    let Some(courses) = courses() else { return };
    let (mut fitted, mut bent) = (0, 0);
    for (name, coli) in courses {
        let graph = read_track_graph(&coli).unwrap();
        let lens = match fit(&graph, 200.0) {
            Ok(lens) => lens,
            Err(error) => {
                println!("{name}: not fitted: {error}");
                continue;
            }
        };
        fitted += 1;
        assert_eq!(apply(&graph, &lens, &lens).unwrap().graph, graph, "{name}: an unedited lens changes nothing");
        // Raise one point halfway round the lap.
        let n = lens.points.len();
        let i = n / 2;
        let mut edited = lens.clone();
        edited.points[i].y += 40.0;
        let (mut out, dropped) = match apply(&graph, &lens, &edited) {
            Ok(bent) => (bent.graph, (bent.unfollowed_turn, bent.roots)),
            // Refused with the root named (counted by the coverage test).
            Err(error @ gx_track::refit::RefitError::Fidelity { .. }) => {
                println!("{name}: refused: {error}");
                continue;
            }
            Err(error) => panic!("{name}: {error}"),
        };
        let before = LapMap::new(&graph).unwrap();
        let after = LapMap::new(&out).unwrap();
        let s = f64::from(lens.anchors[i]);
        let (a, b) = (before.frame(s).unwrap(), after.frame(s).unwrap());
        let rise = b.origin[1] - a.origin[1];
        // Far from the point nothing moves.
        let far = f64::from(lens.anchors[(i + n / 2) % n]);
        let (fa, fb) = (before.frame(far).unwrap(), after.frame(far).unwrap());
        // (A long retail Hermite segment split at the edit's edge reproduces
        // its cubic up to f32 rounding of the split key.)
        let drift = (0..3).map(|k| (fa.origin[k] - fb.origin[k]).abs()).fold(0.0, f64::max);
        assert!(drift < 1e-2, "{name}: far away nothing moves ({drift})");
        let mut report = recompute_edited(&graph, &mut out, EditOptions { allow_stale: true }).unwrap();
        let written = write_edited(&coli, &graph, &mut out, &mut report).unwrap();
        let reread = read_track_graph(&written).unwrap();
        assert_eq!(reread.nodes.len(), graph.nodes.len());
        println!(
            "{name}: {n} points, rise {rise:.2} at s {s:.0}, unfollowed {:.2} modes {:?}; {} recompiled, {} stale, length {} -> {}",
            dropped.0, dropped.1, report.records_recompiled, report.records_stale, report.track_length_before, report.track_length_after
        );
        assert!((rise - 40.0).abs() < 4.0, "{name}: rise {rise}");
        bent += 1;
    }
    println!("{fitted} fitted, {bent} bent");
    assert_eq!(fitted, 37);
    assert!(bent >= 34, "{bent}");
}

/// How many single-point raises bend within tolerance, over every fifth
/// point of every course; the rest are refused with a named root.
#[test]
fn most_single_point_edits_bend_cleanly() {
    let Some(courses) = courses() else { return };
    let (mut tried, mut bent) = (0usize, 0usize);
    let mut refused: Vec<String> = Vec::new();
    for (name, coli) in courses {
        let graph = read_track_graph(&coli).unwrap();
        let lens = fit(&graph, 200.0).unwrap();
        for i in (1..lens.points.len() - 1).step_by(5) {
            let mut edited = lens.clone();
            edited.points[i].y += 40.0;
            tried += 1;
            match apply(&graph, &lens, &edited) {
                Ok(_) => bent += 1,
                Err(gx_track::refit::RefitError::StartMoved(..)) => tried -= 1,
                Err(error) => refused.push(format!("{name} point {i}: {error}")),
            }
        }
    }
    for r in &refused {
        println!("{r}");
    }
    println!("{bent} of {tried} edits bent");
    assert!(bent as f64 >= 0.9 * tried as f64, "{bent}/{tried}");
}

#[test]
fn imported_stretches_follow_the_retail_centreline() {
    use gx_track::layout::{SplineKind, road_path};
    use gx_track::refit::{IMPORT_SPACING, LapMap, place};
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_FILES is required when GX_REQUIRE_RETAIL=1");
        return;
    };
    let stage = std::path::PathBuf::from(root).join("stage");
    let (mut courses, mut worst) = (0, (0.0f64, 0u32));
    for n in 0..60u32 {
        let path = stage.join(format!("COLI_COURSE{n:02}.lz"));
        if !path.exists() {
            continue;
        }
        let coli = gx_formats::lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let graph = gx_formats::coli_layout::read_track_graph(&coli).unwrap();
        let Ok(map) = LapMap::new(&graph) else { continue };
        let lap = map.length();
        // A third of the lap from a fifth in; it may pass the start line.
        let (from, to) = (lap * 0.2, lap * 0.2 + (lap / 3.0).min(4000.0));
        let Ok(stretch) = map.stretch(from, to, IMPORT_SPACING) else { continue };
        courses += 1;
        assert!((stretch.length - (to - from) as f32).abs() < 0.5 && stretch.width.is_finite(), "course {n}");
        let path = road_path(&stretch.points, false, SplineKind::Cubic, stretch.width.max(20.0), 8.0).unwrap_or_else(|| panic!("course {n}: the points make a road"));
        // Every retail centre is close to the editor's road through the points.
        let mut far = 0.0f64;
        for k in 0..=200 {
            let f = map.frame(from + (to - from) * f64::from(k) / 200.0).unwrap();
            far = far.max(path.distance_to(f.origin));
        }
        if far > worst.0 {
            worst = (far, n);
        }
        // Placed elsewhere, it is the same shape: every span keeps its length.
        let mut moved = stretch.points.clone();
        place(&mut moved, 0, [100.0, 50.0, -300.0], [0.0, -1.0]);
        assert!((moved[0].x - 100.0).abs() < 1e-3 && (moved[0].y - 50.0).abs() < 1e-3 && (moved[0].z + 300.0).abs() < 1e-3, "course {n}");
        assert!((moved[1].x - moved[0].x).abs() < 0.05 * (moved[1].z - moved[0].z).abs() + 0.5 && moved[1].z <= moved[0].z + 1e-3, "course {n}: it heads -z from the anchor");
        let span = |p: &[gx_track::layout::LayoutPoint], i: usize| ((p[i + 1].x - p[i].x).powi(2) + (p[i + 1].y - p[i].y).powi(2) + (p[i + 1].z - p[i].z).powi(2)).sqrt();
        for i in 0..moved.len() - 1 {
            assert!((span(&moved, i) - span(&stretch.points, i)).abs() < 0.05, "course {n}, span {i}");
        }
    }
    eprintln!("imported stretches: {courses} courses, worst centreline error {:.2} units (course {})", worst.0, worst.1);
    assert!(courses >= 30, "{courses} courses import");
    assert!(worst.0 < 6.0, "course {}: {:.2} units off the retail centreline", worst.1, worst.0);
}

/// A stretch of every retail course goes into a generated lap: placed with
/// its first point on the lap, heading along it (as the editor's Import
/// does), then inserted where it lies; the lap still builds.
#[test]
fn a_stretch_of_every_retail_course_goes_into_a_lap() {
    use gx_track::layout::Layout;
    let Some(courses) = courses() else { return };
    let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-circuit.json")).unwrap();
    let path = gx_track::layout::road_path(&layout.points, true, layout.spline, layout.width, 8.0).unwrap();
    let entry = path.samples.iter().find(|s| s.distance >= 1000.0).unwrap();
    let flat = entry.tangent[0].hypot(entry.tangent[2]);
    let heading = [entry.tangent[0] / flat, entry.tangent[2] / flat];
    let (mut went, mut refused) = (0, Vec::new());
    for (name, coli) in courses {
        let graph = read_track_graph(&coli).unwrap();
        let Ok(map) = LapMap::new(&graph) else { continue };
        for length in [600.0f64, 1500.0] {
            let Ok(stretch) = map.stretch(0.0, length.min(map.length() - 1.0), gx_track::refit::IMPORT_SPACING) else { continue };
            let mut points = stretch.points;
            gx_track::refit::place(&mut points, 0, entry.position, heading);
            let mut lap = layout.clone();
            lap.add_road(points).unwrap();
            match lap.insert_into_lap(0).map_err(|e| e.to_string()).and_then(|_| lap.clone().track().map(|_| ()).map_err(|e| e.to_string())) {
                Ok(()) => went += 1,
                Err(error) => refused.push(format!("{name} {length}: {error}")),
            }
        }
    }
    println!("{went} stretches went into the lap; {} refused: {refused:#?}", refused.len());
    assert!(went >= 60, "{went} went in; refused: {refused:#?}");
}

#[test]
fn an_untouched_course_layout_bends_nothing_even_when_read_back() {
    let Some(courses) = courses() else { return };
    for (name, coli) in courses {
        let stage: u8 = name.trim_start_matches("COLI_COURSE").trim_end_matches(".lz").parse().unwrap();
        let graph = read_track_graph(&coli).unwrap();
        let layout = gx_track::layout::Layout::from_course(stage, &graph).unwrap();
        layout.check().unwrap_or_else(|e| panic!("{name}: {e}"));
        let read: gx_track::layout::Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        let lens = read.course_lens().unwrap();
        let baseline = gx_track::refit::baseline(&graph, &lens).unwrap();
        assert_eq!(apply(&graph, &baseline, &lens).unwrap().graph, graph, "{name}");
    }
}
