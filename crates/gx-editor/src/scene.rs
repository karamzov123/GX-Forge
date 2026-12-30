//! What the track view draws, in world space, and the painter renderer.
//! A future wgpu renderer implements [`Renderer`] for the same [`Scene`].

use crate::camera::{Camera, V3, cross, dot, norm, sub};
use eframe::egui;
use crate::layout_doc::EffectRef;
use gx_track::generate::{Effects, GeneratedTrack, SurfaceRect, SurfaceSampler};

/// Road that is an in-game course's own: seen until its models are.
pub const OWN_ROAD: [u8; 4] = [121, 124, 136, 255];
/// Road an imported look is laid over: seen until that is drawn.
pub const LOOK_ROAD: [u8; 4] = [120, 124, 137, 255];
pub const ROAD: [u8; 4] = [120, 124, 136, 255];
pub const BARRIER: [u8; 4] = [235, 40, 130, 255];
pub const DASH: [u8; 4] = [255, 200, 0, 255];
pub const PIT: [u8; 4] = [70, 170, 255, 255];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tri {
    pub v: [V3; 3],
    pub color: [u8; 4],
    /// Lies on the road (pads, patches): drawn over it without z-fighting.
    pub decal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub a: V3,
    pub b: V3,
    pub color: [u8; 4],
}

#[derive(Default, Clone)]
pub struct Scene {
    pub tris: Vec<Tri>,
    pub lines: Vec<Line>,
    pub bounds: Option<(V3, V3)>,
}

pub(crate) fn strip_tris(strip: &[V3], color: [u8; 4], out: &mut Vec<Tri>) {
    for k in 0..strip.len().saturating_sub(2) {
        out.push(Tri { v: [strip[k], strip[k + 1], strip[k + 2]], color, decal: false });
    }
}

/// Road and barriers of `track`, sampled like the stage writer (one
/// cross-section per 16 units). Effects are drawn separately by
/// [`effect_tris`], from the live layout.
pub fn build_scene(track: &GeneratedTrack) -> Scene {
    build_scene_beside(track, &[], &[])
}

/// [`build_scene`], with the road between the curve times `own` coloured
/// [`OWN_ROAD`]: an in-game course's own is there. The road (not its tubes)
/// between the lap distances `looks` is coloured [`LOOK_ROAD`].
pub fn build_scene_beside(track: &GeneratedTrack, own: &[(f32, f32)], looks: &[(f32, f32)]) -> Scene {
    let lap = track.lap_length();
    let sections = ((lap / 16.0).round() as usize).max(16);
    let mut tris = Vec::new();
    let own: Vec<(f32, f32)> = own.iter().map(|&(a, b)| (track.distance_in(sections, a), track.distance_in(sections, b))).collect();
    let but = |spans: &[(f32, f32)]| -> Vec<(f32, f32)> {
        let mut spans = spans.to_vec();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut from = 0.0;
        let mut others = Vec::new();
        for (a, b) in spans {
            others.push((from, a));
            from = b.max(from);
        }
        others.push((from, f32::MAX));
        others
    };
    let dressed: Vec<(f32, f32)> = own.iter().chain(looks).copied().collect();
    let mut kinds = vec![(track.followed_strips_without(sections, &dressed), ROAD), (track.tube_strips_without(sections, &own), ROAD)];
    if !own.is_empty() {
        let others = but(&own);
        kinds.extend([(track.followed_strips_without(sections, &others), OWN_ROAD), (track.tube_strips_without(sections, &others), OWN_ROAD)]);
    }
    if !looks.is_empty() {
        // (Branches' roads are in every list: once is enough.)
        let plain = track.followed_strips_without(sections, &[(0.0, f32::MAX)]);
        kinds.push((track.followed_strips_without(sections, &but(looks)).into_iter().filter(|strip| !plain.contains(strip)).collect(), LOOK_ROAD));
    }
    for (strips, color) in kinds {
        for strip in strips {
            let points: Vec<V3> = strip.iter().map(|v| [v[0], v[1], v[2]]).collect();
            strip_tris(&points, color, &mut tris);
        }
    }
    for strip in track.barrier_strips_without(sections, &own) {
        let points: Vec<V3> = strip.iter().map(|v| [v[0], v[1], v[2]]).collect();
        strip_tris(&points, BARRIER, &mut tris);
    }
    for strip in track.ground_strips(sections) {
        let points: Vec<V3> = strip.iter().map(|v| [v[0], v[1], v[2]]).collect();
        strip_tris(&points, GROUND, &mut tris);
    }
    let mut lines = Vec::new();
    for samples in track.ground_samples() {
        for side in [-1.0, 1.0] {
            let edge: Vec<V3> = samples.iter().map(|s| std::array::from_fn(|k| if side < 0.0 { s.rim.first() } else { s.rim.last() }.map_or(s.centre[k], |p| p[k]))).collect();
            dashed(&edge, &mut lines);
        }
    }
    let bounds = bounds_of(&tris);
    Scene { tris, lines, bounds }
}

