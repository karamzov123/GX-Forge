//! A track that is still an in-game course (`gx_track::course`): its road as
//! the points bend it, and its own models as the build leaves them.

use crate::gl_view::AtmosphereGl;
use crate::jobs;
use crate::scene::{Line, Scene, Tri};
use crate::game_view::{GameView, How, Prepared};
use crate::track_tab::{Markers, PreviewResult};
use eframe::egui;
use gx_formats::coli::flags::OBJECT_HIDDEN;
use gx_formats::coli_layout::{self, NewObject, TrackGraph};
use gx_project::ProjectFolder;
use gx_project::road_art::{GameMesh, StageModels, moved};
use gx_project::scenery::{PreviewTriangle, StageFiles};
use gx_track::course::{CourseObject, KnownObjects, ObjectChange};
use crate::objects::{Asset, ObjectId, Pose, course_ids, ray_triangle};
use gx_track::generate::SurfaceSampler;
use gx_track::layout::{Layout, LayoutIssue, Severity};
use gx_track::refit::{self, LapMap, Lens};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub const ROAD: [u8; 4] = [120, 124, 136, 255];
const FOLD: [u8; 4] = [220, 60, 50, 255];
const EDGE: [u8; 4] = [235, 40, 130, 255];

/// What the course's models depend on: the bend (none with normal points),
/// the changed objects, whether another sky was picked, what of the road
/// is still the course's beside normal points, and whether it is unlit.
type Drawn = (Option<Lens>, Vec<ObjectChange>, bool, Vec<(f64, f64)>, bool);

#[derive(Default)]
pub struct CourseView {
    /// The template folder and the course's own road.
    source: Option<(Arc<ProjectFolder>, Arc<TrackGraph>)>,
    view: GameView,
    job: Option<Receiver<Result<CourseArt, String>>>,
    asked: Option<(Drawn, Instant, bool)>,
    /// Counts what was handed to the GPU; 0: nothing yet.
    shown: u64,
    pub problem: Option<String>,
    /// The objects that can be changed, as the bent road has them, and what
    /// each model is picked by.
    pub known: KnownObjects,
    meshes: HashMap<String, PickMesh>,
}

/// What is read of the course at once.
pub struct CourseArt {
    pub drawn: Prepared,
    pub known: KnownObjects,
    pub meshes: HashMap<String, PickMesh>,
}

/// A model's triangles about the point it is held by.
pub struct PickMesh {
    pub triangles: Vec<PreviewTriangle>,
    /// How far they reach from that point.
    pub radius: f32,
    /// The least and the greatest of their corners.
    pub bounds: [[f32; 3]; 2],
}

/// Models that reach further than this (grounds, domes) are chosen in the
/// Outliner only: in the view they would catch every click beside the road.
const TOO_BIG_TO_CLICK: f32 = 2500.0;

/// Whether `name` is part of course `stage`'s road, which its points bend
/// (`own_road`) or have taken the place of, or the game's own map of it.
fn is_road(name: &str, stage: u8, own_road: bool) -> bool {
    let on_it = |parts: &[&str]| name.starts_with(&format!("C{stage:02}_")) && parts.iter().any(|part| name.contains(part));
    gx_project::course::is_road_model(name, stage) || on_it(&["MAP"]) || (own_road && on_it(&["GRID", "ST_F"]))
}

/// The course as the layout in `files` has it; `before` is its layout file
/// without the changes to its objects, `own_road` whether the road is still
/// the course's, `unlit` whether it is raced in a slot too dark for it.
pub fn course_art(files: &StageFiles, before: &[u8], stage: u8, own_road: bool, unlit: bool) -> Result<CourseArt, String> {
    let sky: HashSet<String> = gx_track::atmosphere::venue_for_slot(stage).sky_layers().into_iter().map(|layer| layer.model).collect();
    let (mut known, mut meshes) = (Vec::new(), HashMap::<String, (PickMesh, [f32; 3])>::new());
    let mut models = StageModels::new(files);
    for (index, object) in coli_layout::dynamic_objects(before).map_err(|e| e.to_string())?.iter().enumerate() {
        let Some(name) = object.models.first() else { continue };
        if object.flags & OBJECT_HIDDEN != 0 || object.flags & 1 == 0 || is_road(name, stage, own_road) || sky.contains(name) {
            continue;
        }
        let Ok(new) = coli_layout::object_as_new(before, index) else { continue };
        if !meshes.contains_key(name) {
            let Ok(submeshes) = models.read(name) else { continue };
            let Some(mesh) = pick_mesh(&submeshes) else { continue };
            meshes.insert(name.clone(), mesh);
        }
        known.push(CourseObject {
            index: index as u16,
            name: name.clone(),
            position: new.translation,
            rotation: new.angles.map(|a| f32::from(a) / 65536.0 * 360.0),
            scale: new.scale,
            pivot: meshes[name].1,
            moves: new.raw_anim.is_some(),
        });
    }
    Ok(CourseArt { drawn: course_drawn(files, &mut models, unlit)?, known: KnownObjects(Arc::new(known)), meshes: meshes.into_iter().map(|(name, mesh)| (name, mesh.0)).collect() })
}

