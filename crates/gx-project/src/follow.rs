//! Milestone 4: a retail course's scenery follows a track-graph edit.
//!
//! [`follow_track_edit`] maps, through [`gx_track::warp::TrackWarp`], what
//! was built around the old road onto the edited road:
//!
//! - stage models drawn in world space (every COLI object that shows them has
//!   an identity transform) whose vertices all lie within [`RADIUS`] of the
//!   road and at least [`ON_ROAD_SHARE`] of them on it ([`on_road`]): the
//!   roads, guardrails, pit strips and track furniture; each vertex moves,
//!   and normals and tangents turn with it, in place;
//! - placed COLI objects (dash boards, their signs) whose origin is on the
//!   road: moved and turned rigidly by the frame change at the origin;
//! - static-collision polygons (surface layers: dash, pit, jump, ...) whose
//!   vertices are all on the road, in place when they stay in the grid
//!   cells that list them, otherwise by rebuilding the surface grids.
//!
//! Scenery away from the road (buildings, backdrops, far signs) stays put.
//! Everything keeps its length; points on unchanged roads keep their bytes.

use crate::ProjectError;
use gx_formats::coli_layout::{self, StaticMoveError, SurfacePolygon, TrackGraph};
use gx_formats::{gcmf, gma};
use gx_track::warp::{Located, Mapped, TrackWarp};
use std::collections::{BTreeSet, HashMap};

/// Search radius around the road centre, in world units.
pub const RADIUS: f64 = 300.0;
/// Road band: across (in road widths) and height (world units) limits.
pub const BAND_LATERAL: f64 = 0.75;
pub const BAND_HEIGHT: f64 = 60.0;
/// Share of a model's vertices that must lie on the road band for the model
/// to follow (retail survey: road and guardrail models sit at 50-100 %,
/// buildings and backdrops at 0-10 %).
pub const ON_ROAD_SHARE: f64 = 0.5;

/// Whether a located point lies on the road band (across, height, and in
/// the cross-section plane rather than past a span end).
pub fn on_road(at: &Located) -> bool {
    at.lateral.abs() <= BAND_LATERAL && at.height.abs() <= BAND_HEIGHT && at.along.abs() < 1.0
}

/// What followed an edit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneryReport {
    /// Stage models whose vertices were moved.
    pub models: Vec<String>,
    pub vertices: usize,
    /// Placed COLI objects moved (indices).
    pub objects: Vec<usize>,
    /// Static-collision polygons moved.
    pub polygons: usize,
    /// Whether the static surface grids had to be rebuilt (a polygon left
    /// the cells that listed it).
    pub static_rebuilt: bool,
    /// Polygons on the changed road left in place because the moved shape
    /// is not a valid collision polygon (degenerate, or a quad the edit
    /// twisted out of plane beyond repair).
    pub polygons_kept: usize,
    /// Models near the changed road left alone, with the reason.
    pub skipped: Vec<(String, String)>,
}

pub(crate) fn identity(m: &[[f32; 4]; 3]) -> bool {
    m.iter().enumerate().all(|(i, row)| row.iter().enumerate().all(|(j, v)| (v - if i == j { 1.0 } else { 0.0 }).abs() < 1e-6))
}

/// Memoised locate-and-map of positions (strips repeat their vertices).
struct Mapper<'a> {
    warp: &'a TrackWarp,
    memo: HashMap<[u32; 3], Option<(Located, Option<Mapped>)>>,
}

impl<'a> Mapper<'a> {
    fn new(warp: &'a TrackWarp) -> Self {
        Self { warp, memo: HashMap::new() }
    }

    fn get(&mut self, p: [f32; 3]) -> Option<(Located, Option<Mapped>)> {
        let warp = self.warp;
        *self.memo.entry(p.map(f32::to_bits)).or_insert_with(|| {
            let at = warp.locate(p.map(f64::from))?;
            let mapped = if at.unchanged { None } else { warp.map(&at) };
            Some((at, mapped))
        })
    }
}

fn to_f32(v: [f64; 3]) -> [f32; 3] {
    v.map(|x| x as f32)
}

/// Keep a mapped direction's length (unit normals stay unit).
pub(crate) fn same_length(new: [f64; 3], old: [f32; 3]) -> [f32; 3] {
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (a, b) = (length(new), length(old.map(f64::from)));
    if a > 1e-12 && b.is_finite() { to_f32(new.map(|x| x * b / a)) } else { old }
}

/// Stage model names drawn by COLI objects with the identity transform
/// (world space) and by placed (moved or turned) objects.
pub fn world_models(coli: &[u8]) -> Result<(BTreeSet<String>, BTreeSet<String>), ProjectError> {
    let (mut world, mut placed) = (BTreeSet::new(), BTreeSet::new());
    for object in &coli_layout::dynamic_objects(coli)? {
        let at_identity = match coli_layout::dynamic_object_matrix(coli, object.index)? {
            Some(m) => identity(&m),
            None => object.translation == [0.0; 3],
        };
        for name in object.models.iter().filter(|n| !n.is_empty()) {
            if at_identity { world.insert(name.clone()) } else { placed.insert(name.clone()) };
        }
    }
    Ok((world, placed))
}