/// The box around `tris`.
pub fn bounds_of(tris: &[Tri]) -> Option<(V3, V3)> {
    let mut bounds: Option<(V3, V3)> = None;
    for tri in tris {
        for p in tri.v {
            bounds = Some(match bounds {
                None => (p, p),
                Some((lo, hi)) => (std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k]))),
            });
        }
    }
    bounds
}

/// Solid ground: road that the game does not follow.
pub const GROUND: [u8; 4] = [92, 132, 112, 255];
const GROUND_EDGE: [u8; 4] = [170, 240, 190, 255];

/// A dashed line through `points`, a little above them.
fn dashed(points: &[V3], out: &mut Vec<Line>) {
    const DASH: f32 = 24.0;
    let mut gone = 0.0;
    for pair in points.windows(2) {
        if (gone / DASH) as usize % 2 == 0 {
            let [a, b] = [pair[0], pair[1]].map(|p| [p[0], p[1] + 0.6, p[2]]);
            out.push(Line { a, b, color: GROUND_EDGE });
        }
        gone += (0..3).map(|k| (pair[1][k] - pair[0][k]).powi(2)).sum::<f32>().sqrt();
    }
}

/// A free road laid as solid ground, while there is no built track that has
/// it: its surface, and its edges dashed.
pub fn plain_ground(path: &gx_track::layout::RoadPath) -> (Vec<Tri>, Vec<Line>) {
    let edge = |side: f32| -> Vec<V3> { path.samples.iter().map(|s| std::array::from_fn(|k| s.position[k] + s.right[k] * s.width / 2.0 * side)).collect() };
    let (left, right) = (edge(-1.0), edge(1.0));
    let (mut tris, mut lines) = (Vec::new(), Vec::new());
    strip_tris(&left.iter().zip(&right).flat_map(|(a, b)| [*a, *b]).collect::<Vec<_>>(), GROUND, &mut tris);
    dashed(&left, &mut lines);
    dashed(&right, &mut lines);
    (tris, lines)
}

/// Colours of a hidden free road.
pub const FAINT_ROAD: [u8; 4] = [70, 72, 80, 255];
pub const FAINT_BARRIER: [u8; 4] = [110, 60, 90, 255];
/// Height of a plain road's barriers in the preview.
const PLAIN_BARRIER: f32 = 8.0;

/// A road with ends or a free road, drawn plain: its surface and a barrier
/// along each edge (no items, tubes or profiles).
pub fn plain_road(path: &gx_track::layout::RoadPath, faint: bool) -> Vec<Tri> {
    let (road, barrier) = if faint { (FAINT_ROAD, FAINT_BARRIER) } else { (ROAD, BARRIER) };
    let at = |s: &gx_track::layout::PathSample, across: f32, above: f32| -> V3 { std::array::from_fn(|k| s.position[k] + s.right[k] * across + s.up[k] * above) };
    let mut tris = Vec::new();
    let surface: Vec<V3> = path.samples.iter().flat_map(|s| [at(s, -s.width / 2.0, 0.0), at(s, s.width / 2.0, 0.0)]).collect();
    strip_tris(&surface, road, &mut tris);
    for side in [-0.5, 0.5] {
        let wall: Vec<V3> = path.samples.iter().flat_map(|s| [at(s, side * s.width, 0.0), at(s, side * s.width, PLAIN_BARRIER)]).collect();
        strip_tris(&wall, barrier, &mut tris);
    }
    tris
}