/// The model's triangles about the point it is held by, as placed models are:
/// the middle of its foot.
fn pick_mesh(submeshes: &[GameMesh]) -> Option<(PickMesh, [f32; 3])> {
    let points = || submeshes.iter().flat_map(|s| &s.triangles).flatten().map(|v| v.position);
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points() {
        for k in 0..3 {
            (low[k], high[k]) = (low[k].min(p[k]), high[k].max(p[k]));
        }
    }
    if low[0] > high[0] {
        return None;
    }
    let pivot = [(low[0] + high[0]) / 2.0, low[1], (low[2] + high[2]) / 2.0];
    let about = |p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| p[k] - pivot[k]) };
    let radius = points().map(|p| about(p).iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max).sqrt();
    let triangles = submeshes.iter().flat_map(|s| &s.triangles).map(|tri| (tri.map(|v| about(v.position)), [200; 3])).collect();
    Some((PickMesh { triangles, radius, bounds: [about(low), about(high)] }, pivot))
}

/// The course's visible models, each submesh once with all its places.
fn course_drawn(files: &StageFiles, models: &mut StageModels, unlit: bool) -> Result<Prepared, String> {
    let coli = files.coli.as_deref().ok_or("the course has no layout file")?;
    // (Copies whose textures move alike together.)
    type Speeds = [[u32; 2]; 4];
    let mut places: BTreeMap<(String, Speeds), Vec<NewObject>> = BTreeMap::new();
    for (index, object) in coli_layout::dynamic_objects(coli).map_err(|e| e.to_string())?.iter().enumerate() {
        // Bit 0: drawn with one player's view.
        if object.flags & OBJECT_HIDDEN != 0 || object.flags & 1 == 0 {
            continue;
        }
        if let Ok(new) = coli_layout::object_as_new(coli, index) {
            let speeds = coli_layout::uv_speeds(object.flags, new.block_34.as_ref()).map(|speed| speed.map(f32::to_bits));
            places.entry((new.model.clone(), speeds)).or_default().push(new);
        }
    }
    let mut out = Prepared::default();
    for ((name, speeds), objects) in &places {
        // (A skeleton's model, or a name only the game's code knows.)
        let Ok(meshes) = models.read(name) else { continue };
        let how = How { unlit, speeds: Some(speeds.map(|speed| speed.map(f32::from_bits))), ..How::default() };
        for mesh in &meshes {
            out.add(mesh, how, objects.iter().map(|object| moved(|p| object.point(p))));
        }
    }
    Ok(out.sorted())
}