/// What [`follow_track_edit`] produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Followed {
    pub coli: Vec<u8>,
    /// The new stage GMA, when a model moved.
    pub gma: Option<Vec<u8>>,
    pub report: SceneryReport,
}

/// Map the stage models, objects and static collision of `coli_after`
/// (whose track graph is `after`) from `before` to `after`. `stage_gma` is
/// the decompressed stage archive, if the project has one.
pub fn follow_track_edit(
    before: &TrackGraph,
    after: &TrackGraph,
    coli_after: &[u8],
    stage_gma: Option<&[u8]>,
) -> Result<Followed, ProjectError> {
    let warp = TrackWarp::new(before, after, RADIUS).map_err(|e| ProjectError::Verification(e.to_string()))?;
    let mut report = SceneryReport::default();
    if warp.is_identity() {
        return Ok(Followed { coli: coli_after.to_vec(), gma: None, report });
    }
    let mut mapper = Mapper::new(&warp);
    let objects = coli_layout::dynamic_objects(coli_after)?;

    // Stage models: world-space ones only.
    let (world, placed) = world_models(coli_after)?;
    let stage_gma = stage_gma.unwrap_or_default();
    let mut gma_out = stage_gma.to_vec();
    let models = if stage_gma.is_empty() { Vec::new() } else { gma::named_models(stage_gma)? };
    for (name, start, end) in models {
        if !world.contains(&name) {
            continue;
        }
        let model = &stage_gma[start..end];
        let Ok(positions) = gcmf::vertex_positions(model) else {
            if model.len() >= 0x18 && model.starts_with(b"GCMF") && near_change(&warp, model) {
                report.skipped.push((name, "vertex form not supported".into()));
            }
            continue;
        };
        if positions.is_empty() || !near_change(&warp, model) {
            continue;
        }
        if placed.contains(&name) {
            report.skipped.push((name, "also drawn by a placed object".into()));
            continue;
        }
        let (mut located, mut band) = (0usize, 0usize);
        for &p in &positions {
            if let Some((at, _)) = mapper.get(p) {
                located += 1;
                band += usize::from(on_road(&at));
            }
        }
        if located < positions.len() {
            report.skipped.push((name, format!("{} of {} vertices beyond {RADIUS} units of the road", positions.len() - located, positions.len())));
            continue;
        }
        if (band as f64) < ON_ROAD_SHARE * positions.len() as f64 {
            report.skipped.push((name, format!("only {band} of {} vertices on the road", positions.len())));
            continue;
        }
        let mut moved = 0usize;
        let mapped = gcmf::map_vertices(model, |p, directions| {
            let Some((_, Some(m))) = mapper.get(p) else { return p };
            moved += 1;
            for (k, d) in directions.iter_mut().enumerate() {
                if d.iter().all(|v| v.is_finite()) {
                    let v = d.map(f64::from);
                    *d = same_length(if k == 0 { m.normal(v) } else { m.tangent(v) }, *d);
                }
            }
            to_f32(m.position)
        })?;
        if let Some(bytes) = mapped {
            gma_out[start..start + bytes.len()].copy_from_slice(&bytes);
            report.vertices += moved;
            report.models.push(name);
        }
    }

    // Placed objects on the road move rigidly with it.
    let mut coli = coli_after.to_vec();
    for object in &objects {
        let at_identity = match coli_layout::dynamic_object_matrix(&coli, object.index)? {
            Some(m) => identity(&m),
            None => object.translation == [0.0; 3],
        };
        if at_identity {
            continue;
        }
        let Some((at, Some(m))) = mapper.get(object.translation) else { continue };
        if !on_road(&at) {
            continue;
        }
        let rotation = coli_layout::dynamic_object_rotation(&coli, object.index)?.map(|row| row.map(f64::from));
        let turn = m.rotation();
        let turned: [[f32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| turn[i][k] * rotation[k][j]).sum::<f64>() as f32));
        coli = coli_layout::set_dynamic_object_transform(&coli, object.index, turned, to_f32(m.position))?;
        let to = to_f32(m.position);
        coli = coli_layout::carry_object_anim(&coli, object.index, std::array::from_fn(|k| to[k] - object.translation[k]), [1.0; 3])?;
        report.objects.push(object.index);
    }

    // Static collision on the road.
    let (_, polygons) = coli_layout::static_polygons(&coli)?;
    let mut moves = Vec::new();
    for polygon in &polygons {
        let found: Vec<_> = polygon.vertices.iter().map(|&v| mapper.get(v)).collect();
        if found.iter().any(|f| f.as_ref().is_none_or(|(at, _)| !on_road(at))) || found.iter().all(|f| matches!(f, Some((_, None)))) {
            continue;
        }
        let mut vertices: Vec<[f32; 3]> = polygon
            .vertices
            .iter()
            .zip(&found)
            .map(|(&v, f)| match f {
                Some((_, Some(m))) => to_f32(m.position),
                _ => v,
            })
            .collect();
        if polygon.quad {
            // A bend can lift one corner off the plane of the other three.
            vertices = flattened(&vertices);
        }
        if !rebuildable(polygon.quad, &vertices) {
            report.polygons_kept += 1;
            continue;
        }
        moves.push((polygon, vertices));
    }
    if !moves.is_empty() {
        report.polygons = moves.len();
        coli = match coli_layout::move_static_polygons(&coli, &moves) {
            Ok(bytes) => bytes,
            Err(StaticMoveError::LeavesItsCells { .. }) => {
                report.static_rebuilt = true;
                let moved: HashMap<usize, &Vec<[f32; 3]>> = moves.iter().map(|(p, v)| (p.offset, v)).collect();
                let all: Vec<SurfacePolygon> = polygons
                    .iter()
                    .flat_map(|p| {
                        let vertices = moved.get(&p.offset).map_or_else(|| p.vertices.clone(), |v| (*v).clone());
                        p.layers.iter().map(move |(layer, _)| SurfacePolygon { layer: *layer, vertices: vertices.clone() })
                    })
                    .collect();
                coli_layout::replace_static_surfaces(&coli, &all)?
            }
            Err(StaticMoveError::Coli(message)) => return Err(ProjectError::Verification(message)),
        };
    }
    let gma = (!report.models.is_empty()).then_some(gma_out);
    Ok(Followed { coli, gma, report })
}

