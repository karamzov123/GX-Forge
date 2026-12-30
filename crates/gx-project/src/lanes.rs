//! Recover lanes laid on the road as it is drawn. The road's models are flat
//! pieces: in a hollow they stand above its true surface, on a crest below
//! it, and each course's own are cut differently.

use crate::{ProjectError, ProjectFolder};
use gx_formats::{gcmf, gma, lz};
use std::collections::HashMap;

type V3 = [f32; 3];

/// How far over the drawn road a lane lies.
pub(crate) const LANE_LIFT: f32 = 0.5;
/// Farther above or below the true surface, what is drawn is not the road.
const REACH: f32 = 3.0;
/// Strips side by side a lane is made of where a course's own road is drawn:
/// its rims and panels are uneven, and a lane that rose over them in one
/// piece would hide the machines.
pub(crate) const COLUMNS: usize = 6;
/// Places looked at across a strip.
const ACROSS: usize = 4;
/// Most boxes one triangle goes into.
const MOST_BOXES: f32 = 1000.0;
/// Side of the boxes the triangles are sorted into.
const BOX: f32 = 40.0;

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: V3, b: V3) -> f32 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The triangles of the drawn road, by place.
#[derive(Default)]
struct Drawn {
    triangles: Vec<[V3; 3]>,
    boxes: HashMap<[i32; 3], Vec<usize>>,
    /// Those that would fill more than [`MOST_BOXES`]: looked at everywhere.
    large: Vec<usize>,
}

impl Drawn {
    fn add(&mut self, triangle: [V3; 3]) {
        let at = |v: f32| (v / BOX).floor() as i32;
        let least: V3 = std::array::from_fn(|k| triangle.iter().map(|p| p[k]).fold(f32::MAX, f32::min) - REACH);
        let most: V3 = std::array::from_fn(|k| triangle.iter().map(|p| p[k]).fold(f32::MIN, f32::max) + REACH);
        // (A broken one has no size.)
        let boxes: f32 = (0..3).map(|k| (most[k] - least[k]) / BOX + 2.0).product();
        if !boxes.is_finite() {
            return;
        }
        if boxes > MOST_BOXES {
            self.large.push(self.triangles.len());
            self.triangles.push(triangle);
            return;
        }
        for x in at(least[0])..=at(most[0]) {
            for y in at(least[1])..=at(most[1]) {
                for z in at(least[2])..=at(most[2]) {
                    self.boxes.entry([x, y, z]).or_default().push(self.triangles.len());
                }
            }
        }
        self.triangles.push(triangle);
    }

    /// How far over `p`, along `up`, the topmost piece of road there is.
    fn over(&self, p: V3, up: V3) -> Option<f32> {
        let near = self.boxes.get(&p.map(|v| (v / BOX).floor() as i32)).into_iter().flatten();
        near.chain(&self.large).filter_map(|&i| height(&self.triangles[i], p, up)).filter(|h| h.abs() <= REACH).max_by(f32::total_cmp)
    }
}

/// Where the line through `p` along `up` meets a triangle that lies across
/// it (a wall does not).
fn height([a, b, c]: &[V3; 3], p: V3, up: V3) -> Option<f32> {
    let n = cross(sub(*b, *a), sub(*c, *a));
    let along = dot(n, up);
    if along.abs() < 0.7 * dot(n, n).sqrt() || along == 0.0 {
        return None;
    }
    let h = dot(n, sub(*a, p)) / along;
    let q: V3 = std::array::from_fn(|k| p[k] + h * up[k]);
    // Inside, or on an edge.
    let side = |u: V3, v: V3| dot(cross(sub(v, u), sub(q, u)), n) / dot(n, n);
    [side(*a, *b), side(*b, *c), side(*c, *a)].iter().all(|s| *s >= -1e-3).then_some(h)
}