/// The road of course `graph` as `layout` bends it (pure; run on a worker).
pub fn compute_preview(revision: u64, layout: &Layout, graph: &TrackGraph, cameras: &[(u8, gx_formats::minimap::MinimapCamera)]) -> PreviewResult {
    let mut issues = layout.validate(None).0;
    let mut result = PreviewResult { revision, ..Default::default() };
    let bent = match (issues.iter().any(|i| i.severity == Severity::Error), layout.course_lens()) {
        (false, Some(lens)) => refit::baseline(graph, &lens).and_then(|fitted| refit::apply(graph, &fitted, &lens)).and_then(|bent| Ok((LapMap::new(&bent.graph)?, bent, lens))),
        _ => {
            result.issues = issues;
            return result;
        }
    };
    match bent {
        Err(error) => issues.push(LayoutIssue { severity: Severity::Error, message: format!("The course's road can't be bent like this: {error}.") }),
        Ok((map, bent, lens)) => {
            let warning = |message: String| LayoutIssue { severity: Severity::Warning, message };
            for (from, to) in &bent.folds {
                issues.push(warning(format!("The road folds over itself at {from:.0}–{to:.0} (red): it turns tighter than half its width. Spread the move over more points.")));
            }
            if bent.unfollowed_turn > 0.5 {
                issues.push(warning(format!("Somewhere the road keeps its own angle where the points ask for {:.0}° more: this course's road cannot roll there.", bent.unfollowed_turn)));
            }
            let steps = ((map.length() / 8.0).ceil() as usize).clamp(64, 8000);
            let at = |k: usize| map.length() * k as f64 / steps as f64;
            // (The last frame is the first again: the lap is closed.)
            let frames: Vec<_> = (0..=steps).filter_map(|k| map.frame(at(k % steps))).collect();
            if let Some(sampler) = SurfaceSampler::of_frames(&frames) {
                let samples = sampler.road_samples();
                let distance = |s: f64| -> f32 {
                    let x = (s / map.length()).clamp(0.0, 1.0) * (samples.len() - 1) as f64;
                    let i = (x as usize).min(samples.len() - 2);
                    samples[i].distance + (samples[i + 1].distance - samples[i].distance) * (x - i as f64) as f32
                };
                result.markers = Markers {
                    points: lens.anchors.iter().map(|&a| distance(f64::from(a))).collect(), nodes: (0..map.node_count())
                        .scan(0.0, |s, k| {
                            let at = *s;
                            *s += map.node_length(k).unwrap_or(0.0);
                            Some(distance(at))
                        })
                        .collect(),
                };
                let mut scene = Scene::default();
                for (k, pair) in samples.windows(2).enumerate() {
                    let folded = bent.folds.iter().any(|&(from, to)| (f64::from(from)..=f64::from(to)).contains(&at(k)));
                    let color = if folded { FOLD } else { ROAD };
                    let ([l0, r0], [l1, r1]) = ([pair[0].rim[0], pair[0].rim[1]], [pair[1].rim[0], pair[1].rim[1]]);
                    scene.tris.push(Tri { v: [l0, r0, r1], color, decal: false });
                    scene.tris.push(Tri { v: [l0, r1, l1], color, decal: false });
                    scene.lines.push(Line { a: l0, b: l1, color: EDGE });
                    scene.lines.push(Line { a: r0, b: r1, color: EDGE });
                }
                scene.bounds = crate::scene::bounds_of(&scene.tris);
                issues.push(LayoutIssue { severity: Severity::Info, message: format!("Lap: {:.0} units, {} nodes.", sampler.length(), graph.nodes.len()) });
                result.scene = Some(scene);
                // (The game's own map shows its own course, whatever this says.)
                let centre: Vec<[f32; 3]> = samples.iter().map(|s| s.centre).collect();
                let own = layout.course.as_ref().map(|course| course.stage).filter(|_| bent.graph == *graph);
                result.framing = cameras.iter().filter(|(slot, camera)| own == Some(*slot) || gx_track::minimap::frames(&centre, camera)).map(|c| c.0).collect();
                result.track = Some(Arc::new((sampler, samples)));
            }
        }
    }
    result.issues = issues;
    result
}

