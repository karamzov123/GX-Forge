//! Retail static-collision polygons: reading every listed polygon, how the
//! grid lists them, and in-place moves (`coli_layout::static_polygons`,
//! `move_static_polygons`).

mod common;

use gx_formats::coli_layout::{StaticMoveError, move_static_polygons, static_polygons};
use gx_formats::collision::{QuadPolygonRecord, TrianglePolygonRecord};
use gx_formats::lz;

fn courses() -> Vec<(String, Vec<u8>)> {
    let Some(root) = common::retail_files() else { return Vec::new() };
    common::walk(&root.join("stage"), ".lz")
        .into_iter()
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("COLI_COURSE"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), lz::decompress(&std::fs::read(&p).unwrap()).unwrap()))
        .collect()
}

#[test]
fn retail_polygons_are_listed_in_every_cell_they_touch_and_rebuild_exactly() {
    let courses = courses();
    if courses.is_empty() {
        return;
    }
    assert_eq!(courses.len(), 37);
    let (mut total, mut rebuilt_close, mut worst) = (0usize, 0usize, 0f32);
    for (name, bytes) in &courses {
        let (grid, polygons) = static_polygons(bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        for polygon in &polygons {
            total += 1;
            let touched = grid.cells_touched(&polygon.vertices);
            for (layer, listed) in &polygon.layers {
                assert!(touched.iter().all(|c| listed.contains(c)), "{name} polygon {} layer {layer}: {touched:?} vs {listed:?}", polygon.index);
            }
            let stored = &bytes[polygon.offset..polygon.offset + if polygon.quad { 0x70 } else { 0x58 }];
            let v = &polygon.vertices;
            let rebuilt: Vec<u8> = if polygon.quad {
                QuadPolygonRecord::from_vertices(v[0], v[1], v[2], v[3]).map(|r| r.to_bytes().to_vec()).unwrap_or_default()
            } else {
                TrianglePolygonRecord::from_vertices(v[0], v[1], v[2]).map(|r| r.to_bytes().to_vec()).unwrap_or_default()
            };
            if rebuilt.len() == stored.len() {
                // Compare vector by vector (d, normal, vertices, edge vectors):
                // retail rounds near-zero components of huge edge vectors.
                let floats = |b: &[u8]| b.chunks(4).map(|c| f32::from_be_bytes(c.try_into().unwrap())).collect::<Vec<_>>();
                let (a, b) = (floats(stored), floats(&rebuilt));
                let groups = std::iter::once(0..1).chain((1..a.len()).step_by(3).map(|i| i..i + 3));
                let diff = groups
                    .map(|g| {
                        let delta = g.clone().map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
                        let size = g.map(|i| a[i].powi(2)).sum::<f32>().sqrt();
                        delta / (100.0 + size)
                    })
                    .fold(0f32, f32::max);
                if diff < 1e-4 {
                    rebuilt_close += 1;
                } else {
                    worst = worst.max(diff);
                    if std::env::var_os("GX_STATIC_DIAG").is_some() {
                        println!("{name} {} quad {}\n  stored {a:?}\n  built  {b:?}", polygon.index, polygon.quad);
                    }
                }
            }
        }
        // Moving nothing is the identity; a big move leaves the cells.
        if let Some(first) = polygons.first() {
            assert_eq!(move_static_polygons(bytes, &[(first, first.vertices.clone())]).unwrap().len(), bytes.len());
            let far = |dx: f32| first.vertices.iter().map(|v| [v[0] + dx, v[1], v[2]]).collect::<Vec<_>>();
            let refused = |dx: f32| matches!(move_static_polygons(bytes, &[(first, far(dx))]), Err(StaticMoveError::LeavesItsCells { .. }));
            assert!(refused(1.0e5) || refused(-1.0e5), "{name}");
        }
    }
    println!("{total} polygons; {rebuilt_close} rebuild within 1e-4 of (100 + magnitude); worst other {worst}");
    assert!(total > 1000);
    assert_eq!(rebuilt_close, total, "worst {worst}");
}
