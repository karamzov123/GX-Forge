//! Scenery follows track edits (`gx_track::warp`), against the bytes of all
//! 37 retail courses (skipped without `GX_RETAIL_FILES`).

use gx_formats::coli_layout::{dynamic_object_matrix, dynamic_objects, read_track_graph};
use gx_formats::{gcmf, gma, lz};
use gx_track::warp::TrackWarp;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// (course number, decompressed COLI, decompressed stage GMA).
type Course = (u32, Vec<u8>, Vec<u8>);

fn courses() -> Option<Vec<Course>> {
    let Some(root) = std::env::var_os("GX_RETAIL_FILES") else {
        assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_FILES is required when GX_REQUIRE_RETAIL=1");
        return None;
    };
    let stage = PathBuf::from(root).join("stage");
    let mut out = Vec::new();
    for n in 0..60u32 {
        let coli = stage.join(format!("COLI_COURSE{n:02}.lz"));
        if !coli.exists() {
            continue;
        }
        let gma = stage.join(format!("st{n:02}.gma.lz"));
        out.push((n, lz::decompress(&fs::read(coli).unwrap()).unwrap(), lz::decompress(&fs::read(gma).unwrap()).unwrap()));
    }
    assert_eq!(out.len(), 37);
    Some(out)
}

fn identity_models(coli: &[u8]) -> (Vec<String>, Vec<String>) {
    let (mut identity, mut placed) = (Vec::new(), Vec::new());
    for object in dynamic_objects(coli).unwrap() {
        let m = dynamic_object_matrix(coli, object.index).unwrap();
        let is_identity = match m {
            Some(m) => m.iter().enumerate().all(|(i, row)| row.iter().enumerate().all(|(j, v)| (v - if i == j { 1.0 } else { 0.0 }).abs() < 1e-6)),
            None => object.translation == [0.0; 3],
        };
        let list = if is_identity { &mut identity } else { &mut placed };
        list.extend(object.models.into_iter().filter(|name| !name.is_empty()));
    }
    (identity, placed)
}

/// On every retail course, an unedited warp puts every located vertex of
/// the world-space models back where it was, and finds the road models'
/// vertices: locate and map are inverse.
#[test]
fn locate_and_map_are_inverse_on_every_retail_course() {
    let Some(courses) = courses() else { return };
    let (mut checked, mut roads, mut road_found) = (0usize, 0usize, 0usize);
    for (n, coli, gma_bytes) in courses {
        let graph = read_track_graph(&coli).unwrap();
        let warp = TrackWarp::new(&graph, &graph, 300.0).unwrap();
        assert!(warp.is_identity() && warp.span_count() > 0, "course {n}");
        let (identity, _) = identity_models(&coli);
        for (name, start, end) in gma::named_models(&gma_bytes).unwrap() {
            if !identity.contains(&name) {
                continue;
            }
            let Ok(positions) = gcmf::vertex_positions(&gma_bytes[start..end]) else { continue };
            let is_road = name.contains("_ROAD");
            let mut seen: HashMap<[u32; 3], ()> = HashMap::new();
            for p in positions.iter().step_by(5) {
                if seen.insert(p.map(f32::to_bits), ()).is_some() {
                    continue;
                }
                let at = warp.locate(p.map(f64::from));
                if is_road {
                    roads += 1;
                    road_found += usize::from(at.is_some());
                }
                let Some(at) = at else { continue };
                let back = warp.map(&at).unwrap().position;
                let error = (0..3).map(|k| (back[k] - f64::from(p[k])).abs()).fold(0.0, f64::max);
                assert!(error < 1e-2, "course {n} {name}: {p:?} -> {back:?} ({at:?})");
                checked += 1;
            }
        }
    }
    println!("{checked} vertices round-trip; {road_found} of {roads} road-model vertices located");
    assert!(checked > 50_000);
    assert!(road_found as f64 > 0.97 * roads as f64, "{road_found}/{roads}");
}