impl CourseView {
    /// For the track in `project`; nothing when it is not made from a course.
    pub fn open(layout: &Layout, project: impl FnOnce() -> Result<ProjectFolder, gx_project::ProjectError>) -> Result<CourseView, String> {
        if layout.course.is_none() {
            return Ok(Self::default());
        }
        let project = project().map_err(|e| e.to_string())?;
        let graph = coli_layout::read_track_graph(&project.retail_coli().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        Ok(Self { source: Some((Arc::new(project), Arc::new(graph))), ..Self::default() })
    }

    /// The template folder of the course, if the track is made from one.
    pub fn project(&self) -> Option<Arc<ProjectFolder>> {
        self.source.as_ref().map(|s| s.0.clone())
    }

    pub fn graph(&self) -> Option<Arc<TrackGraph>> {
        self.source.as_ref().map(|s| s.1.clone())
    }

    /// Whether the course's own models can be seen.
    pub fn shows(&self) -> bool {
        self.shown > 0 && !self.view.failed()
    }

    /// Whether what is drawn is the course as the track has it now.
    pub fn is_as_built(&self) -> bool {
        self.shows() && self.job.is_none() && self.asked.as_ref().is_some_and(|asked| asked.2)
    }

    pub fn mesh(&self, asset: &Asset) -> Option<&[PreviewTriangle]> {
        let Asset::Retail { model, .. } = asset else { return None };
        self.meshes.get(model).map(|mesh| mesh.triangles.as_slice())
    }

    /// The edges of the box round `id`, one of the course's own.
    pub fn outline(&self, layout: &Layout, id: ObjectId) -> Vec<[[f32; 3]; 2]> {
        let ObjectId::Course(k) = id else { return Vec::new() };
        let Some((object, place)) = layout.course_object(k) else { return Vec::new() };
        let Some(mesh) = self.meshes.get(&object.name) else { return Vec::new() };
        let at = Pose { position: place.position, angles: place.rotation, scale: place.scale }.transform();
        let corner = |n: usize| at(std::array::from_fn(|a| mesh.bounds[n >> a & 1][a]));
        (0..8usize).flat_map(|n| (0..3).filter(move |a| n >> a & 1 == 0).map(move |a| (n, n | 1 << a))).map(|(a, b)| [corner(a), corner(b)]).collect()
    }

    /// The nearest of the course's visible objects the ray (`dir` of length 1)
    /// meets, with its distance.
    pub fn pick(&self, layout: &Layout, origin: [f32; 3], dir: [f32; 3]) -> Option<(ObjectId, f32)> {
        use crate::camera::{dot, sub};
        let mut best: Option<(ObjectId, f32)> = None;
        for id in course_ids(layout) {
            let ObjectId::Course(k) = id else { continue };
            let Some((object, place)) = layout.course_object(k).filter(|o| !o.1.hidden) else { continue };
            let Some(mesh) = self.meshes.get(&object.name) else { continue };
            // (First whether the ray comes near it at all.)
            let reach = mesh.radius * place.scale.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let to = sub(place.position, origin);
            let along = dot(to, dir);
            if reach > TOO_BIG_TO_CLICK || along < -reach || best.is_some_and(|b| along - reach > b.1) || dot(to, to) - along * along > reach * reach {
                continue;
            }
            let at = Pose { position: place.position, angles: place.rotation, scale: place.scale }.transform();
            let hit = mesh.triangles.iter().filter_map(|(tri, _)| ray_triangle(origin, dir, &tri.map(&at))).min_by(f32::total_cmp);
            if let Some(t) = hit.filter(|t| best.is_none_or(|b| *t < b.1)) {
                best = Some((id, t));
            }
        }
        best
    }

    /// Whether any of its textures moves.
    pub fn moves(&self) -> bool {
        self.shows() && self.view.moves()
    }

    pub fn reading(&self) -> bool {
        self.job.is_some()
    }

    /// Have the models made again when `layout` changed them, once the
    /// pointer is let go.
    pub fn update(&mut self, ctx: &egui::Context, layout: &Layout, kept: &[(f64, f64)], slot: u8, iso: &Path, dragging: bool) {
        let (Some((project, _)), Some(course), lens) = (&self.source, &layout.course, layout.course_lens()) else { return };
        if let Some(ended) = jobs::poll(&mut self.job) {
            match ended.answer().unwrap_or_else(|| Err("the course's models could not be read".into())) {
                Ok(art) => {
                    self.shown += 1;
                    self.view.set(self.shown, art.drawn);
                    (self.known, self.meshes) = (art.known, art.meshes);
                    self.problem = None;
                }
                Err(error) => self.problem = Some(error),
            }
        }
        let unlit = matches!([course.stage, slot].map(|s| gx_track::CourseSlot::new(u16::from(s))), [Ok(own), Ok(raced)] if gx_project::course::course_unlit(own, raced));
        let now: Drawn = (lens, course.objects.clone(), gx_project::course::picks_a_sky(&layout.atmosphere, course.stage), kept.to_vec(), unlit);
        if self.asked.as_ref().is_none_or(|a| a.0 != now) {
            // (The first time at once.)
            let first = self.asked.is_none();
            self.asked = Some((now, if first { Instant::now() - Duration::from_secs(1) } else { Instant::now() }, false));
        }
        let Some((_, since, started)) = &mut self.asked else { return };
        if *started || self.job.is_some() {
            return;
        }
        if dragging || since.elapsed() < Duration::from_millis(250) {
            ctx.request_repaint_after(Duration::from_millis(260));
            return;
        }
        *started = true;
        let (stage, own_road) = (course.stage, layout.is_course_road() || !kept.is_empty());
        let (project, layout, iso, ctx) = (project.clone(), layout.clone(), iso.to_owned(), ctx.clone());
        self.job = Some(jobs::start(move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| project.course_art(&layout, &iso).map_err(|e| e.to_string()).and_then(|(files, before)| course_art(&files, &before, stage, own_road, unlit))));
            ctx.request_repaint();
            made.unwrap_or_else(|_| Err("the course's models could not be read".into()))
        }));
    }

    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect, camera: &crate::camera::Camera, fog: Option<AtmosphereGl>, seconds: f64) {
        if self.shows() {
            painter.add(self.view.callback(rect, camera, fog, seconds, 0.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn courses_are_drawn_and_their_points_lie_on_the_road() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else { return };
        let dir = tempfile::tempdir().unwrap();
        for stage in [1, 5, 15, 21] {
            let workspace = gx_project::TrackWorkspace::create_from_course(&iso, &dir.path().join(stage.to_string()), stage).unwrap();
            let layout = workspace.load_layout().unwrap();
            let project = workspace.template().unwrap();
            let graph = coli_layout::read_track_graph(&project.retail_coli().unwrap()).unwrap();
            let preview = compute_preview(1, &layout, &graph, &[]);
            assert!(preview.issues.iter().all(|i| i.severity == Severity::Info), "{stage}: {:?}", preview.issues);
            let track = preview.track.unwrap();
            assert_eq!(preview.markers.points.len(), layout.points.len());
            for (point, &d) in layout.points.iter().zip(&preview.markers.points) {
                let [x, y, z] = track.0.point(d, 0.0).0;
                let off = (x - point.x).hypot(y - point.y).hypot(z - point.z);
                assert!(off < 8.0, "{stage}: the point at {d} is {off} off");
            }
            let begun = Instant::now();
            let (files, before) = project.course_art(&layout, &iso).unwrap();
            let CourseArt { drawn, known, meshes } = course_art(&files, &before, stage, true, false).unwrap();
            println!("course {stage}: {} objects to change, read in {:?}", known.0.len(), begun.elapsed());
            assert!(known.0.len() > 100 && known.0.iter().all(|o| !is_road(&o.name, stage, true)), "{stage}");
            // Each stands where it is drawn: a ray onto one of its faces meets it
            // there (or its twin: Aeropolis has towers in the same place).
            let mut layout = layout;
            layout.course.as_mut().unwrap().known = known;
            let mut view = CourseView { meshes, ..Default::default() };
            view.known = layout.course.as_ref().unwrap().known.clone();
            let mut met = 0;
            use crate::camera::{cross, norm, sub};
            let slots: Vec<usize> = (0..view.known.0.len()).step_by(9).collect();
            for &k in &slots {
                let (object, place) = layout.course_object(k).unwrap();
                let mesh = &view.meshes[&object.name];
                if mesh.radius * place.scale[0] > TOO_BIG_TO_CLICK {
                    met += 1;
                    continue;
                }
                let at = Pose { position: place.position, angles: place.rotation, scale: place.scale }.transform();
                let hit = mesh.triangles.iter().any(|(tri, _)| {
                    let tri = tri.map(&at);
                    let middle: [f32; 3] = std::array::from_fn(|a| (tri[0][a] + tri[1][a] + tri[2][a]) / 3.0);
                    let face = norm(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0])));
                    let from = std::array::from_fn(|a| middle[a] + face[a]);
                    view.pick(&layout, from, face.map(|v| -v)).is_some_and(|(id, t)| id == ObjectId::Course(k) || t < 1.01)
                });
                met += usize::from(hit);
            }
            assert!(met * 100 >= slots.len() * 95, "{stage}: {met} of {} can be picked", slots.len());
            let (count, triangles, finite) = drawn.counts();
            println!("course {stage}: {count} meshes, {triangles} triangles");
            assert!(count > 20 && triangles > 5000 && finite, "{stage}");
        }
    }
}