/// How much each vertex of a lane goes up (or down) for all of it to lie
/// over the drawn road, its middle and what is between two rows too.
fn raises(drawn: &Drawn, surface: &[(V3, V3)]) -> Vec<f32> {
    let mix = |a: V3, b: V3, t: f32| -> V3 { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) };
    let mut raised: Vec<f32> = surface.iter().map(|(p, up)| drawn.over(*p, *up).unwrap_or(0.0)).collect();
    let rows = surface.len() / 2;
    let row = |i: usize| (surface[2 * i], surface[2 * i + 1]);
    for i in 0..rows {
        let own = row(i);
        // (The next row may be another lane's, somewhere else.)
        let next = (i + 1 < rows).then(|| row(i + 1)).filter(|n| dot(sub(n.0.0, own.0.0), sub(n.0.0, own.0.0)) < 400.0);
        for between in [0.0, 0.25, 0.5, 0.75] {
            let Some(other) = next.or((between == 0.0).then_some(own)) else { break };
            let j = if next.is_some() { i + 1 } else { i };
            let ends = [0, 1].map(|side| {
                let (a, b) = if side == 0 { (own.0, other.0) } else { (own.1, other.1) };
                (mix(a.0, b.0, between), mix(a.1, b.1, between), raised[2 * i + side] * (1.0 - between) + raised[2 * j + side] * between)
            });
            let short = (0..=ACROSS)
                .filter_map(|k| {
                    let t = k as f32 / ACROSS as f32;
                    let over = drawn.over(mix(ends[0].0, ends[1].0, t), mix(ends[0].1, ends[1].1, t))?;
                    Some(over - (ends[0].2 + (ends[1].2 - ends[0].2) * t))
                })
                .fold(0.0, f32::max);
            for at in [i, j].into_iter().take(if i == j || between == 0.0 { 1 } else { 2 }) {
                raised[2 * at] += short;
                raised[2 * at + 1] += short;
            }
        }
    }
    // Strips side by side stay together.
    let key = |p: V3| p.map(|v| (v * 20.0).round() as i32);
    let mut most: HashMap<[i32; 3], f32> = HashMap::new();
    for ((p, _), raise) in surface.iter().zip(&raised) {
        most.entry(key(*p)).and_modify(|m| *m = m.max(*raise)).or_insert(*raise);
    }
    surface.iter().map(|(p, _)| most[&key(*p)]).collect()
}

/// Raise `lanes` ([`gx_track::generate::SurfaceSampler::pit_strips`], [`LANE_LIFT`]
/// over the true surface) as far over the triangles of `road`, as [`ProjectFolder::lay_lanes`] does.
pub(crate) fn raise_lanes(road: impl Iterator<Item = [V3; 3]>, lanes: &mut [Vec<[f32; 11]>]) {
    let mut drawn = Drawn::default();
    road.for_each(|t| drawn.add(t));
    let up = |v: &[f32; 11]| -> V3 { [v[3], v[4], v[5]] };
    let surface: Vec<(V3, V3)> = lanes.iter().flatten().map(|v| (std::array::from_fn(|k| v[k] - LANE_LIFT * up(v)[k]), up(v))).collect();
    for (v, over) in lanes.iter_mut().flatten().zip(raises(&drawn, &surface)) {
        let up = up(v);
        (0..3).for_each(|k| v[k] += over * up[k]);
    }
}