/// Which drawn surface a texture drop targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Road,
    Barrier,
}

/// The nearest road or barrier triangle along the ray, with its distance.
pub fn surface_hit_at(scene: &Scene, origin: V3, dir: V3) -> Option<(Surface, f32)> {
    scene
        .tris
        .iter()
        .filter_map(|t| {
            let kind = if [ROAD, LOOK_ROAD, GROUND].contains(&t.color) {
                Surface::Road
            } else if t.color == BARRIER {
                Surface::Barrier
            } else {
                return None;
            };
            crate::objects::ray_triangle(origin, dir, &t.v).map(|d| (kind, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Each dash plate, recover strip and surface patch as decal triangles on
/// the road surface: the collision rectangles, cut into cells of at most
/// [`DECAL_CELL`] units that follow the surface (banks, profiles, tube
/// walls), lifted [`DECAL_LIFT`] along its normal and patterned by kind. An
/// effect outside the lap is left out; validation reports it.
pub fn effect_tris(sampler: &SurfaceSampler, effects: &Effects) -> Vec<(EffectRef, Vec<Tri>)> {
    let one = |effects: Effects| -> Option<Vec<Tri>> {
        let rects = sampler.rects(&effects).ok()?;
        Some(rects.iter().flat_map(|r| decal(sampler, r)).collect())
    };
    let dash = effects
        .dash
        .iter()
        .enumerate()
        .filter(|(_, d)| !d.hidden)
        .filter_map(|(k, d)| Some((EffectRef::Dash(k), one(Effects { dash: vec![d.clone()], ..Effects::default() })?)));
    let recover = effects
        .recover
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.hidden)
        .filter_map(|(k, r)| Some((EffectRef::Recover(k), one(Effects { recover: vec![r.clone()], ..Effects::default() })?)));
    let surfaces = effects
        .surfaces
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.hidden)
        .filter_map(|(k, p)| Some((EffectRef::Surface(k), one(Effects { surfaces: vec![p.clone()], ..Effects::default() })?)));
    dash.chain(recover).chain(surfaces).collect()
}

/// Largest decal cell, in units along and across (half on dash plates).
pub const DECAL_CELL: f32 = 4.0;
/// Decal height over the road surface.
pub const DECAL_LIFT: f32 = 0.3;

/// One rectangle's grid of cells. Vertices are shared between cells, so
/// [`crate::track_tab::outline`] still finds only the rectangle's border.
fn decal(sampler: &SurfaceSampler, r: &SurfaceRect) -> Vec<Tri> {
    // Dash plates are small and carry chevrons: finer cells.
    let cell = if r.layer == gx_formats::coli_layout::SURFACE_DASH { DECAL_CELL / 2.0 } else { DECAL_CELL };
    let along = (((r.to - r.from) / cell).ceil() as usize).clamp(1, 512);
    let across = (((r.right - r.left) / cell).ceil() as usize).clamp(1, 64);
    let d = |i: usize| r.from + (r.to - r.from) * i as f32 / along as f32;
    let a = |j: usize| r.left + (r.right - r.left) * j as f32 / across as f32;
    let grid: Vec<Vec<V3>> = (0..=along)
        .map(|i| {
            (0..=across)
                .map(|j| {
                    let (p, n) = sampler.point(d(i), a(j));
                    std::array::from_fn(|k| p[k] + DECAL_LIFT * n[k])
                })
                .collect()
        })
        .collect();
    let centre = (r.left + r.right) / 2.0;
    let mut tris = Vec::with_capacity(along * across * 2);
    for i in 0..along {
        for j in 0..across {
            let color = pattern(r.layer, (d(i) + d(i + 1)) / 2.0, (a(j) + a(j + 1)) / 2.0 - centre, r.right - r.left);
            let (p00, p01, p11, p10) = (grid[i][j], grid[i][j + 1], grid[i + 1][j + 1], grid[i + 1][j]);
            tris.push(Tri { v: [p00, p01, p11], color, decal: true });
            tris.push(Tri { v: [p00, p11, p10], color, decal: true });
        }
    }
    tris
}

/// A kind's two-tone pattern at lap distance `d`, `x` units from the
/// rectangle's centre line, `width` wide: chevrons pointing ahead on dash
/// plates, lane stripes on recover strips, bars across jump plates, tiles
/// on ice, speckle on dirt, hazard stripes on damage.
pub fn pattern(layer: usize, d: f32, x: f32, width: f32) -> [u8; 4] {
    use gx_formats::coli_layout::{SURFACE_DAMAGE, SURFACE_DASH, SURFACE_DIRT, SURFACE_JUMP, SURFACE_RECOVER, SURFACE_SLIP};
    let (base, alt) = match layer {
        SURFACE_DASH => (DASH, [255, 120, 0, 255]),
        SURFACE_RECOVER => (PIT, [150, 215, 255, 255]),
        other => {
            let base = surface_colour(other);
            (base, base.map(|c| (f32::from(c) * 0.7) as u8))
        }
    };
    let band = |v: f32, size: f32| (v / size).floor().rem_euclid(2.0) == 1.0;
    let edge = x.abs() > width / 2.0 - 1.5;
    let alt_here = match layer {
        SURFACE_DASH => band(d - 0.6 * x.abs(), 6.0),
        SURFACE_RECOVER => edge,
        SURFACE_JUMP => band(d, 4.0),
        SURFACE_SLIP => band(d, 8.0) != band(x, 8.0),
        SURFACE_DIRT => ((d * 12.9898 + x * 78.233).sin() * 43_758.547).rem_euclid(1.0) > 0.6,
        SURFACE_DAMAGE => band(d + x, 5.0),
        _ => edge,
    };
    let mut color = if alt_here { alt } else { base };
    color[3] = 255;
    color
}

/// The 3D and timeline colour of a surface patch by layer: jump green, ice
/// pale blue, dirt brown, damage red.
pub fn surface_colour(layer: usize) -> [u8; 4] {
    use gx_formats::coli_layout::{SURFACE_DAMAGE, SURFACE_DIRT, SURFACE_JUMP, SURFACE_SLIP};
    match layer {
        SURFACE_JUMP => [90, 230, 120, 255],
        SURFACE_SLIP => [190, 235, 255, 255],
        SURFACE_DIRT => [150, 105, 60, 255],
        SURFACE_DAMAGE => [235, 60, 60, 255],
        _ => [160, 160, 160, 255],
    }
}

/// Screen triangles, culled when any corner is behind the camera, sorted
/// far to near, flat-shaded two-sided from a fixed light.
pub fn project_tris(camera: &Camera, size: [f32; 2], tris: &[Tri]) -> Vec<([[f32; 2]; 3], [u8; 4])> {
    let light = norm([0.3, 1.0, 0.2]);
    let shade_channel = |c: u8, shade: f32| (f32::from(c) * shade).round().clamp(0.0, 255.0) as u8;
    let mut out: Vec<(f32, [[f32; 2]; 3], [u8; 4])> = tris
        .iter()
        .filter_map(|tri| {
            let a = camera.project(tri.v[0], size)?;
            let b = camera.project(tri.v[1], size)?;
            let c = camera.project(tri.v[2], size)?;
            let normal = norm(cross(sub(tri.v[1], tri.v[0]), sub(tri.v[2], tri.v[0])));
            let shade = 0.55 + 0.45 * dot(normal, light).abs();
            let color = [
                shade_channel(tri.color[0], shade),
                shade_channel(tri.color[1], shade),
                shade_channel(tri.color[2], shade),
                tri.color[3],
            ];
            Some(((a.1 + b.1 + c.1) / 3.0, [a.0, b.0, c.0], color))
        })
        .collect();
    out.sort_by(|x, y| y.0.total_cmp(&x.0));
    out.into_iter().map(|(_, pixels, color)| (pixels, color)).collect()
}

pub trait Renderer {
    fn draw(&mut self, painter: &egui::Painter, rect: egui::Rect, camera: &Camera, scene: &Scene);
}

pub struct PainterRenderer;

impl Renderer for PainterRenderer {
    fn draw(&mut self, painter: &egui::Painter, rect: egui::Rect, camera: &Camera, scene: &Scene) {
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let mut mesh = egui::Mesh::default();
        for (pixels, color) in project_tris(camera, size, &scene.tris) {
            let color = egui::Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3]);
            let base = mesh.vertices.len() as u32;
            for p in pixels {
                mesh.colored_vertex(at(p), color);
            }
            mesh.add_triangle(base, base + 1, base + 2);
        }
        painter.add(egui::Shape::mesh(mesh));
        Self::draw_lines(painter, rect, camera, scene);
    }
}

impl PainterRenderer {
    /// The scene's lines, over whatever drew the triangles.
    pub fn draw_lines(painter: &egui::Painter, rect: egui::Rect, camera: &Camera, scene: &Scene) {
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        for line in &scene.lines {
            if let (Some((a, _)), Some((b, _))) = (camera.project(line.a, size), camera.project(line.b, size)) {
                let color = egui::Color32::from_rgba_unmultiplied(line.color[0], line.color[1], line.color[2], line.color[3]);
                painter.line_segment([at(a), at(b)], egui::Stroke::new(1.5_f32, color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout_doc::EffectRef;

    fn track() -> (GeneratedTrack, Effects) {
        let layout: gx_track::layout::Layout =
            serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        (layout.track().unwrap(), layout.effects)
    }

    #[test]
    fn surface_hit_tells_road_from_barrier() {
        let tri = |y: f32, color| Tri { v: [[-10.0, y, -10.0], [10.0, y, -10.0], [0.0, y, 10.0]], color, decal: false };
        let scene = Scene { tris: vec![tri(0.0, ROAD), tri(5.0, BARRIER)], lines: Vec::new(), bounds: None };
        assert_eq!(surface_hit_at(&scene, [0.0, 10.0, 0.0], [0.0, -1.0, 0.0]).map(|h| h.0), Some(Surface::Barrier), "the nearer one");
        assert_eq!(surface_hit_at(&scene, [0.0, 3.0, 0.0], [0.0, -1.0, 0.0]).map(|h| h.0), Some(Surface::Road));
        assert_eq!(surface_hit_at(&scene, [100.0, 3.0, 0.0], [0.0, -1.0, 0.0]).map(|h| h.0), None);
    }

    #[test]
    fn scene_covers_road_and_barriers() {
        let (track, _) = track();
        let scene = build_scene(&track);
        let road = scene.tris.iter().filter(|t| t.color == ROAD).count();
        let barrier = scene.tris.iter().filter(|t| t.color == BARRIER).count();
        assert!(road > 500 && barrier > road && road + barrier == scene.tris.len(), "{road} {barrier}");
        let (min, max) = scene.bounds.unwrap();
        assert!(min[1] > 550.0 && max[1] < 800.0);
        assert!(min[0] < 0.0 && max[0] > 1000.0);
    }

    #[test]
    fn the_road_under_a_look_can_be_told_from_the_rest() {
        let (track, _) = track();
        let whole = build_scene(&track);
        let scene = build_scene_beside(&track, &[], &[(300.0, 700.0)]);
        let count = |scene: &Scene, color| scene.tris.iter().filter(|t| t.color == color).count();
        assert!(count(&scene, LOOK_ROAD) > 0 && count(&scene, ROAD) > 0);
        assert!(count(&scene, LOOK_ROAD) + count(&scene, ROAD) >= count(&whole, ROAD), "no hole between them");
        assert_eq!(count(&scene, BARRIER), count(&whole, BARRIER));
        // It is road all the same: a click there hits it.
        let t = scene.tris.iter().find(|t| t.color == LOOK_ROAD).unwrap().v;
        let middle: V3 = std::array::from_fn(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
        assert_eq!(surface_hit_at(&scene, [middle[0], middle[1] + 5.0, middle[2]], [0.0, -1.0, 0.0]).unwrap().0, Surface::Road);
    }

    #[test]
    fn surface_patches_are_drawn_in_their_kind_colour() {
        let (track, mut effects) = track();
        effects.surfaces.push(gx_track::generate::SurfacePatch { layer: gx_formats::coli_layout::SURFACE_JUMP, from: 300.0, to: 420.0, lateral: 0.0, width: 20.0, hidden: false });
        let groups = effect_tris(&track.surface_sampler(), &effects);
        let (id, tris) = groups.last().unwrap();
        assert_eq!(*id, EffectRef::Surface(0));
        let jump = surface_colour(gx_formats::coli_layout::SURFACE_JUMP);
        assert!(!tris.is_empty() && tris.iter().all(|t| t.decal && t.color[1] >= t.color[0]), "green bars");
        assert!(tris.iter().any(|t| t.color == jump) && tris.iter().any(|t| t.color != jump), "two-tone bars");
        assert_ne!(surface_colour(gx_formats::coli_layout::SURFACE_JUMP), surface_colour(gx_formats::coli_layout::SURFACE_DAMAGE));
    }

    #[test]
    fn effect_tris_are_grouped_per_effect_and_lifted() {
        let (track, effects) = track();
        let groups = effect_tris(&track.surface_sampler(), &effects);
        let refs: Vec<EffectRef> = groups.iter().map(|g| g.0).collect();
        assert_eq!(refs, [EffectRef::Dash(0), EffectRef::Dash(1), EffectRef::Recover(0)]);
        // Cells of at most DECAL_CELL units: a 20×20 plate is a 10×10 grid, two-tone chevrons.
        assert!(groups[..2].iter().all(|g| g.1.len() == 200 && g.1.iter().all(|t| t.decal)));
        assert!(groups[0].1.iter().any(|t| t.color == DASH) && groups[0].1.iter().any(|t| t.color != DASH));
        assert!(!groups[2].1.is_empty() && groups[2].1.iter().any(|t| t.color == PIT));
        // Its border is still one outline (cells share vertices).
        assert_eq!(crate::track_tab::outline(&groups[0].1).len(), 4 * 10, "40 border edges of a 10×10 grid");
        // Lifted over the road: the plate at lateral −0.4 sits above the surface there.
        let road = track.surface_frame(effects.dash[0].at, effects.dash[0].lateral).unwrap().position;
        let lowest = groups[0].1.iter().flat_map(|t| t.v).map(|v| v[1]).fold(f32::MAX, f32::min);
        assert!(lowest > road[1] - 1.0, "{lowest} vs {}", road[1]);
    }

    #[test]
    fn hidden_effects_are_not_drawn_and_keep_their_indices() {
        let (track, mut effects) = track();
        effects.dash[0].hidden = true;
        let refs: Vec<EffectRef> = effect_tris(&track.surface_sampler(), &effects).iter().map(|g| g.0).collect();
        assert_eq!(refs, [EffectRef::Dash(1), EffectRef::Recover(0)]);
    }

    #[test]
    fn a_bad_effect_is_left_out_not_fatal() {
        let (track, mut effects) = track();
        effects.dash[0].at = -100.0;
        let refs: Vec<EffectRef> = effect_tris(&track.surface_sampler(), &effects).iter().map(|g| g.0).collect();
        assert_eq!(refs, [EffectRef::Dash(1), EffectRef::Recover(0)]);
    }

    #[test]
    fn projection_sorts_far_to_near_and_culls_behind() {
        let camera = Camera { target: [0.0, 0.0, 0.0], yaw: 0.0, pitch: 0.0, distance: 100.0, fov_y: 0.8 };
        let tri = |z: f32, color: [u8; 4]| Tri { v: [[-1.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]], color, decal: false };
        // Same normal, so shading scales both colours alike: 200 stays > 100.
        let tris = [tri(0.0, [100, 0, 0, 255]), tri(-50.0, [200, 0, 0, 255]), tri(150.0, [50, 0, 0, 255])];
        let projected = project_tris(&camera, [800.0, 600.0], &tris);
        assert_eq!(projected.len(), 2, "the triangle behind the eye is culled");
        assert!(projected[0].1[0] > projected[1].1[0], "far one (200) first: {projected:?}");
    }
}