/// Move every vertex of a world-space `model` that lies near a changed
/// stretch of road (no on-road share needed: for models that are copies of
/// the road, like the course-select preview); vertices moved and the new
/// model, `None` when nothing moved.
pub fn follow_model(warp: &TrackWarp, model: &[u8]) -> Result<(usize, Option<Vec<u8>>), ProjectError> {
    if warp.is_identity() || !near_change(warp, model) {
        return Ok((0, None));
    }
    let mut mapper = Mapper::new(warp);
    let mut moved = 0usize;
    let bytes = gcmf::map_vertices(model, |p, directions| {
        let Some((_, Some(m))) = mapper.get(p) else { return p };
        moved += 1;
        for (k, d) in directions.iter_mut().enumerate() {
            if d.iter().all(|v| v.is_finite()) {
                let v = d.map(f64::from);
                *d = same_length(if k == 0 { m.normal(v) } else { m.tangent(v) }, *d);
            }
        }
        to_f32(m.position)
    })?;
    Ok((moved, bytes))
}

/// `vertices` projected onto their best-fit plane (Newell normal through
/// the centroid).
fn flattened(vertices: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let v: Vec<[f64; 3]> = vertices.iter().map(|p| p.map(f64::from)).collect();
    let mut normal = [0.0f64; 3];
    for (i, a) in v.iter().enumerate() {
        let b = v[(i + 1) % v.len()];
        normal[0] += (a[1] - b[1]) * (a[2] + b[2]);
        normal[1] += (a[2] - b[2]) * (a[0] + b[0]);
        normal[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let length = (normal.iter().map(|x| x * x).sum::<f64>()).sqrt();
    if length.is_nan() || length <= 1e-12 {
        return vertices.to_vec();
    }
    let n = normal.map(|x| x / length);
    let centre: [f64; 3] = std::array::from_fn(|k| v.iter().map(|p| p[k]).sum::<f64>() / v.len() as f64);
    v.iter()
        .map(|p| {
            let off = (0..3).map(|k| (p[k] - centre[k]) * n[k]).sum::<f64>();
            to_f32(std::array::from_fn(|k| p[k] - off * n[k]))
        })
        .collect()
}

fn rebuildable(quad: bool, v: &[[f32; 3]]) -> bool {
    use gx_formats::collision::{QuadPolygonRecord, TrianglePolygonRecord};
    match (quad, v) {
        (false, [a, b, c]) => TrianglePolygonRecord::from_vertices(*a, *b, *c).is_ok(),
        (true, [a, b, c, d]) => QuadPolygonRecord::from_vertices(*a, *b, *c, *d).is_ok(),
        _ => false,
    }
}

/// Whether a model's bounding sphere comes near a changed stretch of road.
fn near_change(warp: &TrackWarp, model: &[u8]) -> bool {
    let float = |at: usize| f64::from(f32::from_be_bytes([model[at], model[at + 1], model[at + 2], model[at + 3]]));
    let (centre, radius) = ([float(8), float(12), float(16)], float(20));
    if !radius.is_finite() || centre.iter().any(|v| !v.is_finite()) {
        return true;
    }
    warp.touches(centre, radius + warp.radius())
}