impl ProjectFolder {
    /// Lay the lanes in model `lanes` (drawn [`LANE_LIFT`] over the true
    /// surface) as far over what `road` and the retail looks draw there.
    pub(crate) fn lay_lanes(&mut self, lanes: &str, road: &str) -> Result<(), ProjectError> {
        let name = format!("stage/st{:02}.gma.lz", self.target_slot.get());
        let asset = self.assets.iter().find(|a| a.name == name).ok_or_else(|| ProjectError::MissingProjectColiAsset(name.clone()))?;
        let stage = lz::decompress(&asset.bytes)?;
        let models = gma::named_models(&stage)?;
        let Some(&(_, start, end)) = models.iter().find(|m| m.0 == lanes) else { return Ok(()) };
        let mut drawn = Drawn::default();
        for (_, from, to) in models.iter().filter(|m| m.0 == road || m.0.starts_with("GXF_LOOK")) {
            gcmf::textured_triangles(&stage[*from..*to])?.into_iter().for_each(|(_, t)| drawn.add(t.map(|v| v.0)));
        }
        // The true surface under every vertex. A lane's rows are pairs, one
        // from each side of it (`GeneratedTrack::pit_strips`).
        let mut surface: Vec<(V3, V3)> = Vec::new();
        gcmf::map_vertices(&stage[start..end], |p, directions| {
            let up = directions[0];
            surface.push((std::array::from_fn(|k| p[k] - LANE_LIFT * up[k]), up));
            p
        })?;
        let raised = raises(&drawn, &surface);
        let mut next = raised.iter();
        let laid = gcmf::map_vertices(&stage[start..end], |p, directions| {
            let over = next.next().copied().unwrap_or(0.0);
            std::array::from_fn(|k| p[k] + over * directions[0][k])
        })?;
        if let Some(laid) = laid {
            let stage = gma::resize_model(&stage, lanes, &laid)?;
            self.set_asset(&name, &stage);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_topmost_road_near_the_surface_counts_and_walls_do_not() {
        let mut drawn = Drawn::default();
        let flat = |y: f32| [[0.0, y, 0.0], [0.0, y, 90.0], [90.0, y, 0.0]];
        let up = [0.0, 1.0, 0.0];
        assert_eq!(drawn.over([10.0, 0.0, 10.0], up), None);
        for y in [-2.0, 1.5, 8.0] {
            drawn.add(flat(y));
        }
        drawn.add([[10.0, -5.0, 0.0], [10.0, 2.5, 0.0], [10.0, 2.5, 90.0]]);
        assert_eq!(drawn.over([10.0, 0.0, 10.0], up), Some(1.5), "8 up is another road");
        assert_eq!(drawn.over([10.0, 7.0, 10.0], up), Some(1.0));
        assert_eq!(drawn.over([80.0, 0.0, 80.0], up), None, "beside it");
        // One larger than any road, or broken, costs no more than another.
        drawn.add([[-1e9, 2.0, -1e9], [-1e9, 2.0, 1e9], [1e9, 2.0, 0.0]]);
        drawn.add([[f32::INFINITY, 0.0, 0.0], [0.0, 0.0, 90.0], [90.0, 0.0, 0.0]]);
        assert!(drawn.boxes.len() < 10_000);
        assert_eq!(drawn.over([10.0, 0.0, 10.0], up), Some(2.0));
        // Seen from the other side too: some courses draw both.
        let [a, b, c] = flat(-1.0);
        let mut turned = Drawn::default();
        turned.add([a, c, b]);
        assert_eq!(turned.over([10.0, 0.0, 10.0], up), Some(-1.0));
    }

    /// Screw Drive's lanes run through its loop, where its road's flat pieces
    /// are long: none of it may show through, and the lane may not hide the
    /// machines either.
    #[test]
    fn lanes_on_a_courses_own_road_lie_just_over_it() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(std::path::PathBuf::from) else {
            assert!(std::env::var_os("GX_REQUIRE_RETAIL").is_none(), "GX_RETAIL_ISO is not set");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let mut layout = crate::course::road_of(&iso, 31).unwrap().0;
        (layout.course, layout.max_nodes) = (None, None);
        let workspace = crate::TrackWorkspace::create(&iso, &dir.path().join("track"), &layout).unwrap();
        let mods = dir.path().join("mods");
        workspace.write_slot_to_fzgx_mod_dir(&layout, gx_track::CourseSlot::new(9).unwrap(), &iso, &crate::TrackVisuals::course01_default(), &mods).unwrap();
        let stage = lz::decompress(&std::fs::read(mods.join("stage/st09.gma.lz")).unwrap()).unwrap();
        let mut drawn = Drawn::default();
        let mut lanes = Vec::new();
        for (name, from, to) in gma::named_models(&stage).unwrap() {
            let triangles = || gcmf::textured_triangles(&stage[from..to]).unwrap().into_iter().map(|(_, t)| t.map(|v| v.0));
            if name.starts_with("GXF_LOOK") {
                triangles().for_each(|t| drawn.add(t));
            } else if name == crate::TrackVisuals::course01_default().pit_model.unwrap() {
                lanes.extend(triangles());
            }
        }
        let sampler = layout.active().track().unwrap().surface_sampler();
        let samples = sampler.road_samples();
        let mut over = Vec::new();
        for t in &lanes {
            for (a, b) in [(0.33, 0.33), (0.1, 0.1), (0.8, 0.1), (0.1, 0.8), (0.5, 0.5), (0.0, 0.5), (0.5, 0.0)] {
                let p: V3 = std::array::from_fn(|k| t[0][k] * (1.0 - a - b) + t[1][k] * a + t[2][k] * b);
                let near = samples.iter().min_by(|x, y| dot(sub(x.centre, p), sub(x.centre, p)).total_cmp(&dot(sub(y.centre, p), sub(y.centre, p)))).unwrap();
                let up = sampler.cross_section(near.distance).unwrap().up;
                over.extend(drawn.over(p, up).map(|h| -h));
            }
        }
        assert!(lanes.len() > 100 && over.len() > lanes.len() / 2, "{} of {}", over.len(), lanes.len());
        let through = over.iter().filter(|h| **h < 0.0).count();
        let high = over.iter().filter(|h| **h > 1.5).count();
        assert!(through == 0 && high * 20 < over.len() && over.iter().all(|h| *h < 2.5), "{through} through, {high} high of {} places: {:?} to {:?}", over.len(), over.iter().copied().min_by(f32::total_cmp), over.iter().copied().max_by(f32::total_cmp));
    }
}
