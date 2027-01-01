//! The Track tab: edit a layout in 3D, see the generated road live, check
//! it, and Build & Test into Dolphin.

use crate::kit::Choices as _;
use crate::asset_browser::{placed_tris, stage_label};
use crate::library::{AssetLibrary, Dragged, LibraryDrag, TextureDrag};
use crate::scene::{Surface, surface_hit_at};
use crate::objects::{Asset, ObjectId, object_asset, object_ids, pick_object};
use crate::branch_edit::{PointRef, RoadAt, live_routes, road_at, route_forward, route_insert_index};
use crate::camera::{Camera, V3};
use crate::dolphin::{LaunchConfig, Session, foreign_dolphins};
use crate::gizmo::{AxisDrag, Gizmo, Handle, point_forward};
use crate::items::Clip;
use crate::layout_doc::{EffectRef, LayoutDoc};
use crate::pick::{
    RecoverPart, RoadPosition, drag_dash, ground_hit, snap_to, drag_patch, drag_recover, recover_lateral, effect_under, pick_point, recover_part, road_hit, road_under,
};
use crate::timeline;

#[path = "timeline_ui.rs"]
mod timeline_ui;
#[path = "view3d.rs"]
pub(crate) mod view3d;
#[path = "roads_ui.rs"]
mod roads_ui;
#[path = "brushes.rs"]
mod brushes;
#[path = "commands.rs"]
mod commands;
#[path = "filter.rs"]
mod filter;
#[path = "dock.rs"]
mod dock;
#[path = "prefs.rs"]
mod prefs;
#[path = "area.rs"]
mod area;
#[path = "designer.rs"]
mod designer;
#[path = "sections.rs"]
mod sections;
#[path = "first_lap.rs"]
mod first_lap;
#[path = "guides.rs"]
pub(crate) mod guides;
#[path = "shapes.rs"]
mod shapes;
#[path = "export_ui.rs"]
mod export_ui;
#[path = "studio/mod.rs"]
mod studio;
#[path = "viewport.rs"]
mod viewport;
#[path = "normal_points.rs"]
mod normal_points;
#[path = "goal_ui.rs"]
mod goal_ui;
#[path = "road_import.rs"]
mod road_import;
#[path = "atmosphere_ui.rs"]
mod atmosphere_ui;
use crate::scene::{Line, PainterRenderer, Renderer, Scene, Tri, build_scene, effect_tris};
use eframe::egui;
use gx_formats::minimap::MinimapCamera;
use gx_project::{BuiltTrack, TrackVisuals, TrackWorkspace, max_generated_nodes};
use gx_track::CourseSlot;
use gx_track::generate::{DashPlate, Rails, RecoverStrip, RoadSample, RoutePoint, Shape, Side, SurfaceSampler};
use gx_track::layout::{Layout, LayoutIssue, LayoutPoint, RoadPath, Severity, SplineKind, TextureRef};
use gx_track::roads::{End, RoadId};


/// `pos` relative to `rect`'s top-left corner.
fn local_pos(pos: egui::Pos2, rect: egui::Rect) -> egui::Pos2 {
    egui::pos2(pos.x - rect.min.x, pos.y - rect.min.y)
}
use gx_project::scenery::{PreviewTriangle, StageFiles};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant, SystemTime};

/// Result of one background preview.
#[derive(Default)]
pub struct PreviewResult {
    pub revision: u64,
    pub issues: Vec<LayoutIssue>,
    pub scene: Option<Scene>,
    /// The generated lap's surface sampler and road cross-sections, for live effects
    /// and picking.
    pub track: Option<Arc<(SurfaceSampler, Vec<RoadSample>)>>,
    /// Route B samples of every visible branch (see `branch_edit::route_samples_for`).
    pub routes: Arc<crate::branch_edit::RouteSamples>,
    /// Slots whose minimap camera frames the track.
    pub framing: Vec<u8>,
    /// Lap distances of the control points and of the checkpoint nodes.
    pub markers: Markers,
    /// Roads drawn plain: an open lap road and every free road.
    pub plain: Arc<Vec<PlainRoad>>,
    /// A cut lap's raced lap, for its timeline.
    pub raced: Option<Raced>,
    pub own: OwnRoad,
    /// The roads that move, in no scene: they are drawn where they are when.
    pub moving: Vec<gx_track::motion::MovingPart>,
}

/// `share` of a lap, never all or nothing of it unless it is.
pub fn percent(share: f32) -> String {
    match (share * 100.0).round() {
        100.0 if share < 0.9999 => "99%".into(),
        0.0 if share > 0.0 => "1%".into(),
        n => format!("{n}%"),
    }
}

/// What of a road of normal points is still its in-game course's own.
#[derive(Clone, Default, PartialEq)]
pub struct OwnRoad {
    /// Curve times of the road between which it is.
    pub times: Vec<(f32, f32)>,
    /// The same in lap distance.
    pub at: Vec<(f32, f32)>,
    /// The same on the course's own lap.
    pub kept: Vec<(f64, f64)>,
    /// How much of the lap, from 0 to 1.
    pub share: f32,
}

/// The lap a cut lap is raced as: what a closed lap's `track`, `markers`
/// and `routes` are, of [`Layout::drivable`]'s lap.
#[derive(Clone)]
pub struct Raced {
    pub track: Arc<(SurfaceSampler, Vec<RoadSample>)>,
    pub markers: Markers,
    pub routes: Arc<crate::branch_edit::RouteSamples>,
}

/// A generated lap's sampler and cross-sections, and the lap distances of
/// `layout`'s control points and of the checkpoint nodes.
fn sampled(layout: &Layout, track: &gx_track::generate::GeneratedTrack) -> (Arc<(SurfaceSampler, Vec<RoadSample>)>, Markers) {
    let sampler = track.surface_sampler();
    let samples = sampler.road_samples();
    let at = |t: f32| distance_at_time(&samples, t);
    let markers = Markers {
        points: layout.point_times().map(|times| times.into_iter().map(at).collect()).unwrap_or_default(),
        // The last time is the loop's end, the same node as the first.
        nodes: track.times[..track.times.len().saturating_sub(1)].iter().map(|&t| at(t)).collect(),
    };
    (Arc::new((sampler, samples)), markers)
}

/// A road drawn without the generator (see `scene::plain_road`).
#[derive(Clone, Debug, PartialEq)]
pub struct PlainRoad {
    pub road: RoadId,
    pub path: RoadPath,
    pub hidden: bool,
    /// Laid as solid ground.
    pub ground: bool,
}

/// The open lap road and every free road of `layout`, sampled for drawing
/// and picking (a road whose points do not make one is left out).
pub fn plain_roads(layout: &Layout) -> Vec<PlainRoad> {
    let step = 16.0;
    let lap = layout.open.then(|| layout.path_of(RoadId::Lap, step)).flatten().map(|path| PlainRoad { road: RoadId::Lap, path, hidden: false, ground: false });
    let free = layout.roads.iter().enumerate().filter_map(|(i, road)| {
        let path = layout.path_of(RoadId::Free(i), step)?;
        Some(PlainRoad { road: RoadId::Free(i), path, hidden: road.hidden, ground: road.ground })
    });
    lap.into_iter().chain(free).collect()
}

/// Where the control points and the game's checkpoint nodes sit along the
/// lap (timeline markers).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Markers {
    pub points: Vec<f32>,
    pub nodes: Vec<f32>,
}

/// Lap distance at curve time `t`, from `samples` taken at equal curve-time
/// steps over the loop (as `SurfaceSampler::road_samples` is).
pub fn distance_at_time(samples: &[RoadSample], t: f32) -> f32 {
    let Some(last) = samples.len().checked_sub(1).filter(|&n| n > 0) else { return 0.0 };
    let x = (t / gx_track::generate::LOOP_TIME).clamp(0.0, 1.0) * last as f32;
    let i = (x.floor() as usize).min(last - 1);
    let f = x - i as f32;
    samples[i].distance + (samples[i + 1].distance - samples[i].distance) * f
}

#[derive(Default)]
pub struct PreviewState {
    pub revision: u64,
    /// Counts every scene applied (a slot change re-meshes the same revision).
    pub scenes: u64,
    pub issues: Vec<LayoutIssue>,
    pub scene: Option<Scene>,
    pub track: Option<Arc<(SurfaceSampler, Vec<RoadSample>)>>,
    pub routes: Arc<crate::branch_edit::RouteSamples>,
    pub framing: Vec<u8>,
    pub markers: Markers,
    pub plain: Arc<Vec<PlainRoad>>,
    pub raced: Option<Raced>,
    pub own: OwnRoad,
    /// The roads that move, in no scene: they are drawn where they are when.
    pub moving: Vec<gx_track::motion::MovingPart>,
}

/// [`compute_preview_on`] a road that never was an in-game course's.
#[cfg(test)]
pub fn compute_preview(revision: u64, layout: &Layout, node_cap: Option<usize>, cameras: &[(u8, MinimapCamera)]) -> PreviewResult {
    compute_preview_on(revision, layout, node_cap, cameras, None)
}

/// Validate and mesh `layout` (pure; run on a worker thread); `course` is the road of the in-game course `layout`
/// was made from, which is still there where nothing was changed.
pub fn compute_preview_on(revision: u64, layout: &Layout, node_cap: Option<usize>, cameras: &[(u8, MinimapCamera)], course: Option<&gx_formats::coli_layout::TrackGraph>) -> PreviewResult {
    let (mut issues, mut track) = layout.validate(node_cap);
    let mut own = OwnRoad::default();
    let has_errors = issues.iter().any(|i| i.severity == Severity::Error);
    if let Some(graph) = course.filter(|_| !has_errors && layout.course.as_ref().is_some_and(|c| c.converted.is_some())) {
        match gx_track::keep::bent(layout, graph).and_then(|bent| bent.map_or(Ok(None), |bent| gx_track::keep::plan(layout, &bent))) {
            Ok(Some(plan)) => match (plan.track(node_cap.is_some()), plan.shown(layout)) {
                (Ok(built), Ok(mut shown)) => {
                    shown.times = plan.node_times(&built);
                    shown.times.push(gx_track::generate::LOOP_TIME);
                    own = OwnRoad { times: plan.undrawn(), kept: plan.kept.iter().map(|k| (k.from, k.to)).collect(), share: plan.share() as f32, at: Vec::new() };
                    track = Some(shown);
                    // (The course's nodes keep their numbers, however many.)
                    issues.retain(|i| !i.message.contains("nodes"));
                    issues.push(LayoutIssue { severity: Severity::Info, message: format!("Lap: {:.0} units, {} of it the course's own road.", plan.length, percent(own.share)) });
                }
                (Err(error), _) | (_, Err(error)) => issues.push(LayoutIssue { severity: Severity::Error, message: format!("The changed road can't be joined to the course's own: {error}.") }),
            },
            Ok(None) => {}
            Err(error) => issues.push(LayoutIssue { severity: Severity::Error, message: format!("The course's own road can't be read: {error}.") }),
        }
    }
    let plain = plain_roads(layout);
    let framing_of = |track: &gx_track::generate::GeneratedTrack| -> Vec<u8> {
        let centreline = gx_track::minimap::centreline(track);
        cameras
            .iter()
            .filter(|(_, camera)| gx_track::minimap::frames(&centreline, camera))
            .map(|(slot, _)| *slot)
            .collect()
    };
    let mut raced_scene = false;
    let mut raced_lap = None;
    let (mut scene, framing) = match &track {
        Some(track) => (Some(crate::scene::build_scene_beside(track, &own.times, &layout.looks.iter().filter(|l| !l.hidden).map(|l| l.span()).collect::<Vec<_>>())), framing_of(track)),
        // An open lap road has no generated track: it is drawn plain. The
        // minimap is that of the lap it is raced as (gaps included).
        None if layout.open && plain.first().is_some_and(|p| p.road == RoadId::Lap) => {
            let drive = layout.drivable().ok().map(|(drive, _)| drive.capped(node_cap));
            let raced = drive.as_ref().and_then(|drive| drive.track().ok());
            raced_scene = raced.is_some();
            if let (Some(drive), Some(track)) = (&drive, &raced) {
                let (sampler, markers) = sampled(drive, track);
                raced_lap = Some(Raced { track: sampler, markers, routes: Arc::new(crate::branch_edit::route_samples_for(drive, track)) });
            }
            // Drawn as it will be raced, when it can be: with its pads, tubes,
            // rails and gaps, the items of every piece included.
            (Some(raced.as_ref().map(build_scene).unwrap_or_default()), raced.as_ref().map(framing_of).unwrap_or_default())
        }
        None => (None, Vec::new()),
    };
    if let Some(scene) = &mut scene {
        // The plain roads are what clicks land on; they are drawn too unless
        // the raced scene already shows that road.
        // Solid ground is part of any built track.
        let built = raced_scene || track.is_some();
        for road in plain.iter().filter(|road| road.hidden || if road.ground { !built } else { !raced_scene }) {
            if road.ground && !road.hidden {
                let (tris, lines) = crate::scene::plain_ground(&road.path);
                scene.tris.extend(tris);
                scene.lines.extend(lines);
                continue;
            }
            scene.tris.extend(crate::scene::plain_road(&road.path, road.hidden));
        }
        scene.bounds = crate::scene::bounds_of(&scene.tris);
    }
    let mut markers = Markers::default();
    let routes = Arc::new(track.as_ref().map(|t| crate::branch_edit::route_samples_for(layout, t)).unwrap_or_default());
    let moving = track.as_ref().map(|t| t.moving_road_parts()).unwrap_or_default();
    let track = track.map(|track| {
        let (sampler, at) = sampled(layout, &track);
        markers = at;
        own.at = own.times.iter().map(|&(a, b)| (distance_at_time(&sampler.1, a), distance_at_time(&sampler.1, b))).collect();
        sampler
    });
    PreviewResult { revision, issues, scene, track, routes, framing, markers, plain: Arc::new(plain), raced: raced_lap, own, moving }
}

/// Whether to start a preview now: never while one is running (so drags
/// get the newest layout as soon as the last preview lands, about 15–40 ms
/// in release), at once while dragging, and otherwise after typing pauses.
pub fn preview_due(running: bool, stale: bool, dragging: bool, since_edit: Duration) -> bool {
    !running && stale && (dragging || since_edit >= Duration::from_millis(120))
}

/// Take `result` unless it is older than what is shown; keep the last good
/// scene when the new layout could not be generated.
pub fn apply_preview(state: &mut PreviewState, result: PreviewResult) {
    if result.revision < state.revision {
        return;
    }
    state.revision = result.revision;
    state.issues = result.issues;
    if result.scene.is_some() {
        state.scenes += 1;
        state.scene = result.scene;
        state.track = result.track;
        state.routes = result.routes;
        state.framing = result.framing;
        state.markers = result.markers;
        state.plain = result.plain;
        state.raced = result.raced;
        state.own = result.own;
        state.moving = result.moving;
    }
}

/// Build, then replace the running race: `previous` is stopped only after
/// `build` succeeds, and handed back untouched when it fails.
pub fn build_then_launch<B, S>(
    build: impl FnOnce() -> Result<B, String>,
    previous: Option<S>,
    stop: impl FnOnce(S),
    launch: impl FnOnce(&B) -> Result<S, String>,
) -> Result<(B, S), (String, Option<S>)> {
    let built = match build() {
        Ok(built) => built,
        Err(error) => return Err((error, previous)),
    };
    if let Some(previous) = previous {
        stop(previous);
    }
    match launch(&built) {
        Ok(session) => Ok((built, session)),
        Err(error) => Err((error, None)),
    }
}

/// Write `layout.json` if `doc` has unsaved edits; true when it did.
pub fn save_if_dirty(workspace: &TrackWorkspace, doc: &mut LayoutDoc) -> Result<bool, String> {
    if !doc.dirty {
        return Ok(false);
    }
    workspace.save_layout(&doc.layout).map_err(|e| format!("saving layout.json: {e}"))?;
    doc.dirty = false;
    Ok(true)
}

pub fn slot_label(slot: u8) -> String {
    match gx_track::courses::course_name(slot) {
        Some((cup, course)) => format!("{slot} · {course} — {cup}"),
        None => slot.to_string(),
    }
}

/// What a side-panel column means, for its header and field tooltips.
pub fn field_help(key: &str) -> &'static str {
    match key {
        "motion" => "The whole road goes to its far end and back during the race, and carries what drives on it: a lift, a ferry, a drawbridge. It carries no pads, strips or looks of the game. Play it in the Studio (F6), or drive a lap here.",
        "ground" => "Laid as solid ground: driven like any road, but without rails, and the game does not follow it (no lap progress of its own). For shortcuts, run-offs and wide aprons. Where it touches a road, that road's rails open. It cannot be a tube. A free road can also move.",
        "kind" => "Pipe: drive inside the tube. Cylinder: drive on the outside. Tunnel: a wide, flat-floored tube (Serial Gaps), entered straight from the road with no ramps.",
        "start" => "Where it begins, as lap distance (units along the road from the start line).",
        "end" => "Where it ends, as lap distance.",
        "radius" => "Tube radius in world units (10–1000); the road width is unaffected. \"+ Size\" lets it change along the tube.",
        "ramp" => "Length of each of the two half-pipe stages at both ends of the tube (lap units); 0 = no ramp.",
        "at" => "Where the pad's centre is, as lap distance.",
        "across" => "Position across the road: −1 left edge, 0 centre, +1 right edge.",
        "side" => "Which road edges the recover lanes cover, or \"across\": one lane placed anywhere across the road (−1 left edge … +1 right edge).",
        "surface" => "Jump: launches the machine. Ice: less grip. Dirt: slows it. Damage: drains energy.",
        "rails" => "Which road-edge rails this stretch keeps. Without a rail the machine can fall off that edge, which ends the race.",
        "width" => "Width of the patch across the road (round the wall in a tube), in world units.",
        "profile" => "The road's cross-section: bank right/left raises one edge, bowl both edges, ridge the middle, valley sinks the middle.",
        "height" => "How far the shape rises (or, negative, sinks) at its highest point, in world units (±60).",
        "blend" => "Distance at each end over which the shape eases in from flat road and back out.",
        "branch" => "A second route: it leaves the main road at Start, runs through its own points (world x, height y, z) and rejoins at End. As many as you like, side by side too: three roads at one place are followed by the game, more there are solid ground without rails. The road is flat where a branch leaves and comes back; at least 300 long.",
        "route_width" => "Width of route B. Off: the road's own width.",
        _ => "",
    }
}

/// A collapsible side-panel group; `open` is its first state, then egui
/// remembers it.
fn group(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    let id = ui.make_persistent_id(title.split(" ·").next().unwrap_or(title));
    egui::CollapsingHeader::new(egui::RichText::new(title).strong()).id_salt(id).default_open(open).show(ui, body);
}

/// A two-column label | control grid for one item's fields, indented.
fn fields(ui: &mut egui::Ui, id: impl std::hash::Hash, body: impl FnOnce(&mut egui::Ui)) {
    ui.indent(egui::Id::new(("fields_indent", egui::Id::new(&id))), |ui| {
        egui::Grid::new(id).num_columns(2).spacing([10.0, 4.0]).min_col_width(70.0).show(ui, body);
    });
}

/// One texture slot: a PNG path field with its file status, or a retail
/// texture's label; "Clear" empties it. Returns the new value when changed.
fn texture_row(ui: &mut egui::Ui, id: &str, root: &std::path::Path, texture: Option<&TextureRef>, hint: &str, thumb: Option<egui::TextureHandle>) -> Option<Option<TextureRef>> {
    let mut change = None;
    ui.vertical(|ui| {
        match texture {
            Some(TextureRef::Retail { stage, texture }) => {
                ui.horizontal(|ui| {
                    if let Some(thumb) = &thumb {
                        ui.add(egui::Image::new(thumb).fit_to_exact_size(egui::vec2(32.0, 32.0)));
                    }
                    ui.label(format!("{} texture #{texture}", stage_label(*stage)));
                });
            }
            png => {
                if let Some(path) = path_field(ui, id, png.and_then(TextureRef::png).unwrap_or(""), hint) {
                    let path = path.trim().to_owned();
                    change = Some((!path.is_empty()).then_some(TextureRef::Png(path)));
                }
                if let Some(path) = png.and_then(TextureRef::png) {
                    ui.label(asset_status(root, path));
                }
            }
        }
        if texture.is_some() && ui.small_button("Clear").clicked() {
            change = Some(None);
        }
    });
    change
}


/// A single-line path field that commits (returns the new text) when it
/// loses focus with a changed value, so typing is not one undo step per
/// letter. While unfocused it shows the layout's value.
fn path_field(ui: &mut egui::Ui, id: &str, current: &str, hint: &str) -> Option<String> {
    let key = ui.id().with(("path_buffer", id));
    let mut text = ui.data_mut(|d| d.get_temp::<String>(key)).unwrap_or_else(|| current.to_owned());
    let response = ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint).desired_width(170.0));
    let committed = (response.lost_focus() && text != current).then(|| text.clone());
    let focused = response.has_focus();
    ui.data_mut(|d| {
        if focused {
            d.insert_temp(key, text);
        } else {
            d.remove_temp::<String>(key);
        }
    });
    committed
}

/// Whether the asset at `path` (relative to `root`) exists, for the panel.
fn asset_status(root: &std::path::Path, path: &str) -> egui::RichText {
    let Ok(full) = gx_project::find_own(root, path) else {
        return egui::RichText::new("not in the track folder").color(crate::theme::BAD);
    };
    match std::fs::metadata(&full) {
        Ok(meta) if meta.is_file() => egui::RichText::new(format!("found · {} KB", meta.len().div_ceil(1024))).weak(),
        Ok(_) => egui::RichText::new("not a file").color(crate::theme::BAD),
        Err(_) => egui::RichText::new("file not found").color(crate::theme::BAD),
    }
}

/// Start and end rows of a lap-distance span; true when either changed.
fn span_fields(ui: &mut egui::Ui, from: &mut f32, to: &mut f32) -> bool {
    ui.label("Start").on_hover_text(field_help("start"));
    let a = crate::fields::resettable(ui, &mut *from, |v| egui::DragValue::new(v).speed(5.0)).changed();
    ui.end_row();
    ui.label("End").on_hover_text(field_help("end"));
    let b = crate::fields::resettable(ui, &mut *to, |v| egui::DragValue::new(v).speed(5.0)).changed();
    ui.end_row();
    a || b
}

/// Rail stretches the editor places, with their add-button names.
const RAIL_KINDS: [(Rails, &str); 3] = [(Rails::None, "Remove both rails"), (Rails::Left, "Left rail only"), (Rails::Right, "Right rail only")];

pub fn build_stamp(now: SystemTime) -> String {
    let secs = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    format!("{secs}")
}

/// How the status line names a pad: "dash 2", or "branch B1 dash 1".
fn pad_name(id: EffectRef) -> String {
    let kind = match id {
        EffectRef::Dash(_) | EffectRef::RouteDash(..) => "dash",
        EffectRef::Recover(_) | EffectRef::RouteRecover(..) => "recover",
        _ => "surface",
    };
    match id.branch() {
        Some(k) => format!("branch B{} {kind} {}", k + 1, id.index()),
        None => format!("{kind} {}", id.index()),
    }
}

/// How the status line names a control point.
fn point_name(point: PointRef) -> String {
    match point {
        PointRef::Main(i) => format!("point {i}"),
        PointRef::Road(r, i) => format!("road {}, point {i}", r + 1),
        PointRef::Route(k, i) => format!("branch B{}, point {}", k + 1, i + 1),
    }
}

enum Drag {
    /// Moving `point` along an arrow of the gizmo captured at drag start.
    Axis { drag: AxisDrag, point: PointRef },
    /// Turning `point`'s bank ring, from `bank` at drag start.
    Bank { gizmo: Gizmo, point: PointRef, start: [f32; 2], bank: f32 },
    /// Moving dash plate `id` from `start`, grabbed at road position `grab`
    /// (on the lap road, or on route B for a branch's own pad).
    Dash { id: EffectRef, start: DashPlate, grab: RoadPosition },
    /// Moving `part` of recover strip `id` from `start`, grabbed at
    /// distance `grab` and road lateral `grab_lateral`.
    Recover { id: EffectRef, start: RecoverStrip, part: RecoverPart, grab: f32, grab_lateral: f32 },
    /// Moving `part` of surface patch `id` from `start`, grabbed at `grab`.
    Surface { id: EffectRef, start: gx_track::generate::SurfacePatch, part: RecoverPart, grab: RoadPosition },
    Orbit,
    Pan,
    /// Sliding one end of the lap's gap `k` along the road (`far`: where
    /// the gap stops and road begins again).
    GapEnd { k: usize, far: bool },
    /// Sliding one end of gap `i` of branch `k`'s route B along that road.
    RouteGapEnd { k: usize, i: usize, far: bool },
    /// Sliding the start or end of tube, rails stretch, profile or branch
    /// `id` along its road, from where it is in `start`.
    ItemEnd { id: EffectRef, grip: timeline::Grip, start: Box<Layout> },
    /// Marking an area of road from `start` (on the lap road, or on branch
    /// `route`'s road).
    Area { route: Option<usize>, start: RoadPosition, base: Vec<area::Area> },
    /// Sliding control point `point` (a gap's end) along the road as it
    /// was when the drag began: `path` is that road's centre (distance
    /// from the stretch's start, place), within the room the point has.
    Slide { point: usize, path: Vec<(f32, V3)> },
    /// Moving a control point of any road on the work plane through
    /// `through` (where it was), keeping the grab `offset`.
    OnPlane { point: PointRef, offset: V3, through: V3 },
    /// Alt+drag: moving a control point off the work plane (on the floor:
    /// up and down), along `axis` from `start`, `per_px` world units per
    /// pixel from screen height `press_y` (up the screen: toward the
    /// camera's side of the plane, `sign`).
    Lift { point: PointRef, axis: usize, start: f32, sign: f32, press_y: f32, per_px: f32 },
    /// Moving the selected objects on the work plane through `through`;
    /// `last` is the plane point under the pointer a frame ago.
    Objects { through: V3, last: V3 },
    /// Alt+drag: raising or lowering the selected objects (`moved` so far).
    ObjectsHeight { press_y: f32, per_px: f32, moved: f32 },
    /// Shift+drag: turning the selected objects (pointer x a frame ago).
    ObjectsTurn { last_x: f32 },
    /// Dragging a 3D gizmo handle (axis, plane, rotate ring, or scale) on selected objects.
    ObjectGizmo {
        gizmo: Gizmo,
        handle: Handle,
        start_mouse: [f32; 2],
        start_states: Vec<(ObjectId, [f32; 3], f32, f32, f32)>,
        pivot: V3,
    },
    /// Alt+drag while drawing a branch: the last draft point's height.
    DraftHeight { y0: f32, press_y: f32, per_px: f32 },
    /// Moving or turning every point of free road `r` from `start`, about
    /// `pivot` (the road's middle when the drag began).
    WholeRoad { r: usize, start: Vec<LayoutPoint>, pivot: V3, how: WholeDrag },
    /// Moving, turning or raising the selected group of points (`idx` of
    /// `road`) from `start` (that road's points when the drag began).
    Group { road: RoadId, idx: Vec<usize>, start: Vec<LayoutPoint>, pivot: V3, how: WholeDrag },
    /// Ctrl+drag on empty space: a selection box (Shift adds to `base`).
    Marquee { from: egui::Pos2, to: egui::Pos2, base: Vec<EffectRef> },
}

/// How far along the road its centre line comes nearest to `mouse` on screen.
fn distance_near(camera: &Camera, samples: &[RoadSample], mouse: [f32; 2], size: [f32; 2]) -> Option<f32> {
    let seen: Vec<Option<[f32; 2]>> = samples.iter().map(|s| camera.project(s.centre, size).map(|(px, _)| px)).collect();
    let pieces = (0..samples.len()).filter_map(|i| {
        let a = seen[i]?;
        // (The next one behind the camera, or none: the place itself.)
        let b = seen.get(i + 1).copied().flatten().unwrap_or(a);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx * dx + dy * dy;
        let part = if long > 0.0 { (((mouse[0] - a[0]) * dx + (mouse[1] - a[1]) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
        let off = (a[0] + dx * part - mouse[0]).hypot(a[1] + dy * part - mouse[1]);
        let next = samples.get(i + 1).map_or(samples[i].distance, |s| s.distance);
        Some((off, samples[i].distance + (next - samples[i].distance) * part))
    });
    pieces.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, distance)| distance)
}

/// How a whole road is being dragged.
enum WholeDrag {
    /// Along an arrow.
    Axis(AxisDrag),
    /// Round the ring: the angle (degrees, +x toward +z) where it was grabbed.
    Turn(f32),
    /// On the work plane by the road itself: the plane point grabbed.
    Ground(V3),
    /// Alt+drag: up and down, `per_px` world units per pixel from screen
    /// height `press_y`.
    Lift { press_y: f32, per_px: f32 },
}

impl WholeDrag {
    /// How far the drag has turned (degrees) and moved things, with the
    /// pointer at `m`: along an arrow, on the work plane, round the ring
    /// (`steps`: 15° at a time) or up and down.
    #[allow(clippy::too_many_arguments)]
    fn motion(&self, camera: &Camera, plane: crate::work_plane::Plane, grid: Option<f32>, pivot: V3, m: [f32; 2], size: [f32; 2], steps: bool) -> Option<(f32, V3)> {
        let mut delta = [0.0; 3];
        match self {
            WholeDrag::Axis(drag) => {
                let a = drag.axis();
                delta[a] = snap_to(drag.target(camera, size, m)[a] - pivot[a], grid);
            }
            WholeDrag::Ground(grab) => {
                let hit = crate::work_plane::hit(camera, size, m, plane, pivot)?;
                for a in plane.axes() {
                    delta[a] = snap_to(hit[a] - grab[a], grid);
                }
            }
            WholeDrag::Turn(from) => {
                let hit = ground_hit(camera, size, m, pivot[1])?;
                let turn = (hit[2] - pivot[2]).atan2(hit[0] - pivot[0]).to_degrees() - from;
                return Some((if steps { (turn / 15.0).round() * 15.0 } else { turn }, delta));
            }
            WholeDrag::Lift { press_y, per_px } => delta[1] = snap_to((press_y - m[1]) * per_px, grid),
        }
        Some((0.0, delta))
    }

    /// The drag a press on `handle` of the gizmo at `pivot` starts.
    fn on_handle(handle: Handle, camera: &Camera, size: [f32; 2], pivot: V3, mouse: [f32; 2]) -> Option<WholeDrag> {
        match handle {
            Handle::Axis(axis) => AxisDrag::start(camera, size, pivot, [0.0, 1.0, 0.0], axis, mouse).map(WholeDrag::Axis),
            Handle::Bank => ground_hit(camera, size, mouse, pivot[1]).map(|hit| WholeDrag::Turn((hit[2] - pivot[2]).atan2(hit[0] - pivot[0]).to_degrees())),
            Handle::Plane(_, _) | Handle::Pitch | Handle::Scale => None,
        }
    }
}

/// What the mouse is over in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hover {
    Handle(Handle),
    /// A control point of any road.
    Point(PointRef),
    Effect(EffectRef),
    /// A placed object (retail model or `.glb`).
    Object(ObjectId),
    /// An end of the lap's gap `k` (true: the far one).
    GapEnd(usize, bool),
    /// An end of gap `.1` of branch `.0`'s route B (true: the far one).
    RouteGapEnd(usize, usize, bool),
    /// The start or end of a selected tube, rails stretch, profile or branch.
    ItemEnd(EffectRef, timeline::Grip),
}

/// Live effect triangles for one (layout, preview) revision pair.
struct EffectCache {
    key: (u64, u64),
    groups: Vec<(EffectRef, Vec<Tri>)>,
}

enum BuildArtifact {
    Pc(gx_project::BuiltPcTrack),
    Dolphin { built: BuiltTrack, trace: PathBuf },
}

type BuildOutcome = Result<(BuildArtifact, Session, u64, u8), (String, Option<Session>)>;

/// Preview meshes read on a worker (an error per model that failed).
type MeshBatch = Vec<(Asset, Result<Arc<Vec<PreviewTriangle>>, String>)>;

/// The left panel's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum SideTab {
    /// What is selected: its tools and fields (the track's settings when
    /// nothing is).
    #[default]
    Inspect,
    /// Everything in the track by kind; with a stretch marked, what lies on it.
    Filter,
    Assets,
    /// The library of textures (put on things in Texture mode).
    Textures,
}

/// Which rows the item lists draw.
#[derive(Clone, Debug, PartialEq, Default)]
enum Rows {
    #[default]
    All,
    /// The selected items (the Inspect tab).
    Selected,
    /// These items (the Outliner with a stretch marked).
    Only(Vec<EffectRef>),
}

pub(super) enum TrackDialogResult {
    ImportFiles(Vec<PathBuf>),
    Export(PathBuf),
    /// A layer for the sky, its file in the track's folder.
    SkyLayer(Result<gx_track::sky::SkyLayer, String>),
}

pub struct TrackTab {
    workspace: TrackWorkspace,
    retail_iso: PathBuf,
    /// Texture mode's panel state.
    designer: designer::Designer,
    doc: LayoutDoc,
    camera: Camera,
    slot: u8,
    cameras: Vec<(u8, MinimapCamera)>,
    preview: PreviewState,
    preview_rx: Option<Receiver<PreviewResult>>,
    requested: u64,
    last_edit: Instant,
    drag: Option<Drag>,
    hover: Option<Hover>,
    effects: Option<EffectCache>,
    /// The 3D view's triangles on the GPU.
    gl: crate::gl_view::GlView,
    /// Where Build & Test launches the track (PC port by default; Dolphin optional).
    test_target: crate::dolphin::TestTarget,
    /// Paths to the native PC port binary and base disc folder.
    /// File → Paths…, as of this frame.
    paths: crate::paths::Paths,
    /// Ask the app to open that window: something in it is missing.
    pub(super) wants_paths: bool,
    /// Where finished mods go (File → Paths…), as the Export window last saw it.
    pub(super) mods_dir: Option<PathBuf>,
    /// Last successful build's `(doc_revision, slot, report)` for exact GC capability meters.
    last_build_report: Option<(u64, u8, gx_project::BuildReport)>,
    /// Build & Test's controller (remembered in egui's persisted memory).
    controls: crate::dolphin::Controls,
    controls_loaded: bool,
    build_rx: Option<Receiver<BuildOutcome>>,
    session: Option<Session>,
    status: String,
    framed: bool,
    /// Free (game-style) camera: WASD fly along the view and mouse drags
    /// turn it. Otherwise the camera orbits its target (a selected point or
    /// the track); A or D leaves the orbit.
    free_camera: bool,
    view3d: view3d::ViewState,
    /// Unsaved edits found in `layout.autosave.json` when the track opened.
    recovery: Option<Layout>,
    /// When the layout was last autosaved, and at which revision.
    autosaved: (Instant, u64),
    /// The 3D view's rect last frame.
    view_rect: Option<egui::Rect>,
    /// Where the lap strip was last frame (none while folded or without a lap).
    timeline_geometry: Option<StripMap>,
    timeline: timeline_ui::TimelineState,
    /// Placed objects' preview meshes (from the library once it exists,
    /// else read on a worker), the ones that failed, and a redraw counter.
    meshes: HashMap<Asset, Arc<Vec<PreviewTriangle>>>,
    mesh_loading: Option<Receiver<MeshBatch>>,
    mesh_failed: HashSet<Asset>,
    mesh_revision: u64,
    /// The meshes of placed objects, drawn in the map as the game draws them.
    textured_meshes: HashMap<Asset, Arc<Vec<gx_project::road_art::GameMesh>>>,
    tex_mesh_loading: Option<Receiver<Vec<(Asset, Option<Arc<Vec<gx_project::road_art::GameMesh>>>)>>>,
    tex_mesh_failed: HashSet<Asset>,
    tex_mesh_revision: u64,
    object_tex_view: crate::game_view::GameView,
    sky: crate::sky_view::SkyView,
    /// The in-game course the track is made from, drawn as it will be built.
    course: crate::course_ui::CourseView,
    /// Imported road looks, boost boards, lanes and patches as they are in the game.
    road_art: crate::road_art::RoadArtView,
    /// The objects that move, drawn again each frame.
    moving_tex_view: crate::game_view::GameView,
    /// The Assets tab's library (made when the tab first shows).
    library: Option<AssetLibrary>,
    /// Selected placed objects; exclusive with point and item selection.
    objects: Vec<ObjectId>,
    /// Coordinate space for object transforms and the 3D object gizmo (World vs Road-Relative).
    object_space: crate::object_xform::TransformSpace,
    /// Multi-object rotation/scale pivot mode (Shared center vs Individual).
    object_pivot: crate::object_xform::PivotMode,
    /// A library row being dragged toward the 3D view.
    asset_drag: Option<LibraryDrag>,
    /// When the last arrow-key nudge happened (its undo step is open).
    nudge_at: Option<Instant>,
    /// `doc.travels()` when `objects` was last checked.
    seen_travels: u64,
    /// Drawing a new branch in the 3D view (B or "Draw branch"), if active.
    draw: Option<crate::branch_edit::DrawBranch>,
    /// Why the last merge click was refused (shown in the controls box).
    draw_refusal: Option<String>,
    /// Drawing a free road in the 3D view (N or "Draw road"), if active.
    road_draw: Option<roads_ui::DrawRoad>,
    /// The road that Esc put away, and the edit it was drawn at: Ctrl+Z brings it back.
    road_put_away: Option<(roads_ui::DrawRoad, u64)>,
    /// The last thing that could not be done (the status line shows it as such).
    failure: String,
    /// The first lap's guide on this track.
    first_lap: first_lap::FirstLap,
    /// While an end point is dragged over another end: (dragged, target).
    join: Option<((RoadId, End), (RoadId, End))>,
    /// The notices window (the caution sign at the bottom right) is open.
    notices_open: bool,
    /// The "Import road from a course" window, while open.
    /// The "Start line and goals" window is open.
    goals_open: bool,
    import: Option<road_import::ImportRoad>,
    /// The "Change to normal points" window, while open.
    to_normal: Option<normal_points::ToNormal>,
    /// The command bar (`;`), while open.
    bar: Option<commands::CommandBar>,
    /// The working mode (F1…F5).
    mode: commands::Mode,
    /// The mode the user chose last; `mode` may be another for now.
    chosen: commands::Mode,
    /// Lap distance of the road under the pointer in the 3D view, if any.
    pointer_lap: Option<f32>,
    /// The pointer in the 3D view (view-local), while it is over it.
    pointer: Option<[f32; 2]>,
    /// What was selected when the mode last followed the selection.
    focus: commands::Focus,
    /// A free road selected whole (every point): it moves and turns as one.
    whole_road: Option<usize>,
    /// Several control points of one road selected together.
    group: Option<shapes::Group>,
    /// The "Shapes & turns" window.
    shapes: shapes::ShapesState,
    /// What the Shapes window's preview shows this frame.
    shapes_preview: Option<shapes::Which>,
    /// Where the dragged point or group was when the drag began (the
    /// coordinates guide shows how far it went).
    guide_anchor: Option<V3>,
    /// Which guides are drawn (kept in the window's memory; `guides_changed`
    /// when a command changed them this frame).
    guides: guides::Guides,
    guides_changed: bool,
    /// File → Export….
    pack_export: export_ui::PackExport,
    /// Cached placed-object + spotlight + volume + gate 3D triangles so orbiting
    /// does not rebuild geometry every frame.
    /// The placed models as they were last drawn textured, and the edit that made them so.
    placed: Option<(Vec<gx_track::layout::Scenery>, Vec<gx_track::layout::PlacedModel>, gx_track::stage_studio::StageStudio, u64)>,
    object_tris_cache: Option<((u64, u64, u64), Vec<ObjectId>, Vec<Tri>)>,
    /// The Studio is open: its panel is beside the 3D view.
    pub(super) studio_open: bool,
    pub(super) studio_section: studio::Section,
    pub(super) studio: studio::State,
    /// Active Stamp Placement Brush (Decorate F3).
    stamp: Option<brushes::StampBrush>,
    /// Active Texture Paint Brush (Texture F4).
    paint_brush: Option<brushes::PaintBrush>,
    /// The `add.…` command whose thing the next clicks on the road put there.
    placing: Option<&'static str>,
    /// One-shot Eyedropper (`I` in Decorate F3 or Texture F4).
    eyedropper: bool,
    stamp_align_default: bool,
    stamp_rand_default: bool,
    paint_full_width_default: bool,
    /// Array Along Road dialog (`Shift+R` in Decorate F3).
    array_dialog: Option<brushes::ArrayRoadDialog>,
    /// Accordion state in Assets tab: true = "In this course" open (Retail closed), false = Retail open.
    in_course_open: bool,
    /// Active background file dialog (keeps the UI loop responsive while open).
    pub(super) file_dialog_rx: Option<Receiver<Option<TrackDialogResult>>>,
    /// A course's road design being read from the disc, to be applied.
    look_rx: Option<Receiver<Result<designer::CourseLook, String>>>,
    /// When the layout was last saved in this session.
    saved_at: Option<Instant>,
    /// The camera views as they are in the project's `editor.json`.
    stored_views: [Option<Camera>; 9],
    /// How Build & Test enters the course (remembered like the controls).
    test_entry: crate::direct::TestEntry,
    /// Which rows the item lists draw now.
    rows: Rows,
    /// The tab shown in the left panel and in the right one, and whether
    /// marking a stretch chose the Outliner.
    side: SideTab,
    side_right: SideTab,
    /// A cut lap as its raced lap, for the timeline (see `timeline_ui::LensView`).
    lens: Option<timeline_ui::LensView>,
    /// The left and the right panel folded to a strip at the window's edge.
    folded: [bool; 2],
    /// Which side has its panel open where there is no room for both.
    open_side: Option<dock::Place>,
    side_was_auto: bool,
    /// Whether the lap road was open last frame (see `follow_focus`).
    lap_was_open: bool,
    /// The Dolphin user folder that holds the Time Attack patch now (taken
    /// out again when the race is stopped).
    patched_profile: Option<PathBuf>,
    /// The gap that releasing the drag would close (an end is on the other).
    gap_closing: Option<usize>,
    /// The route B gap (branch, gap) whose dragged end is on its other end.
    route_gap_closing: Option<(usize, usize)>,
    /// The marked areas of road (Ctrl+drag on the road; with Shift it adds one).
    areas: Vec<area::Area>,
    /// Where across its road the cursor was put: (branch, or the lap road; lateral).
    cursor_across: Option<(Option<usize>, f32)>,
    /// How many test builds stay in `builds/` (older ones are removed after each build).
    keep_builds: usize,
    /// The straight-in practice race: how many computer machines, and their class (0…3).
    rivals: u8,
    /// Build & Test starts the game without sound.
    muted: bool,
    /// Where the modules sit in each mode, what of that is in the settings
    /// file, and the file (none in tests).
    dock: dock::Dock,
    stored_dock: dock::Dock,
    settings: Option<PathBuf>,
    /// The owner's keys from the settings file.
    user_keys: Vec<commands::UserKey>,
    /// The Preferences window.
    prefs: prefs::Prefs,
    /// The Outliner's arrangement, and what of it is in `editor.json`.
    filter: filter::FilterState,
    stored_filter: serde_json::Value,
}

/// Where the lap strip was drawn last frame (what the window tests click).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug)]
struct StripMap {
    axis: timeline::Axis,
    /// Heights of the ruler's middle, and of a spot in the pads' and the
    /// road's row that is clear of what lies there.
    ruler: f32,
    empty: [f32; 2],
    /// Each thing, the ruler of the road it is on, and its height.
    items: Vec<(EffectRef, timeline::Axis, f32)>,
}

use crate::settings::Pref;
const STRIP_OPEN: Pref = Pref { name: "lap_strip", legacy: "gx_lap_strip" };
const CONTROLS_SETTING: Pref = Pref { name: "test_controls", legacy: "gx_test_controls" };
const TARGET_SETTING: Pref = Pref { name: "test_target", legacy: "gx_test_target" };
const ENTRY_SETTING: Pref = Pref { name: "test_entry", legacy: "gx_test_entry" };
const KEEP_SETTING: Pref = Pref { name: "keep_builds", legacy: "gx_keep_builds" };
const RIVALS_SETTING: Pref = Pref { name: "test_rivals", legacy: "gx_test_rivals" };
const FOLDED_SETTING: Pref = Pref { name: "folded_panels", legacy: "gx_folded_panels" };
/// A folded side panel's width.
const FOLDED_WIDTH: f32 = 20.0;

/// The side panels' id: the modes a selection switches between share one, so a width
/// dragged by hand stays when the mode follows the selection.
fn panel_id(side: &'static str, mode: commands::Mode) -> egui::Id {
    egui::Id::new((side, mode == commands::Mode::Texture))
}


/// Purpose-built default width for a side panel based on the active mode,
/// which side it sits on, what tabs live in it, and the current window width.
/// Narrower windows show one side panel at a time.
const ROOM_FOR_BOTH: f32 = 1200.0;

fn default_panel_width(mode: commands::Mode, side: dock::Place, tabs: &[SideTab], win_w: f32) -> f32 {
    use commands::Mode;
    let has_textures = tabs.contains(&SideTab::Textures);
    let has_assets = tabs.contains(&SideTab::Assets);
    let base = match (mode, side) {
        // Selecting something switches between Track, Surface and Decorate by itself: their left
        // panels are one width, or the view and the timeline would slide away under the pointer.
        (Mode::Track | Mode::Surface, dock::Place::Left) => 296.0,
        (Mode::Track | Mode::Surface, _) => {
            if has_textures { 390.0 } else if has_assets { 350.0 } else { 296.0 }
        }
        // Decorate (F3): object transform on left; wider 3D Assets browser + preview on right.
        (Mode::Decorate, dock::Place::Left) => {
            if has_assets { 360.0 } else { 296.0 }
        }
        (Mode::Decorate, _) => {
            if has_assets { (win_w * 0.28).clamp(340.0, 420.0) } else { 280.0 }
        }
        // Texture (F4): the road designer on the left; stages, swatches and preview on the right.
        (Mode::Texture, dock::Place::Left) => {
            if has_textures { (win_w * 0.24).clamp(240.0, 320.0) } else { 284.0 }
        }
        (Mode::Texture, _) => {
            if has_textures { (win_w * 0.2).clamp(290.0, 360.0) } else { 284.0 }
        }
    };
    base.min(win_w * 0.44)
}
/// Test builds kept unless the owner says otherwise (each is a whole 1.4 GB ISO).
const KEEP_BUILDS: usize = 3;

/// Which objects are selected, as part of a drawing's key.
fn objects_key(selected: &[ObjectId]) -> u64 {
    let folded = selected.iter().fold(0u64, |h, id| {
        h.wrapping_mul(131)
            ^ match id {
                ObjectId::Retail(k) => 3 * *k as u64 + 1,
                ObjectId::Glb(k) => 3 * *k as u64 + 2,
                ObjectId::Course(k) => 3 * *k as u64 + 3,
            }
    });
    folded.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

impl TrackTab {
    pub fn new(workspace: TrackWorkspace, retail_iso: PathBuf) -> Result<TrackTab, String> {
        let layout = workspace.load_layout().map_err(|e| e.to_string())?;
        // A crash (or a kill) leaves the last autosave behind: offer it.
        let recovery = workspace.load_autosave().ok().flatten();
        let cameras = workspace
            .template()
            .and_then(|t| t.minimap_cameras())
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(slot, camera)| (slot.get(), camera))
            .collect();
        let camera = Camera::framing([-200.0, 550.0, -1400.0], [1300.0, 750.0, 1000.0]);
        // Saved camera views belong to the project.
        let stored_views = view3d::load_views(workspace.root());
        let filter = view3d::load_filter(workspace.root());
        let first_lap = first_lap::FirstLap::of(workspace.root());
        let settings = crate::settings::path();
        let stored = settings.as_deref().map(crate::settings::load).unwrap_or_default();
        let dock = dock::Dock::from_json(&stored["layouts"]);
        let (user_keys, mut problems) = commands::user_keys(&stored["keys"]);
        problems.extend(crate::presets::all().problems.iter().cloned());
        let course = crate::course_ui::CourseView::open(&layout, || workspace.template())?;
        // A track made from a course replaces that course unless told otherwise.
        let slot = layout.course.as_ref().map_or(9, |course| course.stage);
        let mut doc = LayoutDoc::new(layout);
        doc.course = course.graph();
        Ok(TrackTab {
            workspace,
            retail_iso,
            designer: Default::default(),
            doc,
            course,
            road_art: Default::default(),
            camera,
            slot,
            cameras,
            preview: PreviewState::default(),
            preview_rx: None,
            requested: u64::MAX,
            last_edit: Instant::now(),
            drag: None,
            hover: None,
            effects: None,
            gl: Default::default(),
            test_target: crate::dolphin::TestTarget::Pc,
            paths: Default::default(),
            wants_paths: false,
            mods_dir: None,
            last_build_report: None,
            controls: crate::dolphin::Controls::Keyboard,
            controls_loaded: false,
            build_rx: None,
            session: None,
            // What the settings and preset files got wrong is said at once.
            status: problems.join(" · "),
            framed: false,
            free_camera: false,
            view3d: view3d::ViewState { bookmarks: stored_views, ..Default::default() },
            recovery,
            autosaved: (Instant::now(), 0),
            view_rect: None,
            timeline_geometry: None,
            timeline: timeline_ui::TimelineState::default(),
            lens: None,
            meshes: HashMap::new(),
            mesh_loading: None,
            mesh_failed: HashSet::new(),
            mesh_revision: 0,
            textured_meshes: HashMap::new(),
            tex_mesh_loading: None,
            tex_mesh_failed: HashSet::new(),
            tex_mesh_revision: 0,
            object_tex_view: Default::default(),
            sky: Default::default(),
            moving_tex_view: Default::default(),
            library: None,
            objects: Vec::new(),
            object_space: crate::object_xform::TransformSpace::World,
            object_pivot: crate::object_xform::PivotMode::SharedCenter,
            asset_drag: None,
            nudge_at: None,
            seen_travels: 0,
            draw: None,
            draw_refusal: None,
            road_draw: None,
            road_put_away: None,
            failure: String::new(),
            first_lap,
            join: None,
            notices_open: false,
            goals_open: false,
            import: None,
            to_normal: None,
            bar: None,
            mode: Default::default(),
            chosen: Default::default(),
            pointer_lap: None,
            pointer: None,
            focus: Default::default(),
            whole_road: None,
            group: None,
            shapes: Default::default(),
            shapes_preview: None,
            guide_anchor: None,
            guides: Default::default(),
            guides_changed: false,
            pack_export: Default::default(),
            object_tris_cache: None,
            placed: None,
            studio_open: false,
            studio_section: Default::default(),
            studio: Default::default(),
            stamp: None,
            paint_brush: None,
            placing: None,
            eyedropper: false,
            stamp_align_default: true,
            stamp_rand_default: false,
            paint_full_width_default: true,
            array_dialog: None,
            in_course_open: false,
            file_dialog_rx: None,
            look_rx: None,
            saved_at: None,
            stored_views,
            test_entry: Default::default(),
            rows: Rows::All,
            side: SideTab::default(),
            side_right: SideTab::Filter,
            folded: [false; 2],
            open_side: None,
            side_was_auto: false,
            lap_was_open: false,
            patched_profile: None,
            gap_closing: None,
            route_gap_closing: None,
            areas: Vec::new(),
            cursor_across: None,
            keep_builds: KEEP_BUILDS,
            rivals: 29,
            muted: false,
            stored_dock: dock.clone(),
            dock,
            settings,
            user_keys,
            prefs: prefs::Prefs::default(),
            stored_filter: filter.to_json(),
            filter,
        })
    }

    /// Save unsaved edits and stop this tab's Dolphin before the tab goes
    /// away (closing, replacing, or quitting the editor). Stopping waits here
    /// on purpose: on quit a background thread would die with the process and
    /// leave Dolphin running.
    pub fn close(&mut self) -> Result<(), String> {
        self.unpatch();
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
        save_if_dirty(&self.workspace, &mut self.doc)?;
        self.workspace.clear_autosave().map_err(|e| e.to_string())
    }

    /// Every 20 s with unsaved edits, write them to `layout.autosave.json`.
    fn autosave(&mut self) {
        let revision = self.doc.revision();
        if self.doc.dirty && revision != self.autosaved.1 && self.autosaved.0.elapsed() >= Duration::from_secs(20) {
            if let Err(error) = self.workspace.save_autosave(&self.doc.layout) {
                self.fail(format!("autosave failed: {error}"));
            }
            self.autosaved = (Instant::now(), revision);
        }
    }

    fn node_cap(&self) -> Option<usize> {
        CourseSlot::new(u16::from(self.slot)).ok().and_then(max_generated_nodes)
    }

    fn has_errors(&self) -> bool {
        self.preview.issues.iter().any(|i| i.severity == Severity::Error)
    }

    fn poll_workers(&mut self, ctx: &egui::Context) {
        if let Some(result) = crate::jobs::poll(&mut self.preview_rx).and_then(crate::jobs::Ended::answer) {
            apply_preview(&mut self.preview, result);
            if !self.framed
                && let Some((min, max)) = self.preview.scene.as_ref().and_then(|scene| scene.bounds)
            {
                self.camera = Camera::framing(min, max);
                self.framed = true;
            }
        }
        let revision = self.doc.revision();
        let dragging = self.drag.is_some() || self.timeline.drag.is_some() || ctx.dragged_id().is_some();
        if preview_due(self.preview_rx.is_some(), self.requested != revision, dragging, self.last_edit.elapsed()) {
            self.requested = revision;
            let (tx, rx) = channel();
            let (layout, cap, cameras) = (self.doc.layout.clone(), self.node_cap(), self.cameras.clone());
            let graph = self.doc.course.clone();
            std::thread::spawn(move || {
                let _ = tx.send(match graph {
                    Some(graph) if layout.is_course_road() => crate::course_ui::compute_preview(revision, &layout, &graph, &cameras),
                    graph => compute_preview_on(revision, &layout, cap, &cameras, graph.as_deref()),
                });
            });
            self.preview_rx = Some(rx);
        }
        self.course.update(ctx, &self.doc.layout, &self.preview.own.kept, self.slot, &self.retail_iso, dragging);
        self.road_art.update(ctx, (self.preview.scenes, revision), &self.doc.layout, self.preview.track.as_ref(), &self.preview.routes, self.preview.scene.as_ref(), self.slot, &self.retail_iso);
        if let Some(problem) = self.road_art.take_problem() {
            self.fail(format!("the road is drawn plain here: {problem}"));
        }
        // (Undo and a file read again bring back layouts that know less.)
        if let Some(course) = &mut self.doc.layout.course
            && !Arc::ptr_eq(&course.known.0, &self.course.known.0)
        {
            course.known = self.course.known.clone();
            self.mesh_revision += 1;
        }
        if let Some(ended) = crate::jobs::poll(&mut self.build_rx) {
            match ended.answer().unwrap_or_else(|| Err(("the build stopped unexpectedly".into(), None))) {
                Ok((artifact, session, rev, slot)) => {
                    let (cup, course) = gx_track::courses::course_name(slot).unwrap_or(("Grand Prix", "slot"));
                    match artifact {
                        BuildArtifact::Pc(built) => {
                            self.last_build_report = Some((rev, slot, built.report));
                            self.status = match self.test_entry {
                                crate::direct::TestEntry::Menus => format!(
                                    "FZGX-Native is running ({} files in {}) · select {cup} › {course}",
                                    built.files.len(),
                                    built.mods_dir.display()
                                ),
                                crate::direct::TestEntry::Race | crate::direct::TestEntry::Direct => format!(
                                    "FZGX-Native is up: booting straight into the race on {course} ({cup})"
                                ),
                            };
                        }
                        BuildArtifact::Dolphin { built, trace } => {
                            self.last_build_report = Some((rev, slot, built.report));
                            self.status = match self.test_entry {
                                crate::direct::TestEntry::Menus => format!("Racing {} · trace {} · Time Attack › {cup} › {course}", built.iso.display(), trace.display()),
                                crate::direct::TestEntry::Race | crate::direct::TestEntry::Direct => format!("{} is up: it boots straight into the race on {course} (about 15 s of black first)", built.iso.display()),
                            };
                        }
                    }
                    if let Some((.., gx_project::BuildReport { sky_left_out: Some(why), .. })) = &self.last_build_report {
                        self.status.push_str(&format!(" · without the course's own sky: {why}"));
                    }
                    self.session = Some(session);
                    self.first_lap.race_started();
                }
                Err((error, previous)) => {
                    self.session = previous;
                    self.fail(format!("Build & Test failed: {error}"));
                }
            }
        }
        if self.preview_rx.is_some() || self.build_rx.is_some() || self.requested != revision {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// The nearest object the ray meets, placed ones and the in-game course's
    /// own, with its distance.
    pub(super) fn pick_any(&self, origin: V3, dir: V3) -> Option<(ObjectId, f32)> {
        let placed = pick_object(&self.doc.layout, &self.meshes, self.moving_frame(), origin, dir);
        let own = self.course.pick(&self.doc.layout, origin, dir);
        placed.into_iter().chain(own).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// The assets of the placed objects, each once.
    fn placed_assets(&self) -> Vec<Asset> {
        let mut assets: Vec<Asset> = object_ids(&self.doc.layout).into_iter().filter_map(|id| object_asset(&self.doc.layout, id).map(|o| o.0)).collect();
        assets.sort_by_cached_key(|a| a.label());
        assets.dedup();
        // A model named outside the track folder is never looked at.
        assets.retain(|a| !matches!(a, Asset::Glb(path) if gx_project::own_file(self.workspace.root(), path).is_none()));
        assets
    }

    /// Fetch the preview meshes the placed objects lack: from the library
    /// once it exists, else on a worker (each asset once, even when it fails).
    fn load_meshes(&mut self, ctx: &egui::Context) {
        let placed = self.placed_assets();
        // Always load real textured submeshes for placed objects so textures appear in the 3D map.
        self.load_textured_meshes(ctx, &placed);
        if let Some(library) = &mut self.library {
            library.poll(ctx);
            for asset in placed {
                if !self.meshes.contains_key(&asset)
                    && let Some(mesh) = library.mesh(&asset)
                {
                    self.meshes.insert(asset, mesh);
                    self.mesh_revision += 1;
                }
            }
            return;
        }
        if let Some(ended) = crate::jobs::poll(&mut self.mesh_loading) {
            // (A reader that crashed would crash again: those are not asked for twice.)
            let results = ended.answer().unwrap_or_else(|| {
                let have = &self.meshes;
                self.mesh_failed.extend(placed.iter().filter(|a| !have.contains_key(a)).cloned());
                Vec::new()
            });
            for (asset, result) in results {
                match result {
                    Ok(mesh) => {
                        self.meshes.insert(asset, mesh);
                    }
                    Err(error) => {
                        self.fail(format!("{}: {error}", asset.label()));
                        self.mesh_failed.insert(asset);
                    }
                }
            }
            self.mesh_revision += 1;
        }
        if self.mesh_loading.is_some() {
            return;
        }
        let iso_ok = self.retail_iso.is_file();
        let missing: Vec<Asset> = placed
            .into_iter()
            .filter(|a| !self.meshes.contains_key(a) && !self.mesh_failed.contains(a) && (iso_ok || matches!(a, Asset::Glb(_))))
            .collect();
        if missing.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let (iso, root, ctx) = (self.retail_iso.clone(), self.workspace.root().to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let mut stages: HashMap<u8, Result<StageFiles, String>> = HashMap::new();
            let results = missing
                .into_iter()
                .map(|asset| {
                    let mesh = match &asset {
                        Asset::Retail { stage, model } => match stages.entry(*stage).or_insert_with(|| StageFiles::read(&iso, *stage).map_err(|e| e.to_string())) {
                            Ok(files) => files.preview(model).map(Arc::new).map_err(|e| e.to_string()),
                            Err(error) => Err(error.clone()),
                        },
                        Asset::Glb(path) => gx_project::read_own(&root, path, gx_formats::glb::MAX_GLB_BYTES as u64, "model").map_err(|e| e.to_string()).and_then(|bytes| crate::objects::glb_preview(&bytes)).map(Arc::new),
                    };
                    (asset, mesh)
                })
                .collect();
            let _ = tx.send(results);
            ctx.request_repaint();
        });
        self.mesh_loading = Some(rx);
    }

    /// Background loader for textured submeshes of placed objects (retail GCMF+TPL and custom `.glb`).
    fn load_textured_meshes(&mut self, ctx: &egui::Context, placed: &[Asset]) {
        if let Some(ended) = crate::jobs::poll(&mut self.tex_mesh_loading) {
            // (A reader that crashed would crash again: those are not asked for twice.)
            let results = ended.answer().unwrap_or_else(|| {
                let have = &self.textured_meshes;
                self.tex_mesh_failed.extend(placed.iter().filter(|a| !have.contains_key(a)).cloned());
                Vec::new()
            });
            for (asset, submeshes) in results {
                match submeshes {
                    Some(subs) => {
                        self.textured_meshes.insert(asset, subs);
                    }
                    None => {
                        self.tex_mesh_failed.insert(asset);
                    }
                }
            }
            self.tex_mesh_revision += 1;
        }
        if self.tex_mesh_loading.is_some() {
            return;
        }
        let iso_ok = self.retail_iso.is_file();
        let missing: Vec<Asset> = placed
            .iter()
            .filter(|a| {
                !self.textured_meshes.contains_key(*a)
                    && !self.tex_mesh_failed.contains(*a)
                    && (iso_ok || matches!(a, Asset::Glb(_)))
            })
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let (iso, root, ctx) = (self.retail_iso.clone(), self.workspace.root().to_path_buf(), ctx.clone());
        std::thread::spawn(move || {
            let mut stages: HashMap<u8, Result<StageFiles, String>> = HashMap::new();
            let results = missing
                .into_iter()
                .map(|asset| {
                    let subs = match &asset {
                        Asset::Retail { stage, model } => match stages
                            .entry(*stage)
                            .or_insert_with(|| StageFiles::read(&iso, *stage).map_err(|e| e.to_string()))
                        {
                            Ok(files) => gx_project::road_art::StageModels::new(files).placed(model).ok().map(Arc::new),
                            Err(_) => None,
                        },
                        Asset::Glb(path) => gx_project::read_own(&root, path, gx_formats::glb::MAX_GLB_BYTES as u64, "model")
                            .ok()
                            .and_then(|bytes| crate::objects::glb_drawn(&bytes).ok())
                            .map(|mesh| Arc::new(vec![mesh])),
                    };
                    (asset, subs)
                })
                .collect();
            let _ = tx.send(results);
            ctx.request_repaint();
        });
        self.tex_mesh_loading = Some(rx);
    }

    /// Render real textures on all visible placed objects (retail models & `.glb`) in the 3D viewport.
    pub(super) fn textured_objects(&mut self, painter: &egui::Painter, rect: egui::Rect) {
        if self.object_tex_view.failed() || self.textured_meshes.is_empty() {
            return;
        }
        // (An edit of the road leaves them as they are.)
        let layout = &self.doc.layout;
        let now = (&layout.scenery, &layout.retail_scenery, &layout.studio);
        if self.placed.as_ref().is_none_or(|(a, b, c, _)| (a, b, c) != now) {
            self.placed = Some((layout.scenery.clone(), layout.retail_scenery.clone(), layout.studio.clone(), self.doc.revision()));
        }
        let placed = self.placed.as_ref().map_or(0, |p| p.3);
        let key = placed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ self.tex_mesh_revision.wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ objects_key(&self.objects)
            ^ u64::from(self.slot).wrapping_mul(0x1656_67B1_9E37_79F9);
        let frame = self.moving_frame();
        let moves = |id: &ObjectId| frame.is_some() && crate::objects::object_moves(&self.doc.layout, *id);
        // (What stands still is sent once; what moves, each frame.)
        let (moving, still): (Vec<ObjectId>, Vec<ObjectId>) = object_ids(&self.doc.layout).into_iter().partition(moves);
        let still_key = key ^ u64::from(frame.is_some());
        if !self.object_tex_view.has(still_key) {
            self.object_tex_view.set(still_key, self.objects_drawn(&still, None));
        }
        let atmosphere = self.live_atmosphere();
        painter.add(self.object_tex_view.callback(rect, &self.camera, atmosphere, self.view3d.texture_clock, 0.0));
        if let (Some(frame), false) = (frame, moving.is_empty()) {
            let moving_key = key ^ u64::from(frame.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            if !self.moving_tex_view.has(moving_key) {
                self.moving_tex_view.set(moving_key, self.objects_drawn(&moving, Some(frame)));
            }
            painter.add(self.moving_tex_view.callback(rect, &self.camera, atmosphere, self.view3d.texture_clock, 0.0));
        }
    }

    /// Move the textures on, while any that is seen moves and the window is
    /// in front.
    pub(super) fn tick_textures(&mut self, ctx: &egui::Context) {
        let seen = self.road_art.moves() || self.course.moves() || self.object_tex_view.moves() || self.sky.moves() || (self.road_is_textured() && self.designer.road_view.moves());
        if seen && !self.view3d.still_textures && ctx.input(|i| i.focused) {
            self.view3d.texture_clock += f64::from(ctx.input(|i| i.stable_dt).min(0.1));
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }
    }

    /// The meshes of `ids`, as they stand at `frame`.
    fn objects_drawn(&self, ids: &[ObjectId], frame: Option<f32>) -> crate::game_view::Prepared {
        // (Every copy of a model in one go; what is selected is brighter.)
        let mut places: Vec<(Asset, bool, [f32; 2], Vec<crate::objects::Pose>)> = Vec::new();
        let mut known: HashMap<(Asset, bool, [u32; 2]), usize> = HashMap::new();
        for &id in ids {
            let Some((asset, .., false)) = object_asset(&self.doc.layout, id) else { continue };
            let Some(pose) = crate::objects::object_pose(&self.doc.layout, id, frame) else { continue };
            let selected = self.objects.contains(&id);
            // (A speed of its own takes the place of the model's.)
            let own = crate::objects::own_speed(&self.doc.layout, id);
            let k = *known.entry((asset.clone(), selected, own.map(f32::to_bits))).or_insert_with(|| {
                places.push((asset, selected, own, Vec::new()));
                places.len() - 1
            });
            places[k].3.push(pose);
        }
        let mut drawn = crate::game_view::Prepared::default();
        let raced = gx_track::CourseSlot::new(u16::from(self.slot)).ok();
        for (asset, selected, own, poses) in &places {
            let unlit = matches!((asset, raced), (Asset::Retail { stage, .. }, Some(raced)) if gx_project::scenery::placed_unlit(*stage, raced));
            for mesh in self.textured_meshes.get(asset).into_iter().flat_map(|meshes| meshes.iter()) {
                let speeds = (*own != [0.0; 2]).then_some([*own, [0.0; 2], [0.0; 2], [0.0; 2]]);
                drawn.add(mesh, crate::game_view::How { bright: if *selected { 1.28 } else { 1.0 }, unlit, speeds, sky: false }, poses.iter().map(|pose| gx_project::road_art::moved(pose.transform())));
            }
        }
        drawn.sorted()
    }

    /// Whether `asset`'s preview could not be read.
    fn mesh_failed(&self, asset: &Asset) -> bool {
        self.mesh_failed.contains(asset) || self.library.as_ref().is_some_and(|l| l.failed(asset).is_some())
    }

    /// The frame the triangles of [`Self::object_tris`] are drawn at, as a
    /// key: 0 while nothing in them moves. (A moving model with its textures
    /// loaded is drawn by [`Self::textured_objects`] alone, so that the road
    /// is not sent to the GPU again every frame.)
    fn moving_tris_key(&self) -> u64 {
        let Some(frame) = self.moving_frame() else { return 0 };
        let layout = &self.doc.layout;
        let moves = !layout.studio.moving_cells.is_empty()
            || !self.preview.moving.is_empty()
            || object_ids(layout).into_iter().any(|id| crate::objects::object_moves(layout, id) && !self.drawn_textured(id));
        1 + if moves { u64::from(frame.to_bits()) + 1 } else { 0 }
    }

    /// Whether `id` is drawn with its own textures.
    fn drawn_textured(&self, id: ObjectId) -> bool {
        !self.object_tex_view.failed() && object_asset(&self.doc.layout, id).is_some_and(|(asset, ..)| self.textured_meshes.contains_key(&asset))
    }

    /// Triangles of the placed objects, spotlights, volumes, and gates (kept
    /// until the layout, the selection, the loaded meshes or what moves in
    /// them changes).
    fn object_tris(&mut self) -> Vec<Tri> {
        let frame = self.moving_frame();
        let key = (self.doc.revision(), self.mesh_revision ^ self.tex_mesh_revision.rotate_left(32), self.moving_tris_key());
        if let Some((kept, selected, tris)) = &self.object_tris_cache
            && *kept == key
            && *selected == self.objects
        {
            return tris.clone();
        }
        let mut tris = Vec::new();
        for id in object_ids(&self.doc.layout) {
            let Some((asset, .., hidden)) = object_asset(&self.doc.layout, id) else { continue };
            if hidden || (frame.is_some() && crate::objects::object_moves(&self.doc.layout, id) && self.drawn_textured(id)) {
                continue;
            }
            if let (Some(mesh), Some(pose)) = (self.meshes.get(&asset), crate::objects::object_pose(&self.doc.layout, id, frame)) {
                let tint = self.objects.contains(&id).then_some([80, 220, 255]);
                tris.extend(crate::asset_browser::placed_tris_full(mesh, pose.position, pose.angles, pose.scale, tint));
            }
        }
        // The selected ones of the course's own, where they are being put (the
        // course's models are drawn there once they were read again).
        for &id in self.objects.iter().filter(|id| matches!(id, ObjectId::Course(_))) {
            if let (Some((asset, ..)), Some(pose)) = (object_asset(&self.doc.layout, id), crate::objects::object_pose(&self.doc.layout, id, None))
                && let Some(mesh) = self.course.mesh(&asset)
            {
                tris.extend(crate::asset_browser::placed_tris_full(mesh, pose.position, pose.angles, pose.scale, Some([80, 220, 255])));
            }
        }
        let platforms: Vec<_> = self.doc.layout.studio.moving_cells.iter().filter_map(gx_track::motion::MovingPart::platform).collect();
        for (part, colour) in self.preview.moving.iter().map(|p| (p, crate::scene::GROUND)).chain(platforms.iter().map(|p| (p, studio::PLATFORM))) {
            let now = part.movement.at(frame.unwrap_or(0.0) / 60.0);
            for strip in &part.strips {
                // (Shaded by which way the face looks.)
                let up = strip.first().map_or(1.0, |v| 0.7 + 0.3 * v[4]);
                let colour = [0, 1, 2].map(|k| (f32::from(colour[k]) * up) as u8);
                let points: Vec<V3> = strip.iter().map(|v| gx_track::motion::moved([v[0], v[1], v[2]], part.pivot, now)).collect();
                crate::scene::strip_tris(&points, [colour[0], colour[1], colour[2], 255], &mut tris);
            }
        }
        // Draw the Studio's dynamic spotlights as glowing 3D light cones + road pools.
        for sp in &self.doc.layout.studio.spotlights {
            let rgb = match sp.color_mode {
                gx_track::stage_studio::SpotlightColorMode::White => [255, 250, 225],
                gx_track::stage_studio::SpotlightColorMode::Red => [255, 85, 85],
                gx_track::stage_studio::SpotlightColorMode::Blue => [85, 165, 255],
                gx_track::stage_studio::SpotlightColorMode::ColorCycle => [220, 125, 255],
            };
            let apex = [sp.position[0], sp.position[1] + 95.0, sp.position[2]];
            let r = sp.radius.clamp(24.0, 420.0) * 0.45;
            let base_y = sp.position[1] + 1.5;
            let cone_col = [rgb[0], rgb[1], rgb[2], (90.0 * sp.intensity.clamp(0.2, 2.0)).min(180.0) as u8];
            let pool_col = [rgb[0], rgb[1], rgb[2], (145.0 * sp.intensity.clamp(0.2, 2.0)).min(220.0) as u8];
            let segs = 12usize;
            for s in 0..segs {
                let a0 = (s as f32 / segs as f32) * std::f32::consts::TAU;
                let a1 = ((s + 1) as f32 / segs as f32) * std::f32::consts::TAU;
                let p0 = [sp.position[0] + a0.cos() * r, base_y, sp.position[2] + a0.sin() * r];
                let p1 = [sp.position[0] + a1.cos() * r, base_y, sp.position[2] + a1.sin() * r];
                let center = [sp.position[0], base_y, sp.position[2]];
                tris.push(Tri { v: [apex, p0, p1], color: cone_col, decal: true });
                tris.push(Tri { v: [center, p0, p1], color: pool_col, decal: true });
            }
        }
        // Draw the Studio's Effect & Trigger Volumes as translucent 3D boxes.
        for vol in &self.doc.layout.studio.volumes {
            let col = if vol.kind == gx_track::stage_studio::VolumeKind::Trigger {
                [190, 115, 255, 52]
            } else if vol.dark {
                [95, 165, 255, 48]
            } else {
                [100, 225, 210, 48]
            };
            let (hx, hy, hz) = (vol.size[0] * 0.5, vol.size[1] * 0.5, vol.size[2] * 0.5);
            let [cx, cy, cz] = vol.position;
            let c = [
                [cx - hx, cy - hy, cz - hz], [cx + hx, cy - hy, cz - hz], [cx + hx, cy + hy, cz - hz], [cx - hx, cy + hy, cz - hz],
                [cx - hx, cy - hy, cz + hz], [cx + hx, cy - hy, cz + hz], [cx + hx, cy + hy, cz + hz], [cx - hx, cy + hy, cz + hz],
            ];
            for [a, b, d, e] in [[0, 1, 2, 3], [4, 6, 5, 7], [0, 4, 5, 1], [3, 2, 6, 7], [0, 3, 7, 4], [1, 5, 6, 2]] {
                tris.push(Tri { v: [c[a], c[b], c[d]], color: col, decal: true });
                tris.push(Tri { v: [c[a], c[d], c[e]], color: col, decal: true });
            }
        }
        // Draw the Studio's Sprint / Story Gates as glowing green 3D archways.
        for gate in &self.doc.layout.studio.gates {
            let col = [90, 235, 145, 150];
            let hw = gate.width * 0.5;
            let h = gate.height.max(10.0);
            let t = 5.0_f32;
            let [cx, cy, cz] = gate.position;
            for side in [-1.0_f32, 1.0] {
                let x = cx + side * hw;
                let a = [x - t, cy, cz];
                let b = [x + t, cy, cz];
                let c = [x + t, cy + h, cz];
                let d = [x - t, cy + h, cz];
                tris.push(Tri { v: [a, b, c], color: col, decal: true });
                tris.push(Tri { v: [a, c, d], color: col, decal: true });
            }
            let a = [cx - hw, cy + h - t, cz];
            let b = [cx + hw, cy + h - t, cz];
            let c = [cx + hw, cy + h + t, cz];
            let d = [cx - hw, cy + h + t, cz];
            tris.push(Tri { v: [a, b, c], color: col, decal: true });
            tris.push(Tri { v: [a, c, d], color: col, decal: true });
        }
        self.object_tris_cache = Some((key, self.objects.clone(), tris.clone()));
        tris
    }

    /// Drop the selection of objects that no longer exist (after undo).
    fn prune_objects(&mut self) {
        // Undo and redo move entries between list positions: an old id may
        // name another object now.
        if self.doc.travels() != self.seen_travels {
            self.seen_travels = self.doc.travels();
            self.objects.clear();
            self.whole_road = None;
            self.group = None;
        }
        if let Some(piece) = self.designer.piece
            && !self.pieces().contains(&piece)
        {
            self.designer.piece = None;
        }
        // A whole road stays selected only while nothing else is.
        if self.whole_road.is_some_and(|r| r >= self.doc.layout.roads.len()) || self.doc.picked().is_some() || !self.doc.selected().is_empty() || !self.objects.is_empty() {
            self.whole_road = None;
        }
        let layout = &self.doc.layout;
        self.objects.retain(|&id| object_asset(layout, id).is_some());
    }

    /// Select exactly `ids` (clearing point and item selection).
    fn select_objects(&mut self, ids: Vec<ObjectId>) {
        if !ids.is_empty() {
            self.doc.select_point(None);
            self.doc.select_effect(None);
        }
        self.objects = ids;
    }

    /// A library drag released: left places `drag.asset` at `at` (the road
    /// or ground under the pointer, `None` outside the view); right gives the
    /// selected objects (else the one `under` the pointer) that model.
    fn drop_asset(&mut self, drag: LibraryDrag, at: Option<[f32; 3]>, under: Option<ObjectId>) {
        let Dragged::Model(asset) = drag.item else {
            self.status = "drop textures onto the road or a barrier".into();
            return;
        };
        // A model from one of the user's places is copied into the track.
        let asset = match asset {
            Asset::Glb(path) if std::path::Path::new(&path).is_absolute() => match crate::places::copy_in(self.workspace.root(), std::path::Path::new(&path)) {
                Ok(relative) => Asset::Glb(relative),
                Err(error) => {
                    self.fail(error);
                    return;
                }
            },
            asset => asset,
        };
        if drag.replace {
            let targets = if self.objects.is_empty() { under.into_iter().collect::<Vec<_>>() } else { self.objects.clone() };
            if targets.is_empty() {
                self.status = "right-drop replaces the selected objects (or the one under the cursor); nothing to replace".into();
                return;
            }
            match self.doc.replace_objects(&targets, &asset) {
                Ok(ids) => {
                    self.status = format!("{} object(s) now {}", ids.len(), asset.label());
                    self.select_objects(ids);
                    self.last_edit = Instant::now();
                }
                Err(error) => self.fail(error),
            }
            return;
        }
        let Some(position) = at else {
            self.status = "dropped outside the 3D view: nothing placed".into();
            return;
        };
        // A Road model becomes road you can drive: the stretch of its
        // course that it lies along, snapped onto a road end.
        let mut why_scenery = None;
        if let Asset::Retail { stage, model } = &asset
            && crate::categories::is_road(model)
        {
            let vertices: Option<Vec<[f32; 3]>> = self.library.as_mut().and_then(|l| l.mesh(&asset)).map(|mesh| mesh.iter().flat_map(|t| t.0).collect());
            match vertices.ok_or_else(|| "its shape is still loading: drop it again in a moment".to_string()).and_then(|v| self.drop_road_model(*stage, &v, position)) {
                Ok(done) => {
                    self.status = done;
                    self.last_edit = Instant::now();
                    return;
                }
                Err(reason) => why_scenery = Some(reason),
            }
        }
        match self.doc.add_object(&asset, position) {
            Ok(id) => {
                self.select_objects(vec![id]);
                self.last_edit = Instant::now();
                self.status = match why_scenery {
                    Some(reason) => format!("placed {} as scenery, not as road: {reason}", asset.label()),
                    None => format!("placed {} at {:.0}, {:.0}, {:.0}", asset.label(), position[0], position[1], position[2]),
                };
            }
            Err(error) => self.fail(error),
        }
    }

    /// The road (else the ground at height 0) and the object under the
    /// pointer, when it is over the 3D view.
    fn drop_target(&self, ctx: &egui::Context) -> Option<(Option<[f32; 3]>, Option<ObjectId>)> {
        let rect = self.view_rect?;
        let pos = ctx.pointer_latest_pos().filter(|p| rect.contains(*p))?;
        let (size, mouse) = ([rect.width(), rect.height()], [pos.x - rect.min.x, pos.y - rect.min.y]);
        let (origin, dir) = self.camera.ray(mouse, size);
        let road = self.samples().and_then(|track| road_hit(origin, dir, &track.1)).map(|(t, _)| [origin[0] + dir[0] * t, origin[1] + dir[1] * t, origin[2] + dir[2] * t]);
        let at = road.or_else(|| ground_hit(&self.camera, size, mouse, 0.0));
        let under = self.pick_any(origin, dir).map(|(id, _)| id);
        Some((at, under))
    }

    /// Follow a library drag and act on its release.
    /// Set the road's or the barriers' texture from a library drop.
    fn drop_texture(&mut self, texture: TextureDrag, surface: Option<Surface>) {
        // All texturing is Texture mode's.
        if self.mode != commands::Mode::Texture {
            self.status = "Textures are applied in Texture mode: press F4 (or right-click → Texture mode), then drop it".into();
            return;
        }
        let reference = match texture {
            TextureDrag::Png(path) => match crate::places::copy_in(self.workspace.root(), &path) {
                Ok(relative) => TextureRef::Png(relative),
                Err(error) => {
                    self.fail(error);
                    return;
                }
            },
            TextureDrag::Retail { stage, texture } => TextureRef::Retail { stage, texture },
        };
        let label = match &reference {
            TextureRef::Png(path) => path.clone(),
            TextureRef::Retail { stage, texture } => format!("{} texture #{texture}", stage_label(*stage)),
        };
        // With a mesh of a look picked, the texture goes on that mesh,
        // wherever in the view it is dropped.
        if let Some((design, mesh)) = self.designer.mesh.filter(|m| self.designer.selected == Some(m.0)) {
            let result = self.doc.edit_design_part(design, mesh, |part| part.textures = vec![Some(reference.clone())]);
            match result {
                Ok(()) => {
                    self.status = format!("{label} on the picked mesh (shown here and drawn in the game)");
                    self.last_edit = Instant::now();
                }
                Err(error) => self.fail(error),
            }
            return;
        }
        // A painted area picked (and nothing marked since): the texture replaces its own.
        let marked = self.paint_targets();
        if marked.is_empty()
            && let Some(result) = self.retexture_piece(&reference)
        {
            match result {
                Ok(()) => {
                    self.status = format!("{label} on the picked area, in place of its texture");
                    self.last_edit = Instant::now();
                }
                Err(error) => self.fail(error),
            }
            return;
        }
        let Some(surface) = surface else {
            self.status = "drop a texture on the road or a barrier (or pick a mesh of a look first: it goes on that)".into();
            return;
        };
        // With areas (or a stretch) marked on the lap road or a branch's, a
        // texture dropped on the road paints those only.
        if surface == Surface::Road && !marked.is_empty() {
            let n = marked.len();
            let paint = marked.iter().map(|a| (a.route, gx_track::layout::Paint { from: a.from, to: a.to, left: a.left, right: a.right, texture: reference.clone(), tile: None, adjust: None, hidden: false })).collect();
            match self.doc.add_paint(paint) {
                Ok(()) => {
                    self.status = format!("{label} on {n} marked part(s) of the road");
                    self.last_edit = Instant::now();
                }
                Err(error) => self.fail(error),
            }
            return;
        }
        let result = match surface {
            Surface::Road => self.doc.set_road_texture_ref(Some(reference)),
            Surface::Barrier => self.doc.set_barrier_texture_ref(Some(reference)),
        };
        match result {
            Ok(()) => {
                self.status = format!("{label} on the {} (shown here and drawn in the game)", if surface == Surface::Road { "road" } else { "barriers" });
                self.last_edit = Instant::now();
            }
            Err(error) => self.fail(error),
        }
    }

    /// The road or barrier a texture released now would land on: outer
    /// `None` outside the view, inner `None` over neither (or with an object
    /// in front).
    fn drop_target_surface(&self, ctx: &egui::Context) -> Option<Option<Surface>> {
        let rect = self.view_rect?;
        let pos = ctx.pointer_latest_pos().filter(|p| rect.contains(*p))?;
        let (size, mouse) = ([rect.width(), rect.height()], [pos.x - rect.min.x, pos.y - rect.min.y]);
        let (origin, dir) = self.camera.ray(mouse, size);
        let Some((surface, t)) = self.preview.scene.as_ref().and_then(|scene| surface_hit_at(scene, origin, dir)) else { return Some(None) };
        let blocked = self.mode != commands::Mode::Texture && self.pick_any(origin, dir).is_some_and(|(_, o)| o < t);
        Some((!blocked).then_some(surface))
    }

    /// Where a texture released now would go: [`Self::drop_target_surface`],
    /// but with a part of the road marked, anywhere in the view means that
    /// part (its barriers and what stands before it are easily hit instead).
    fn texture_target(&self, ctx: &egui::Context) -> Option<Option<Surface>> {
        let under = self.drop_target_surface(ctx)?;
        let marked = self.mode == commands::Mode::Texture && self.designer.mesh.is_none() && !self.paint_targets().is_empty();
        Some(if marked { Some(Surface::Road) } else { under })
    }

    fn track_asset_drag(&mut self, ctx: &egui::Context) {
        let Some(drag) = self.asset_drag.clone() else { return };
        if let Some(pos) = ctx.pointer_latest_pos() {
            let verb = match (&drag.item, drag.replace) {
                (Dragged::Texture(_), _) => "texture",
                (_, true) => "replace with",
                (_, false) => "place",
            };
            egui::Area::new(egui::Id::new("asset_drag")).fixed_pos(pos + egui::vec2(14.0, 14.0)).interactable(false).show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(format!("{verb} {}", drag.label())));
            });
            ctx.request_repaint();
        }
        if ctx.input(|i| i.pointer.any_released()) {
            self.asset_drag = None;
            if let Dragged::Texture(texture) = drag.item {
                // (Dropped on the designer's preview: the picked mesh takes it.)
                let on_preview = ctx.pointer_latest_pos().is_some_and(|p| self.designer.preview_rect.is_some_and(|r| r.contains(p)));
                match self.texture_target(ctx).or(on_preview.then_some(None)) {
                    Some(surface) => self.drop_texture(texture, surface),
                    None => self.status = "released outside the 3D view: nothing changed".into(),
                }
                return;
            }
            match self.drop_target(ctx) {
                Some((at, under)) => self.drop_asset(drag, at, under),
                None => self.status = "released outside the 3D view: nothing changed".into(),
            }
        }
    }

    /// Turn, tip or lean the selected objects by `degrees`: the `object.*`
    /// command `id`. Presses in quick succession are one undo step, as with
    /// the keys.
    fn turn_nudge(&mut self, id: &str, degrees: f32) -> Result<(), String> {
        use crate::work_plane::{Shift, tip_axis};
        let axis = match id {
            "object.turn_left" => [0.0, -1.0, 0.0],
            "object.turn_right" => [0.0, 1.0, 0.0],
            "object.tip_away" => tip_axis(&self.camera, Shift::Up),
            "object.tip_toward" => tip_axis(&self.camera, Shift::Down),
            "object.lean_left" => tip_axis(&self.camera, Shift::Left),
            _ => tip_axis(&self.camera, Shift::Right),
        };
        self.doc.turn_objects(&self.objects.clone(), axis, degrees)?;
        self.nudge_at = Some(Instant::now());
        Ok(())
    }

    /// Arrow/Page/bracket keys over the 3D view nudge the selected objects,
    /// else the selected control point, else the selected route point.
    /// Presses less than 500 ms apart are one undo step.
    fn nudge_keys(&mut self, ctx: &egui::Context, over_view: bool) {
        if self.nudge_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(500)) {
            self.doc.end_gesture();
            self.nudge_at = None;
        }
        // Nothing to move in 3D: leave the keys to the timeline (items).
        let has_group = self.group.as_ref().is_some_and(|g| g.points.len() >= 2);
        let brush_armed = self.stamp.is_some() || self.paint_brush.is_some();
        let target = brush_armed || !self.objects.is_empty() || has_group || self.doc.selection().is_some() || self.doc.route_point().is_some() || self.doc.road_point().is_some();
        if !over_view || !target || ctx.wants_keyboard_input() {
            return;
        }
        let keys = [egui::Key::ArrowUp, egui::Key::ArrowDown, egui::Key::ArrowLeft, egui::Key::ArrowRight, egui::Key::PageUp, egui::Key::PageDown, egui::Key::OpenBracket, egui::Key::CloseBracket];
        let shift = ctx.input(|i| i.modifiers.shift);
        for key in keys {
            if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key) || i.consume_key(egui::Modifiers::SHIFT, key)) {
                continue;
            }
            if matches!(key, egui::Key::OpenBracket | egui::Key::CloseBracket) {
                let dir = if key == egui::Key::OpenBracket { -1.0 } else { 1.0 };
                if let Some(stamp) = &mut self.stamp {
                    stamp.yaw = (stamp.yaw + dir * if shift { 15.0 } else { 1.0 }).rem_euclid(360.0);
                    self.status = format!("Stamp yaw: {:.0}°", stamp.yaw);
                    continue;
                }
                if let Some(brush) = &mut self.paint_brush {
                    brush.length = (brush.length + dir * if shift { 80.0 } else { 20.0 }).clamp(20.0, 2000.0);
                    self.status = format!("Paint brush length: {:.0} u", brush.length);
                    continue;
                }
            }
            if brush_armed && !(!self.objects.is_empty() || has_group || self.doc.selection().is_some() || self.doc.route_point().is_some() || self.doc.road_point().is_some()) {
                continue;
            }
            use crate::work_plane::Shift as S;
            let (arrow, page) = match key {
                egui::Key::ArrowUp => (S::Up, None),
                egui::Key::ArrowDown => (S::Down, None),
                egui::Key::ArrowLeft => (S::Left, None),
                egui::Key::ArrowRight => (S::Right, None),
                egui::Key::PageUp => (S::Up, Some(true)),
                egui::Key::PageDown => (S::Up, Some(false)),
                _ => (S::Up, Some(true)),
            };
            let delta = if matches!(key, egui::Key::OpenBracket | egui::Key::CloseBracket) { [0.0; 3] } else { crate::work_plane::nudge_step(&self.camera, self.view3d.plane, arrow, page, shift) };
            let turn = match key {
                egui::Key::OpenBracket => -1.0,
                egui::Key::CloseBracket => 1.0,
                _ => 0.0,
            };
            // [ ] turn objects and bank points 1°, with Shift 15° (the ring's steps).
            let turn = turn * if shift { 15.0 } else { 1.0 };
            let alt = ctx.input(|i| i.modifiers.alt);
            let result = if alt && page.is_none() && !self.objects.is_empty() {
                self.doc.turn_objects(&self.objects.clone(), crate::work_plane::tip_axis(&self.camera, arrow), if shift { 15.0 } else { 1.0 })
            } else if !self.objects.is_empty() {
                self.doc.nudge_objects(&self.objects.clone(), delta, turn)
            } else if let Some(group) = self.group.clone().filter(|g| g.points.len() >= 2) {
                let mut next = self.doc.layout.clone();
                let start = (group.road == RoadId::Lap).then_some(next.start);
                for &i in &group.points {
                    let pt = match group.road {
                        RoadId::Lap => next.points.get_mut(i),
                        RoadId::Free(r) => next.roads.get_mut(r).and_then(|rd| rd.points.get_mut(i)),
                    };
                    if let Some(p) = pt {
                        if start != Some(i) {
                            p.x += delta[0];
                            p.z += delta[2];
                        }
                        p.y += delta[1];
                        p.bank = (p.bank + turn).clamp(-90.0, 90.0);
                    }
                }
                self.doc.set_layout(next)
            } else if let Some(point) = self.doc.point() {
                self.doc.nudge_point_ref(point, delta, turn)
            } else {
                continue;
            };
            match result {
                Ok(()) => {
                    self.nudge_at = Some(Instant::now());
                    self.last_edit = Instant::now();
                }
                Err(error) => self.fail(error),
            }
        }
    }


    #[cfg(test)]
    fn test_meshes(&mut self, meshes: &[(Asset, Vec<PreviewTriangle>)]) {
        for (asset, mesh) in meshes {
            self.meshes.insert(asset.clone(), Arc::new(mesh.clone()));
        }
    }

    fn save_layout(&mut self) {
        match self.workspace.save_layout(&self.doc.layout) {
            Ok(()) => {
                self.doc.dirty = false;
                self.saved_at = Some(Instant::now());
                self.status = "layout.json saved".into();
            }
            Err(error) => self.fail(error.to_string()),
        }
    }

    /// [`Self::edited`], saying `done` when it worked.
    fn edited_as(&mut self, result: Result<(), String>, done: impl Into<String>) {
        let ok = result.is_ok();
        self.edited(result);
        if ok {
            self.status = done.into();
        }
    }

    fn edited(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.last_edit = Instant::now(),
            Err(error) => {
                self.offer_if_needed(&error);
                self.fail(error);
            }
        }
    }

    /// Take the Time Attack patch out of the profile it was put in, so that
    /// Dolphin started by hand from that profile boots the game as usual.
    pub(super) fn unpatch(&mut self) {
        if let Some(profile) = self.patched_profile.take()
            && let Err(error) = crate::direct::set_patch(&profile, None)
        {
            self.fail(format!("the Time Attack patch: {error}"));
        }
    }

    fn build_and_test(&mut self) {
        if let Err(error) = self.workspace.save_layout(&self.doc.layout) {
            self.fail(format!("saving layout.json: {error}"));
            return;
        }
        self.doc.dirty = false;
        let slot_num = self.slot;
        let slot = match CourseSlot::new(u16::from(slot_num)) {
            Ok(slot) => slot,
            Err(error) => {
                self.fail(error.to_string());
                return;
            }
        };
        let stamp = build_stamp(SystemTime::now());
        let keep = self.keep_builds.max(1);
        let rev = self.doc.revision();
        let (layout, iso) = (self.doc.layout.clone(), self.retail_iso.clone());
        let root = self.workspace.root().to_path_buf();
        let entry = self.test_entry;
        let race = match entry {
            crate::direct::TestEntry::Race => Some(crate::direct::Race::Practice { rivals: self.rivals }),
            crate::direct::TestEntry::Direct => Some(crate::direct::Race::TimeAttack),
            crate::direct::TestEntry::Menus => None,
        };
        let patch = race.map(|race| crate::direct::Start { stage: slot_num, machine: crate::direct::MACHINE, race, laps: if layout.is_one_way() { 1 } else { 3 } });

        match self.test_target {
            crate::dolphin::TestTarget::Pc => {
                let game = match crate::dolphin::pc_game(self.paths.pc_game.as_deref()) {
                    Ok(game) => game,
                    Err(error) => {
                        self.fail(error);
                        self.wants_paths = true;
                        return;
                    }
                };
                let muted = self.muted;
                let previous = self.session.take();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let outcome = build_then_launch(
                        || {
                            TrackWorkspace::open(&root)
                                .and_then(|workspace| {
                                    let visuals = TrackVisuals {
                                        surface_art: Some(iso.clone()),
                                        allow_over_budget: true,
                                        ..TrackVisuals::course01_default()
                                    };
                                    let built = workspace.build_pc(&layout, slot, &iso, &visuals, &stamp)?;
                                    let _ = workspace.prune_builds(keep);
                                    Ok(built)
                                })
                                .map_err(|e| e.to_string())
                        },
                        previous,
                        |mut session: Session| session.stop(),
                        |built: &gx_project::BuiltPcTrack| {
                            let log = root.join("builds").join(format!("{:02}-{stamp}-pc.log", slot.get()));
                            Session::start_pc(&game, &built.mods_dir, patch, muted, &log)
                        },
                    )
                    .map(|(built, session)| (BuildArtifact::Pc(built), session, rev, slot_num));
                    let _ = tx.send(outcome);
                });
                self.build_rx = Some(rx);
                self.status = "Building for FZGX-Native…".into();
            }
            crate::dolphin::TestTarget::Dolphin => {
                let config = match LaunchConfig::new(&self.paths, &self.controls, self.muted) {
                    Ok(config) => config,
                    Err(error) => {
                        self.fail(error);
                        self.wants_paths = true;
                        return;
                    }
                };
                // Straight in: the game patch goes into the test profile (and comes
                // out of it for any other start).
                if let Err(error) = crate::direct::set_patch(&config.profile, patch) {
                    self.fail(format!("the Time Attack patch: {error}"));
                    return;
                }
                self.patched_profile = patch.map(|_| config.profile.clone());
                let own = self.session.as_ref().map(Session::groups).unwrap_or_default();
                let foreign = foreign_dolphins(&config.dolphin, &own);
                if !foreign.is_empty() {
                    self.status = format!("close the Dolphin not started by the editor first (PID {foreign:?})");
                    return;
                }
                let trace = self.workspace.traces_dir().join(format!("{:02}-{stamp}.jsonl", slot_num));
                let previous = self.session.take();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let outcome = build_then_launch(
                        || {
                            TrackWorkspace::open(&root)
                                .and_then(|workspace| {
                                    let visuals = TrackVisuals { surface_art: Some(iso.clone()), ..TrackVisuals::course01_default() };
                                    let built = workspace.build(&layout, slot, &iso, &visuals, &stamp)?;
                                    // Older builds go (a running Dolphin keeps its own open).
                                    let _ = workspace.prune_builds(keep);
                                    Ok(built)
                                })
                                .map_err(|e| e.to_string())
                        },
                        previous,
                        |mut session: Session| session.stop(),
                        |built: &BuiltTrack| {
                            let log = root.join("builds").join(format!("{:02}-{stamp}.log", slot.get()));
                            // gcmem-server reports the ISO path it was given; pass an
                            // absolute one so readiness can match it exactly.
                            let iso = std::fs::canonicalize(&built.iso).map_err(|e| format!("{}: {e}", built.iso.display()))?;
                            Session::start_dolphin(&config, &iso, &trace, &log)
                        },
                    )
                    .map(|(built, session)| (BuildArtifact::Dolphin { built, trace }, session, rev, slot_num));
                    let _ = tx.send(outcome);
                });
                self.build_rx = Some(rx);
                self.status = "Building ISO for Dolphin…".into();
            }
        }
    }

    fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.file_dialog_rx.take() else { return };
        match rx.try_recv() {
            Ok(Some(TrackDialogResult::ImportFiles(paths))) => {
                self.import_external_files(&paths);
                ctx.request_repaint();
            }
            Ok(Some(TrackDialogResult::Export(path))) => {
                self.start_export(path);
                ctx.request_repaint();
            }
            Ok(Some(TrackDialogResult::SkyLayer(Err(error)))) => self.fail(error),
            Ok(Some(TrackDialogResult::SkyLayer(Ok(layer)))) => {
                let mut atmo = self.doc.layout.atmosphere.clone();
                atmosphere_ui::add_layer(&mut atmo, self.sky_slot(), layer);
                let res = self.doc.set_atmosphere(atmo);
                self.edited(res);
                ctx.request_repaint();
            }
            Ok(None) => {}
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.file_dialog_rx = Some(rx);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
    }

    /// One frame of the editor. What is changed while the pointer is down,
    /// whichever field or handle does it, is one undo step.
    pub fn ui(&mut self, ctx: &egui::Context) {
        let (down, released) = ctx.input(|i| (i.pointer.any_down(), i.pointer.any_released()));
        if down || released {
            self.doc.hold();
        }
        self.show(ctx);
        if !down {
            self.doc.release();
        }
    }

    fn show(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.guides_changed) {
            self.guides.set(ctx);
        } else {
            self.guides = guides::Guides::get(ctx);
        }
        self.view3d.remember(ctx);
        self.prefs_capture(ctx);
        self.handle_os_dropped_files(ctx);
        self.poll_file_dialog(ctx);
        self.poll_course_look(ctx);
        self.poll_workers(ctx);
        self.prune_objects();
        self.load_meshes(ctx);
        let over_view = self.view_rect.is_some_and(|r| ctx.pointer_hover_pos().is_some_and(|p| r.contains(p)));
        self.view3d.keys.track(ctx);
        self.nudge_keys(ctx, over_view);
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.view3d.flying {
                self.toggle_fly();
                // (A drawing or a selection keeps this Esc from being its own.)
                ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            } else if self.eyedropper || self.stamp.is_some() || self.paint_brush.is_some() || self.placing.is_some() || self.array_dialog.is_some() {
                self.put_tools_away();
                self.array_dialog = None;
                self.status = "Put away".into();
            } else if self.view3d.quick_add_at.is_some() || self.view3d.guides_menu_at.is_some() {
                self.view3d.quick_add_at = None;
                self.view3d.guides_menu_at = None;
            } else if self.draw.is_none() && self.road_draw.is_none() && self.view3d.play.is_none() && self.view3d.sim.is_none() {
                self.select_nothing();
            }
        }
        self.tick_play(ctx);
        self.tick_sim(ctx);
        self.autosave();
        self.load_controls(ctx);
        // The status bar and the toolbar span the window; the rest sits between them.
        egui::TopBottomPanel::bottom("track_status")
            .resizable(false)
            .exact_height(24.0)
            .show(ctx, |ui| self.status_bar(ui));
        let bar_pal = crate::theme::palette(ctx);
        egui::TopBottomPanel::top("track_toolbar")
            .exact_height(24.0)
            .frame(
                egui::Frame::NONE
                    .fill(bar_pal.bar)
                    .stroke(egui::Stroke::new(1.0_f32, bar_pal.border))
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| self.toolbar(ui));
        if self.studio_open {
            self.show_studio(ctx);
            self.central_view(ctx);
            self.goals_window(ctx);
            self.pack_export_window(ctx);
            self.help_window(ctx);
            self.prefs_window(ctx);
            self.keep_views();
            self.mode_input(ctx);
            self.command_bar(ctx);
            return;
        }
        // Responsive side-panel bounds: allow collapsing close to the edge (~112px),
        // with per-mode default widths tailored to what each bar actually edits.
        let win_w = ctx.content_rect().width().max(640.0);
        let left_min = 112.0_f32.min(win_w * 0.25);
        let left_max = (win_w * 0.48).max(left_min + 40.0);
        let right_min = 112.0_f32.min(win_w * 0.25);
        let right_max = (win_w * 0.48).max(right_min + 40.0);
        let layout = self.dock.of(self.mode).clone();
        let (left, right) = (layout.on(dock::Place::Left), layout.on(dock::Place::Right));
        let left_default = default_panel_width(self.mode, dock::Place::Left, &left, win_w).clamp(left_min, left_max);
        let right_default = default_panel_width(self.mode, dock::Place::Right, &right, win_w).clamp(right_min, right_max);
        let chosen = self.folded;
        // A small window has room for one panel beside the view: the one last
        // opened, else Inspect's. (What was folded by hand stays as it is.)
        let folded = if win_w < ROOM_FOR_BOTH && !left.is_empty() && !right.is_empty() && chosen == [false; 2] {
            let open = self.open_side.unwrap_or_else(|| layout.place(SideTab::Inspect));
            if open == dock::Place::Right { [true, false] } else { [false, true] }
        } else {
            chosen
        };
        let folded_frame = egui::Frame::NONE
            .fill(bar_pal.panel)
            .stroke(egui::Stroke::new(1.0_f32, bar_pal.border))
            .inner_margin(egui::Margin::symmetric(1, 4));
        if !left.is_empty() && folded[0] {
            egui::SidePanel::left("track_panel_folded")
                .resizable(false)
                .exact_width(FOLDED_WIDTH)
                .frame(folded_frame)
                .show(ctx, |ui| self.folded_panel(ui, &left, dock::Place::Left));
        } else if !left.is_empty() {
            egui::SidePanel::left(panel_id("left_panel", self.mode))
                .width_range(left_min..=left_max)
                .default_width(left_default)
                .show(ctx, |ui| {
                    self.side_panel(ui, &left, dock::Place::Left, true);
                });
        }
        if !right.is_empty() && folded[1] {
            egui::SidePanel::right("track_panel_right_folded")
                .resizable(false)
                .exact_width(FOLDED_WIDTH)
                .frame(folded_frame)
                .show(ctx, |ui| self.folded_panel(ui, &right, dock::Place::Right));
        } else if !right.is_empty() {
            egui::SidePanel::right(egui::Id::new(("right_panel", self.mode.name())))
                .width_range(right_min..=right_max)
                .default_width(right_default)
                .show(ctx, |ui| {
                    self.side_panel(ui, &right, dock::Place::Right, left.is_empty());
                });
        }
        if self.folded != chosen {
            let folded = self.folded;
            let _ = crate::settings::set(ctx, FOLDED_SETTING, folded);
        }
        // A changed arrangement goes into the settings file.
        if self.dock != self.stored_dock {
            self.stored_dock = self.dock.clone();
            if let Some(path) = &self.settings
                && let Err(error) = crate::settings::save_key(path, "layouts", self.dock.to_json())
            {
                self.fail(format!("settings not saved: {error}"));
            }
        }
        egui::TopBottomPanel::bottom("track_timeline").resizable(false).show(ctx, |ui| self.timeline_panel(ui));
        self.central_view(ctx);
        self.import_window(ctx);
        self.goals_window(ctx);
        self.normal_points_window(ctx);
        self.shapes_window(ctx);
        self.pack_export_window(ctx);
        self.array_dialog_window(ctx);
        self.library_windows(ctx);
        self.help_window(ctx);
        self.prefs_window(ctx);
        self.keep_views();
        self.follow_focus();
        self.mode_input(ctx);
        self.command_bar(ctx);
        self.track_asset_drag(ctx);
    }

    /// Say in the status line that something could not be done.
    pub(super) fn fail(&mut self, why: impl Into<String>) {
        self.status = why.into();
        self.failure = self.status.clone();
    }

    /// Say something of the window's (a file chosen, a track opened). What
    /// the track found while `opening` is not covered by it.
    pub fn say(&mut self, text: &str, opening: bool) {
        if !opening || self.status.is_empty() {
            self.status = text.to_string();
        }
    }

    /// Nothing is selected, and no place on a road is marked.
    fn select_nothing(&mut self) {
        self.on_raced_lap(|tab| tab.doc.select_effect(None));
        self.objects.clear();
        self.studio.picked = None;
        (self.whole_road, self.group) = (None, None);
        self.doc.select_point(None);
        self.doc.select_effect(None);
        (self.timeline.cursor, self.timeline.range, self.cursor_across) = (None, None, None);
        (self.timeline.route_cursor, self.timeline.route_range) = (None, None);
        self.areas.clear();
    }

    /// The 3D view, in what the panels left of the window.
    fn central_view(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(crate::theme::palette(ctx).bg).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| self.view(ui));
    }

    /// Write the saved camera views and the filter when they changed.
    fn keep_views(&mut self) {
        // A camera view saved or replaced goes into the project at once.
        let arranged = self.filter.to_json();
        if self.view3d.bookmarks != self.stored_views || arranged != self.stored_filter {
            self.stored_views = self.view3d.bookmarks;
            self.stored_filter = arranged;
            if let Err(error) = view3d::save_views(self.workspace.root(), &self.stored_views, &self.filter) {
                self.fail(format!("editor.json not saved: {error}"));
            }
        }
    }

    fn strip_open(&self, ctx: &egui::Context) -> bool {
        crate::settings::get(ctx, STRIP_OPEN).unwrap_or(true)
    }

    pub fn set_strip_open(&self, ctx: &egui::Context, open: bool) {
        let _ = crate::settings::set(ctx, STRIP_OPEN, open);
    }

    /// The track is tested where the slot's map camera is the game's own, and
    /// that one does not show it whole. (A disc image brings its own, but for
    /// the slots that have no record of theirs.)
    fn map_is_cut(&self) -> bool {
        let fixed = self.test_target == crate::dolphin::TestTarget::Pc || !gx_formats::minimap::has_own_camera(self.slot.into());
        fixed && !self.cameras.is_empty() && !self.preview.framing.contains(&self.slot)
    }

    /// Everything worth knowing about the track: validation findings plus
    /// the minimap framing, worst first.
    fn notices(&self) -> Vec<LayoutIssue> {
        let mut notices = self.preview.issues.clone();
        if self.map_is_cut() {
            let fits: Vec<String> = self.preview.framing.iter().take(8).map(u8::to_string).collect();
            let advice = if fits.is_empty() {
                "No slot's map is wide enough for it: the map will be cut off.".to_string()
            } else {
                format!("Slots whose map fits it: {}. Pick one under Course, or race it anyway.", fits.join(", "))
            };
            notices.push(LayoutIssue {
                severity: Severity::Warning,
                message: format!("The in-race minimap of slot {} cannot show this whole track in FZGX-Native, where each slot's map camera is fixed. {advice} A disc image is not limited: it gets a map camera made for the track.", self.slot),
            });
        }
        let preview_only = self.doc.layout.preview_only();
        if !preview_only.is_empty() {
            notices.push(LayoutIssue {
                severity: Severity::Info,
                message: format!("Only the editor shows these so far, a built track does not have them: {}.", preview_only.join(", ")),
            });
        }
        if let Some(override_y) = self.doc.layout.studio.rules.min_y_override
            && let Some(lowest) = self.doc.layout.points.iter().map(|p| p.y).reduce(f32::min)
            && lowest < override_y - 850.0
        {
            notices.push(LayoutIssue {
                severity: Severity::Warning,
                message: format!(
                    "Track dips to Y={lowest:.0}, near or below the manual fall-off death plane (Y={:.0}). Let it follow the road in the Studio (F6), Zones & rules.",
                    override_y - 900.0
                ),
            });
        }
        let rank = |s: Severity| match s {
            Severity::Error => 0,
            Severity::Warning => 1,
            Severity::Info => 2,
        };
        notices.sort_by_key(|n| rank(n.severity));
        notices
    }

    /// The status bar along the bottom of the window: the mode (shown here
    /// and nowhere else), red problems that block a build and the status
    /// line; at the right the lap's size, when it was saved, the caution
    /// sign (click: every notice) and Build & Test.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let notices = self.notices();
        let pal = crate::theme::palette(ui.ctx());
        let red = pal.bad;
        let yellow = pal.warn;
        ui.horizontal_centered(|ui| {
            let (name, colour, about) = if self.studio_open { ("STUDIO", studio::COLOUR, studio::ABOUT) } else { (self.mode.name(), self.mode.colour(), self.mode.about()) };
            ui.label(egui::RichText::new(name).strong().color(colour)).on_hover_text(about);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.build_buttons(ui);
                let cautions = notices.iter().filter(|n| n.severity != Severity::Info).count();
                if cautions > 0 {
                    let sign = egui::Button::new(egui::RichText::new(format!("⚠ {cautions}")).color(yellow).strong());
                    if ui.add(sign).on_hover_text("Things to know about this track (click)").clicked() {
                        self.notices_open = !self.notices_open;
                    }
                } else if ui.small_button("✔").on_hover_text("No problems. Click for the lap's length and node count.").clicked() {
                    self.notices_open = !self.notices_open;
                }
                ui.separator();
                let age = |at: Instant| match at.elapsed().as_secs() {
                    s if s < 60 => "just now".to_string(),
                    s if s < 3600 => format!("{} min ago", s / 60),
                    s => format!("{} h ago", s / 3600),
                };
                let saved = match (self.doc.dirty, self.saved_at) {
                    (true, Some(at)) => format!("● unsaved · last saved {}", age(at)),
                    (true, None) => "● unsaved".to_string(),
                    (false, Some(at)) => format!("saved {}", age(at)),
                    (false, None) => "saved".to_string(),
                };
                let saved = if self.doc.dirty { egui::RichText::new(saved).color(yellow) } else { egui::RichText::new(saved).weak() };
                ui.label(saved).on_hover_text(format!("{} (Ctrl+S saves; unsaved edits are autosaved every 20 s)", self.workspace.root().join("layout.json").display()));
                ui.separator();
                let lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance));
                let size = match lap {
                    Some(lap) => format!("lap {lap:.0} · {} points · {} nodes", self.doc.layout.points.len(), self.preview.markers.nodes.len()),
                    None if self.doc.layout.roads.is_empty() => format!("{} points · lap open", self.doc.layout.points.len()),
                    None => format!("{} points · {} roads", self.doc.layout.points.len(), self.doc.layout.roads.len() + 1),
                };
                ui.weak(size).on_hover_text("The lap's length in world units, its control points and the game's checkpoint nodes");
                ui.separator();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    for issue in notices.iter().filter(|n| n.severity == Severity::Error) {
                        ui.add(egui::Label::new(egui::RichText::new(&issue.message).color(red)).truncate())
                            .on_hover_text(&issue.message);
                        ui.separator();
                    }
                    if !self.status.is_empty() {
                        let failed = self.status == self.failure;
                        let text = egui::RichText::new(if failed { format!("⚠ {}", self.status) } else { self.status.clone() });
                        ui.add(egui::Label::new(if failed { text.color(red) } else { text }).truncate())
                            .on_hover_text(&self.status);
                    }
                });
            });
        });
        if !self.notices_open {
            return;
        }
        let mut open = true;
        crate::kit::dialog(ui.ctx(), "Track notices", &mut open)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-10.0, -36.0))
            .default_width(460.0)
            .show(ui.ctx(), |ui| {
                ui.set_max_width(460.0);
                if notices.is_empty() {
                    ui.weak("Nothing to report.");
                }
                for notice in &notices {
                    let (mark, color, kind) = match notice.severity {
                        Severity::Error => ("⛔", red, "Must fix before Build & Test"),
                        Severity::Warning => ("⚠", yellow, "Worth knowing; the track still builds"),
                        Severity::Info => ("ℹ", ui.visuals().weak_text_color(), "For information"),
                    };
                    ui.horizontal_top(|ui| {
                        ui.colored_label(color, mark).on_hover_text(kind);
                        ui.add(egui::Label::new(&notice.message).wrap());
                    });
                    ui.add_space(4.0);
                }
            });
        self.notices_open = open;
    }

    /// Whether module `tab` is on screen now.
    fn tab_shown(&self, tab: SideTab) -> bool {
        match self.dock.of(self.mode).place(tab) {
            dock::Place::Left => self.side == tab,
            dock::Place::Right => self.side_right == tab,
            dock::Place::Hidden => false,
        }
    }

    /// Bring module `tab` to the front of its panel (nothing while hidden).
    fn show_tab(&mut self, tab: SideTab) {
        self.open_side = Some(self.dock.of(self.mode).place(tab));
        match self.dock.of(self.mode).place(tab) {
            dock::Place::Left => self.side = tab,
            dock::Place::Right => self.side_right = tab,
            dock::Place::Hidden => {}
        }
    }

    /// One side panel: the modules that sit on `side` in this mode, as tabs.
    /// A tab's right-click menu moves it across or hides it.
    fn side_panel(&mut self, ui: &mut egui::Ui, tabs: &[SideTab], side: dock::Place, with_header: bool) {
        // (Bounded: the panel is as wide as it was dragged, whatever a module holds.)
        crate::kit::fill(ui, "side_panel", |ui| self.side_panel_contents(ui, tabs, side, with_header));
    }

    fn side_panel_contents(&mut self, ui: &mut egui::Ui, tabs: &[SideTab], side: dock::Place, with_header: bool) {
        if with_header {
            self.panel_header(ui);
        }
        let shown = if side == dock::Place::Left { self.side } else { self.side_right };
        // The tab last shown may have moved away: the first one here then.
        let mut tab = if tabs.contains(&shown) { shown } else { tabs[0] };
        let mut moved: Option<(SideTab, dock::Place)> = None;
        crate::kit::tabs(ui, |ui| {
            let (arrow, at) = if side == dock::Place::Left { ("⏴", 0) } else { ("⏵", 1) };
            if ui.small_button(arrow).on_hover_text("Fold panel").clicked() {
                self.folded[at] = true;
            }
            for &choice in tabs {
                let label = ui.selectable_value(&mut tab, choice, choice.name()).on_hover_text("Right-click to move or hide");
                label.context_menu(|ui| {
                    let across = if side == dock::Place::Left { ("Move to right", dock::Place::Right) } else { ("Move to left", dock::Place::Left) };
                    if ui.button(across.0).clicked() {
                        moved = Some((choice, across.1));
                        ui.close();
                    }
                    if ui.button("Hide").clicked() {
                        moved = Some((choice, dock::Place::Hidden));
                        ui.close();
                    }
                });
            }
        });
        if tab != shown {
            // Chosen by hand: it stays.
            if side == dock::Place::Left { self.side = tab } else { self.side_right = tab }
            self.side_was_auto = false;
        }
        if let Some((tab, place)) = moved {
            self.dock.of_mut(self.mode).put(tab, place);
            self.show_tab(tab);
        }
        ui.separator();
        match tab {
            SideTab::Assets => self.assets_tab(ui),
            SideTab::Textures => self.textures_tab(ui),
            SideTab::Inspect => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.inspect_tab(ui));
            }
            SideTab::Filter => {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.filter_tab(ui));
            }
        }
    }

    /// A folded side panel: a strip with the button that opens it again,
    /// one for each of its tabs, and quick popout toggles for Assets/Textures/Directory.
    fn folded_panel(&mut self, ui: &mut egui::Ui, tabs: &[SideTab], side: dock::Place) {
        let (arrow, at) = if side == dock::Place::Left { ("⏵", 0) } else { ("⏴", 1) };
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
        ui.spacing_mut().button_padding = egui::vec2(2.0, 2.0);
        ui.vertical_centered(|ui| {
            if ui.small_button(arrow).on_hover_text("Open this panel").clicked() {
                (self.folded[at], self.open_side) = (false, Some(side));
            }
            for &tab in tabs {
                let initial: String = tab.name().chars().take(1).collect();
                if ui.small_button(initial).on_hover_text(format!("{}: {}", tab.name(), tab.about())).clicked() {
                    (self.folded[at], self.open_side) = (false, Some(side));
                    if side == dock::Place::Left { self.side = tab } else { self.side_right = tab }
                    self.side_was_auto = false;
                }
            }
            if tabs.contains(&SideTab::Assets) || tabs.contains(&SideTab::Textures) {
                ui.separator();
                for (letter, about, open) in self.library().window_switches() {
                    ui.toggle_value(open, egui::RichText::new(letter).small()).on_hover_text(about);
                }
            }
        });
    }

    /// The View menu's Panels entries: where each module sits in this mode.
    pub fn panels_menu(&mut self, ui: &mut egui::Ui) {
        ui.weak(format!("In {} mode", self.mode.name().to_lowercase()));
        for tab in SideTab::ALL {
            let mut place = self.dock.of(self.mode).place(tab);
            let before = place;
            ui.horizontal(|ui| {
                ui.label(tab.name());
                ui.selectable_value(&mut place, dock::Place::Left, "left");
                ui.selectable_value(&mut place, dock::Place::Right, "right");
                ui.selectable_value(&mut place, dock::Place::Hidden, "hidden");
            });
            if place != before {
                self.dock.of_mut(self.mode).put(tab, place);
                self.show_tab(tab);
            }
        }
        if ui.button("Same arrangement in every mode").on_hover_text("Copy this mode's arrangement to the others").clicked() {
            let layout = self.dock.of(self.mode).clone();
            self.dock.layouts = std::array::from_fn(|_| layout.clone());
        }
    }

    /// The track's name and, after a crash, the offer to restore.
    fn panel_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Track");
            let root = self.workspace.root();
            let name = root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
            ui.add(egui::Label::new(egui::RichText::new(name).weak()).truncate())
                .on_hover_text(root.display().to_string());
        });
        if let Some(recovered) = self.recovery.clone() {
            let pal = crate::theme::palette(ui.ctx());
            egui::Frame::new().fill(pal.widget).stroke(egui::Stroke::new(1.0_f32, pal.warn)).inner_margin(6.0).corner_radius(pal.corners()).show(ui, |ui| {
                ui.label("Unsaved changes from an earlier session were autosaved.");
                ui.horizontal(|ui| {
                    if ui.button("Restore them").on_hover_text("One undo step; Save keeps them").clicked() {
                        self.doc.replace_layout(recovered);
                        self.recovery = None;
                        self.status = "autosaved changes restored (not saved yet)".into();
                    }
                    if ui.button("Discard").clicked() {
                        self.recovery = None;
                        if let Err(error) = self.workspace.clear_autosave() {
                            self.fail(error.to_string());
                        }
                    }
                });
            });
        }
    }

    /// The Inspect tab: the selection with the mode's tools, then its
    /// fields; with nothing selected, the track's own settings.
    fn inspect_tab(&mut self, ui: &mut egui::Ui) {
        use commands::Focus;
        self.first_lap_card(ui);
        self.inspector(ui);
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        if self.stretch_summary_banner(ui).is_some() {
            ui.add_space(4.0);
        }
        // Texture mode: the designer, whatever is selected.
        if self.mode == commands::Mode::Texture {
            self.road_look_panel(ui);
            group(ui, "Road and barrier pictures", false, |ui| self.texture_fields(ui));
            return;
        }
        // Points selected together: what they are and what can be done to them.
        if let Some(count) = self.group.as_ref().map(|g| g.points.len()).filter(|&n| n >= 2) {
            group(ui, &format!("{count} points"), true, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Shapes & turns… (M)").clicked() {
                        self.shapes.open = true;
                    }
                    if ui.button("Select none").clicked() {
                        self.group = None;
                    }
                });
            });
        }
        match self.focus() {
            Focus::Point => {
                match self.doc.road_point() {
                    Some((r, i)) => group(ui, "Point", true, |ui| self.road_point_panel(ui, r, i)),
                    None => group(ui, "Point", true, |ui| self.point_panel(ui)),
                }
                if self.doc.layout.open || !self.doc.layout.roads.is_empty() {
                    group(ui, "Ends and gaps", true, |ui| self.ends_panel(ui));
                }
            }
            Focus::Shape | Focus::Pad => {
                // The selected items' own rows and fields, kind by kind.
                use EffectRef as E;
                let selected = self.doc.selected().to_vec();
                let has = |kind: fn(&EffectRef) -> bool| selected.iter().any(kind);
                if selected.len() > 1 {
                    group(ui, &format!("All {} together", selected.len()), true, |ui| self.shared_fields(ui));
                }
                self.rows = Rows::Selected;
                if has(|id| matches!(id, E::Section(_))) {
                    group(ui, "Tube", true, |ui| self.sections_panel(ui));
                }
                if has(|id| matches!(id, E::Rail(_))) {
                    group(ui, "Rails", true, |ui| self.rails_panel(ui));
                }
                if has(|id| matches!(id, E::Profile(_))) {
                    group(ui, "Road profile", true, |ui| self.profiles_panel(ui));
                }
                if has(|id| id.branch().is_some() || matches!(id, E::Branch(_))) {
                    group(ui, "Branch", true, |ui| self.branches_panel(ui));
                }
                if has(|id| matches!(id, E::Dash(_))) {
                    group(ui, "Boost pad", true, |ui| self.dash_panel(ui));
                }
                if has(|id| matches!(id, E::Recover(_))) {
                    group(ui, "Recover strip", true, |ui| self.recover_panel(ui));
                }
                if has(|id| matches!(id, E::Surface(_))) {
                    group(ui, "Surface", true, |ui| self.surfaces_panel(ui));
                }
                self.rows = Rows::All;
            }
            Focus::WholeRoad(r) => {
                group(ui, "Road", true, |ui| self.road_fields(ui, r));
                group(ui, "Ends and gaps", self.doc.layout.open || !self.doc.layout.roads.is_empty(), |ui| self.ends_panel(ui));
                self.roads_group(ui);
            }
            Focus::Object => {
                group(ui, if self.objects.len() > 1 { "Objects" } else { "Object" }, true, |ui| self.object_fields(ui));
                group(ui, &format!("In this course · {}", object_ids(&self.doc.layout).len()), false, |ui| self.placed_objects(ui));
            }
            Focus::Nothing | Focus::Spot(_) | Focus::Stretch(..) => {
                if self.doc.layout.open || !self.doc.layout.roads.is_empty() {
                    group(ui, "Ends and gaps", self.doc.layout.open, |ui| self.ends_panel(ui));
                    self.roads_group(ui);
                }
                // The whole track's own settings: when nothing on it is picked.
                if self.focus() == Focus::Nothing {
                    group(ui, "Course", true, |ui| self.course_panel(ui));
                }
            }
        }
    }

    /// One form for several selected items: slide them all along the road,
    /// hide or show them, remove them.
    fn shared_fields(&mut self, ui: &mut egui::Ui) {
        let lap = self.lap_length();
        let ids = self.doc.selected().to_vec();
        let spans: Vec<(f32, f32)> = ids.iter().filter_map(|&id| crate::items::clip(&self.doc.layout, id).map(|clip| clip.span())).collect();
        let (from, to) = spans.iter().fold((f32::MAX, f32::MIN), |(lo, hi), span| (lo.min(span.0), hi.max(span.1)));
        fields(ui, "shared_fields", |ui| {
            ui.label("Span").on_hover_text("From the first item's start to the last one's end");
            ui.weak(format!("{from:.0} – {to:.0}"));
            ui.end_row();
            ui.label("Slide all").on_hover_text("Move every selected item along the road together (one undo step per change)");
            let mut first = from;
            if crate::fields::resettable(ui, &mut first, |v| egui::DragValue::new(v).speed(5.0).prefix("starts at ")).changed() && lap > 0.0 {
                self.doc.nudge_selected(first - from, lap);
                self.last_edit = Instant::now();
            }
            ui.end_row();
        });
        let hidden = ids.iter().all(|&id| crate::items::clip(&self.doc.layout, id).is_some_and(|clip| clip.hidden()));
        ui.horizontal(|ui| {
            if ui.button(if hidden { "Show all" } else { "Hide all" }).on_hover_text("Hidden items stay in the track but are left out of the build").clicked() {
                self.doc.set_hidden(&ids, !hidden);
                self.last_edit = Instant::now();
            }
            if ui.button("Duplicate all").clicked() {
                self.doc.duplicate_selected();
                self.last_edit = Instant::now();
            }
            if ui.button("Delete all").clicked() {
                self.doc.remove_selected();
                self.last_edit = Instant::now();
            }
        });
    }

    /// The selected objects' own fields: World vs Road-Relative coordinates,
    /// surface/guardrail snapping, and multi-object pivot/distribution/mirroring.
    fn object_fields(&mut self, ui: &mut egui::Ui) {
        use crate::object_xform::{PivotMode, SnapTarget, TransformSpace};
        let ids = self.objects.clone();
        let Some((asset, position, yaw, scale, hidden)) = ids.first().and_then(|&id| object_asset(&self.doc.layout, id)) else { return };
        let name = if ids.len() > 1 { format!("{} and {} more", asset.label(), ids.len() - 1) } else { asset.label() };
        let of_course: Vec<usize> = ids.iter().filter_map(|id| if let ObjectId::Course(k) = id { Some(*k) } else { None }).collect();
        ui.add(egui::Label::new(egui::RichText::new(&name).weak()).truncate()).on_hover_text(name);
        if self.mesh_failed(&asset) {
            ui.colored_label(
                crate::theme::palette(ui.ctx()).warn,
                "⚠ Model/texture preview failed to decode — check stage textures or replace in Texture mode (F4).",
            );
        } else if let Asset::Retail { model, .. } = &asset
            && let Some(hit) = gx_track::name_rules::inspect_model_name(model, self.doc.layout.atmosphere.venue)
            && hit.venue_mismatch
        {
            ui.colored_label(
                crate::theme::palette(ui.ctx()).warn,
                format!("⚠ Venue hook ({}) belongs to another venue — may stay static here.", hit.rule.detail),
            );
        }
        let samples = self.samples().map(|t| t.1.clone());

        // Transform space toggle: World vs Road-Relative (S/T/H)
        ui.horizontal_wrapped(|ui| {
            ui.label("Space");
            ui.selectable_value(&mut self.object_space, TransformSpace::World, "World")
                .on_hover_text("World X/Y/Z axes");
            ui.selectable_value(&mut self.object_space, TransformSpace::RoadRelative, "Road (S/T/H)")
                .on_hover_text("Road-relative along-track S, lateral T, height H, and relative yaw");
        });

        let (mut at, mut turn, mut size) = (position, yaw, scale);
        let mut done: Option<Result<(), String>> = None;
        fields(ui, "object_fields", |ui| {
            match self.object_space {
                TransformSpace::World => {
                    ui.label("Position").on_hover_text("Of the first selected object; the others move with it");
                    crate::kit::cell(ui, |ui| {
                        let mut moved = false;
                        for (axis, name) in ["x ", "y ", "z "].into_iter().enumerate() {
                            moved |= crate::fields::resettable(ui, &mut at[axis], |v| egui::DragValue::new(v).speed(2.0).prefix(name)).changed();
                        }
                        if moved {
                            let delta = [at[0] - position[0], at[1] - position[1], at[2] - position[2]];
                            done = Some(self.doc.edit_objects(&ids, |p, _, _| *p = [p[0] + delta[0], p[1] + delta[1], p[2] + delta[2]]));
                        }
                    });
                    ui.end_row();
                    ui.label("Turned").on_hover_text("Horizontal yaw about +Y, in degrees");
                    if crate::fields::resettable(ui, &mut turn, |v| egui::DragValue::new(v).speed(1.0).suffix("°")).changed() {
                        done = Some(self.doc.edit_objects(&ids, |_, yaw, _| *yaw = turn));
                    }
                    ui.end_row();
                    let mut pitch = ids.first().map_or(0.0, |&id| crate::objects::object_pitch(&self.doc.layout, id));
                    ui.label("Tilt (Pitch)").on_hover_text("Vertical tilt in degrees (or drag the cyan vertical ring)");
                    if crate::fields::resettable(ui, &mut pitch, |v| egui::DragValue::new(v).speed(1.0).suffix("°")).changed() {
                        let updates: Vec<(ObjectId, f32)> = ids.iter().map(|&id| (id, pitch)).collect();
                        done = Some(self.doc.edit_objects_pitch(&updates));
                    }
                    ui.end_row();
                    let mut roll = ids.first().map_or(0.0, |&id| crate::objects::object_roll(&self.doc.layout, id));
                    ui.label("Roll").on_hover_text("Bank/roll about local +Z, in degrees");
                    if crate::fields::resettable(ui, &mut roll, |v| egui::DragValue::new(v).speed(1.0).suffix("°")).changed() {
                        let updates: Vec<(ObjectId, f32)> = ids.iter().map(|&id| (id, roll)).collect();
                        done = Some(self.doc.edit_objects_roll(&updates));
                    }
                    ui.end_row();
                }
                TransformSpace::RoadRelative => {
                    if let Some(ref road_samples) = samples
                        && let Some(rc) = crate::object_xform::world_to_road(position, yaw, road_samples)
                    {
                        let (mut s, mut t, mut h, mut rel_yaw) = (rc.s, rc.t, rc.h, rc.rel_yaw);
                        ui.label("Along / Across").on_hover_text("Along-track distance S and lateral offset T (+ right)");
                        crate::kit::cell(ui, |ui| {
                            let sc = ui.add(egui::DragValue::new(&mut s).speed(4.0).prefix("S ")).changed();
                            let tc = ui.add(egui::DragValue::new(&mut t).speed(1.0).prefix("T ")).changed();
                            if (sc || tc)
                                && let Some((new_pos, new_yaw)) = crate::object_xform::road_to_world(s, t, h, rel_yaw, road_samples)
                            {
                                let delta = [new_pos[0] - position[0], new_pos[1] - position[1], new_pos[2] - position[2]];
                                let dyaw = new_yaw - yaw;
                                done = Some(self.doc.edit_objects(&ids, |p, y, _| {
                                    *p = [p[0] + delta[0], p[1] + delta[1], p[2] + delta[2]];
                                    *y += dyaw;
                                }));
                            }
                        });
                        ui.end_row();
                        ui.label("Height / Yaw").on_hover_text("Height H above road surface and yaw relative to road heading");
                        crate::kit::cell(ui, |ui| {
                            let hc = ui.add(egui::DragValue::new(&mut h).speed(1.0).prefix("H ")).changed();
                            let yc = ui.add(egui::DragValue::new(&mut rel_yaw).speed(1.0).suffix("°")).changed();
                            if (hc || yc)
                                && let Some((new_pos, new_yaw)) = crate::object_xform::road_to_world(s, t, h, rel_yaw, road_samples)
                            {
                                let delta = [new_pos[0] - position[0], new_pos[1] - position[1], new_pos[2] - position[2]];
                                let dyaw = new_yaw - yaw;
                                done = Some(self.doc.edit_objects(&ids, |p, y, _| {
                                    *p = [p[0] + delta[0], p[1] + delta[1], p[2] + delta[2]];
                                    *y += dyaw;
                                }));
                            }
                        });
                        ui.end_row();
                    } else {
                        ui.label("Road");
                        ui.weak("Build/valid road needed for S/T/H");
                        ui.end_row();
                    }
                }
            }
            ui.label("Nudge").on_hover_text("Turn it a little, as you see it now: 1° a click, 15° with Shift");
            crate::kit::cell(ui, |ui| {
                for (words, id, what) in [
                    ("↺", "object.turn_left", "Turn left ( [ )"),
                    ("↻", "object.turn_right", "Turn right ( ] )"),
                    ("↑", "object.tip_away", "Tip away from you (Alt+↑)"),
                    ("↓", "object.tip_toward", "Tip toward you (Alt+↓)"),
                    ("←", "object.lean_left", "Lean left (Alt+←)"),
                    ("→", "object.lean_right", "Lean right (Alt+→)"),
                ] {
                    if ui.button(words).on_hover_text(format!("{what}: 1°, with Shift 15°")).clicked() {
                        let degrees = if ui.input(|i| i.modifiers.shift) { 15.0 } else { 1.0 };
                        done = Some(self.turn_nudge(id, degrees));
                    }
                }
            });
            ui.end_row();
            ui.label("Size").on_hover_text("1 is the model's own size");
            if crate::fields::resettable(ui, &mut size, |v| egui::DragValue::new(v).speed(0.01).range(0.01..=1000.0).prefix("×")).changed() {
                done = Some(self.doc.edit_objects(&ids, |_, _, scale| *scale = size));
            }
            ui.end_row();
            let mut sxyz = ids.first().map_or([size; 3], |&id| crate::objects::object_scale_xyz(&self.doc.layout, id));
            ui.label("Scale XYZ").on_hover_text("Non-uniform per-axis scale (X, Y, Z) for stretched barriers or arches");
            crate::kit::cell(ui, |ui| {
                let mut changed = false;
                for (axis, prefix) in ["x ", "y ", "z "].into_iter().enumerate() {
                    changed |= ui.add(egui::DragValue::new(&mut sxyz[axis]).speed(0.02).range(0.01..=1000.0).prefix(prefix)).changed();
                }
                if changed {
                    let updates: Vec<(ObjectId, Option<[f32; 3]>)> = ids.iter().map(|&id| (id, Some(sxyz))).collect();
                    done = Some(self.doc.edit_objects_scale_xyz(&updates));
                }
            });
            ui.end_row();
        });

        // Surface & Guardrail Snapping
        if let Some(ref road_samples) = samples {
            ui.horizontal_wrapped(|ui| {
                ui.label("Snap:").on_hover_text("Hold S while dragging in 3D, or snap directly here");
                for (label, target) in [
                    ("Road", SnapTarget::RoadSurface),
                    ("L-Rail", SnapTarget::LeftGuardrail),
                    ("R-Rail", SnapTarget::RightGuardrail),
                    ("Center", SnapTarget::Centerline),
                ] {
                    if ui.small_button(label).clicked() {
                        let snaps: Vec<(ObjectId, [f32; 3], f32)> = ids
                            .iter()
                            .filter_map(|&id| {
                                let (_, pos, _, _, _) = object_asset(&self.doc.layout, id)?;
                                let (npos, nyaw) = crate::object_xform::snap_to_surface(pos, road_samples, target)?;
                                Some((id, npos, nyaw))
                            })
                            .collect();
                        done = Some(self.doc.edit_objects_by_id(&snaps, |p, y, _, np, ny| {
                            *p = np;
                            *y = ny;
                        }));
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("⇄ Mirror Across Road").on_hover_text("Mirror selected object(s) across the nearest road centerline").clicked() {
                    let mirrored: Vec<(ObjectId, [f32; 3], f32)> = ids
                        .iter()
                        .filter_map(|&id| {
                            let (_, pos, y, _, _) = object_asset(&self.doc.layout, id)?;
                            let (npos, nyaw) = crate::object_xform::mirror_across_road(pos, y, road_samples)?;
                            Some((id, npos, nyaw))
                        })
                        .collect();
                    done = Some(self.doc.edit_objects_by_id(&mirrored, |p, y, _, np, ny| {
                        *p = np;
                        *y = ny;
                    }));
                }
            });
        }

        // Multi-object pivot & distribution
        if ids.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label("Pivot:");
                ui.selectable_value(&mut self.object_pivot, PivotMode::SharedCenter, "Shared")
                    .on_hover_text("Rotate/scale around the group's shared center");
                ui.selectable_value(&mut self.object_pivot, PivotMode::Individual, "Individual")
                    .on_hover_text("Rotate/scale each object around its own origin");
            });
            if ids.len() >= 3
                && ui.small_button("Distribute Evenly").on_hover_text("Space selected objects evenly between the first and last").clicked()
            {
                let positions: Vec<[f32; 3]> = ids
                    .iter()
                    .filter_map(|&id| object_asset(&self.doc.layout, id).map(|o| o.1))
                    .collect();
                let distributed = crate::object_xform::distribute_evenly(&positions);
                let updates: Vec<(ObjectId, [f32; 3], f32)> = ids
                    .iter()
                    .copied()
                    .zip(distributed)
                    .map(|(id, p)| (id, p, 0.0))
                    .collect();
                done = Some(self.doc.edit_objects_by_id(&updates, |p, _, _, np, _| *p = np));
            }
        }

        if of_course.iter().any(|&k| self.doc.layout.course_object_changed(k))
            && ui.button("Put back").on_hover_text("As the course has it: its place, turn and size, and shown").clicked()
        {
            done = Some(self.doc.put_back_objects(&ids));
        }
        if ids.iter().any(|id| matches!(id, ObjectId::Retail(_) | ObjectId::Course(_))) {
            let mut out = hidden;
            if ui.check(&mut out, "Left out of builds").on_hover_text("A hidden model stays in the track but is not in the race").changed() {
                done = Some(self.doc.set_objects_hidden(&ids, out));
            }
        }
        if let Some(done) = done {
            self.edited(done);
        }
    }

    /// A free road's own fields: its size, width and whether it is built.
    fn road_fields(&mut self, ui: &mut egui::Ui, r: usize) {
        let Some(road) = self.doc.layout.roads.get(r).cloned() else { return };
        let length = self.preview.plain.iter().find(|plain| plain.road == RoadId::Free(r)).map(|plain| plain.path.length);
        let mut done: Option<Result<(), String>> = None;
        fields(ui, "road_fields", |ui| {
            ui.label("Size");
            ui.weak(match length {
                Some(length) => format!("{length:.0} long · {} nodes{}", road.points.len(), if road.closed { " · a loop" } else { "" }),
                None => format!("{} nodes", road.points.len()),
            });
            ui.end_row();
            ui.label("Width").on_hover_text("This road's own width; off: the track's width");
            ui.horizontal(|ui| {
                let mut own = road.width.is_some();
                let mut width = road.width.unwrap_or(self.doc.layout.width);
                let toggled = ui.check(&mut own, "").changed();
                let changed = ui.add_enabled(own, egui::DragValue::new(&mut width).speed(1.0).range(20.0..=1000.0).suffix(" u")).changed();
                if toggled || changed {
                    done = Some(self.doc.set_road_width(r, own.then_some(width)));
                }
            });
            ui.end_row();
        });
        let mut hidden = road.hidden;
        if ui.check(&mut hidden, "Left out of builds").on_hover_text("A hidden road stays in the track but is not raced").changed() {
            done = Some(self.doc.set_road_hidden(r, hidden));
        }
        let mut ground = road.ground;
        if ui.check(&mut ground, "Solid ground").on_hover_text(field_help("ground")).changed() {
            done = Some(self.doc.set_road_ground(r, ground));
        }
        if road.ground {
            let mut moves = road.motion.is_some();
            let mut motion = road.motion.unwrap_or_default();
            let mut changed = ui.check(&mut moves, "It moves").on_hover_text(field_help("motion")).changed();
            if moves {
                changed |= studio::motion_fields(ui, &mut motion);
            }
            if changed {
                done = Some(self.doc.set_road_motion(r, moves.then_some(motion)));
            }
        }
        if let Some(done) = done {
            self.edited(done);
        }
    }

    /// Build & Test with its runner choice, the Export button, and Stop
    /// (laid out from the right end of the status bar).
    fn build_buttons(&mut self, ui: &mut egui::Ui) {
        let busy = self.build_rx.is_some();
        let label = if busy {
            "⏳ Building…".to_string()
        } else {
            format!("▶ Build & Test ({})", self.test_target.short_label())
        };
        let build = egui::Button::new(egui::RichText::new(label).strong()).fill(crate::theme::palette(ui.ctx()).go);
        // Why it cannot build (the first red problem), else what it does.
        let problem = self.preview.issues.iter().find(|i| i.severity == Severity::Error).map(|i| i.message.clone());
        let default_hint = match self.test_target {
            crate::dolphin::TestTarget::Pc => "Save, build the track and race it in FZGX-Native (F5)".to_string(),
            crate::dolphin::TestTarget::Dolphin => "Save, build the GameCube ISO and race it in Dolphin (F5)".to_string(),
        };
        let hint = problem.unwrap_or(default_hint);
        if ui.add_enabled(!self.has_errors() && !busy, build).on_hover_text(hint.clone()).on_disabled_hover_text(hint).clicked() {
            self.build_and_test();
        }
        if ui.button("📦 Export…").on_hover_text("The finished track to share or to play: a course pack, a folder for FZGX-Native, or a disc image (Ctrl+Shift+B)").clicked() {
            self.open_pack_export();
        }
        ui.menu_button("🎮", |ui| self.controls_menu(ui)).response.on_hover_text(format!(
            "Test runner ({}) and controller / launch settings",
            self.test_target.label()
        ));
        if self.session.is_some() && ui.button("■ Stop").on_hover_text(format!("Stop {}", self.test_target.short_label())).clicked() {
            self.unpatch();
            let stopped = self.test_target.short_label();
            if let Some(mut session) = self.session.take() {
                // Stopping waits for the processes to exit; keep the UI live.
                std::thread::spawn(move || session.stop());
            }
            self.status = format!("{stopped} stopped");
        }
    }

    /// How many test builds are in `builds/` and their size.
    fn builds_on_disk(&self) -> (usize, u64) {
        std::fs::read_dir(self.workspace.root().join("builds"))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "iso"))
            .fold((0, 0), |(count, bytes), entry| (count + 1, bytes + entry.metadata().map(|m| m.len()).unwrap_or(0)))
    }

    /// The controller choice is remembered between runs: read it once.
    fn load_controls(&mut self, ctx: &egui::Context) {
        self.paths = crate::paths::Paths::load(ctx);
        if !self.controls_loaded {
            self.controls_loaded = true;
            if let Some(setting) = crate::settings::get::<String>(ctx, TARGET_SETTING) {
                self.test_target = crate::dolphin::TestTarget::from_setting(&setting);
            }
            if let Some(setting) = crate::settings::get::<String>(ctx, CONTROLS_SETTING) {
                self.controls = crate::dolphin::Controls::from_setting(&setting);
            }
            if let Some(setting) = crate::settings::get::<String>(ctx, ENTRY_SETTING) {
                self.test_entry = crate::direct::TestEntry::from_setting(&setting);
            }
            if let Some(keep) = crate::settings::get::<usize>(ctx, KEEP_SETTING) {
                self.keep_builds = keep.clamp(1, 50);
            }
            if let Some(folded) = crate::settings::get::<[bool; 2]>(ctx, FOLDED_SETTING) {
                self.folded = folded;
            }
            if let Some(rivals) = crate::settings::get::<u8>(ctx, RIVALS_SETTING) {
                self.rivals = rivals.clamp(1, 29);
            }
            self.muted = crate::settings::get(ctx, crate::dolphin::MUTED_SETTING).unwrap_or(false);
        }
    }

    /// Which runner and controller Build & Test uses (the menu beside Build & Test).
    fn controls_menu(&mut self, ui: &mut egui::Ui) {
        use crate::dolphin::{Controls, KEYBOARD_KEYS, TestTarget};
        ui.weak("Run Build & Test in");
        let target_before = self.test_target;
        for choice in TestTarget::ALL {
            let hint = match choice {
                TestTarget::Pc => "The native PC game: ready in about a second, and with more memory for textures than the console",
                TestTarget::Dolphin => "A whole GameCube disc image (1.4 GB) with your track in its slot, started in the Dolphin emulator",
            };
            ui.pick_value(&mut self.test_target, choice, choice.label()).on_hover_text(hint);
        }
        if self.test_target != target_before {
            let setting = self.test_target.to_setting().to_string();
            let _ = crate::settings::set(ui.ctx(), TARGET_SETTING, setting);
        }
        if ui.button("Paths…").on_hover_text("Where the game and Dolphin are").clicked() {
            self.wants_paths = true;
        }
        if self.test_target == TestTarget::Pc {
            ui.weak("Keyboard: Arrows steer · Z accel · X brake · C boost · A/D slide · Enter start");
        }
        ui.separator();
        // How the test opens (Dolphin direct-entry patch): Time Attack unless chosen otherwise.
        ui.weak("Build & Test opens the course in");
        let entry = self.test_entry;
        for choice in crate::direct::TestEntry::ALL {
            ui.pick_value(&mut self.test_entry, choice, choice.label()).on_hover_text(choice.about());
        }
        if self.test_entry != entry {
            let setting = self.test_entry.to_setting().to_string();
            let _ = crate::settings::set(ui.ctx(), ENTRY_SETTING, setting);
        }
        if self.test_entry == crate::direct::TestEntry::Race {
            let before = self.rivals;
            ui.horizontal(|ui| {
                ui.label("Rivals");
                crate::fields::resettable(ui, &mut self.rivals, |v| egui::DragValue::new(v).range(1..=29)).on_hover_text("Computer machines on the grid with you (29 = the full 30). The game's practice race has no last lap: it goes on until you stop it");
            });
            if self.rivals != before {
                let rivals = self.rivals;
                let _ = crate::settings::set(ui.ctx(), RIVALS_SETTING, rivals);
            }
        }
        if ui.check(&mut self.muted, "Muted").on_hover_text("Start the game without sound, from the next Build & Test. The game's own volume settings stay as they are").changed() {
            let _ = crate::settings::set(ui.ctx(), crate::dolphin::MUTED_SETTING, self.muted);
        }
        ui.separator();
        let before = self.controls.clone();
        ui.weak("Test controls (from the next Build & Test)");
        let keys: String = KEYBOARD_KEYS.iter().map(|(key, pad)| format!("{key}: {pad}\n")).collect();
        ui.pick_value(&mut self.controls, Controls::Keyboard, "Keyboard")
            .on_hover_text(format!("Dolphin settings of their own with controller 1 on the keyboard; made once, then yours to remap in Dolphin\n\n{}", keys.trim_end()));
        ui.pick_value(&mut self.controls, Controls::Adapter, "As set up in Dolphin").on_hover_text("The Dolphin user folder of File → Paths…, with the controller set up there");
        if ui.pick(matches!(self.controls, Controls::Custom(_)), "Custom profile…").clicked() && !matches!(self.controls, Controls::Custom(_)) {
            self.controls = Controls::Custom(PathBuf::new());
        }
        if let Controls::Custom(path) = &mut self.controls {
            let mut text = path.display().to_string();
            ui.label("Dolphin user folder");
            if ui.add(egui::TextEdit::singleline(&mut text).hint_text("/path/to/profile (has Config/)").desired_width(260.0)).changed() {
                *path = PathBuf::from(text.trim());
            }
        }
        if self.controls != before {
            let setting = self.controls.to_setting();
            let _ = crate::settings::set(ui.ctx(), CONTROLS_SETTING, setting);
        }
        ui.separator();
        // Every build is a whole ISO: only the newest few are kept.
        let (count, bytes) = self.builds_on_disk();
        ui.weak(format!("Test builds on disk: {count} · {:.1} GB", bytes as f64 / 1e9)).on_hover_text(self.workspace.root().join("builds").display().to_string());
        ui.horizontal(|ui| {
            ui.label("Keep the newest");
            let mut keep = self.keep_builds;
            if crate::fields::resettable(ui, &mut keep, |v| egui::DragValue::new(v).range(1..=50)).on_hover_text("Older builds, with their logs and traces, are removed after each Build & Test").changed() {
                self.keep_builds = keep;
                let _ = crate::settings::set(ui.ctx(), KEEP_SETTING, keep);
            }
            if ui.add_enabled(count > self.keep_builds, egui::Button::new("Clean now")).on_hover_text("Remove the older builds now").clicked() {
                self.status = match self.workspace.prune_builds(self.keep_builds) {
                    Ok((removed, freed)) => format!("{removed} old build(s) removed · {:.1} GB freed", freed as f64 / 1e9),
                    Err(error) => format!("cleaning builds: {error}"),
                };
            }
        });
    }

    fn course_panel(&mut self, ui: &mut egui::Ui) {
        fields(ui, "course_fields", |ui| {
            ui.label("Slot").on_hover_text("The retail course this track replaces");
            let mut slot = self.slot;
            egui::ComboBox::from_id_salt("slot").selected_text(slot_label(slot)).width(ui.available_width().clamp(80.0, 260.0)).truncate().show_ui(ui, |ui| {
                for &id in gx_track::RETAIL_COURSE_SLOTS {
                    let mut text = slot_label(id);
                    if self.preview.framing.contains(&id) {
                        text.push_str("  ✔ minimap");
                    }
                    if let Some(cap) = CourseSlot::new(u16::from(id)).ok().and_then(max_generated_nodes) {
                        text.push_str(&format!("  cap {cap}"));
                    }
                    ui.selectable_value(&mut slot, id, text);
                }
            });
            if slot != self.slot {
                self.slot = slot;
                self.requested = u64::MAX;
            }
            if self.map_is_cut()
                && let Some((_, cam)) = self.cameras.iter().find(|(s, _)| *s == self.slot).copied()
                && ui
                    .small_button("Fit to minimap")
                    .on_hover_text("Center and scale the track so this slot's fixed HUD minimap frames 100% of it")
                    .clicked()
                {
                    let res = self.doc.fit_to_minimap_camera(&cam);
                    self.edited(res);
                }
            ui.end_row();
            if self.doc.layout.is_course_road() {
                let course = self.doc.layout.course.as_ref().map_or(0, |c| c.stage);
                ui.label("Made from");
                ui.label(crate::new_track::title(course)).on_hover_text("The road and everything round it are the game's own until you change them. Select a point to move, bank or widen the road there.");
                ui.end_row();
                if self.course.reading() {
                    ui.label("");
                    ui.weak("Reading its models…");
                    ui.end_row();
                } else if let Some(problem) = &self.course.problem {
                    ui.label("");
                    ui.add(egui::Label::new(format!("⚠ {problem}")).wrap());
                    ui.end_row();
                }
                ui.label("Road");
                if ui.button("Normal points…").on_hover_text("Make it a road that anything can be added to: pads, branches, shapes, textures. The course's own road stays wherever you change nothing.").clicked() {
                    let _ = self.offer_normal_points(None);
                }
                ui.end_row();
                return;
            }
            if self.doc.layout.course.as_ref().is_some_and(|c| c.converted.is_some()) {
                ui.label("Original road");
                ui.label(format!("{} of the lap", percent(self.preview.own.share))).on_hover_text("The game's own road stays wherever you have not changed it. Only the stretch round a change is new road, joined to it at both ends. Undo a change, or put things back as they were, and the original is there again.");
                ui.end_row();
            }
            ui.label("Road width");
            let mut width = self.doc.layout.width;
            if crate::fields::resettable(ui, &mut width, |v| egui::DragValue::new(v).speed(1.0).suffix(" u")).changed() {
                let result = self.doc.set_width(width);
                self.edited(result);
            }
            ui.end_row();
            ui.label("Node spacing").on_hover_text("Distance between the game's checkpoint nodes");
            let mut spacing = self.doc.layout.node_spacing;
            if crate::fields::resettable(ui, &mut spacing, |v| egui::DragValue::new(v).speed(1.0).suffix(" u")).changed() {
                let result = self.doc.set_node_spacing(spacing);
                self.edited(result);
            }
            ui.end_row();
            ui.label("Curve").on_hover_text("How the road passes through the points: Cubic is smoother, Catmull(-Rom) follows older builds");
            let mut spline = self.doc.layout.spline;
            crate::kit::cell(ui, |ui| {
                ui.selectable_value(&mut spline, SplineKind::Cubic, "Cubic");
                ui.add_enabled_ui(!self.doc.layout.fine, |ui| {
                    ui.selectable_value(&mut spline, SplineKind::CatmullRom, "Catmull").on_disabled_hover_text("This road follows an in-game course's: its points are fitted for the cubic curve");
                });
            });
            if spline != self.doc.layout.spline {
                let result = self.doc.set_spline(spline);
                self.edited(result);
            }
            ui.end_row();
        });
        ui.add_space(6.0);
        self.sky_summary(ui);
    }

    /// A pad or strip does not go onto an in-game course's own road: offer
    /// one that takes it.
    fn say_if_refused(&mut self) {
        if self.doc.layout.is_course_road() {
            let _ = self.offer_normal_points(None);
        }
    }

    fn point_panel(&mut self, ui: &mut egui::Ui) {
        let Some(index) = self.doc.selection() else {
            ui.weak("Select a point.");
            return;
        };
        let p = self.doc.layout.points[index];
        let start = self.doc.layout.start;
        if index == start {
            ui.weak("The start line: it stays at x = z = 0.");
        }
        let (mut x, mut y, mut z, mut bank) = (p.x, p.y, p.z, p.bank);
        let mut changed = false;
        // (A course's start line stays altogether, and its road may have
        // rolled over more often than a drawn one can.)
        let width = self.doc.layout.course.as_ref().and_then(|c| c.road.as_ref()).and_then(|road| road.widths.get(index).copied());
        if width.is_some() && index == start {
            ui.disable();
        }
        fields(ui, "point_fields", |ui| {
            ui.label("Position");
            ui.horizontal(|ui| {
                if index == start {
                    ui.add_enabled(false, egui::DragValue::new(&mut 0.0_f32).prefix("x "));
                    ui.add_enabled(false, egui::DragValue::new(&mut 0.0_f32).prefix("z "));
                    return;
                }
                ui.scope(|ui| {
                    changed |= crate::fields::resettable(ui, &mut x, |v| egui::DragValue::new(v).prefix("x ")).changed();
                    changed |= crate::fields::resettable(ui, &mut z, |v| egui::DragValue::new(v).prefix("z ")).changed();
                });
            });
            ui.end_row();
            ui.label("Height");
            changed |= crate::fields::resettable(ui, &mut y, |v| egui::DragValue::new(v).prefix("y ")).changed();
            ui.end_row();
            ui.label("Bank").on_hover_text("Roll of the road here: + tips the right edge down; ±180° is upside down");
            let max = gx_track::layout::MAX_BANK.max(p.bank.abs());
            if crate::fields::resettable(ui, &mut bank, |v| egui::DragValue::new(v).suffix("°").range(-max..=max)).changed() {
                let result = self.doc.set_bank(index, bank);
                self.edited(result);
            }
            ui.end_row();
            if let Some(mut width) = width {
                ui.label("Width").on_hover_text("How wide the road is here");
                if crate::fields::resettable(ui, &mut width, |v| egui::DragValue::new(v).suffix(" u").range(0.1..=1000.0)).changed() {
                    let result = self.doc.set_course_width(index, width);
                    self.edited(result);
                }
                ui.end_row();
            } else {
                ui.label("Width").on_hover_text("How wide the road is here. The road goes evenly from one point's width to the next");
                ui.horizontal(|ui| {
                    let mut width = p.width.unwrap_or(self.doc.layout.width);
                    if crate::fields::resettable(ui, &mut width, |v| egui::DragValue::new(v).suffix(" u").range(10.0..=1000.0)).changed() {
                        let result = self.doc.set_point_width(index, Some(width));
                        self.edited(result);
                    }
                    if p.width.is_some() && ui.small_button("as the road").on_hover_text(format!("Back to the whole road's {:.0} u", self.doc.layout.width)).clicked() {
                        let result = self.doc.set_point_width(index, None);
                        self.edited(result);
                    }
                });
                ui.end_row();
            }
        });
        if changed {
            let result = self.doc.set_point(index, [x, y, z]);
            self.edited(result);
        }
        ui.horizontal(|ui| {
            for (label, value) in [("level", 0.0), ("90°", 90.0), ("upside down", 180.0)] {
                if ui.small_button(label).on_hover_text(format!("Bank {value}°")).clicked() {
                    let result = self.doc.set_bank(index, value);
                    self.edited(result);
                }
            }
        });
    }

    fn history_panel(&mut self, ui: &mut egui::Ui) {
        let history = self.doc.history();
        egui::ScrollArea::vertical().id_salt("history_scroll").max_height(180.0).show(ui, |ui| {
            let mut jump = None;
            // Newest first; clicking a step undoes everything after it.
            for (i, step) in history.iter().enumerate().rev() {
                let current = i + 1 == history.len();
                if ui.selectable_label(current, format!("{}. {step}", i + 1)).on_hover_text("Go back to just after this step (Redo returns)").clicked() {
                    jump = Some(Some(i));
                }
            }
            if ui.selectable_label(history.is_empty(), "0. opened").clicked() {
                jump = Some(None);
            }
            if let Some(entry) = jump {
                self.doc.undo_to(entry);
            }
        });
    }

    /// Pipe and cylinder sections, entered and left through half-pipe
    /// transitions (rungs 4d and 4e). The issue strip reports sections that
    /// overlap, leave no road at the line, or have a stage without a node.
    fn sections_panel(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for k in 0..self.doc.layout.sections.len() {
            let mut section = self.doc.layout.sections[k].clone();
            let id = EffectRef::Section(k);
            let current = section.shape.name();
            let summary = format!("{current}  {:.0} – {:.0}", section.from, section.to);
            if !self.item_row(ui, id, &summary, section.hidden, &mut remove) {
                continue;
            }
            let mut radius = section.shape.radius().unwrap_or(60.0);
            let mut shape = section.shape;
            let mut changed = false;
            fields(ui, ("section_fields", k), |ui| {
                ui.label("Kind").on_hover_text(field_help("kind"));
                egui::ComboBox::from_id_salt(("section_kind", k)).selected_text(current).show_ui(ui, |ui| {
                    for option in Shape::choices(radius) {
                        if ui.selectable_label(option.name() == current, option.name()).clicked() && option.name() != current {
                            shape = option;
                        }
                    }
                });
                ui.end_row();
                changed |= span_fields(ui, &mut section.from, &mut section.to);
                if section.sizes.is_empty() {
                    ui.label("Radius").on_hover_text(field_help("radius"));
                    if crate::fields::resettable(ui, &mut radius, |v| egui::DragValue::new(v).speed(1.0).range(10.0..=gx_track::generate::MAX_RADIUS).suffix(" u")).changed() {
                        shape = shape.sized(radius);
                    }
                    ui.end_row();
                }
                changed |= size_fields(ui, &mut section);
                ui.label("Ramps").on_hover_text(field_help("ramp"));
                changed |= crate::fields::resettable(ui, &mut section.transition, |v| egui::DragValue::new(v).speed(5.0).range(0.0..=1000.0).suffix(" u")).changed();
                ui.end_row();
            });
            if shape != section.shape {
                section = section.reshaped(shape);
                changed = true;
            }
            if changed {
                let result = self.doc.set_section(k, section);
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
        }
        if let Some(k) = remove {
            self.doc.remove_section(k);
            self.doc.clamp_selection();
        }
        if ui.button("+ Pipe section").clicked() {
            let result = self.doc.add_section().map(|_| ());
            self.edited(result);
        }
    }

    /// Road stretches with one or no rails (raced 2026-09-24). The first
    /// and last nodes keep both rails; the timeline flags stretches on tubes,
    /// overlapping or crossing the line.
    fn rails_panel(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for k in 0..self.doc.layout.rails.len() {
            let mut stretch = self.doc.layout.rails[k];
            let id = EffectRef::Rail(k);
            let summary = format!("{}  {:.0} – {:.0}", timeline::rails_label(stretch.rails), stretch.from, stretch.to);
            if !self.item_row(ui, id, &summary, stretch.hidden, &mut remove) {
                continue;
            }
            let before = stretch.rails;
            let mut changed = false;
            fields(ui, ("rail_fields", k), |ui| {
                ui.label("Keeps").on_hover_text(field_help("rails"));
                egui::ComboBox::from_id_salt(("rails_kind", k)).selected_text(timeline::rails_label(stretch.rails)).show_ui(ui, |ui| {
                    for (rails, _) in RAIL_KINDS {
                        ui.selectable_value(&mut stretch.rails, rails, timeline::rails_label(rails));
                    }
                });
                ui.end_row();
                changed |= span_fields(ui, &mut stretch.from, &mut stretch.to);
            });
            if changed || stretch.rails != before {
                let result = self.doc.set_rail(k, stretch);
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
        }
        if let Some(k) = remove {
            self.doc.remove_rail(k);
        }
        ui.horizontal_wrapped(|ui| {
            for (rails, name) in RAIL_KINDS {
                if ui.button(format!("+ {name}")).clicked() {
                    let at = self.doc.layout.rails.last().map_or(600.0, |r| r.to + 300.0);
                    let result = self.doc.add_rail_at(at, rails).map(|_| ());
                    self.edited(result);
                }
            }
        });
    }

    /// Raised cross-sections (raced 2026-09-24): banks, bowls, ridges and
    /// valleys, eased in and out over `blend` at each end.
    fn profiles_panel(&mut self, ui: &mut egui::Ui) {
        use gx_track::generate::{MAX_PROFILE_HEIGHT, ProfileKind};
        let mut remove = None;
        for k in 0..self.doc.layout.profiles.len() {
            let mut profile = self.doc.layout.profiles[k];
            let id = EffectRef::Profile(k);
            let summary = format!("{} {:.0}  {:.0} – {:.0}", profile.kind.name(), profile.height, profile.from, profile.to);
            if !self.item_row(ui, id, &summary, profile.hidden, &mut remove) {
                continue;
            }
            let before = profile;
            fields(ui, ("profile_fields", k), |ui| {
                ui.label("Shape").on_hover_text(field_help("profile"));
                egui::ComboBox::from_id_salt(("profile_kind", k)).selected_text(profile.kind.name()).show_ui(ui, |ui| {
                    for (kind, name) in ProfileKind::ALL {
                        ui.selectable_value(&mut profile.kind, kind, name);
                    }
                });
                ui.end_row();
                span_fields(ui, &mut profile.from, &mut profile.to);
                ui.label("Height").on_hover_text(field_help("height"));
                ui.add(egui::Slider::new(&mut profile.height, -60.0..=60.0).clamping(egui::SliderClamping::Never).custom_parser(|text| text.trim().trim_end_matches('u').trim().parse::<f64>().ok().map(|v| v.clamp(-f64::from(MAX_PROFILE_HEIGHT), f64::from(MAX_PROFILE_HEIGHT)))).suffix(" u"));
                ui.end_row();
                ui.label("Blend").on_hover_text(field_help("blend"));
                crate::fields::resettable(ui, &mut profile.blend, |v| egui::DragValue::new(v).speed(5.0).range(0.0..=1000.0).suffix(" u"));
                ui.end_row();
            });
            if profile != before {
                let result = self.doc.set_profile(k, profile);
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
        }
        if let Some(k) = remove {
            self.doc.remove_items(&[EffectRef::Profile(k)]);
        }
        ui.horizontal_wrapped(|ui| {
            for (kind, name) in ProfileKind::ALL {
                if ui.button(format!("+ {name}")).clicked() {
                    let from = self.doc.layout.profiles.iter().map(|p| p.to).fold(500.0, f32::max) + 200.0;
                    let result = self.doc.add_clip(crate::items::Clip::Profile(timeline_ui::profile_clip(kind, from, from + 600.0))).map(|_| ());
                    self.edited(result);
                }
            }
        });
    }

    /// Second routes: lap span, width, hide, and route B's points (world
    /// position and bank; also draggable in 3D).
    fn branches_panel(&mut self, ui: &mut egui::Ui) {
        let lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).unwrap_or(0.0);
        let problems: Vec<Option<String>> = if lap > 0.0 {
            let t = timeline::build_with(&self.doc.layout, lap, &self.route_lengths());
            (0..self.doc.layout.branches.len())
                .map(|k| t.paths.iter().flat_map(|p| &p.lanes).flat_map(|l| &l.items).find(|i| i.id == EffectRef::Branch(k)).and_then(|i| i.error.clone()))
                .collect()
        } else {
            Vec::new()
        };
        let mut remove = None;
        let ground = self.doc.layout.ground_branches();
        for k in 0..self.doc.layout.branches.len() {
            let mut branch = self.doc.layout.branches[k].clone();
            let id = EffectRef::Branch(k);
            let summary = format!("B{}  {:.0} – {:.0}  ·  {} pts", k + 1, branch.from, branch.to, branch.points.len());
            // A selected route B pad opens its branch too.
            let pad_selected = self.doc.selected().iter().any(|e| e.branch() == Some(k));
            // A stretch marked on this branch's road (the Outliner's
            // list): the branch opens on what lies there, nothing else.
            let stretch = self.listed_route_stretch(k);
            if !self.item_row(ui, id, &summary, branch.hidden, &mut remove) && !pad_selected && stretch.is_none() {
                continue;
            }
            if matches!(&self.rows, Rows::Only(ids) if !ids.contains(&id)) {
                continue;
            }
            if let Some(Some(problem)) = problems.get(k) {
                ui.colored_label(crate::theme::palette(ui.ctx()).bad, format!("⚠ {problem}"));
            }
            let before = branch.clone();
            if stretch.is_some() {
                self.route_pads_panel(ui, k, &mut branch);
                if branch != before {
                    let result = self.doc.set_branch(k, branch.clone());
                    self.edited(result);
                }
                continue;
            }
            if ground.contains(&k) {
                ui.add(egui::Label::new(egui::RichText::new(if branch.ground {
                    "Solid ground: driven like the others, without rails; the game does not follow it."
                } else {
                    "Solid ground without rails: the game follows three roads at one place, and this is the fourth or a later one there."
                }).weak()).wrap());
            }
            fields(ui, ("branch_fields", k), |ui| {
                span_fields(ui, &mut branch.from, &mut branch.to);
                ui.label("Width").on_hover_text(field_help("route_width"));
                ui.horizontal(|ui| {
                    let mut custom = branch.width.is_some();
                    if ui.check(&mut custom, "").changed() {
                        branch.width = custom.then_some(self.doc.layout.width);
                    }
                    if let Some(width) = &mut branch.width {
                        crate::fields::resettable(ui, &mut *width, |v| egui::DragValue::new(v).speed(1.0).range(10.0..=1000.0).suffix(" u"));
                    } else {
                        ui.weak("road width");
                    }
                });
                ui.end_row();
                ui.label("Hidden").on_hover_text("Kept in the layout but left off the track");
                ui.check(&mut branch.hidden, "");
                ui.end_row();
                ui.label("Solid ground").on_hover_text(field_help("ground"));
                ui.check(&mut branch.ground, "");
                ui.end_row();
            });
            self.route_pads_panel(ui, k, &mut branch);
            if branch != before {
                // (The switch has reasons of its own to refuse.)
                let result = if branch.ground != before.ground { self.doc.set_branch_ground(k, branch.ground) } else { self.doc.set_branch(k, branch.clone()) };
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
            ui.weak("Route B's points (world units; drag them in 3D):").on_hover_text(field_help("branch"));
            let picked = self.doc.route_point().filter(|&(b, _)| b == k).map(|(_, i)| i);
            ui.horizontal_wrapped(|ui| {
                for i in 0..branch.points.len() {
                    if ui.selectable_label(picked == Some(i), format!("{}", i + 1)).clicked() {
                        self.doc.select_route_point(k, i);
                    }
                }
            });
            if let Some(i) = picked {
                let p = branch.points[i];
                let (mut x, mut y, mut z, mut bank) = (p.x, p.y, p.z, p.bank);
                let mut moved = false;
                fields(ui, ("route_point_fields", k), |ui| {
                    ui.label("Position");
                    ui.horizontal(|ui| {
                        moved |= crate::fields::resettable(ui, &mut x, |v| egui::DragValue::new(v).prefix("x ")).changed();
                        moved |= crate::fields::resettable(ui, &mut z, |v| egui::DragValue::new(v).prefix("z ")).changed();
                    });
                    ui.end_row();
                    ui.label("Height");
                    moved |= crate::fields::resettable(ui, &mut y, |v| egui::DragValue::new(v).prefix("y ")).changed();
                    ui.end_row();
                    ui.label("Bank").on_hover_text("Roll of route B here: + tips the right edge down");
                    let max = gx_track::layout::MAX_BANK;
                    if crate::fields::resettable(ui, &mut bank, |v| egui::DragValue::new(v).suffix("°").range(-max..=max)).changed() {
                        let result = self.doc.set_route_bank(k, i, bank);
                        self.edited(result);
                    }
                    ui.end_row();
                });
                if moved {
                    let result = self.doc.set_route_point(k, i, [x, y, z]);
                    self.edited(result);
                }
                ui.horizontal(|ui| {
                    if ui.button("Insert after").clicked() {
                        let result = self.doc.insert_route_point(k, i).map(|_| ());
                        self.edited(result);
                    }
                    if ui.add_enabled(branch.points.len() > 1, egui::Button::new("Delete point")).clicked() {
                        let result = self.doc.delete_route_point(k, i);
                        self.edited(result);
                    }
                });
            } else {
                ui.weak("Pick a point above, or click one in 3D.");
            }
        }
        if let Some(k) = remove {
            self.doc.remove_items(&[EffectRef::Branch(k)]);
        }
        if ui.button("+ branch").on_hover_text(field_help("branch")).clicked() {
            let at = self.timeline.cursor.unwrap_or_else(|| self.doc.layout.branches.iter().map(|b| b.to).fold(500.0, f32::max) + 200.0);
            let result = self.doc.add_branch_at(at).map(|_| ());
            self.edited(result);
        }
        let drawing = self.draw.is_some();
        if ui
            .add_enabled(!drawing, egui::Button::new("✏ Draw branch"))
            .on_hover_text("Click the fork on the road, route B's points on the ground, then the merge (B over the view)")
            .clicked()
        {
            self.start_drawing();
        }
    }

    /// The stretch marked on branch `k`'s road, while the Outliner lists
    /// only what lies on a stretch.
    fn listed_route_stretch(&self, k: usize) -> Option<(f32, f32)> {
        let (branch, from, to) = self.route_stretch()?;
        (branch == k && matches!(self.rows, Rows::Only(_))).then_some((from, to))
    }

    /// Branch `k`'s own pads: boost pads and recover strips on route B, by
    /// distance along route B from the fork. Edits `branch` in place.
    fn route_pads_panel(&self, ui: &mut egui::Ui, k: usize, branch: &mut gx_track::generate::Branch) {
        use gx_track::generate::{DashPlate, RecoverStrip, Side};
        let length = self.route_length(k);
        // With a stretch marked on this road: only what lies on it, and
        // new items go onto it.
        let stretch = self.listed_route_stretch(k);
        let on = |from: f32, to: f32| stretch.is_none_or(|(a, b)| from <= b && to >= a);
        let range = 0.0..=length.unwrap_or(f32::MAX);
        let along = "Distance along route B from the fork.";
        ui.weak(match (stretch, length) {
            (Some((a, b)), _) => format!("On route B from {a:.0} to {b:.0} (0 at the fork):"),
            (None, Some(length)) => format!("Pads on route B (0 at the fork, {length:.0} at the merge):"),
            (None, None) => "Pads on route B (distance from the fork):".into(),
        });
        let mut remove_dash = None;
        let mut remove_recover = None;
        fields(ui, ("route_pads", k), |ui| {
            for (i, plate) in branch.effects.dash.iter_mut().enumerate() {
                if !on(plate.at, plate.at) {
                    continue;
                }
                ui.label("Boost").on_hover_text(along);
                ui.horizontal(|ui| {
                    crate::fields::resettable(ui, &mut plate.at, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("at ")).on_hover_text(along);
                    crate::fields::resettable(ui, &mut plate.lateral, |v| egui::DragValue::new(v).speed(0.02).range(-1.0..=1.0).prefix("across ")).on_hover_text(field_help("across"));
                    if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                        remove_dash = Some(i);
                    }
                });
                ui.end_row();
            }
            for (i, strip) in branch.effects.recover.iter_mut().enumerate() {
                if !on(strip.from, strip.to) {
                    continue;
                }
                ui.label("Recover").on_hover_text(along);
                ui.horizontal(|ui| {
                    crate::fields::resettable(ui, &mut strip.from, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("from ")).on_hover_text(along);
                    crate::fields::resettable(ui, &mut strip.to, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("to ")).on_hover_text(along);
                    egui::ComboBox::from_id_salt(("route_recover_side", k, i)).width(60.0).selected_text(format!("{:?}", strip.side)).show_ui(ui, |ui| {
                        for side in [Side::Both, Side::Left, Side::Right] {
                            ui.selectable_value(&mut strip.side, side, format!("{side:?}"));
                        }
                    });
                    if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                        remove_recover = Some(i);
                    }
                });
                ui.end_row();
            }
        });
        let mut remove_surface = None;
        if !branch.effects.surfaces.is_empty() {
            fields(ui, ("route_surfaces", k), |ui| {
                for (i, patch) in branch.effects.surfaces.iter_mut().enumerate() {
                    if !on(patch.from, patch.to) {
                        continue;
                    }
                    ui.label("Surface").on_hover_text("A jump plate, ice, dirt or damage patch on route B");
                    ui.horizontal_wrapped(|ui| {
                        egui::ComboBox::from_id_salt(("route_surface_kind", k, i)).width(60.0).selected_text(crate::layout_doc::surface_name(patch.layer).unwrap_or("surface")).show_ui(ui, |ui| {
                            for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                                ui.selectable_value(&mut patch.layer, layer, name);
                            }
                        });
                        crate::fields::resettable(ui, &mut patch.from, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("from ")).on_hover_text(along);
                        crate::fields::resettable(ui, &mut patch.to, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("to ")).on_hover_text(along);
                        crate::fields::resettable(ui, &mut patch.lateral, |v| egui::DragValue::new(v).speed(0.02).range(-1.0..=1.0).prefix("across ")).on_hover_text(field_help("across"));
                        crate::fields::resettable(ui, &mut patch.width, |v| egui::DragValue::new(v).speed(1.0).range(4.0..=1000.0).prefix("width "));
                        if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                            remove_surface = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
        }
        if let Some(i) = remove_surface {
            branch.effects.surfaces.remove(i);
        }
        let mut remove_rail = None;
        if !branch.rails.is_empty() {
            fields(ui, ("route_rails", k), |ui| {
                for (i, stretch) in branch.rails.iter_mut().enumerate() {
                    if !on(stretch.from, stretch.to) {
                        continue;
                    }
                    ui.label("Rails").on_hover_text("A stretch of route B with fewer rails; it applies where the two roads are apart");
                    ui.horizontal(|ui| {
                        crate::fields::resettable(ui, &mut stretch.from, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("from ")).on_hover_text(along);
                        crate::fields::resettable(ui, &mut stretch.to, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("to ")).on_hover_text(along);
                        egui::ComboBox::from_id_salt(("route_rail_kind", k, i)).width(80.0).selected_text(timeline::rails_label(stretch.rails)).show_ui(ui, |ui| {
                            for rails in [gx_track::generate::Rails::None, gx_track::generate::Rails::Left, gx_track::generate::Rails::Right] {
                                ui.selectable_value(&mut stretch.rails, rails, timeline::rails_label(rails));
                            }
                        });
                        if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                            remove_rail = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
        }
        if let Some(i) = remove_rail {
            branch.rails.remove(i);
        }
        let mut remove_profile = None;
        if !branch.profiles.is_empty() {
            fields(ui, ("route_profiles", k), |ui| {
                for (i, profile) in branch.profiles.iter_mut().enumerate() {
                    if !on(profile.from, profile.to) {
                        continue;
                    }
                    ui.label("Profile").on_hover_text("A stretch of route B with a raised cross-section; it applies where the two roads are apart");
                    ui.horizontal_wrapped(|ui| {
                        crate::fields::resettable(ui, &mut profile.from, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("from ")).on_hover_text(along);
                        crate::fields::resettable(ui, &mut profile.to, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("to ")).on_hover_text(along);
                        egui::ComboBox::from_id_salt(("route_profile_kind", k, i)).width(80.0).selected_text(profile.kind.name()).show_ui(ui, |ui| {
                            for (kind, name) in gx_track::generate::ProfileKind::ALL {
                                ui.selectable_value(&mut profile.kind, kind, name);
                            }
                        });
                        let max = gx_track::generate::MAX_PROFILE_HEIGHT;
                        crate::fields::resettable(ui, &mut profile.height, |v| egui::DragValue::new(v).speed(0.5).range(-max..=max).prefix("height "));
                        if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                            remove_profile = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
        }
        if let Some(i) = remove_profile {
            branch.profiles.remove(i);
        }
        let mut remove_section = None;
        if !branch.sections.is_empty() {
            use gx_track::generate::Shape;
            fields(ui, ("route_sections", k), |ui| {
                for (i, section) in branch.sections.iter_mut().enumerate() {
                    if !on(section.from, section.to) {
                        continue;
                    }
                    ui.label("Tube").on_hover_text("A tube section of route B; with its ramps it must lie where the two roads are apart");
                    ui.horizontal_wrapped(|ui| {
                        crate::fields::resettable(ui, &mut section.from, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("from ")).on_hover_text(along);
                        crate::fields::resettable(ui, &mut section.to, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("to ")).on_hover_text(along);
                        let name = section.shape.name();
                        let radius = section.shape.radius().unwrap_or(40.0);
                        egui::ComboBox::from_id_salt(("route_section_shape", k, i)).width(90.0).selected_text(name).show_ui(ui, |ui| {
                            for option in Shape::choices(radius) {
                                if ui.selectable_label(option.name() == name, option.name()).clicked() && option.name() != name {
                                    *section = section.clone().reshaped(option);
                                }
                            }
                        });
                        let mut r = radius;
                        if section.sizes.is_empty() && crate::fields::resettable(ui, &mut r, |v| egui::DragValue::new(v).speed(1.0).range(10.0..=gx_track::generate::MAX_RADIUS).prefix("r ")).changed() {
                            section.shape = section.shape.sized(r);
                        }
                        if !matches!(section.shape, Shape::Tunnel { .. }) {
                            crate::fields::resettable(ui, &mut section.transition, |v| egui::DragValue::new(v).speed(2.0).range(0.0..=400.0).prefix("ramp ")).on_hover_text(field_help("ramp"));
                        }
                        if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                            remove_section = Some(i);
                        }
                    });
                    ui.end_row();
                    size_fields(ui, section);
                }
            });
        }
        if let Some(i) = remove_section {
            branch.sections.remove(i);
        }
        let mut remove_gap = None;
        if !branch.gaps.is_empty() {
            fields(ui, ("route_gaps", k), |ui| {
                for (i, gap) in branch.gaps.iter_mut().enumerate() {
                    if !on(gap.from, gap.to) {
                        continue;
                    }
                    ui.label("Gap").on_hover_text("A stretch of route B with no road: machines must jump it. Where the two roads are apart, clear of route B's tubes, rail stretches and profiles");
                    ui.horizontal(|ui| {
                        crate::fields::resettable(ui, &mut gap.from, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("from ")).on_hover_text(along);
                        crate::fields::resettable(ui, &mut gap.to, |v| egui::DragValue::new(v).speed(5.0).range(range.clone()).prefix("to ")).on_hover_text(along);
                        ui.weak(format!("{:.0} long", gap.to - gap.from));
                        if ui.small_button("🗑").on_hover_text("Close this gap: the road is back").clicked() {
                            remove_gap = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
        }
        if let Some(i) = remove_gap {
            branch.gaps.remove(i);
        }
        if let Some(i) = remove_dash {
            branch.effects.dash.remove(i);
        }
        if let Some(i) = remove_recover {
            branch.effects.recover.remove(i);
        }
        let middle = stretch.map_or(length.unwrap_or(200.0) / 2.0, |(a, b)| (a + b) / 2.0);
        // On a marked stretch a new stretch-like item covers it.
        let span = |half: f32| stretch.unwrap_or((middle - half, middle + half));
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Boost pad on B").clicked() {
                branch.effects.dash.push(DashPlate { at: middle, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
            }
            if ui.button("+ Rail change on B").on_hover_text("A stretch of route B without rails (choose which in its row); where the two roads are apart").clicked() {
                let half = (length.unwrap_or(400.0) / 4.0).clamp(50.0, 150.0);
                let (from, to) = span(half);
                branch.rails.push(gx_track::generate::RailSection { from, to, rails: gx_track::generate::Rails::None, hidden: false });
            }
            if ui.button("+ Gap on B").on_hover_text("A stretch of route B with no road, where the two roads are apart (G with the cursor on this road does the same there)").clicked() {
                let half = (length.unwrap_or(400.0) / 6.0).clamp(50.0, 125.0);
                let (from, to) = span(half);
                branch.gaps.push(gx_track::generate::GapSection { from, to });
            }
            if ui.button("+ Pipe on B").on_hover_text("A pipe section of route B with ramps (choose the shape in its row); where the two roads are apart").clicked() {
                branch.sections.push(gx_track::generate::ShapeSection {
                    from: middle - 100.0,
                    to: middle + 100.0,
                    shape: gx_track::generate::Shape::Pipe { radius: 40.0 },
                    transition: 100.0,
                    hidden: false,
                    sizes: Vec::new(),
                });
            }
            if ui.button("+ Profile on B").on_hover_text("A stretch of route B with a raised cross-section (a bowl to start with); where the two roads are apart").clicked() {
                let half = (length.unwrap_or(400.0) / 4.0).clamp(50.0, 150.0);
                let (from, to) = span(half);
                branch.profiles.push(gx_track::generate::ProfileSection {
                    from,
                    to,
                    kind: gx_track::generate::ProfileKind::Bowl,
                    height: 25.0,
                    blend: gx_track::generate::DEFAULT_PROFILE_BLEND.min(half),
                    hidden: false,
                });
            }
            if ui.button("+ Recover strip on B").clicked() {
                let half = (length.unwrap_or(200.0) / 4.0).min(60.0);
                let (from, to) = span(half);
                branch.effects.recover.push(RecoverStrip { from, to, side: Side::Both, width: None, lateral: None, hidden: false });
            }
        });
    }

    fn dash_panel(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for k in 0..self.doc.layout.effects.dash.len() {
            let mut plate = self.doc.layout.effects.dash[k].clone();
            let id = EffectRef::Dash(k);
            let summary = format!("at {:.0}  ·  across {}", plate.at, crate::kit::across(plate.lateral));
            if !self.item_row(ui, id, &summary, plate.hidden, &mut remove) {
                continue;
            }
            let mut changed = false;
            fields(ui, ("dash_fields", k), |ui| {
                ui.label("At").on_hover_text(field_help("at"));
                changed |= crate::fields::resettable(ui, &mut plate.at, |v| egui::DragValue::new(v).speed(5.0)).changed();
                ui.end_row();
                ui.label("Across").on_hover_text(field_help("across"));
                changed |= ui.add(egui::Slider::new(&mut plate.lateral, -1.0..=1.0)).changed();
                ui.end_row();
            });
            if changed {
                let result = self.doc.set_dash(k, plate);
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
        }
        if let Some(k) = remove {
            self.doc.remove_dash(k);
        }
        if ui.button("+ Boost pad").clicked() {
            self.doc.add_dash(500.0);
            self.say_if_refused();
        }
    }

    fn recover_panel(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for k in 0..self.doc.layout.effects.recover.len() {
            let mut strip = self.doc.layout.effects.recover[k].clone();
            let id = EffectRef::Recover(k);
            let side = match strip.lateral {
                Some(across) => format!("across {}", crate::kit::across(across)),
                None => format!("{:?}", strip.side).to_lowercase(),
            };
            let summary = format!("{side}  {:.0} – {:.0}", strip.from, strip.to);
            if !self.item_row(ui, id, &summary, strip.hidden, &mut remove) {
                continue;
            }
            let before = (strip.side, strip.lateral);
            let mut changed = false;
            fields(ui, ("recover_fields", k), |ui| {
                changed |= span_fields(ui, &mut strip.from, &mut strip.to);
                // Edge lanes by side, or one lane placed across the road.
                ui.label("Lanes").on_hover_text(field_help("side"));
                egui::ComboBox::from_id_salt(("recover_side", k))
                    .selected_text(if strip.lateral.is_some() { "one lane across".to_string() } else { format!("{:?} edge(s)", strip.side) })
                    .show_ui(ui, |ui| {
                        for side in [Side::Both, Side::Left, Side::Right] {
                            if ui.selectable_label(strip.lateral.is_none() && strip.side == side, format!("{side:?} edge(s)")).clicked() {
                                (strip.side, strip.lateral) = (side, None);
                            }
                        }
                        if ui.selectable_label(strip.lateral.is_some(), "one lane across").clicked() && strip.lateral.is_none() {
                            strip.lateral = Some(0.0);
                        }
                    });
                ui.end_row();
                if let Some(across) = &mut strip.lateral {
                    ui.label("Across").on_hover_text(field_help("across"));
                    changed |= ui.add(egui::Slider::new(across, -1.0..=1.0)).changed();
                    ui.end_row();
                }
            });
            if changed || (strip.side, strip.lateral) != before {
                let result = self.doc.set_recover(k, strip);
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
        }
        if let Some(k) = remove {
            self.doc.remove_recover(k);
        }
        if ui.button("+ Recover strip").clicked() {
            self.doc.add_recover(1000.0, 1300.0);
            self.say_if_refused();
        }
    }

    /// The Textures module: the library's textures, dragged or one-click applied
    /// in Texture mode (F4).
    fn textures_tab(&mut self, ui: &mut egui::Ui) {
        if self.mode != commands::Mode::Texture {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Textures are applied in Texture mode.");
                if ui.small_button("Texture mode (F4)").clicked() {
                    self.set_mode(commands::Mode::Texture);
                }
            });
        }
        self.show_library(ui, crate::library::Shelf::Textures);
    }

    /// Open one of the system's file windows on a thread of its own (the
    /// editor goes on drawing); [`Self::poll_file_dialog`] takes the answer.
    /// Only one is open at a time.
    pub(super) fn ask_for_file(&mut self, ask: impl FnOnce() -> Option<TrackDialogResult> + Send + 'static) {
        if self.file_dialog_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(ask());
        });
        self.file_dialog_rx = Some(rx);
    }

    /// The library, made the first time it is asked for.
    pub(super) fn library(&mut self) -> &mut AssetLibrary {
        self.library.get_or_insert_with(|| AssetLibrary::new(self.workspace.root().to_path_buf(), self.retail_iso.clone()))
    }

    /// What the library is told of the track beside it.
    fn library_context(&self) -> crate::library::LibraryContext {
        crate::library::LibraryContext {
            used_textures: self.used_textures(),
            placed_models: self.placed_assets(),
            equipped_model: self.stamp.as_ref().map(|s| s.asset.clone()),
            equipped_texture: self.paint_brush.as_ref().map(|b| b.texture.clone()),
            has_selected_objects: !self.objects.is_empty(),
            has_selected_mesh: self.designer.mesh.is_some(),
            has_marked_stretch: self.timeline.range.is_some(),
        }
    }

    /// One shelf of the library, and what was done there.
    fn show_library(&mut self, ui: &mut egui::Ui, shelf: crate::library::Shelf) {
        let track = self.library_context();
        let library = self.library();
        library.poll(ui.ctx());
        let outcome = library.show(ui, shelf, &track);
        self.library_outcome(outcome);
    }

    /// The library's floating windows (they stay in every mode).
    fn library_windows(&mut self, ctx: &egui::Context) {
        if self.library.is_none() {
            return;
        }
        let track = self.library_context();
        let outcome = self.library().windows(ctx, &track);
        self.library_outcome(outcome);
    }

    fn library_outcome(&mut self, outcome: crate::library::LibraryOutcome) {
        if let Some(drag) = outcome.drag {
            self.asset_drag = Some(drag);
        }
        if let Some(action) = outcome.action {
            self.handle_library_action(action);
        }
    }

    fn assets_tab(&mut self, ui: &mut egui::Ui) {
        crate::kit::tabs(ui, |ui| {
            // The library, or what is placed: each with the whole panel.
            let placed = format!("In this course · {}", object_ids(&self.doc.layout).len());
            ui.selectable_value(&mut self.in_course_open, false, "Library");
            ui.selectable_value(&mut self.in_course_open, true, placed);
            // Driveable road is not a model: say so where people look for it.
            if ui.small_button("Import road…").on_hover_text("Your whole road is replaced by that of one of the game's courses").clicked() {
                self.open_import();
            }
            if ui.small_button("Array…").on_hover_text("Repeat the selected or equipped object evenly along the road (Shift+R)").clicked() {
                self.open_array_dialog();
            }
        });
        ui.add_space(2.0);
        if self.in_course_open {
            egui::ScrollArea::vertical().id_salt("assets_in_course").auto_shrink([false, false]).show(ui, |ui| {
                self.placed_objects(ui);
                group(ui, "Road and barrier textures", self.doc.layout.road_texture.is_some() || self.doc.layout.barrier_texture.is_some(), |ui| self.texture_fields(ui));
            });
        } else {
            self.show_library(ui, crate::library::Shelf::Models);
        }
    }

    /// The in-game course's own objects by model: what was changed first,
    /// then every model with its copies.
    pub(super) fn surroundings_panel(&mut self, ui: &mut egui::Ui) {
        /// Rows shown of one model; the rest is picked in the view.
        const MANY: usize = 100;
        let layout = &self.doc.layout;
        let Some(course) = &layout.course else { return };
        if course.known.0.is_empty() {
            ui.weak(if self.course.reading() { "Reading the course…" } else { "This course's objects could not be read." });
            return;
        }
        let mut find = ui.data_mut(|d| d.get_temp::<String>(egui::Id::new("find_surroundings")).unwrap_or_default());
        ui.add(egui::TextEdit::singleline(&mut find).hint_text("Filter…").desired_width(f32::INFINITY));
        ui.data_mut(|d| d.insert_temp(egui::Id::new("find_surroundings"), find.clone()));
        let find = find.trim().to_uppercase();
        let mut models: std::collections::BTreeMap<&str, Vec<usize>> = Default::default();
        let title = |name: &str| Asset::Retail { stage: course.stage, model: name.to_owned() }.title();
        for (k, object) in course.known.0.iter().enumerate() {
            models.entry(&object.name).or_default().push(k);
        }
        models.retain(|name, _| find.is_empty() || name.to_uppercase().contains(&find) || title(name).to_uppercase().contains(&find));
        let changed: Vec<usize> = (0..course.known.0.len()).filter(|&k| layout.course_object_changed(k)).collect();
        let (mut clicked, mut back, mut whole) = (None, false, None);
        let mut row = |ui: &mut egui::Ui, k: usize, named: bool| {
            let Some((object, place)) = layout.course_object(k) else { return };
            let id = ObjectId::Course(k);
            let place_text = format!("{:.0}, {:.0}, {:.0}", place.position[0], place.position[1], place.position[2]);
            let mut text = if named { title(&object.name) } else { place_text.clone() };
            if place.hidden {
                text += " · hidden";
            } else if layout.course_object_changed(k) {
                text += " · changed";
            }
            if ui.selectable_label(self.objects.contains(&id), text).on_hover_text(format!("{} at {place_text}", object.name)).clicked() {
                clicked = Some((id, ui.input(|i| i.modifiers.command)));
            }
        };
        if !changed.is_empty() {
            ui.strong(format!("Changed · {}", changed.len()));
            changed.iter().for_each(|&k| row(ui, k, true));
            back = ui.button("Put all back").on_hover_text("Every object as the course has it (Ctrl+Z undoes this)").clicked();
            ui.separator();
        }
        for (name, slots) in &models {
            if let [only] = slots[..] {
                row(ui, only, true);
                continue;
            }
            egui::CollapsingHeader::new(format!("{} · {}", title(name), slots.len())).id_salt(("surroundings", name)).show(ui, |ui| {
                if ui.small_button("Select all of them").clicked() {
                    whole = Some(slots.iter().map(|&k| ObjectId::Course(k)).collect::<Vec<_>>());
                }
                slots.iter().take(MANY).for_each(|&k| row(ui, k, false));
                if slots.len() > MANY {
                    ui.weak(format!("and {} more: click them in the view", slots.len() - MANY));
                }
            });
        }
        if models.is_empty() {
            ui.weak("No model has that in its name.");
        }
        if let Some((id, add)) = clicked {
            let mut ids = if add { self.objects.clone() } else { Vec::new() };
            match ids.iter().position(|&o| o == id) {
                Some(at) => drop(ids.remove(at)),
                None => ids.push(id),
            }
            self.select_objects(ids);
        }
        if let Some(ids) = whole {
            self.select_objects(ids);
        }
        if back {
            let ids: Vec<ObjectId> = changed.into_iter().map(ObjectId::Course).collect();
            let result = self.doc.put_back_objects(&ids);
            self.edited(result);
        }
    }

    /// The placed objects: click selects (Ctrl adds); a single selected
    /// object shows its fields.
    fn placed_objects(&mut self, ui: &mut egui::Ui) {
        let layout = self.doc.layout.clone();
        let ids = object_ids(&layout);
        if ids.is_empty() {
            ui.weak("Drag a model from the library into the 3D view.");
        }
        let mut result: Option<Result<(), String>> = None;
        let mut clicked = None;
        let mut remove = false;
        for id in ids {
            let Some((asset, position, yaw, scale, hidden)) = object_asset(&layout, id) else { continue };
            let selected = self.objects.contains(&id);
            let mut title = asset.label();
            if hidden {
                title += " · hidden";
            }
            if self.mesh_failed(&asset) {
                title += " · ⚠ not loaded";
            }
            if ui.selectable_label(selected, title).clicked() {
                clicked = Some((id, ui.input(|i| i.modifiers.command)));
            }
            if !(selected && self.objects.len() == 1) {
                continue;
            }
            let (mut at, mut turn, mut size, mut hide) = (position, yaw, scale, hidden);
            fields(ui, ("object_fields", format!("{id:?}")), |ui| {
                for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                    ui.label(name);
                    crate::fields::resettable(ui, &mut at[axis], |v| egui::DragValue::new(v).speed(2.0).suffix(" u"));
                    ui.end_row();
                }
                ui.label("Yaw").on_hover_text("Degrees about the up axis ([ and ] in the view)");
                crate::fields::resettable(ui, &mut turn, |v| egui::DragValue::new(v).speed(1.0).suffix("°"));
                ui.end_row();
                ui.label("Scale");
                crate::fields::resettable(ui, &mut size, |v| egui::DragValue::new(v).speed(0.01).range(0.01..=1000.0));
                ui.end_row();
                if let ObjectId::Retail(_) = id {
                    ui.label("Hide").on_hover_text("Kept in the layout but not built");
                    ui.check(&mut hide, "");
                    ui.end_row();
                }
            });
            if (at, turn, size, hide) != (position, yaw, scale, hidden) {
                result = Some(match id {
                    ObjectId::Retail(k) => {
                        let item = gx_track::layout::PlacedModel { position: at, yaw: turn, scale: size, hidden: hide, ..layout.retail_scenery[k].clone() };
                        self.doc.set_retail_scenery(k, item)
                    }
                    ObjectId::Glb(k) => {
                        let item = gx_track::layout::Scenery { position: at, yaw: turn, scale: size, ..layout.scenery[k].clone() };
                        self.doc.set_scenery(k, item)
                    }
                    ObjectId::Course(_) => Ok(()),
                });
            }
            if ui.button("🗑 Remove").on_hover_text("Delete in the 3D view").clicked() {
                remove = true;
            }
        }
        if let Some((id, add)) = clicked {
            if add {
                if let Some(at) = self.objects.iter().position(|&o| o == id) {
                    self.objects.remove(at);
                } else {
                    let mut ids = self.objects.clone();
                    ids.push(id);
                    self.select_objects(ids);
                }
            } else {
                self.select_objects(vec![id]);
            }
        }
        if remove {
            result = Some(self.doc.remove_objects(&self.objects));
            self.objects.clear();
        }
        if let Some(result) = result {
            self.edited(result);
        }
    }

    /// Road and barrier PNGs. Paths are typed (there is no file picker)
    /// and relative to the track folder; they are read when Build & Test runs.
    fn texture_fields(&mut self, ui: &mut egui::Ui) {
        let root = self.workspace.root().to_path_buf();
        let layout = self.doc.layout.clone();
        let mut result: Option<Result<(), String>> = None;
        let mut thumb = |texture: &Option<TextureRef>| match (texture, self.library.as_mut()) {
            (Some(TextureRef::Retail { stage, texture }), Some(library)) => library.retail_thumb(*stage, *texture),
            _ => None,
        };
        let (road_thumb, barrier_thumb) = (thumb(&layout.road_texture), thumb(&layout.barrier_texture));
        ui.weak("One picture for the whole road, and one for its barriers. Drag a PNG or a retail texture onto the road or a barrier in the view, or type a PNG's path in the track's folder. A PNG is fitted to a power of two (8–256) when you build.");
        fields(ui, "asset_fields", |ui| {
            ui.label("Road").on_hover_text("Drawn on the generated road; repeats every 'tile' units");
            if let Some(change) = texture_row(ui, "road_png", &root, layout.road_texture.as_ref(), "road.png", road_thumb.clone()) {
                result = Some(self.doc.set_road_texture_ref(change));
            }
            ui.end_row();
            if layout.road_texture.is_some() {
                ui.label("Tile").on_hover_text("World units one repeat covers across and along the road (default: the road width)");
                let [mut across, mut along] = layout.road_texture_tile.unwrap_or([layout.width; 2]);
                ui.horizontal(|ui| {
                    let a = crate::fields::resettable(ui, &mut across, |v| egui::DragValue::new(v).speed(1.0).range(1.0..=100_000.0).suffix(" u")).changed();
                    let b = crate::fields::resettable(ui, &mut along, |v| egui::DragValue::new(v).speed(1.0).range(1.0..=100_000.0).suffix(" u")).changed();
                    if a || b {
                        result = Some(self.doc.set_road_tile(Some([across, along])));
                    }
                    if layout.road_texture_tile.is_some() && ui.small_button("reset").clicked() {
                        result = Some(self.doc.set_road_tile(None));
                    }
                });
                ui.end_row();
            }
            ui.label("Barriers").on_hover_text("Replaces the energy barrier's base layer");
            if let Some(change) = texture_row(ui, "barrier_png", &root, layout.barrier_texture.as_ref(), "barrier.png", barrier_thumb.clone()) {
                result = Some(self.doc.set_barrier_texture_ref(change));
            }
            ui.end_row();
        });
        if let Some(result) = result {
            self.edited(result);
        }
    }

    fn surfaces_panel(&mut self, ui: &mut egui::Ui) {
        let mut remove = None;
        for k in 0..self.doc.layout.effects.surfaces.len() {
            let mut patch = self.doc.layout.effects.surfaces[k].clone();
            let id = EffectRef::Surface(k);
            let name = crate::layout_doc::surface_name(patch.layer).unwrap_or("?");
            let summary = format!("{name}  {:.0} – {:.0}", patch.from, patch.to);
            if !self.item_row(ui, id, &summary, patch.hidden, &mut remove) {
                continue;
            }
            let before = patch.layer;
            let mut changed = false;
            fields(ui, ("surface_fields", k), |ui| {
                ui.label("Kind").on_hover_text(field_help("surface"));
                egui::ComboBox::from_id_salt(("surface_kind", k)).selected_text(name).show_ui(ui, |ui| {
                    for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                        ui.selectable_value(&mut patch.layer, layer, name);
                    }
                });
                ui.end_row();
                changed |= span_fields(ui, &mut patch.from, &mut patch.to);
                ui.label("Across").on_hover_text(field_help("across"));
                changed |= ui.add(egui::Slider::new(&mut patch.lateral, -1.0..=1.0)).changed();
                ui.end_row();
                ui.label("Width").on_hover_text(field_help("width"));
                changed |= crate::fields::resettable(ui, &mut patch.width, |v| egui::DragValue::new(v).speed(1.0).range(1.0..=500.0).suffix(" u")).changed();
                ui.end_row();
            });
            if changed || patch.layer != before {
                let result = self.doc.set_surface(k, patch);
                self.doc.select_effect(Some(id));
                self.edited(result);
            }
        }
        if let Some(k) = remove {
            self.doc.remove_surface(k);
        }
        ui.horizontal_wrapped(|ui| {
            for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                if ui.button(format!("+ {name}")).clicked() {
                    let result = self.doc.add_surface_at(1000.0, layer).map(|_| ());
                    self.edited(result);
                }
            }
        });
    }

    /// One item's summary line: click selects it (Ctrl adds), 🗑 removes it.
    /// Returns whether it is selected, i.e. whether to show its fields.
    fn item_row(&mut self, ui: &mut egui::Ui, id: EffectRef, summary: &str, hidden: bool, remove: &mut Option<usize>) -> bool {
        let selected = self.doc.is_selected(id);
        // The inspector lists only what is selected.
        match &self.rows {
            Rows::Selected if !selected => return false,
            Rows::Only(ids) if !ids.contains(&id) => return false,
            _ => {}
        }
        // Right to left: ✕ at the edge, the summary fills what is left
        // (sizing it from the full width would widen the panel every frame).
        let row = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(row, egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("🗑").on_hover_text("Remove").clicked() {
                *remove = Some(id.index());
            }
            // A full-width, left-aligned selectable line.
            let (rect, line) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row.y), egui::Sense::click());
            let visuals = ui.style().interact_selectable(&line, selected);
            if selected || line.hovered() {
                ui.painter().rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
            }
            let color = if hidden { ui.visuals().weak_text_color() } else { visuals.text_color() };
            let label = if hidden { format!("{summary}  (hidden)") } else { summary.to_string() };
            let galley = ui.painter().layout_no_wrap(label, egui::TextStyle::Body.resolve(ui.style()), color);
            let at = egui::pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
            ui.painter().with_clip_rect(rect).galley(at, galley, color);
            if line.clicked() {
                if ui.input(|i| i.modifiers.command) {
                    self.doc.toggle_effect(id);
                } else {
                    self.doc.select_effect(Some(id));
                }
            }
        });
        selected
    }
    fn points(&self) -> Vec<V3> {
        self.doc.layout.points.iter().map(|p| [p.x, p.y, p.z]).collect()
    }

    /// Every branch's points as (branch, index, position).
    fn route_points(&self) -> Vec<(usize, usize, V3)> {
        let l = &self.doc.layout;
        l.branches.iter().enumerate().flat_map(|(k, b)| b.points.iter().enumerate().map(move |(i, p)| (k, i, [p.x, p.y, p.z]))).collect()
    }

    /// Route B's centre line for each branch (see `Branch::centre_line`).
    fn route_lines(&self, samples: &[RoadSample]) -> Vec<(usize, Vec<V3>)> {
        self.doc
            .layout
            .branches
            .iter()
            .enumerate()
            .filter(|(_, b)| b.from < b.to && !b.points.is_empty())
            .filter_map(|(k, b)| {
                let (start, end) = (view3d::road_frame(samples, b.from)?, view3d::road_frame(samples, b.to)?);
                Some((k, b.centre_line((start.0, start.1), (end.0, end.1), 96.max(4 * b.points.len()), self.doc.layout.fine)))
            })
            .collect()
    }

    /// Effect triangles for the current layout, rebuilt when the layout or
    /// the generated track changes (every frame of an effect drag).
    fn effect_groups(&mut self) -> &[(EffectRef, Vec<Tri>)] {
        let key = (self.doc.revision(), self.preview.scenes);
        if self.effects.as_ref().is_none_or(|cache| cache.key != key) {
            let groups = match &self.preview.track {
                Some(track) => effect_tris(&track.0, &self.doc.layout.effects),
                None => Vec::new(),
            };
            // The branches' own pads, on their route B.
            let mut groups = groups;
            for route in live_routes(&self.preview.routes, &self.doc.layout) {
                if let Some(sampler) = &route.sampler {
                    let pads = effect_tris(sampler, &self.doc.layout.branches[route.k].effects);
                    groups.extend(pads.into_iter().map(|(id, tris)| (id.on_route(route.k), tris)));
                }
            }
            self.effects = Some(EffectCache { key, groups });
        }
        self.effects.as_ref().map_or(&[], |cache| &cache.groups)
    }

    /// The road a pad of `home` lies on, under `mouse`: the lap road, or
    /// branch `home`'s route B; with that road's length.
    fn pad_road(&self, home: Option<usize>, mouse: [f32; 2], size: [f32; 2]) -> Option<(RoadPosition, f32)> {
        match home {
            None => {
                let track = self.samples()?;
                Some((road_under(&self.camera, size, mouse, &track.1)?, track.1.last()?.distance))
            }
            Some(k) => {
                let route = live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k)?;
                Some((road_under(&self.camera, size, mouse, &route.samples)?, route.samples.last()?.distance))
            }
        }
    }

    /// The previewed length of each live branch's route B: `(branch, length)`.
    pub(crate) fn route_lengths(&self) -> Vec<(usize, f32)> {
        live_routes(&self.preview.routes, &self.doc.layout).filter_map(|r| Some((r.k, r.samples.last()?.distance))).collect()
    }

    /// Route B's length for layout branch `k`, once previewed.
    fn route_length(&self, k: usize) -> Option<f32> {
        live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k)?.samples.last().map(|s| s.distance)
    }

    fn samples(&self) -> Option<Arc<(SurfaceSampler, Vec<RoadSample>)>> {
        self.preview.track.clone()
    }

    /// A click on branch `k`'s route B, `along` it from the fork: the
    /// branch is selected, the timeline shows that route, and its cursor
    /// goes there (with Shift: a stretch from the cursor, the selection kept).
    fn click_route_road(&mut self, k: usize, along: f32, extend: bool) {
        if !extend {
            self.doc.select_effect(Some(EffectRef::Branch(k)));
        }
        self.show_route(Some(k));
        // A route's cursor is on the lap's ruler: its fork plus the distance along it.
        let d = self.doc.layout.branches.get(k).map_or(0.0, |b| b.from) + along;
        let state = &mut self.timeline;
        match (extend, state.route_cursor) {
            (true, Some(c)) if (c - d).abs() > 1.0 => state.route_range = Some((c.min(d), c.max(d))),
            _ => (state.route_cursor, state.route_range) = (Some(d), None),
        }
    }

    /// The road under `mouse`: the lap road or a route B, whichever is nearer.
    fn road_spot(&self, mouse: [f32; 2], size: [f32; 2]) -> Option<RoadAt> {
        let track = self.samples()?;
        let (origin, direction) = self.camera.ray(mouse, size);
        road_at(origin, direction, &track.1, live_routes(&self.preview.routes, &self.doc.layout)).map(|(_, at)| at)
    }

    /// What is under `mouse`: a gizmo handle, then a control point, then an
    /// effect not hidden by nearer road.
    /// The road ends either side of each of the lap's own gaps: (gap, far
    /// end, where), a little above the road.
    fn gap_ends(&self) -> Vec<(usize, bool, V3)> {
        let Some(track) = self.samples() else { return Vec::new() };
        let at = |d: f32| track.1.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).map(|s| [s.centre[0], s.centre[1] + 2.0, s.centre[2]]);
        let gaps = &self.doc.layout.gaps;
        gaps.iter().enumerate().flat_map(|(k, gap)| [(k, false, at(gap.from)), (k, true, at(gap.to))]).filter_map(|(k, far, p)| Some((k, far, p?))).collect()
    }

    /// The road ends either side of each gap of a branch's route B:
    /// (branch, gap, far end, where), a little above the road.
    fn route_gap_ends(&self) -> Vec<(usize, usize, bool, V3)> {
        let mut ends = Vec::new();
        for route in live_routes(&self.preview.routes, &self.doc.layout) {
            let Some(branch) = self.doc.layout.branches.get(route.k) else { continue };
            let at = |d: f32| route.samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).map(|s| [s.centre[0], s.centre[1] + 2.0, s.centre[2]]);
            for (i, gap) in branch.gaps.iter().enumerate() {
                ends.extend([(false, at(gap.from)), (true, at(gap.to))].into_iter().filter_map(|(far, p)| Some((route.k, i, far, p?))));
            }
        }
        ends
    }

    /// Both ends of each selected tube, rails stretch, profile and branch:
    /// what, which end, and the two road edges there, a little above the road.
    /// (On a cut lap, of what is selected on its strip.)
    fn item_ends(&mut self) -> Vec<(EffectRef, timeline::Grip, [V3; 2])> {
        if self.doc.layout.open { self.on_raced_lap(|tab| tab.item_ends_here()).unwrap_or_default() } else { self.item_ends_here() }
    }

    fn item_ends_here(&self) -> Vec<(EffectRef, timeline::Grip, [V3; 2])> {
        let layout = &self.doc.layout;
        let Some(track) = self.samples() else { return Vec::new() };
        let mut ends = Vec::new();
        for &id in self.doc.selected() {
            let Some(clip) = crate::items::clip(layout, id).filter(|c| matches!(c, Clip::Section(_) | Clip::Rail(_) | Clip::Profile(_) | Clip::Branch(_))) else { continue };
            let samples = match id.branch() {
                None => &track.1,
                Some(k) => match live_routes(&self.preview.routes, layout).find(|r| r.k == k) {
                    Some(route) => &route.samples,
                    None => continue,
                },
            };
            let (from, to) = clip.span();
            for (grip, d) in [(timeline::Grip::Start, from), (timeline::Grip::End, to)] {
                // Between the two samples either side of it.
                let after = samples.partition_point(|s| s.distance < d);
                if let (Some(a), Some(b)) = (samples.get(after.saturating_sub(1)), samples.get(after).or(samples.last())) {
                    let part = if b.distance > a.distance { ((d - a.distance) / (b.distance - a.distance)).clamp(0.0, 1.0) } else { 0.0 };
                    let edge = |side: f32| {
                        let of = |s: &RoadSample, i: usize| s.centre[i] + s.right[i] * s.half_width * side;
                        std::array::from_fn(|i| of(a, i) + (of(b, i) - of(a, i)) * part + if i == 1 { 2.0 } else { 0.0 })
                    };
                    ends.push((id, grip, [edge(-1.0), edge(1.0)]));
                }
            }
        }
        ends
    }

    /// Item `id` of `start` with `grip` dragged from `grab` to `now` along
    /// its road, on a lap `lap` long: live, inside the drag's undo step.
    fn drag_item_live(&mut self, start: &Layout, id: EffectRef, grip: timeline::Grip, grab: f32, now: f32, lap: f32) -> Result<(), String> {
        // Something on a branch's road stays on it (once its length is known).
        let length = id.branch().map_or(lap, |k| self.route_length(k).unwrap_or(1.0e7));
        match timeline::dragged(start, id, grip, grab, now, length) {
            Some(timeline::Edit::Item(id, clip)) => self.doc.set_item_live(id, clip),
            Some(timeline::Edit::Dash(k, plate)) => self.doc.set_dash_live(k, plate),
            Some(timeline::Edit::Recover(k, strip)) => self.doc.set_recover_live(k, strip),
            Some(timeline::Edit::Section(k, section)) => self.doc.set_section_live(k, section),
            Some(timeline::Edit::Surface(k, patch)) => self.doc.set_surface_live(k, patch),
            Some(timeline::Edit::Rail(k, stretch)) => self.doc.set_rail_live(k, stretch),
            Some(timeline::Edit::Profile(k, profile)) => self.doc.set_profile_live(k, profile),
            Some(timeline::Edit::Branch(k, branch)) => self.doc.set_branch_live(k, branch),
            None => Ok(()),
        }
    }

    /// Run `act` where the items of [`Self::item_ends`] are: here, or on a
    /// cut lap's raced lap.
    fn where_items_are(&mut self, act: impl FnOnce(&mut TrackTab)) {
        if self.doc.layout.open {
            self.on_raced_lap(act);
        } else {
            act(self);
        }
    }

    /// Item `id` in words: what it is, where it runs, and the rule it breaks.
    fn item_words(&self, id: EffectRef) -> String {
        let Some((from, to)) = crate::items::clip(&self.doc.layout, id).map(|c| c.span()) else { return String::new() };
        let t = timeline::build_with(&self.doc.layout, self.lap_length(), &self.route_lengths());
        let item = t.paths.iter().flat_map(|p| &p.lanes).flat_map(|l| &l.items).find(|i| i.id == id);
        let name = item.map_or("", |i| &i.label);
        let error = item.and_then(|i| i.error.as_ref()).map_or(String::new(), |e| format!(" · ⚠ {e}"));
        let along = if id.branch().is_some() { " from the fork" } else { "" };
        format!("{name}: {from:.0} – {to:.0}{along} · {:.0} long{error}", to - from)
    }

    /// How far along branch `k`'s route B the road centre nearest `mouse` is.
    fn route_distance_near(&self, k: usize, mouse: [f32; 2], size: [f32; 2]) -> Option<f32> {
        let route = live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k)?;
        distance_near(&self.camera, &route.samples, mouse, size)
    }

    /// The gap ends that are not control points (an older layout's): they
    /// have a node of their own that slides.
    fn loose_gap_ends(&self) -> Vec<(usize, bool, V3)> {
        let anchors = crate::layout_doc::gap_anchors(&self.doc.layout);
        self.gap_ends().into_iter().filter(|end| !anchors.iter().any(|a| (a.0, a.1) == (end.0, end.1))).collect()
    }

    /// For a control point that is a gap's end: the road it may slide along
    /// (as it is now), from just past the node before it to just short of
    /// the node after it, keeping the gap at least its smallest length.
    fn slide_path(&self, point: usize) -> Option<Vec<(f32, V3)>> {
        let layout = &self.doc.layout;
        let (_, far, _) = crate::layout_doc::gap_anchors(layout).into_iter().find(|a| a.2 == point)?;
        if point == layout.start {
            return None;
        }
        let n = layout.points.len();
        let path = layout.path_of(RoadId::Lap, 4.0)?;
        let (before, after) = (path.point_distances[(point + n - 1) % n], path.point_distances[(point + 1) % n]);
        let room = (after - before).rem_euclid(path.length);
        // The gap lies after a near end and before a far one.
        let least = gx_track::generate::MIN_SECTION + 4.0;
        let (lo, hi) = if far { (least, room - 12.0) } else { (12.0, room - least) };
        let found: Vec<(f32, V3)> = path
            .samples
            .iter()
            .map(|sample| ((sample.distance - before).rem_euclid(path.length), sample.position))
            .filter(|(along, _)| *along >= lo && *along <= hi)
            .collect();
        (!found.is_empty()).then_some(found)
    }

    /// The gap end being dragged: its own node, or the control point it sits on.
    fn dragged_gap_end(&self) -> Option<(usize, bool)> {
        match self.drag {
            Some(Drag::GapEnd { k, far }) => Some((k, far)),
            Some(Drag::OnPlane { point: PointRef::Main(point), .. } | Drag::Lift { point: PointRef::Main(point), .. } | Drag::Slide { point, .. }) => crate::layout_doc::gap_anchors(&self.doc.layout).into_iter().find(|a| a.2 == point).map(|a| (a.0, a.1)),
            _ => None,
        }
    }

    /// The lap distance of the road centre nearest `mouse` on screen (a
    /// gap leaves no road surface to point at).
    fn lap_distance_near(&self, mouse: [f32; 2], size: [f32; 2]) -> Option<f32> {
        distance_near(&self.camera, &self.samples()?.1, mouse, size)
    }

    fn hover_at(&mut self, gizmo: Option<&Gizmo>, points: &[V3], mouse: [f32; 2], size: [f32; 2]) -> Option<Hover> {
        let (origin, direction) = self.camera.ray(mouse, size);
        // The centre of a point (inside the gizmo's arrows) grabs the point
        // itself, for a free ground drag.
        if let Some(point) = pick_point(&self.camera, size, points, mouse, 8.0) {
            return Some(Hover::Point(PointRef::Main(point)));
        }
        let roads = self.road_points();
        let road_positions: Vec<V3> = roads.iter().map(|r| r.2).collect();
        if let Some(n) = pick_point(&self.camera, size, &road_positions, mouse, 8.0) {
            return Some(Hover::Point(PointRef::Road(roads[n].0, roads[n].1)));
        }
        // The ends of what is selected.
        let item_ends = self.item_ends();
        let knobs: Vec<V3> = item_ends.iter().flat_map(|end| end.2).collect();
        if let Some(n) = pick_point(&self.camera, size, &knobs, mouse, 10.0) {
            let (id, grip, _) = item_ends[n / 2];
            return Some(Hover::ItemEnd(id, grip));
        }
        // The road ends either side of a gap.
        let gap_ends = self.loose_gap_ends();
        let gap_positions: Vec<V3> = gap_ends.iter().map(|end| end.2).collect();
        if let Some(n) = pick_point(&self.camera, size, &gap_positions, mouse, 10.0) {
            return Some(Hover::GapEnd(gap_ends[n].0, gap_ends[n].1));
        }
        let route_gap_ends = self.route_gap_ends();
        let route_gap_positions: Vec<V3> = route_gap_ends.iter().map(|end| end.3).collect();
        if let Some(n) = pick_point(&self.camera, size, &route_gap_positions, mouse, 10.0) {
            return Some(Hover::RouteGapEnd(route_gap_ends[n].0, route_gap_ends[n].1, route_gap_ends[n].2));
        }
        let route = self.route_points();
        let route_positions: Vec<V3> = route.iter().map(|r| r.2).collect();
        if let Some(n) = pick_point(&self.camera, size, &route_positions, mouse, 8.0) {
            return Some(Hover::Point(PointRef::Route(route[n].0, route[n].1)));
        }
        if let Some(handle) = gizmo.and_then(|g| g.hit(&self.camera, size, mouse)) {
            return Some(Hover::Handle(handle));
        }
        if let Some(point) = pick_point(&self.camera, size, points, mouse, 12.0) {
            return Some(Hover::Point(PointRef::Main(point)));
        }
        if let Some(n) = pick_point(&self.camera, size, &route_positions, mouse, 10.0) {
            return Some(Hover::Point(PointRef::Route(route[n].0, route[n].1)));
        }
        if let Some(n) = pick_point(&self.camera, size, &road_positions, mouse, 12.0) {
            return Some(Hover::Point(PointRef::Road(roads[n].0, roads[n].1)));
        }
        let road = self.samples().and_then(|track| road_hit(origin, direction, &track.1)).map(|(t, _)| t);
        // (Texture mode shows the road through what stands in front: it is what is meant there.)
        let object = if road.is_some() && self.mode == commands::Mode::Texture { None } else { self.pick_any(origin, direction) };
        // The nearest of road, effects and objects: effects lie on the road,
        // an object behind the road is hidden by it.
        let nearer = match (road, object) {
            (Some(r), Some((_, t))) => Some(r.min(t)),
            (road, object) => road.or(object.map(|o| o.1)),
        };
        if let Some(effect) = effect_under(origin, direction, self.effect_groups(), nearer) {
            return Some(Hover::Effect(effect));
        }
        object.filter(|&(_, t)| road.is_none_or(|r| t < r)).map(|(id, _)| Hover::Object(id))
    }

    /// While a pad, strip or patch is dragged: when the pointer is over the
    /// other road (the lap road, or a branch's route B) the item moves onto
    /// that road, centred under the pointer, and the drag carries on there.
    /// Still inside the drag's undo step.
    fn carry_pad_across(&mut self, mouse: [f32; 2], size: [f32; 2]) {
        let id = match &self.drag {
            Some(Drag::Dash { id, .. } | Drag::Recover { id, .. } | Drag::Surface { id, .. }) => *id,
            _ => return,
        };
        let (home, now) = match self.road_spot(mouse, size) {
            Some(RoadAt::Lap(at)) => (None, at),
            Some(RoadAt::Route(k, at)) => (Some(k), at),
            None => return,
        };
        if home == id.branch() {
            return;
        }
        let Some(clip) = crate::items::clip(&self.doc.layout, id) else { return };
        let (from, to) = clip.span();
        // Centred under the pointer; on a route B, not before its fork.
        let shift = now.distance - (from + to) / 2.0;
        let moved = clip.shifted(shift + (0.0 - (from + shift)).max(0.0));
        let added = match home {
            None => self.doc.add_clip(moved.clone()),
            Some(k) => self.doc.add_route_clip(k, moved.clone()),
        };
        match added {
            Ok(new) => {
                self.doc.remove_items(&[id]);
                self.doc.select_effect(Some(new));
                self.drag = match moved {
                    Clip::Dash(start) => Some(Drag::Dash { id: new, start, grab: now }),
                    Clip::Recover(start) => Some(Drag::Recover { id: new, start, part: RecoverPart::Body, grab: now.distance, grab_lateral: now.lateral }),
                    Clip::Surface(start) => Some(Drag::Surface { id: new, start, part: RecoverPart::Body, grab: now }),
                    _ => None,
                };
                self.effects = None;
                self.status = match home {
                    Some(k) => format!("moved onto branch B{}", k + 1),
                    None => "moved onto the lap road".to_string(),
                };
            }
            Err(reason) => self.status = format!("it cannot go on that road: {reason}"),
        }
    }

    /// Start dragging `effect` from the road under `mouse` (a route B pad:
    /// from its route B).
    fn start_effect_drag(&mut self, effect: EffectRef, mouse: [f32; 2], size: [f32; 2]) -> Option<Drag> {
        let (grab, _) = self.pad_road(effect.branch(), mouse, size)?;
        self.doc.select_effect(Some(effect));
        self.doc.begin_gesture();
        match crate::items::clip(&self.doc.layout, effect)? {
            Clip::Dash(start) => Some(Drag::Dash { id: effect, start, grab }),
            Clip::Recover(start) => Some(Drag::Recover { id: effect, part: recover_part(&start, grab.distance), start, grab: grab.distance, grab_lateral: grab.lateral }),
            Clip::Surface(start) => {
                let as_strip = RecoverStrip { from: start.from, to: start.to, side: Side::Both, width: None, lateral: None, hidden: false };
                Some(Drag::Surface { id: effect, part: recover_part(&as_strip, grab.distance), start, grab })
            }
            // Sections, rail stretches, profiles and branches: their end
            // handles drag them (`Drag::ItemEnd`), or the lap strip.
            Clip::Section(_) | Clip::Rail(_) | Clip::Profile(_) | Clip::Branch(_) => None,
        }
    }

    /// Frame the whole generated track (or the default box before there is one).
    fn reset_camera(&mut self) {
        self.free_camera = false;
        self.camera = match self.preview.scene.as_ref().and_then(|scene| scene.bounds) {
            Some((min, max)) => Camera::framing(min, max),
            None => Camera::framing([-200.0, 550.0, -1400.0], [1300.0, 750.0, 1000.0]),
        };
    }

    /// Items whose 3D triangles' centre projects inside `boxed` (view pixels).
    fn effects_in_box(&mut self, boxed: egui::Rect, size: [f32; 2]) -> Vec<EffectRef> {
        let camera = self.camera;
        self.effect_groups()
            .iter()
            .filter(|(_, tris)| {
                let n = (tris.len() * 3).max(1) as f32;
                let sum = tris.iter().flat_map(|t| t.v).fold([0.0; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]);
                camera.project(sum.map(|c| c / n), size).is_some_and(|(px, _)| boxed.contains(egui::pos2(px[0], px[1])))
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// B over the view starts drawing a branch in Track mode; other modes
    /// use the key themselves. Not while typing.
    fn draw_branch_key(&mut self, ctx: &egui::Context) {
        let pressed = !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::B) && !i.modifiers.any());
        if pressed && self.draw.is_none() && self.mode == commands::Mode::Track {
            self.start_drawing();
        }
    }

    /// While a branch is drawn, Esc cancels and Backspace (or Delete) drops
    /// the last point (then the fork). Not while typing.
    fn draw_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (esc, back) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete)));
        if esc && self.draw.is_some() {
            self.draw = None;
            self.status = "branch drawing cancelled".into();
        } else if back && let Some(draw) = &mut self.draw {
            draw.back();
            self.status = draw.next_step().into();
        }
    }

    /// The draw-mode controls box over the top of the view: the steps (the
    /// current one marked), the keys, and why the last merge was refused.
    /// Painted, not widgets: an `Area` here took the view's hover (and so
    /// its clicks and keys) on the frame after it appeared.
    fn draw_box(&self, painter: &egui::Painter, rect: egui::Rect, step: usize) {
        use crate::branch_edit::{DRAW_KEYS, DRAW_STEPS};
        let pal = crate::theme::palette(painter.ctx());
        let (accent, weak) = (pal.lit, pal.muted);
        let font = crate::theme::words(painter.ctx());
        let mut lines = vec![("Drawing a branch".to_string(), font.clone(), accent)];
        for (n, text) in DRAW_STEPS.iter().enumerate() {
            let current = n + 1 == step;
            let line = format!("{} {}  {text}", if current { "▶" } else { "  " }, n + 1);
            lines.push((line, font.clone(), if current { accent } else { weak }));
        }
        if let Some(refusal) = &self.draw_refusal {
            lines.push((format!("⚠ {refusal}"), font.clone(), pal.bad));
        }
        lines.push((DRAW_KEYS.to_string(), crate::theme::small(painter.ctx()), weak));
        crate::kit::view_note(painter, rect, lines);
    }

    /// Start drawing a new branch (B over the view, or the Branches group's button).
    fn start_drawing(&mut self) {
        // Keys that act on a selection (Delete, H, arrows) must not touch
        // the course while drawing.
        self.put_tools_away();
        self.doc.select_point(None);
        self.doc.select_effect(None);
        self.objects.clear();
        let draw = crate::branch_edit::DrawBranch::default();
        self.status = draw.next_step().into();
        self.draw_refusal = None;
        self.draw = Some(draw);
    }

    /// A click while drawing a branch: the fork or merge on the lap road,
    /// else a route point on the ground (at the last point's height, or the
    /// fork's).
    fn draw_click(&mut self, mouse: [f32; 2], size: [f32; 2]) {
        use crate::branch_edit::{DrawStep, check_drawn};
        let Some(mut draw) = self.draw.take() else { return };
        let step = match self.road_spot(mouse, size) {
            Some(RoadAt::Lap(at)) => draw.click_road(at.distance),
            _ => {
                let through = draw.points.last().map(|p| [p.x, p.y, p.z]).or_else(|| {
                    let track = self.samples()?;
                    Some(view3d::road_frame(&track.1, draw.fork?)?.0)
                });
                match through.and_then(|through| self.plane_spot(size, mouse, through)) {
                    Some(hit) => draw.click_ground(hit),
                    None => DrawStep::Hint("click the road where the branch leaves it"),
                }
            }
        };
        match step {
            DrawStep::Hint(hint) => self.status = hint.into(),
            DrawStep::Placed => {
                self.status = draw.next_step().into();
                self.draw_refusal = None;
            }
            DrawStep::Merge(branch) => {
                let lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).unwrap_or(0.0);
                match check_drawn(&self.doc.layout, &branch, lap).and_then(|_| self.doc.add_branch(*branch)) {
                    Ok(k) => {
                        self.draw_refusal = None;
                        self.status = format!("branch B{} added", k + 1);
                        self.last_edit = Instant::now();
                        self.reveal_in_timeline(EffectRef::Branch(k));
                        return;
                    }
                    Err(error) => {
                        self.fail(format!("{error} — keep drawing, or Esc"));
                        self.draw_refusal = Some(error);
                    }
                }
            }
        }
        self.draw = Some(draw);
    }

    /// Double-click: Ctrl on the road inserts a control point there, between
    /// the points around it; on empty ground a point follows the selected
    /// one (or the last) at its height.
    fn add_point_at(&mut self, mouse: [f32; 2], size: [f32; 2], on_road: bool) -> Result<(), String> {
        let n = self.doc.layout.points.len();
        let grid = self.view3d.point_grid;
        let spot = self.road_spot(mouse, size);
        // Ctrl+double-click on route B: a route point there, between its neighbours.
        if on_road && let Some(RoadAt::Route(k, at)) = spot {
            let samples = &live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k).ok_or("no route B preview yet")?.samples;
            let route = &self.doc.layout.branches.get(k).ok_or("no such branch")?.points;
            let s = samples
                .iter()
                .min_by(|a, b| (a.distance - at.distance).abs().total_cmp(&(b.distance - at.distance).abs()))
                .ok_or("no route B preview yet")?;
            let index = route_insert_index(route, samples, at.distance);
            let bank = route.get(index.saturating_sub(1)).map_or(0.0, |p| p.bank);
            let point = RoutePoint { x: snap_to(s.centre[0], grid), y: snap_to(s.centre[1], grid), z: snap_to(s.centre[2], grid), bank, width: None };
            return self.doc.add_route_point(k, index, point).map(|_| ());
        }
        // Ctrl+double-click on a plain road (an open lap road or a free
        // road): a point there, between the two around it.
        if on_road
            && spot.is_none()
            && let Some(plain) = self.plain_spot(mouse, size)
        {
            let (points, _) = self.doc.layout.road(plain.road).ok_or("no such road")?;
            let bank = points.get(plain.span).map_or(0.0, |p| p.bank);
            let point = LayoutPoint { x: snap_to(plain.centre[0], grid), y: snap_to(plain.centre[1], grid), z: snap_to(plain.centre[2], grid), bank, width: None, pitch: None, turn: None };
            return match plain.road {
                RoadId::Lap => self.doc.insert_point(plain.span, point).map(|_| ()),
                RoadId::Free(r) => self.doc.insert_road_point(r, plain.span + 1, point),
            };
        }
        let road = match spot {
            Some(RoadAt::Lap(at)) => self.samples().and_then(|track| Some((at.distance, view3d::road_frame(&track.1, at.distance)?.0))),
            _ => None,
        };
        match road {
            Some((d, centre)) if on_road => {
                let after = self.preview.markers.points.iter().rposition(|&p| p <= d).unwrap_or(n - 1).min(n - 1);
                let bank = self.doc.layout.points[after].bank;
                let point = LayoutPoint { x: snap_to(centre[0], grid), y: snap_to(centre[1], grid), z: snap_to(centre[2], grid), bank, width: None, pitch: None, turn: None };
                self.doc.insert_point(after, point).map(|_| ())
            }
            Some(_) => Ok(()),
            None if on_road => Err("Ctrl+double-click on the road to insert a point there".into()),
            None => {
                // The first click of the double-click cleared the selection:
                // continue from the point picked before it.
                let picked = self.doc.point().or(self.view3d.last_picked);
                // A free road grows from the picked point: before its first
                // end, otherwise after the point.
                if let Some(PointRef::Road(r, i)) = picked
                    && let Some(road) = self.doc.layout.roads.get(r)
                    && let Some(p) = road.points.get(i).copied()
                {
                    let hit = self.plane_spot(size, mouse, [p.x, p.y, p.z]).ok_or("aim at the grid to add a point")?;
                    let point = LayoutPoint { x: hit[0], y: hit[1], z: hit[2], bank: 0.0, width: None, pitch: None, turn: None };
                    let index = if i == 0 && !road.closed && road.points.len() > 1 { 0 } else { i + 1 };
                    return self.doc.insert_road_point(r, index, point);
                }
                // An open lap road grows backwards from its first end.
                if picked == Some(PointRef::Main(0)) && self.doc.layout.open && n > 1 {
                    let p = self.doc.layout.points[0];
                    let hit = self.plane_spot(size, mouse, [p.x, p.y, p.z]).ok_or("aim at the grid to add a point")?;
                    return self.doc.prepend_point(LayoutPoint { x: hit[0], y: hit[1], z: hit[2], bank: 0.0, width: None, pitch: None, turn: None });
                }
                if let Some(PointRef::Route(k, i)) = picked
                    && let Some(p) = self.doc.layout.branches.get(k).and_then(|b| b.points.get(i)).copied()
                {
                    let hit = self.plane_spot(size, mouse, [p.x, p.y, p.z]).ok_or("aim at the grid to add a point")?;
                    let point = RoutePoint { x: hit[0], y: hit[1], z: hit[2], bank: p.bank, width: None };
                    return self.doc.add_route_point(k, i + 1, point).map(|_| ());
                }
                let after = match picked {
                    Some(PointRef::Main(i)) => i,
                    _ => n - 1,
                }
                .min(n - 1);
                let p = self.doc.layout.points[after];
                let hit = self.plane_spot(size, mouse, [p.x, p.y, p.z]).ok_or("aim at the grid to add a point")?;
                let point = LayoutPoint { x: hit[0], y: hit[1], z: hit[2], bank: 0.0, width: None, pitch: None, turn: None };
                self.doc.insert_point(after, point).map(|_| ())
            }
        }
    }

    /// Start dragging control point `point` (already selected): on the work
    /// plane, or off it with Alt. The start line's point keeps x = z = 0:
    /// only its height moves.
    fn point_drag(&mut self, point: PointRef, mouse: [f32; 2], size: [f32; 2], alt: bool) -> Option<Drag> {
        self.doc.begin_gesture();
        let p = self.doc.point_ref_at(point)?;
        let start_line = point == PointRef::Main(self.doc.layout.start);
        if !alt && !start_line && let Some(hit) = self.plane_hit(size, mouse, p) {
            return Some(Drag::OnPlane { point, offset: [p[0] - hit[0], p[1] - hit[1], p[2] - hit[2]], through: p });
        }
        let axis = if start_line { 1 } else { self.view3d.plane.normal() };
        // Up the screen: toward the camera's side of the plane (on the floor: up).
        let sign = if axis == 1 || self.camera.eye()[axis] >= p[axis] { 1.0 } else { -1.0 };
        self.camera.project(p, size).map(|(_, depth)| Drag::Lift { point, axis, start: p[axis], sign, press_y: mouse[1], per_px: self.camera.per_pixel(depth, size[1]) })
    }

    /// Keyboard camera, while the pointer is over the 3D view (see
    /// [`view3d::KeyCamera`]); the orbit turns about the selected lap point.
    fn camera_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let centre = self.doc.selection().and_then(|i| self.doc.layout.points.get(i)).map_or(self.camera.target, |p| [p.x, p.y, p.z]);
        if self.view3d.keys.fly(ctx, &mut self.camera, &mut self.free_camera, self.view3d.fly_speed, centre, self.drag.is_some(), self.view3d.flying) && self.free_camera {
            self.view3d.swing = None;
            view3d::camera_moved(ctx);
        }
    }

}

/// Boundary edges of a triangle group: edges used by exactly one triangle
/// (shared vertices are bit-identical, as `surface_polygons` builds them).
pub fn outline(tris: &[Tri]) -> Vec<(V3, V3)> {
    type Key = [u32; 3];
    let key = |p: V3| -> Key { p.map(f32::to_bits) };
    let mut edges: std::collections::HashMap<(Key, Key), (V3, V3, u32)> = std::collections::HashMap::new();
    for tri in tris {
        for (a, b) in [(tri.v[0], tri.v[1]), (tri.v[1], tri.v[2]), (tri.v[2], tri.v[0])] {
            let (ka, kb) = (key(a), key(b));
            let k = if ka <= kb { (ka, kb) } else { (kb, ka) };
            edges.entry(k).or_insert((a, b, 0)).2 += 1;
        }
    }
    edges.into_values().filter(|e| e.2 == 1).map(|(a, b, _)| (a, b)).collect()
}

/// Rows for the sizes of a tube that grows or narrows along its length (grid
/// rows of [`fields`]); whether one was changed. A tunnel has none.
fn size_fields(ui: &mut egui::Ui, section: &mut gx_track::generate::ShapeSection) -> bool {
    use gx_track::generate::{MAX_RADIUS, Shape, TubeSize};
    if matches!(section.shape, Shape::Tunnel { .. } | Shape::Road) {
        return false;
    }
    let half = matches!(section.shape, Shape::HalfPipe { .. });
    let (mut changed, mut remove) = (false, None);
    for k in 0..section.sizes.len() {
        // (Each stays between its neighbours.)
        let least = k.checked_sub(1).map_or(0.0, |j| section.sizes[j].at) * 100.0;
        let most = section.sizes.get(k + 1).map_or(1.0, |s| s.at) * 100.0;
        let size = &mut section.sizes[k];
        ui.label("Size").on_hover_text("How big the tube is at one place of it. It eases from each size to the next; two sizes at one place make a step");
        ui.horizontal_wrapped(|ui| {
            let mut at = size.at * 100.0;
            if ui.add(egui::DragValue::new(&mut at).speed(0.5).range(least..=most).max_decimals(1).prefix("at ").suffix(" %")).on_hover_text("Where, from the tube's start (0) to its end (100)").changed() {
                size.at = (at / 100.0).clamp(0.0, 1.0);
                changed = true;
            }
            changed |= ui.add(egui::DragValue::new(&mut size.radius).speed(1.0).range(10.0..=MAX_RADIUS).max_decimals(1).prefix("r ")).on_hover_text("Radius there").changed();
            if half {
                let mut depth = size.depth.unwrap_or(1.0) * 100.0;
                if ui.add(egui::DragValue::new(&mut depth).speed(1.0).range(0.0..=150.0).max_decimals(0).prefix("depth ").suffix(" %")).on_hover_text("How deep it is: 100 % is round, 0 % flat road").changed() {
                    size.depth = (depth != 100.0).then_some(depth / 100.0);
                    changed = true;
                }
                let mut closed = size.closed.unwrap_or(0.5) * 100.0;
                if ui.add(egui::DragValue::new(&mut closed).speed(1.0).range(50.0..=100.0).max_decimals(0).prefix("closed ").suffix(" %")).on_hover_text("How much of the circle there is: 50 % is half a pipe, 100 % a whole one").changed() {
                    size.closed = (closed != 50.0).then_some(closed / 100.0);
                    changed = true;
                }
            }
            changed |= ui.check(&mut size.straight, "straight").on_hover_text("Go straight to the next size, not eased").changed();
            if ui.small_button("🗑").on_hover_text("Remove this size").clicked() {
                remove = Some(k);
            }
        });
        ui.end_row();
    }
    if let Some(k) = remove {
        section.sizes.remove(k);
        changed = true;
        // One left is one size all along.
        if let [last] = section.sizes[..]
            && last.depth.is_none()
            && last.closed.is_none()
        {
            section.shape = section.shape.sized(last.radius);
            section.sizes.clear();
        }
    }
    ui.label("");
    if ui.small_button("+ Size").on_hover_text("Let the tube grow, narrow or step along its length").clicked() {
        let own = TubeSize { at: 0.0, radius: section.shape.radius().unwrap_or(60.0), depth: None, closed: None, straight: false };
        match section.sizes.last().copied() {
            None => section.sizes = vec![own, TubeSize { at: 0.5, radius: (own.radius * 1.5).min(MAX_RADIUS), ..own }, TubeSize { at: 1.0, ..own }],
            // In the middle of the widest space between two.
            Some(last) => {
                let mut ends: Vec<TubeSize> = section.sizes.clone();
                ends.insert(0, TubeSize { at: 0.0, ..section.sizes[0] });
                ends.push(TubeSize { at: 1.0, ..last });
                let widest = (0..ends.len() - 1).max_by(|&a, &b| (ends[a + 1].at - ends[a].at).total_cmp(&(ends[b + 1].at - ends[b].at))).unwrap_or(0);
                let (a, b) = (ends[widest], ends[widest + 1]);
                section.sizes.insert(widest, TubeSize { at: (a.at + b.at) / 2.0, radius: (a.radius + b.radius) / 2.0, ..a });
            }
        }
        changed = true;
    }
    ui.end_row();
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    mod ease;
    mod ground;
    mod share;
    mod strip;

    fn layout() -> Layout {
        serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap()
    }

    /// A TrackTab over `layout` with a synchronous preview (no ISO, no worker).
    fn test_tab(layout: Layout) -> TrackTab {
        let dir = tempfile::tempdir().unwrap().keep();
        std::fs::create_dir(dir.join("template")).unwrap();
        std::fs::write(dir.join("template/project.json"), "{}").unwrap();
        std::fs::write(dir.join("layout.json"), serde_json::to_string(&layout).unwrap()).unwrap();
        let workspace = TrackWorkspace::open(&dir).unwrap();
        let mut tab = TrackTab {
            workspace,
            retail_iso: PathBuf::new(),
            designer: Default::default(),
            doc: LayoutDoc::new(layout.clone()),
            camera: Camera::framing([-200.0, 550.0, -1400.0], [1300.0, 750.0, 1000.0]),
            slot: 9,
            cameras: Vec::new(),
            preview: PreviewState::default(),
            preview_rx: None,
            requested: 0,
            last_edit: Instant::now(),
            drag: None,
            hover: None,
            effects: None,
            gl: Default::default(),
            test_target: crate::dolphin::TestTarget::Pc,
            paths: Default::default(),
            wants_paths: false,
            mods_dir: None,
            last_build_report: None,
            controls: crate::dolphin::Controls::Adapter,
            controls_loaded: false,
            build_rx: None,
            session: None,
            status: String::new(),
            framed: true,
            free_camera: false,
            view3d: view3d::ViewState::default(),
            recovery: None,
            autosaved: (Instant::now(), 0),
            view_rect: None,
            timeline_geometry: None,
            timeline: timeline_ui::TimelineState::default(),
            lens: None,
            meshes: HashMap::new(),
            mesh_loading: None,
            mesh_failed: HashSet::new(),
            mesh_revision: 0,
            textured_meshes: HashMap::new(),
            tex_mesh_loading: None,
            tex_mesh_failed: HashSet::new(),
            tex_mesh_revision: 0,
            object_tex_view: Default::default(),
            sky: Default::default(),
            course: Default::default(),
            road_art: Default::default(),
            moving_tex_view: Default::default(),
            library: None,
            objects: Vec::new(),
            object_space: crate::object_xform::TransformSpace::World,
            object_pivot: crate::object_xform::PivotMode::SharedCenter,
            asset_drag: None,
            nudge_at: None,
            seen_travels: 0,
            draw: None,
            draw_refusal: None,
            road_draw: None,
            road_put_away: None,
            failure: String::new(),
            first_lap: first_lap::FirstLap { raced: true, ..Default::default() },
            join: None,
            notices_open: false,
            goals_open: false,
            import: None,
            to_normal: None,
            bar: None,
            mode: Default::default(),
            chosen: Default::default(),
            pointer_lap: None,
            pointer: None,
            focus: Default::default(),
            whole_road: None,
            group: None,
            shapes: Default::default(),
            shapes_preview: None,
            guide_anchor: None,
            guides: Default::default(),
            guides_changed: false,
            pack_export: Default::default(),
            object_tris_cache: None,
            placed: None,
            studio_open: false,
            studio_section: Default::default(),
            studio: Default::default(),
            stamp: None,
            paint_brush: None,
            placing: None,
            eyedropper: false,
            stamp_align_default: true,
            stamp_rand_default: false,
            paint_full_width_default: true,
            array_dialog: None,
            in_course_open: false,
            file_dialog_rx: None,
            look_rx: None,
            saved_at: None,
            stored_views: [None; 9],
            test_entry: Default::default(),
            rows: Rows::All,
            side: SideTab::default(),
            side_right: SideTab::Filter,
            folded: [false; 2],
            open_side: None,
            side_was_auto: false,
            lap_was_open: false,
            patched_profile: None,
            gap_closing: None,
            route_gap_closing: None,
            areas: Vec::new(),
            cursor_across: None,
            keep_builds: KEEP_BUILDS,
            rivals: 29,
            muted: false,
            dock: Default::default(),
            stored_dock: Default::default(),
            settings: None,
            user_keys: Vec::new(),
            prefs: prefs::Prefs::default(),
            stored_filter: filter::FilterState::default().to_json(),
            filter: Default::default(),
        };
        apply_preview(&mut tab.preview, compute_preview(0, &layout, None, &[]));
        tab
    }

    /// Every kind of number in the example tracks, replaced by hostile ones:
    /// the editor still draws a frame of each, in time and without a crash.
    #[test]
    fn a_track_with_wild_numbers_still_draws() {
        fn leaves(v: &serde_json::Value, path: &str, out: &mut Vec<String>) {
            match v {
                serde_json::Value::Number(_) => out.push(path.to_owned()),
                serde_json::Value::Array(list) => list.iter().enumerate().for_each(|(i, v)| leaves(v, &format!("{path}/{i}"), out)),
                serde_json::Value::Object(map) => map.iter().for_each(|(k, v)| leaves(v, &format!("{path}/{k}"), out)),
                _ => {}
            }
        }
        let running = Arc::new(std::sync::Mutex::new((String::new(), Instant::now())));
        // (It ends with the test: slower ones may still be running after it.)
        let watched = Arc::downgrade(&running);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let Some(watched) = watched.upgrade() else { return };
            let now = watched.lock().unwrap();
            if now.1.elapsed() > Duration::from_secs(60) {
                eprintln!("hangs: {}", now.0);
                std::process::abort();
            }
        });
        let mut seen = HashSet::new();
        let mut drawn = 0;
        for text in [
            include_str!("../../../examples/layouts/demo-effects.json"),
            include_str!("../../../examples/layouts/demo-branches.json"),
            include_str!("../../../examples/layouts/demo-gaps.json"),
            include_str!("../../../examples/layouts/demo-profiles.json"),
            include_str!("../../../examples/layouts/demo-rails.json"),
        ] {
            let mut full: Layout = serde_json::from_str(text).unwrap();
            full.scenery.push(serde_json::from_value(serde_json::json!({ "model": "//host/share/a.glb", "position": [0.0, 0.0, 0.0], "yaw": 1.0, "scale": 1.0,
                "behavior": { "animation": { "enabled": true, "duration_frames": 60.0, "keyframes": [{ "frame": 0.0 }, { "frame": 30.0 }] } } })).unwrap());
            let value = serde_json::to_value(&full).unwrap();
            let mut paths = Vec::new();
            leaves(&value, "", &mut paths);
            for path in paths {
                let kind: String = path.split('/').filter(|p| p.parse::<usize>().is_err()).collect::<Vec<_>>().join("/");
                if !seen.insert(kind) {
                    continue;
                }
                for wild in [1e30, -1e30, 1e9, 0.0, 255.0] {
                    let mut value = value.clone();
                    *value.pointer_mut(&path).unwrap() = if wild == 255.0 { serde_json::json!(255) } else { serde_json::json!(wild) };
                    let Ok(layout) = serde_json::from_value::<Layout>(value) else { continue };
                    *running.lock().unwrap() = (format!("{path} = {wild}"), Instant::now());
                    let ctx = egui::Context::default();
                    let mut tab = test_tab(layout);
                    assert!(tab.placed_assets().iter().all(|a| !a.label().contains("host")), "no share is looked at");
                    frame(&ctx, &mut tab, vec![]);
                    tab.studio_open = true;
                    frame(&ctx, &mut tab, vec![]);
                    let took = running.lock().unwrap().1.elapsed();
                    if took > Duration::from_secs(2) {
                        eprintln!("slow: {path} = {wild}: {took:?}");
                    }
                    drawn += 1;
                    let _ = std::fs::remove_dir_all(tab.workspace.root());
                }
            }
        }
        assert!(drawn > 150, "{drawn}");
    }

    /// One frame of `tab` with `events`, at 1400x900.
    fn frame(ctx: &egui::Context, tab: &mut TrackTab, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| tab.ui(ctx));
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    fn frame_with(ctx: &egui::Context, tab: &mut TrackTab, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        let events = events
            .into_iter()
            .map(|e| match e {
                egui::Event::PointerButton { pos, button, pressed, .. } => egui::Event::PointerButton { pos, button, pressed, modifiers },
                egui::Event::Key { key, physical_key, pressed, repeat, .. } => egui::Event::Key { key, physical_key, pressed, repeat, modifiers },
                other => other,
            })
            .collect();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| tab.ui(ctx));
    }

    #[test]
    fn side_panels_fold_to_a_strip_and_give_the_view_their_width() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.dock.of_mut(tab.mode).put(SideTab::Filter, dock::Place::Right);
        let view = |ctx: &egui::Context, tab: &mut TrackTab| {
            frame(ctx, tab, vec![]);
            frame(ctx, tab, vec![]);
            ctx.available_rect()
        };
        let open = view(&ctx, &mut tab);
        tab.folded = [true, false];
        let left = view(&ctx, &mut tab);
        assert!(left.left() < 40.0 && open.left() - left.left() > 200.0 && (left.right() - open.right()).abs() < 1.0, "{open:?} {left:?}");
        tab.folded = [true, true];
        let both = view(&ctx, &mut tab);
        assert!(both.right() > 1400.0 - 40.0 && both.width() > open.width() + 400.0, "{open:?} {both:?}");
        // The strip's first button opens the panel again.
        let at = egui::pos2(left.left() / 2.0, both.top() + 12.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut tab, vec![button(at, true)]);
        frame(&ctx, &mut tab, vec![button(at, false)]);
        assert_eq!(tab.folded, [false, true]);
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
    }

    #[test]
    fn a_shifted_key_pressed_within_one_frame_is_not_the_plain_key() {
        let (ctx, mut tab) = (egui::Context::default(), test_tab(layout()));
        frame(&ctx, &mut tab, vec![]);
        let quick = egui::Event::Key { key: egui::Key::P, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT };
        // (Shift is up again when the frame is drawn.)
        let _ = ctx.run(egui::RawInput { events: vec![quick], ..Default::default() }, |ctx| tab.ui(ctx));
        assert!(tab.view3d.sim.is_some() && tab.view3d.play.is_none());
    }

    /// Click at `pos` (press and release in one frame each) with `modifiers`.
    fn click(ctx: &egui::Context, tab: &mut TrackTab, pos: egui::Pos2, modifiers: egui::Modifiers) {
        frame_with(ctx, tab, vec![egui::Event::PointerMoved(pos), button(pos, true)], modifiers);
        frame_with(ctx, tab, vec![button(pos, false)], modifiers);
    }

    /// Let a second pass, so the next click is not a double or triple click.
    fn pause(ctx: &egui::Context, tab: &mut TrackTab) {
        for _ in 0..60 {
            frame(ctx, tab, vec![]);
        }
    }

    /// A tab over a plain lap with no items, its strip laid out, snap off.
    fn timeline_tab() -> (egui::Context, TrackTab) {
        let ctx = egui::Context::default();
        let mut l = layout();
        l.effects = Default::default();
        let mut tab = test_tab(l);
        tab.timeline.snap = false;
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        (ctx, tab)
    }

    const NONE: egui::Modifiers = egui::Modifiers::NONE;

    /// Where the strip is.
    fn strip(tab: &TrackTab) -> StripMap {
        tab.timeline_geometry.clone().expect("the strip is laid out")
    }

    /// `d` along item `id`'s road (on a branch's: counted on from its fork),
    /// at the item's height on the strip.
    fn on(tab: &TrackTab, id: EffectRef, d: f32) -> egui::Pos2 {
        let map = strip(tab);
        let (_, axis, y) = map.items.iter().find(|i| i.0 == id).expect("the item is on the strip");
        egui::pos2(axis.x(d), *y)
    }

    /// An empty spot of the strip's pads row (0) or road row (1), `d` along the lap.
    fn bare(tab: &TrackTab, row: usize, d: f32) -> egui::Pos2 {
        let map = strip(tab);
        egui::pos2(map.axis.x(d), map.empty[row])
    }

    fn ruler(tab: &TrackTab, d: f32) -> egui::Pos2 {
        let map = strip(tab);
        egui::pos2(map.axis.x(d), map.ruler)
    }

    /// A tab with one branch (from lap 1000), previewed.
    fn branch_tab() -> (egui::Context, TrackTab) {
        let ctx = egui::Context::default();
        let mut l = layout();
        l.effects = Default::default();
        let mut tab = test_tab(l);
        tab.timeline.snap = false;
        tab.doc.add_branch_at(1000.0).unwrap();
        tab.doc.select_effect(None);
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        for _ in 0..3 {
            frame(&ctx, &mut tab, vec![]);
        }
        (ctx, tab)
    }

    /// Re-run the preview for the current layout (tests have no worker).
    fn repreview(tab: &mut TrackTab, revision: u64) {
        apply_preview(&mut tab.preview, compute_preview(revision, &tab.doc.layout, None, &[]));
    }

    #[test]
    fn what_is_on_a_branchs_road_is_added_dragged_and_removed_on_its_bar() {
        let (ctx, mut tab) = branch_tab();
        let length = tab.route_length(0).unwrap();
        let fork = tab.doc.layout.branches[0].from;
        let bar = EffectRef::Branch(0);
        // The bar runs from fork to merge, whatever the length of the road itself.
        let scale = strip(&tab).axis.x(tab.doc.layout.branches[0].to) - on(&tab, bar, fork).x;
        assert!(scale > 20.0 && length > 0.0);
        let along = |tab: &TrackTab, d: f32| -> egui::Pos2 {
            let b = &tab.doc.layout.branches[0];
            on(tab, EffectRef::Branch(0), b.from + d * (b.to - b.from) / length)
        };
        // A click on it puts the cursor on that road; the lap's is left alone.
        let spot = along(&tab, 150.0);
        click(&ctx, &mut tab, spot, NONE);
        assert_eq!((tab.timeline.route, tab.timeline.cursor), (Some(0), None));
        assert_eq!(tab.doc.effect(), Some(bar));
        assert!(tab.timeline.route_cursor.is_some_and(|c| (c - fork - 150.0).abs() < 10.0), "{:?}", tab.timeline.route_cursor);
        // So that is where a pad goes.
        tab.run_command("add.boost").unwrap();
        let dash = tab.doc.layout.branches[0].effects.dash.clone();
        assert_eq!(dash.len(), 1, "{}", tab.status);
        assert!((dash[0].at - 150.0).abs() < 10.0, "{}", dash[0].at);
        assert!(tab.doc.layout.effects.dash.is_empty(), "not a lap pad");
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteDash(0, 0)));
        // Off that road nothing is added; rails and profiles only where the two roads are apart.
        let route = Some((0, fork, length));
        for off in [fork - 60.0, fork + length + 60.0] {
            assert!(tab.add_default(timeline::LaneKind::RouteBoost, off, route).unwrap_err().contains("off the branch's road"));
        }
        let apart = tab.preview.routes[0].apart.expect("the roads part");
        assert!(apart.0 > 20.0 && apart.1 < length - 20.0, "{apart:?}");
        assert!(tab.add_default(timeline::LaneKind::RouteRails, fork + apart.0 / 2.0, route).unwrap_err().contains("apart"));
        tab.add_default(timeline::LaneKind::RouteRecover, fork + 300.0, route).unwrap();
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteRecover(0, 0)));
        let strip = tab.doc.layout.branches[0].effects.recover[0].clone();
        assert!((strip.from - 300.0).abs() < 1.0 && strip.to - strip.from == 150.0, "{strip:?}");
        // Drag the boost pad 200 along: its distance from the fork follows.
        pause(&ctx, &mut tab);
        let pad = EffectRef::RouteDash(0, 0);
        let d0 = tab.doc.layout.branches[0].effects.dash[0].at;
        let (press, to) = (on(&tab, pad, fork + d0), on(&tab, pad, fork + d0 + 200.0));
        drag(&ctx, &mut tab, press, to, NONE);
        let d1 = tab.doc.layout.branches[0].effects.dash[0].at;
        assert!((d1 - d0 - 200.0).abs() < 12.0, "{d0} -> {d1}");
        // Dragged far right it stops at route B's end.
        pause(&ctx, &mut tab);
        let press = on(&tab, pad, fork + d1);
        let past = egui::pos2(along(&tab, length).x + 300.0, press.y);
        drag(&ctx, &mut tab, press, past, NONE);
        let d2 = tab.doc.layout.branches[0].effects.dash[0].at;
        assert!(d2 <= length && d2 > length - 30.0, "{d2} of {length}");
        // The edited layout still builds, with the pads on route B.
        repreview(&mut tab, 9);
        assert!(tab.preview.issues.iter().all(|i| i.severity != gx_track::layout::Severity::Error), "{:?}", tab.preview.issues);
        // Moving the branch keeps its pads' distances from the fork.
        let mut branch = tab.doc.layout.branches[0].clone();
        (branch.from, branch.to) = (branch.from + 100.0, branch.to + 100.0);
        tab.doc.set_branch(0, branch).unwrap();
        assert_eq!(tab.doc.layout.branches[0].effects.dash[0].at, d2);
        // Delete removes the selected pad only.
        tab.doc.select_effect(Some(EffectRef::RouteRecover(0, 0)));
        tab.doc.remove_selected();
        assert!(tab.doc.layout.branches[0].effects.recover.is_empty());
        assert_eq!(tab.doc.layout.branches[0].effects.dash.len(), 1);
        // Duplicate stays on route B; copy and paste return to it.
        tab.doc.select_effect(Some(EffectRef::RouteDash(0, 0)));
        tab.doc.nudge_selected(-400.0, 5700.0);
        tab.doc.duplicate_selected();
        assert_eq!(tab.doc.layout.branches[0].effects.dash.len(), 2);
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteDash(0, 1)));
        tab.doc.copy_selected();
        let fork = tab.doc.layout.branches[0].from;
        tab.doc.paste_at(fork + 60.0);
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteDash(0, 2)));
        assert!((tab.doc.layout.branches[0].effects.dash[2].at - 70.0).abs() < 0.01, "its start (centre − 10) at 60 from the fork");
        assert!(tab.doc.layout.effects.dash.is_empty());
        // Deleting the branch takes its pads and the selection with it, and
        // the cursor falls back to the lap.
        tab.doc.remove_items(&[EffectRef::Branch(0)]);
        assert!(tab.doc.layout.branches.is_empty() && tab.doc.selected().is_empty());
        repreview(&mut tab, 10);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.timeline.route, None);
    }

    #[test]
    fn rails_stretches_are_added_and_resized_on_a_branchs_bar() {
        let (ctx, mut tab) = branch_tab();
        let length = tab.route_length(0).unwrap();
        let fork = tab.doc.layout.branches[0].from;
        let middle = (length / 2.0 - 100.0).round();
        tab.add_default(timeline::LaneKind::RouteRails, fork + middle, Some((0, fork, length))).unwrap();
        frame(&ctx, &mut tab, vec![]);
        let rails = tab.doc.layout.branches[0].rails.clone();
        assert_eq!(rails.len(), 1, "{}", tab.status);
        assert!((rails[0].from - middle).abs() < 10.0 && rails[0].to - rails[0].from == 200.0 && rails[0].rails == Rails::None, "{rails:?}");
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteRail(0, 0)));
        assert!(tab.doc.layout.rails.is_empty(), "not a lap rail stretch");
        // The layout builds: route B loses its rails on a run of nodes.
        repreview(&mut tab, 5);
        assert!(tab.preview.issues.iter().all(|i| i.severity != gx_track::layout::Severity::Error), "{:?}", tab.preview.issues);
        let track = tab.doc.layout.track().unwrap();
        assert!(track.runs().iter().any(|r| r.stage.routes.iter().flatten().any(|b| b.rails == Rails::None)));
        // Drag its end 40 further.
        let id = EffectRef::RouteRail(0, 0);
        let end = tab.doc.layout.branches[0].rails[0].to;
        frame(&ctx, &mut tab, vec![]);
        let (press, to) = (on(&tab, id, fork + end) - egui::vec2(1.0, 0.0), on(&tab, id, fork + end + 40.0) - egui::vec2(1.0, 0.0));
        drag(&ctx, &mut tab, press, to, NONE);
        let after = tab.doc.layout.branches[0].rails[0];
        assert!((after.to - end - 40.0).abs() < 8.0 && after.from == rails[0].from, "{after:?}");
        // Removing the branch's item leaves the branch.
        tab.doc.remove_selected();
        assert!(tab.doc.layout.branches[0].rails.is_empty() && tab.doc.layout.branches.len() == 1);
    }

    #[test]
    fn route_b_profiles_are_added_and_previewed_raised() {
        let (_, mut tab) = branch_tab();
        let length = tab.route_length(0).unwrap();
        let fork = tab.doc.layout.branches[0].from;
        let from = (length / 2.0 - 150.0).round();
        tab.add_default(timeline::LaneKind::RouteProfiles, fork + from, Some((0, fork, length))).unwrap();
        let profiles = tab.doc.layout.branches[0].profiles.clone();
        assert_eq!(profiles.len(), 1, "{}", tab.status);
        assert!((profiles[0].from - from).abs() < 10.0 && profiles[0].to - profiles[0].from == 300.0, "{profiles:?}");
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteProfile(0, 0)));
        assert!(tab.doc.layout.profiles.is_empty(), "not a lap profile");
        repreview(&mut tab, 5);
        assert!(tab.preview.issues.iter().all(|i| i.severity != gx_track::layout::Severity::Error), "{:?}", tab.preview.issues);
        assert!(tab.doc.layout.track().unwrap().runs().iter().any(|r| r.stage.routes.iter().flatten().any(|b| b.profile.is_some())));
        tab.doc.remove_selected();
        assert!(tab.doc.layout.branches[0].profiles.is_empty());
    }

    #[test]
    fn route_b_tube_sections_are_added() {
        let ctx = egui::Context::default();
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        l.branches.truncate(1);
        let mut tab = test_tab(l);
        tab.timeline.snap = false;
        for _ in 0..3 {
            frame(&ctx, &mut tab, vec![]);
        }
        let fork = tab.doc.layout.branches[0].from;
        let apart = tab.preview.routes[0].apart.unwrap();
        let route = Some((0, fork, tab.route_length(0).unwrap()));
        // A little into the part where the roads are apart.
        tab.add_default(timeline::LaneKind::RouteShape, fork + apart.0 + 60.0, route).unwrap();
        let sections = tab.doc.layout.branches[0].sections.clone();
        assert_eq!(sections.len(), 1, "{}", tab.status);
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteSection(0, 0)));
        assert!(tab.doc.layout.sections.is_empty(), "not a lap tube section");
        // Its entry ramp (two 100-unit stages) starts at the click.
        assert!((sections[0].from - 200.0 - apart.0 - 60.0).abs() < 12.0 && sections[0].to - sections[0].from == 200.0, "{sections:?} for apart {apart:?}");
        repreview(&mut tab, 5);
        assert!(tab.preview.issues.iter().all(|i| i.severity != gx_track::layout::Severity::Error), "{:?}", tab.preview.issues);
        let track = tab.doc.layout.track().unwrap();
        assert_eq!(track.runs().iter().filter(|r| r.stage.routes.iter().flatten().any(|b| b.kind != gx_track::generate::StageKind::Road)).count(), 5);
        // In the overlap near the fork a tube is refused.
        let refused = tab.add_default(timeline::LaneKind::RouteShape, fork + apart.0 / 2.0, route).unwrap_err();
        assert_eq!(tab.doc.layout.branches[0].sections.len(), 1);
        assert!(refused.contains("apart"), "{refused}");
    }

    #[test]
    fn route_b_pads_are_picked_dragged_and_added_in_3d() {
        let (ctx, mut tab) = branch_tab();
        let length = tab.route_length(0).unwrap();
        // A spot on route B whose screen position is clear of every control
        // point (their handles win over pads).
        // Look at the branch from close by.
        let (lo, hi) = tab.preview.routes[0].samples.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), s| {
            (std::array::from_fn(|i| lo[i].min(s.centre[i])), std::array::from_fn(|i| hi[i].max(s.centre[i])))
        });
        tab.camera = Camera::framing(lo, hi);
        frame(&ctx, &mut tab, vec![]);
        let start = {
            let rect = tab.view_rect.unwrap();
            let size = [rect.width(), rect.height()];
            let points: Vec<[f32; 2]> = tab
                .route_points()
                .iter()
                .map(|r| r.2)
                .chain(tab.doc.layout.points.iter().map(|p| [p.x, p.y, p.z]))
                .filter_map(|p| tab.camera.project(p, size).map(|(px, _)| px))
                .collect();
            let samples = &tab.preview.routes[0].samples;
            let clear = |d: f32| {
                samples.iter().filter(|s| (s.distance - d).abs() < 15.0).all(|s| {
                    let px = tab.camera.project(s.centre, size).map(|(px, _)| px).unwrap();
                    points.iter().all(|p| (p[0] - px[0]).hypot(p[1] - px[1]) > 16.0)
                })
            };
            (4..36).map(|i| length * i as f32 / 40.0).find(|&d| clear(d)).expect("a clear stretch of route B")
        };
        tab.doc.add_route_clip(0, Clip::Dash(DashPlate { at: start, lateral: 0.0, length: 20.0, width: 20.0, hidden: false })).unwrap();
        tab.doc.select_effect(None);
        repreview(&mut tab, 2);
        frame(&ctx, &mut tab, vec![]);
        // (The view is laid out again when the timeline flips routes.)
        let on_route = |tab: &TrackTab, d: f32| -> egui::Pos2 {
            let rect = tab.view_rect.unwrap();
            let size = [rect.width(), rect.height()];
            let samples = &tab.preview.routes[0].samples;
            let s = samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap();
            let (px, _) = tab.camera.project(s.centre, size).unwrap();
            rect.min + egui::vec2(px[0], px[1])
        };
        // Hovering the pad finds it; a click selects it.
        let press = on_route(&tab, start);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(press)]);
        assert_eq!(tab.hover, Some(Hover::Effect(EffectRef::RouteDash(0, 0))));
        assert_eq!(tab.timeline.route, None);
        click(&ctx, &mut tab, press, NONE);
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteDash(0, 0)));
        assert_eq!(tab.timeline.route, Some(0), "the timeline flips to the pad's route");
        // Dragged 80 further along route B, it follows the pointer there.
        pause(&ctx, &mut tab);
        let press = on_route(&tab, start);
        let to = on_route(&tab, start + 80.0);
        assert!((to - press).length() > 8.0, "the drag is visible on screen");
        drag(&ctx, &mut tab, press, to, NONE);
        let at = tab.doc.layout.branches[0].effects.dash[0].at;
        assert!((at - start - 80.0).abs() < 16.0, "{at} from {}", start);
        assert!(tab.doc.layout.effects.dash.is_empty());
        assert!(tab.doc.undo(), "one undo step");
        assert_eq!(tab.doc.layout.branches[0].effects.dash[0].at, start);
        // Right-click on route B's road (off the pad) offers pads there.
        pause(&ctx, &mut tab);
        let spot = on_route(&tab, start + 200.0);
        let secondary = |pressed| egui::Event::PointerButton { pos: spot, button: egui::PointerButton::Secondary, pressed, modifiers: NONE };
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(spot), secondary(true)]);
        frame(&ctx, &mut tab, vec![secondary(false)]);
        assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Route(0, d)) if (d - start - 200.0).abs() < 16.0), "{:?}", tab.timeline.menu);
    }

    fn route_px(tab: &TrackTab, k: usize, f: f32) -> egui::Pos2 {
        let rect = tab.view_rect.unwrap();
        let samples = &tab.preview.routes.iter().find(|r| r.k == k).expect("route samples").samples;
        let s = &samples[((samples.len() - 1) as f32 * f) as usize];
        let (px, _) = tab.camera.project(s.centre, [rect.width(), rect.height()]).unwrap();
        rect.min + egui::vec2(px[0], px[1])
    }

    #[test]
    fn a_branchs_pads_are_drawn_on_route_b_and_edited_in_its_panel() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.effect_groups().iter().all(|g| g.0.branch().is_none()));
        let length = tab.route_length(0).expect("route B previewed");
        // The panel's pad rows show for the selected branch.
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("+ Boost pad on B") && text.contains("at the merge"), "{text}");
        let mut branch = tab.doc.layout.branches[0].clone();
        branch.effects.dash.push(gx_track::generate::DashPlate { at: length / 2.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        tab.doc.set_branch(0, branch.clone()).unwrap();
        apply_preview(&mut tab.preview, compute_preview(2, &tab.doc.layout, None, &[]));
        let samples = tab.preview.routes[0].samples.clone();
        let mid = samples.iter().min_by(|a, b| (a.distance - length / 2.0).abs().total_cmp(&(b.distance - length / 2.0).abs())).unwrap().centre;
        let groups: Vec<_> = tab.effect_groups().iter().filter(|g| g.0.branch().is_some()).cloned().collect();
        assert_eq!(groups.iter().map(|g| g.0).collect::<Vec<_>>(), [EffectRef::RouteDash(0, 0)]);
        let tris = groups[0].1.clone();
        assert!(!tris.is_empty() && tris.iter().all(|t| t.decal));
        assert!(tris.iter().flat_map(|t| t.v).all(|v| (0..3).map(|i| (v[i] - mid[i]).powi(2)).sum::<f32>().sqrt() < 25.0), "the pad lies at route B's middle");
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("Boost"));
        // Past route B's end the layout is refused with a reason.
        branch.effects.dash[0].at = length + 100.0;
        tab.doc.set_branch(0, branch).unwrap();
        let result = compute_preview(3, &tab.doc.layout, None, &[]);
        assert!(result.issues.iter().any(|i| i.message.contains("branch effects")), "{:?}", result.issues);
    }

    #[test]
    fn route_b_is_outlined_and_clicking_its_road_selects_the_branch() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.preview.routes.len(), 1);
        tab.doc.select_effect(None);
        // (Nothing selected, the side panel takes its own width first.)
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // On route B's road away from the lap road and between its points
        // (halfway along there is a route point, which a click would pick).
        let at = route_px(&tab, 0, 0.36);
        assert!(tab.hover_at(None, &[], [at.x - tab.view_rect.unwrap().min.x, at.y - tab.view_rect.unwrap().min.y], [tab.view_rect.unwrap().width(), tab.view_rect.unwrap().height()]).is_none_or(|h| matches!(h, Hover::Effect(_))), "not on a point");
        let rect = tab.view_rect.unwrap();
        let size = [rect.width(), rect.height()];
        let local = [at.x - rect.min.x, at.y - rect.min.y];
        assert!(matches!(tab.road_spot(local, size), Some(RoadAt::Route(0, _))));
        click(&ctx, &mut tab, at, NONE);
        assert_eq!(tab.doc.effect(), Some(EffectRef::Branch(0)));
        // The cursor is put there, on the timeline's view of that route; the lap's is left alone.
        let fork = tab.doc.layout.branches[0].from;
        let samples = tab.preview.routes[0].samples.clone();
        let along = |f: f32| samples[((samples.len() - 1) as f32 * f) as usize].distance;
        assert_eq!((tab.timeline.route, tab.timeline.cursor), (Some(0), None), "{rect:?} then {:?}", tab.view_rect);
        let cursor = tab.timeline.route_cursor.expect("a cursor on route B");
        assert!((cursor - fork - along(0.36)).abs() < 30.0, "{cursor} against {}", fork + along(0.36));
        // Shift+click further along: a stretch of route B from the cursor.
        pause(&ctx, &mut tab);
        let further = route_px(&tab, 0, 0.65);
        click(&ctx, &mut tab, further, egui::Modifiers::SHIFT);
        let (from, to) = tab.timeline.route_range.expect("a stretch on route B");
        assert!((from - cursor).abs() < 1.0 && (to - fork - along(0.65)).abs() < 30.0, "{from}..{to}");
        assert_eq!((tab.timeline.range, tab.doc.effect()), (None, Some(EffectRef::Branch(0))));
        // With the cursor on route B, Add boost puts the pad on that route there.
        tab.timeline.route_range = None;
        tab.run_command("add.boost").unwrap();
        let pads = &tab.doc.layout.branches[0].effects.dash;
        assert_eq!((pads.len(), tab.doc.layout.effects.dash.len()), (1, layout().effects.dash.len()), "{}", tab.status);
        assert!((pads[0].at - (cursor - fork)).abs() < 15.0, "{} against {}", pads[0].at, cursor - fork);
        assert!(tab.doc.undo());
        // A route point in front of route B's road still wins.
        pause(&ctx, &mut tab);
        let p = tab.doc.layout.branches[0].points[1];
        let (px, _) = tab.camera.project([p.x, p.y, p.z], size).unwrap();
        click(&ctx, &mut tab, rect.min + egui::vec2(px[0], px[1]), NONE);
        assert_eq!(tab.doc.route_point(), Some((0, 1)));
    }

    #[test]
    fn the_gap_command_opens_a_gap_in_a_branchs_road_when_the_cursor_is_on_it() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![]);
        let fork = tab.doc.layout.branches[0].from;
        let (apart_from, apart_to) = tab.preview.routes[0].apart.expect("the roads part");
        let middle = (apart_from + apart_to) / 2.0;
        let steps = tab.doc.history().len();
        // A stretch marked on route B (the timeline shows that route).
        tab.timeline.route = Some(0);
        tab.timeline.route_cursor = Some(fork + middle - 60.0);
        tab.timeline.route_range = Some((fork + middle - 60.0, fork + middle + 60.0));
        tab.run_command("road.gap").unwrap();
        let gaps = tab.doc.layout.branches[0].gaps.clone();
        assert!(gaps.len() == 1 && (gaps[0].from - (middle - 60.0)).abs() < 0.01 && (gaps[0].to - (middle + 60.0)).abs() < 0.01, "{gaps:?} {}", tab.status);
        assert!(tab.doc.layout.gaps.is_empty() && tab.doc.history().len() == steps + 1 && tab.status.contains("branch B1"), "{}", tab.status);
        // It previews and builds; the branch's rows list it.
        let result = compute_preview(2, &tab.doc.layout, None, &[]);
        assert!(result.issues.iter().all(|i| i.severity != gx_track::layout::Severity::Error), "{:?}", result.issues);
        tab.doc.select_effect(Some(EffectRef::Branch(0)));
        tab.show_tab(SideTab::Filter);
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("+ Gap on B"));
        // Refused with the reason, and nothing left behind: at the fork
        // (the roads overlap there), and over the first gap.
        let before = tab.doc.layout.clone();
        tab.timeline.route_range = None;
        tab.timeline.route_cursor = Some(fork);
        let refused = tab.run_command("road.gap").unwrap_err();
        assert!(refused.contains("no gap there") && tab.doc.layout == before, "{refused}");
        assert!(tab.doc.add_route_gap(0, middle, middle + 150.0).unwrap_err().contains("overlap"));
        assert!(tab.doc.undo() && tab.doc.layout.branches[0].gaps.is_empty());
    }

    #[test]
    fn a_stretch_marked_on_a_branchs_road_opens_the_filter_on_what_lies_there() {
        use gx_track::generate::{DashPlate, GapSection};
        use crate::track_tab::commands::Mode;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![]);
        let length = tab.preview.routes[0].samples.last().unwrap().distance;
        let mut branch = tab.doc.layout.branches[0].clone();
        let pad = |at: f32| DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false };
        branch.effects.dash = vec![pad(length * 0.2), pad(length * 0.5)];
        branch.gaps = vec![GapSection { from: length * 0.45, to: length * 0.45 + 120.0 }];
        tab.doc.set_branch(0, branch).unwrap();
        apply_preview(&mut tab.preview, compute_preview(2, &tab.doc.layout, None, &[]));
        tab.filter.open = vec![crate::track_tab::filter::Group::Points, crate::track_tab::filter::Group::Boosts];
        // Click the branch's road, then Shift+click further along.
        tab.click_route_road(0, length * 0.4, false);
        tab.click_route_road(0, length * 0.7, true);
        assert_eq!(tab.doc.effect(), Some(EffectRef::Branch(0)));
        let text = frame_text(&ctx, &mut tab, vec![]);
        // (A new grid is laid out unseen for a frame.)
        drop(text);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        // The Outliner is up, the other groups are shut, and the branch is
        // open on that stretch: the pad and the gap there, not the pad before it.
        assert!(tab.tab_shown(SideTab::Filter) && tab.filter.open == [crate::track_tab::filter::Group::Branches], "{:?}", tab.filter.open);
        assert_eq!(tab.stretch_items(), [EffectRef::Branch(0), EffectRef::RouteDash(0, 1)]);
        assert!(text.contains("On branch B1,") && text.contains("· 1 item(s)") && text.contains("Branches · 1 of 1"), "{text}");
        assert!(text.contains("at 3") && !text.contains("at 1") && text.contains("120 long"), "{text}");
        assert!(!text.contains("Route B's points"), "only what lies on the stretch");
        // The stretch put the editor in Surface mode: G is still the gap
        // there (and in Track mode, for a cursor alone), not dirt.
        assert_eq!(tab.mode, Mode::Surface);
        for mode in [Mode::Track, Mode::Surface] {
            assert_eq!(tab.key_of(mode, "road.gap"), "G");
        }
        // A right-click inside the stretch has the stretch's menu, outside
        // it the road's own — not the branch item's.
        pause(&ctx, &mut tab);
        // (Spots by distance from the fork, clear of route B's nodes, which have their own menu.)
        let spot = |tab: &TrackTab, d: f32| {
            let samples = &tab.preview.routes[0].samples;
            let i = (0..samples.len()).min_by(|&a, &b| (samples[a].distance - d).abs().total_cmp(&(samples[b].distance - d).abs())).unwrap();
            route_px(tab, 0, i as f32 / (samples.len() - 1) as f32)
        };
        let clear = |tab: &mut TrackTab, range: std::ops::Range<usize>| {
            let rect = tab.view_rect.unwrap();
            let size = [rect.width(), rect.height()];
            let spots: Vec<egui::Pos2> = range.step_by(5).map(|d| spot(tab, d as f32)).collect();
            spots
                .into_iter()
                .find(|p| {
                    let local = [p.x - rect.min.x, p.y - rect.min.y];
                    matches!(tab.hover_at(None, &[], local, size), None | Some(Hover::Effect(EffectRef::Branch(_)))) && matches!(tab.road_spot(local, size), Some(RoadAt::Route(..)))
                })
                .expect("a clear spot on route B")
        };
        // (Closer in, so nodes and gap ends do not cover the road between them.)
        {
            let samples = &tab.preview.routes[0].samples;
            let c = samples.iter().min_by(|a, b| (a.distance - 480.0).abs().total_cmp(&(b.distance - 480.0).abs())).unwrap().centre;
            let r = 160.0;
            tab.camera = Camera::framing([c[0] - r, c[1] - r, c[2] - r], [c[0] + r, c[1] + r, c[2] + r]);
            frame(&ctx, &mut tab, vec![]);
        }
        let at = clear(&mut tab, 455..500);
        let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        // (Not `right_click`: its Escape also clears the selection.)
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at), right(at, true)]);
        frame(&ctx, &mut tab, vec![right(at, false)]);
        assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::RouteRange(0, ..))), "{:?}", tab.timeline.menu);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Make this stretch") && text.contains("Open a gap over it") && text.contains("Clear the stretch"), "{text}");
        let at = clear(&mut tab, 505..600);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at), right(at, true)]);
        frame(&ctx, &mut tab, vec![right(at, false)]);
        assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Route(0, _))), "{:?}", tab.timeline.menu);
        // A node of the branch's road has the node's menu.
        // (The last node: the second sits under the gap's near end.)
        let p = tab.doc.layout.branches[0].points[3];
        let rect = tab.view_rect.unwrap();
        let (px, _) = tab.camera.project([p.x, p.y, p.z], [rect.width(), rect.height()]).unwrap();
        let at = rect.min + egui::vec2(px[0], px[1]);
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at), right(at, true)]);
        frame(&ctx, &mut tab, vec![right(at, false)]);
        assert_eq!(tab.timeline.menu, Some(timeline_ui::MenuTarget::RoutePoint(0, 3)), "hover {:?}", tab.hover);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Add node after") && text.contains("Bank (") && text.contains("Delete point") && text.contains("Put the cursor here"), "{text}");
        // The gap's two ends are ringed nodes; dragging the far one slides it along the branch's road.
        let ends = tab.route_gap_ends();
        assert_eq!(ends.iter().map(|e| (e.0, e.1, e.2)).collect::<Vec<_>>(), [(0, 0, false), (0, 0, true)]);
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        pause(&ctx, &mut tab);
        let rect = tab.view_rect.unwrap();
        let (px, _) = tab.camera.project(ends[1].3, [rect.width(), rect.height()]).unwrap();
        let (press, to, steps) = (rect.min + egui::vec2(px[0], px[1]), spot(&tab, 470.0), tab.doc.history().len());
        let was = tab.doc.layout.branches[0].gaps[0];
        drag(&ctx, &mut tab, press, to, NONE);
        let now = tab.doc.layout.branches[0].gaps[0];
        assert!(now.from == was.from && (now.to - 470.0).abs() < 12.0 && tab.doc.history().len() == steps + 1, "{was:?} -> {now:?} {}", tab.status);
        // A jump plate on the stretch is one of its items and has a row.
        tab.doc.add_route_clip(0, crate::items::Clip::Surface(gx_track::generate::SurfacePatch { layer: gx_formats::coli_layout::SURFACE_JUMP, from: length * 0.6, to: length * 0.6 + 40.0, lateral: 0.0, width: 40.0, hidden: false })).unwrap();
        assert!(tab.route_items_on(0, length * 0.4, length * 0.7).contains(&EffectRef::RouteSurface(0, 0)));
        // Show all: the stretch is cleared and everything is listed again.
        tab.timeline.route_range = None;
        assert!(tab.stretch_items().is_empty() && tab.listed_route_stretch(0).is_none());
    }

    #[test]
    fn ctrl_drag_on_the_road_marks_an_area_that_is_filled_from_its_menu() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // A place on the road: `d` along, `lateral` across.
        let px = |tab: &TrackTab, d: f32, lateral: f32| {
            let rect = tab.view_rect.unwrap();
            let track = tab.samples().unwrap();
            let s = track.1.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap();
            let r = s.half_width * lateral;
            let (p, _) = tab.camera.project([s.centre[0] + s.right[0] * r, s.centre[1] + s.right[1] * r, s.centre[2] + s.right[2] * r], [rect.width(), rect.height()]).unwrap();
            rect.min + egui::vec2(p[0], p[1])
        };
        // Close in on the road at 3000, from above, so the road has width on screen.
        let c = tab.samples().unwrap().1.iter().min_by(|a, b| (a.distance - 3100.0).abs().total_cmp(&(b.distance - 3100.0).abs())).unwrap().centre;
        let r = 140.0;
        tab.camera = Camera::framing([c[0] - r, c[1] - r, c[2] - r], [c[0] + r, c[1] + r, c[2] + r]);
        frame(&ctx, &mut tab, vec![]);
        // A click puts the cursor there and remembers where across.
        let at = px(&tab, 3000.0, 0.5);
        click(&ctx, &mut tab, at, NONE);
        let across = tab.cursor_across.expect("the cursor's place across");
        assert!(across.0.is_none() && (across.1 - 0.5).abs() < 0.15 && tab.timeline.cursor.is_some_and(|c| (c - 3000.0).abs() < 12.0), "{across:?} {:?}", tab.timeline.cursor);
        assert_eq!(tab.cursor_across_lines().len(), 1);
        // A boost pad added at the cursor lies there across the road, in one undo step.
        let steps = tab.doc.history().len();
        tab.run_command("add.boost").unwrap();
        let pad = tab.doc.layout.effects.dash.last().unwrap().clone();
        assert!((pad.lateral - across.1).abs() < 1e-6 && tab.doc.history().len() == steps + 1, "{pad:?}");
        // Ctrl+drag over the road's right half marks an area.
        pause(&ctx, &mut tab);
        let (from, to) = (px(&tab, 3060.0, 0.1), px(&tab, 3180.0, 0.8));
        drag(&ctx, &mut tab, from, to, egui::Modifiers::COMMAND);
        let area = *tab.areas.first().expect("an area");
        assert_eq!(tab.areas.len(), 1);
        assert!(area.route.is_none() && (area.from - 3060.0).abs() < 12.0 && (area.to - 3180.0).abs() < 12.0 && (area.left - 0.1).abs() < 0.15 && (area.right - 0.8).abs() < 0.15, "{area:?}");
        assert!(tab.area_lines().len() > 4);
        // Ctrl+Shift+drag adds a second area; Ctrl+drag alone starts again with one.
        pause(&ctx, &mut tab);
        let (a, b) = (px(&tab, 3200.0, -0.8), px(&tab, 3240.0, -0.2));
        drag(&ctx, &mut tab, a, b, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
        assert!(tab.areas.len() == 2 && tab.areas[0] == area && tab.areas[1].right < 0.0, "{:?}", tab.areas);
        // Filled with boost pads, an area is covered edge to edge.
        let pads = TrackTab::area_pads(&tab.areas[0], 48.0);
        let (long, wide) = (tab.areas[0].to - tab.areas[0].from, (tab.areas[0].right - tab.areas[0].left) * 48.0);
        let covered: f32 = pads.iter().map(|clip| match clip { crate::items::Clip::Dash(pad) => pad.length * pad.width, _ => 0.0 }).sum();
        assert!(pads.len() >= 4 && (covered - long * wide).abs() < 1.0, "{} pads cover {covered} of {}", pads.len(), long * wide);
        // A right-click inside it has the area's menu; outside, the road's.
        pause(&ctx, &mut tab);
        let right = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        let inside = px(&tab, 3120.0, 0.45);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(inside), right(inside, true)]);
        frame(&ctx, &mut tab, vec![right(inside, false)]);
        assert_eq!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Area));
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Fill with") && text.contains("Select what lies in it") && text.contains("Clear the area"), "{text}");
        // Filled with ice: one patch exactly its size; then it lies in the area.
        let half = tab.samples().unwrap().1[0].half_width;
        let patch = crate::items::Clip::Surface(gx_track::generate::SurfacePatch { layer: gx_formats::coli_layout::SURFACE_SLIP, from: area.from, to: area.to, lateral: (area.left + area.right) / 2.0, width: (area.right - area.left) * half, hidden: false });
        tab.doc.add_clip(patch).unwrap();
        let k = tab.doc.layout.effects.surfaces.len() - 1;
        assert!(tab.area_items(&area).contains(&EffectRef::Surface(k)), "{:?}", tab.area_items(&area));
        assert!(!tab.area_items(&area).contains(&EffectRef::Dash(tab.doc.layout.effects.dash.len() - 1)), "the pad at 3000 is before it");
        // A plain click on the road clears the area.
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        pause(&ctx, &mut tab);
        let at = px(&tab, 3000.0, 0.0);
        click(&ctx, &mut tab, at, NONE);
        assert!(tab.areas.is_empty());
    }

    #[test]
    fn a_road_is_split_at_any_spot_by_a_node_put_on_the_curve_there() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let shape = |l: &Layout| gx_track::layout::road_path(&l.points, false, l.spline, l.width, 4.0).unwrap();
        let before = tab.doc.layout.clone();
        let whole = gx_track::layout::road_path(&before.points, true, before.spline, before.width, 4.0).unwrap();
        // No node is at lap 3010: C with the cursor there splits the road at that spot.
        tab.timeline.cursor = Some(3010.0);
        let steps = tab.doc.history().len();
        tab.run_command("road.cut").unwrap();
        let l = tab.doc.layout.clone();
        assert!(l.open && l.points.len() == before.points.len() + 2 && tab.doc.history().len() == steps + 1, "{} points, {}", l.points.len(), tab.status);
        // The road keeps its shape: every place of the old lap is still on the split road.
        let now = shape(&l);
        let apart = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
        let moved = whole.samples.iter().map(|old| now.samples.iter().map(|new| apart(&old.position, &new.position)).fold(f32::MAX, f32::min)).fold(0.0, f32::max);
        assert!(moved < 4.0 && (now.length - whole.length).abs() < 4.0, "moved {moved}, {} against {}", now.length, whole.length);
        // Its two ends are where the cursor was.
        let spot = tab.preview.track.as_ref().map(|t| t.1.iter().min_by(|a, b| (a.distance - 3010.0).abs().total_cmp(&(b.distance - 3010.0).abs())).unwrap().centre);
        let (first, last) = (l.points[0], l.points[l.points.len() - 1]);
        if let Some(spot) = spot {
            assert!(apart(&[first.x, first.y, first.z], &spot) < 6.0 && apart(&[last.x, last.y, last.z], &spot) < 6.0, "{first:?} {last:?} {spot:?}");
        }
        // The open road is split again in its middle: the far part becomes a road of its own.
        let (count, roads) = (l.points.len(), l.roads.len());
        tab.split_here(RoadId::Lap, now.length / 2.0 + 3.0, false).unwrap();
        let l = &tab.doc.layout;
        assert!(l.roads.len() == roads + 1 && l.points.len() + l.roads[roads].points.len() == count + 2, "{}", tab.status);
        // At a node that is already there no node is added.
        let at = gx_track::layout::road_path(&l.points, false, l.spline, l.width, 4.0).unwrap().point_distances[1];
        let count = l.points.len() + l.roads.iter().map(|r| r.points.len()).sum::<usize>();
        tab.split_here(RoadId::Lap, at, false).unwrap();
        let l = &tab.doc.layout;
        assert_eq!(l.points.len() + l.roads.iter().map(|r| r.points.len()).sum::<usize>(), count + 1, "only the split's shared point");
        // Off the road: refused.
        assert!(tab.split_here(RoadId::Lap, 1.0e7, false).is_err());
    }

    #[test]
    fn a_selected_route_point_has_the_gizmo_and_bank_ring() {
        use crate::branch_edit::route_forward;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        tab.doc.select_route_point(0, 1);
        frame(&ctx, &mut tab, vec![]);
        let rect = tab.view_rect.unwrap();
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let before = tab.doc.layout.branches[0].points[1];
        let origin = [before.x, before.y, before.z];
        let gizmo = Gizmo::new(&tab.camera, origin, route_forward(&tab.doc.layout.branches[0].points, 1, [0.0, 0.0, -1.0]), size).unwrap();
        // The x arrow: grab it 70% out and pull further out along it.
        let o = tab.camera.project(origin, size).unwrap().0;
        let e = tab.camera.project(gizmo.axis_end(0), size).unwrap().0;
        let grab = at([o[0] + 0.7 * (e[0] - o[0]), o[1] + 0.7 * (e[1] - o[1])]);
        let pull = egui::vec2(e[0] - o[0], e[1] - o[1]).normalized() * 40.0;
        drag(&ctx, &mut tab, grab, grab + pull, NONE);
        let moved = tab.doc.layout.branches[0].points[1];
        assert!(moved.x > before.x + 5.0 && moved.y == before.y && moved.z == before.z, "{before:?} → {moved:?}");
        assert!(tab.doc.undo() && tab.doc.layout.branches[0].points[1] == before, "one undo step");
        // The bank ring: drag along it.
        pause(&ctx, &mut tab);
        tab.doc.select_route_point(0, 1);
        frame(&ctx, &mut tab, vec![]);
        let ring: Vec<[f32; 2]> = gizmo.ring_points(48).into_iter().filter_map(|p| tab.camera.project(p, size)).map(|(px, _)| px).collect();
        let (a, b) = (ring[0], ring[3]);
        drag(&ctx, &mut tab, at(a), at(a) + egui::vec2(b[0] - a[0], b[1] - a[1]) * 2.0, NONE);
        let banked = tab.doc.layout.branches[0].points[1];
        assert!(banked.bank != before.bank && (banked.x, banked.y, banked.z) == (before.x, before.y, before.z), "{banked:?}");
    }

    #[test]
    fn double_clicks_add_and_insert_route_points() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![]);
        // Ctrl+double-click route B halfway (along it) between its points 1 and 2.
        let samples = tab.preview.routes[0].samples.clone();
        let along = |p: gx_track::generate::RoutePoint| {
            let d = |s: &RoadSample| (0..3).map(|k| (s.centre[k] - [p.x, p.y, p.z][k]).powi(2)).sum::<f32>();
            samples.iter().min_by(|a, b| d(a).total_cmp(&d(b))).unwrap().distance
        };
        let points = &tab.doc.layout.branches[0].points;
        let mid = (along(points[1]) + along(points[2])) / 2.0;
        let f = mid / samples.last().unwrap().distance;
        // Close over route B so its points are far apart on screen.
        let c = samples[((samples.len() - 1) as f32 * f) as usize].centre;
        tab.camera = Camera::looking([c[0], c[1] + 350.0, c[2] + 150.0], c, 0.8);
        frame(&ctx, &mut tab, vec![]);
        let at = route_px(&tab, 0, f);
        click(&ctx, &mut tab, at, egui::Modifiers::COMMAND);
        click(&ctx, &mut tab, at, egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout.branches[0].points.len(), 5, "{}", tab.status);
        assert_eq!(tab.doc.route_point(), Some((0, 2)));
        assert!(tab.doc.undo());
        // Double-click empty ground after selecting route point 3: appended after it, at its height.
        pause(&ctx, &mut tab);
        tab.doc.select_route_point(0, 3);
        frame(&ctx, &mut tab, vec![]);
        let y = tab.doc.layout.branches[0].points[3].y;
        let corner = tab.view_rect.unwrap().left_bottom() + egui::vec2(40.0, -40.0);
        click(&ctx, &mut tab, corner, NONE);
        click(&ctx, &mut tab, corner, NONE);
        assert_eq!(tab.doc.layout.branches[0].points.len(), 5, "{}", tab.status);
        assert_eq!((tab.doc.route_point(), tab.doc.layout.branches[0].points[4].y), (Some((0, 4)), y));
        // With a main point picked last, the ground double-click still adds a main point.
        let n = tab.doc.layout.points.len();
        pause(&ctx, &mut tab);
        tab.doc.select_point(Some(1));
        frame(&ctx, &mut tab, vec![]);
        // Another corner: the appended route point now lies under the first.
        let other = tab.view_rect.unwrap().right_bottom() + egui::vec2(-40.0, -40.0);
        click(&ctx, &mut tab, other, NONE);
        click(&ctx, &mut tab, other, NONE);
        assert_eq!(tab.doc.layout.points.len(), n + 1, "{}", tab.status);
    }

    #[test]
    fn a_branch_is_drawn_fork_points_merge_and_is_one_undo_step() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let size = [view.width(), view.height()];
        let over = egui::Event::PointerMoved(view.center());
        // B over the view starts drawing; Esc cancels.
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::B)]);
        assert!(tab.draw.is_some());
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::Escape)]);
        assert!(tab.draw.is_none());
        // Draw: fork at 1000, four points 260 to the right, Backspace one, then merges.
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::B)]);
        let at = road_px(&tab, 1000.0);
        click(&ctx, &mut tab, at, NONE);
        pause(&ctx, &mut tab);
        assert!(tab.draw.as_ref().unwrap().fork.is_some(), "{}", tab.status);
        let beside = |tab: &TrackTab, d: f32| {
            let track = tab.samples().unwrap();
            let s = track.1.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap();
            let fork = track.1.iter().min_by(|a, b| (a.distance - 1000.0).abs().total_cmp(&(b.distance - 1000.0).abs())).unwrap();
            let y = tab.draw.as_ref().and_then(|dr| dr.points.last().map(|p| p.y)).unwrap_or(fork.centre[1]);
            let p = [s.centre[0] + s.right[0] * 260.0, y, s.centre[2] + s.right[2] * 260.0];
            let (px, _) = tab.camera.project(p, size).unwrap();
            view.min + egui::vec2(px[0], px[1])
        };
        for d in [1120.0, 1270.0, 1420.0, 1480.0] {
            let at = beside(&tab, d);
            click(&ctx, &mut tab, at, NONE);
            pause(&ctx, &mut tab);
        }
        assert_eq!(tab.draw.as_ref().unwrap().points.len(), 4, "{}", tab.status);
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::Backspace)]);
        assert_eq!(tab.draw.as_ref().unwrap().points.len(), 3);
        // A plain drag orbits and places nothing.
        drag(&ctx, &mut tab, view.center(), view.center() + egui::vec2(30.0, 0.0), NONE);
        assert_eq!(tab.draw.as_ref().unwrap().points.len(), 3);
        pause(&ctx, &mut tab);
        let at = road_px(&tab, 700.0);
        click(&ctx, &mut tab, at, NONE);
        assert!(tab.draw.is_some() && tab.status.contains("after the fork"), "{}", tab.status);
        pause(&ctx, &mut tab);
        let depth = tab.doc.history().len();
        let at = road_px(&tab, 1550.0);
        click(&ctx, &mut tab, at, NONE);
        assert!(tab.draw.is_none(), "{}", tab.status);
        assert_eq!(tab.doc.layout.branches.len(), 1);
        assert_eq!(tab.doc.effect(), Some(EffectRef::Branch(0)));
        assert_eq!(tab.doc.history().len(), depth + 1);
        assert!(tab.doc.layout.track().is_ok());
        assert!(tab.doc.undo() && tab.doc.layout.branches.is_empty());
    }

    #[test]
    fn stale_route_samples_are_ignored_after_a_failed_preview_and_a_delete() {
        let branches: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        let ctx = egui::Context::default();
        let mut tab = test_tab(branches);
        tab.reset_camera();
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.preview.routes.len(), 2);
        let old = route_px(&tab, 1, 0.5);
        // Break branch 1 so the preview fails (the last good routes stay), then delete branch 0.
        let mut b = tab.doc.layout.branches[1].clone();
        b.to = b.from + 100.0;
        tab.doc.set_branch(1, b).unwrap();
        apply_preview(&mut tab.preview, compute_preview(9, &tab.doc.layout, None, &[]));
        tab.doc.remove_items(&[EffectRef::Branch(0)]);
        assert_eq!(tab.doc.layout.branches.len(), 1);
        // Ctrl+double-click the ghost of old route B 1: no panic, nothing changes.
        let before = tab.doc.layout.clone();
        click(&ctx, &mut tab, old, egui::Modifiers::COMMAND);
        click(&ctx, &mut tab, old, egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout, before);
        let rect = tab.view_rect.unwrap();
        let spot = tab.road_spot([old.x - rect.min.x, old.y - rect.min.y], [rect.width(), rect.height()]);
        assert!(!matches!(spot, Some(RoadAt::Route(..))), "{spot:?}");
    }

    #[test]
    fn double_clicking_the_ground_while_drawing_places_one_point() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(view.center()), key(egui::Key::B)]);
        let at = road_px(&tab, 1000.0);
        click(&ctx, &mut tab, at, NONE);
        pause(&ctx, &mut tab);
        let corner = view.left_bottom() + egui::vec2(40.0, -40.0);
        click(&ctx, &mut tab, corner, NONE);
        click(&ctx, &mut tab, corner, NONE);
        assert_eq!(tab.draw.as_ref().unwrap().points.len(), 1, "{}", tab.status);
    }

    #[test]
    fn delete_while_drawing_drops_a_draft_point_not_the_selection() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let over = egui::Event::PointerMoved(view.center());
        let n = tab.doc.layout.points.len();
        tab.doc.select_point(Some(2));
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::B)]);
        let at = road_px(&tab, 1000.0);
        click(&ctx, &mut tab, at, NONE);
        pause(&ctx, &mut tab);
        click(&ctx, &mut tab, view.left_bottom() + egui::vec2(40.0, -40.0), NONE);
        assert_eq!(tab.draw.as_ref().unwrap().points.len(), 1);
        frame(&ctx, &mut tab, vec![over, key(egui::Key::Delete)]);
        assert_eq!(tab.doc.layout.points.len(), n, "the lap keeps its points");
        assert_eq!(tab.draw.as_ref().unwrap().points.len(), 0, "Delete acts like Backspace");
    }

    /// Every text drawn in one frame of `tab` with `events`, joined by newlines.
    fn frame_text(ctx: &egui::Context, tab: &mut TrackTab, events: Vec<egui::Event>) -> String {
        frame_text_in(ctx, tab, events, 900.0)
    }

    /// The text of a window `height` tall (a long panel shows only what fits).
    fn frame_text_in(ctx: &egui::Context, tab: &mut TrackTab, events: Vec<egui::Event>, height: f32) -> String {
        fn collect(shape: &egui::Shape, out: &mut String) {
            match shape {
                egui::Shape::Text(t) => {
                    out.push_str(t.galley.text());
                    out.push('\n');
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, height))),
            events,
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| tab.ui(ctx));
        let mut text = String::new();
        output.shapes.iter().for_each(|s| collect(&s.shape, &mut text));
        text
    }

    /// Where a button (or any text) that reads `label` was drawn.
    fn text_at(ctx: &egui::Context, tab: &mut TrackTab, label: &str) -> egui::Pos2 {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))), ..Default::default() };
        let output = ctx.run(input, |ctx| tab.ui(ctx));
        output.shapes.iter().find_map(|s| find(&s.shape, label)).unwrap_or_else(|| panic!("no {label:?} on screen"))
    }

    #[test]
    fn drawing_shows_a_controls_box_with_the_current_step_and_refusals() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let over = egui::Event::PointerMoved(view.center());
        assert!(!frame_text(&ctx, &mut tab, vec![over.clone()]).contains("Esc: cancel"));
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::B)]);
        let text = frame_text(&ctx, &mut tab, vec![over.clone()]);
        for line in ["Drawing a branch", "Click the road where it leaves", "Click the ground to add route B points", "Click the road where it rejoins — this finishes the branch", "Esc: cancel"] {
            assert!(text.contains(line), "{line:?} missing from:\n{text}");
        }
        assert!(text.contains("▶ 1"), "step 1 is current:\n{text}");
        let at = road_px(&tab, 1000.0);
        click(&ctx, &mut tab, at, NONE);
        pause(&ctx, &mut tab);
        click(&ctx, &mut tab, view.left_bottom() + egui::vec2(40.0, -40.0), NONE);
        pause(&ctx, &mut tab);
        assert!(frame_text(&ctx, &mut tab, vec![over.clone()]).contains("▶ 3"), "a point placed: rejoin (or more points) is next");
        let at = road_px(&tab, 700.0);
        click(&ctx, &mut tab, at, NONE);
        let text = frame_text(&ctx, &mut tab, vec![over]);
        assert!(text.contains("the merge must come after the fork"), "the refusal shows in the box:\n{text}");
    }

    #[test]
    fn route_points_drag_on_the_ground_and_delete_alone() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let px = |tab: &TrackTab, i: usize| {
            let rect = tab.view_rect.unwrap();
            let p = tab.doc.layout.branches[0].points[i];
            let (px, _) = tab.camera.project([p.x, p.y, p.z], [rect.width(), rect.height()]).unwrap();
            rect.min + egui::vec2(px[0], px[1])
        };
        let before = tab.doc.layout.branches[0].points[1];
        let from = px(&tab, 1);
        drag(&ctx, &mut tab, from, from + egui::vec2(40.0, 0.0), NONE);
        let after = tab.doc.layout.branches[0].points[1];
        assert_eq!(tab.doc.route_point(), Some((0, 1)));
        assert_eq!(after.y, before.y, "a plain drag keeps the height");
        assert!((after.x - before.x).abs() + (after.z - before.z).abs() > 5.0, "{before:?} → {after:?}");
        assert!(tab.doc.layout.track().is_ok());
        assert!(tab.doc.undo() && tab.doc.layout.branches[0].points[1] == before, "one undo step");
        // Alt+drag raises it.
        pause(&ctx, &mut tab);
        drag(&ctx, &mut tab, from, from + egui::vec2(0.0, -50.0), egui::Modifiers::ALT);
        let raised = tab.doc.layout.branches[0].points[1];
        assert!(raised.y > before.y && raised.x == before.x && raised.z == before.z, "{raised:?}");
        // Delete removes the picked point only.
        pause(&ctx, &mut tab);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), key(egui::Key::Delete)]);
        assert_eq!((tab.doc.layout.branches.len(), tab.doc.layout.branches[0].points.len()), (1, 3));
    }

    #[test]
    fn ctrl_shift_and_box_select_then_delete_removes_them_all() {
        let (ctx, mut tab) = timeline_tab();
        for at in [800.0, 1600.0, 2400.0, 3200.0] {
            tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Boost, at, 0)).unwrap();
        }
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Recover, 2000.0, 0)).unwrap();
        tab.doc.select_effect(None);
        frame(&ctx, &mut tab, vec![]);
        let spots: Vec<egui::Pos2> = (0..4).map(|k| on(&tab, EffectRef::Dash(k), 800.0 * (k + 1) as f32)).collect();
        let dash = |d: f32| spots[(d / 800.0) as usize - 1];
        click(&ctx, &mut tab, dash(800.0), NONE);
        click(&ctx, &mut tab, dash(2400.0), egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.selected(), [EffectRef::Dash(0), EffectRef::Dash(2)]);
        click(&ctx, &mut tab, dash(2400.0), egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.selected(), [EffectRef::Dash(0)], "Ctrl+click again deselects");
        click(&ctx, &mut tab, dash(3200.0), egui::Modifiers::SHIFT);
        assert_eq!(tab.doc.selected().len(), 4, "Shift+click takes the pads between: {:?}", tab.doc.selected());
        // Ctrl+drag boxes the pads row around 1500..2500.
        tab.doc.select_effect(None);
        let (from, to) = (bare(&tab, 0, 1500.0), bare(&tab, 1, 2500.0) - egui::vec2(0.0, 2.0));
        let ctrl = egui::Modifiers::COMMAND;
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), button(from, true)], ctrl);
        for k in 1..=8 {
            frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))], ctrl);
        }
        frame_with(&ctx, &mut tab, vec![button(to, false)], ctrl);
        let mut boxed = tab.doc.selected().to_vec();
        boxed.sort_by_key(|id| (id.kind(), id.index()));
        assert_eq!(boxed, [EffectRef::Dash(1), EffectRef::Dash(2), EffectRef::Recover(0)]);
        let off = bare(&tab, 0, 100.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(off), key(egui::Key::Delete)]);
        assert_eq!(tab.doc.layout.effects.dash.len(), 2);
        assert!(tab.doc.layout.effects.recover.is_empty());
        assert!(tab.doc.undo() && tab.doc.layout.effects.dash.len() == 4, "one undo step");
    }

    #[test]
    fn a_selection_drags_together_and_h_hides_it_off_the_track() {
        let (ctx, mut tab) = timeline_tab();
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Boost, 1000.0, 0)).unwrap();
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Recover, 2000.0, 0)).unwrap();
        tab.doc.select_all();
        frame(&ctx, &mut tab, vec![]);
        let (from, to) = (on(&tab, EffectRef::Recover(0), 2050.0), on(&tab, EffectRef::Recover(0), 2250.0));
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for k in 1..=8 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))]);
        }
        frame(&ctx, &mut tab, vec![button(to, false)]);
        let moved = tab.doc.layout.effects.dash[0].at - 1000.0;
        assert!((moved - 200.0).abs() < 15.0, "{moved}");
        assert!((tab.doc.layout.effects.recover[0].from - 2000.0 - moved).abs() < 1e-3, "both moved together");
        let after = tab.doc.layout.clone();
        assert!(tab.doc.undo(), "the group drag is one undo step");
        assert_eq!(tab.doc.layout.effects.dash[0].at, 1000.0);
        assert!(tab.doc.redo());
        assert_eq!(tab.doc.layout, after);
        // H hides everything selected; the preview leaves it out; H shows it again.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), key(egui::Key::H)]);
        assert!(tab.doc.layout.effects.dash[0].hidden && tab.doc.layout.effects.recover[0].hidden);
        assert!(tab.doc.layout.active().effects.dash.is_empty());
        assert!(tab.effect_groups().is_empty(), "hidden items are not drawn in 3D");
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), key(egui::Key::H)]);
        assert!(!tab.doc.layout.effects.dash[0].hidden);
    }

    #[test]
    fn dragging_empty_strip_scrolls_and_leaves_items_alone() {
        let (ctx, mut tab) = timeline_tab();
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Boost, 3000.0, 0)).unwrap();
        tab.doc.select_effect(None);
        tab.timeline.view = Some((1000.0, 2000.0));
        frame(&ctx, &mut tab, vec![]);
        let (from, to) = (bare(&tab, 1, 1500.0), bare(&tab, 1, 1300.0));
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for k in 1..=8 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))]);
        }
        frame(&ctx, &mut tab, vec![button(to, false)]);
        let view = tab.timeline.view.unwrap();
        assert!((view.0 - 1200.0).abs() < 15.0 && (view.1 - view.0 - 1000.0).abs() < 1e-2, "dragged 200 left scrolls 200 right: {view:?}");
        assert!(tab.doc.selected().is_empty(), "no box selection");
        assert_eq!(tab.doc.layout.effects.dash[0].at, 3000.0);
    }

    #[test]
    fn a_node_is_added_after_a_branchs_and_a_box_takes_what_it_holds() {
        let (ctx, mut tab) = branch_tab();
        let branch = tab.doc.layout.branches[0].clone();
        let n = branch.points.len();
        assert!(n >= 2);
        tab.doc.select_route_point(0, 0);
        // "Add node after": a node between it and the next, on route B as it is.
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.command_state("road.add_node").is_ok());
        let road: Vec<V3> = live_routes(&tab.preview.routes, &tab.doc.layout).next().unwrap().samples.iter().map(|s| s.centre).collect();
        tab.run_command("road.add_node").unwrap();
        let grown = &tab.doc.layout.branches[0].points;
        assert_eq!((grown.len(), tab.doc.route_point()), (n + 1, Some((0, 1))), "{}", tab.status);
        assert_eq!((grown[0], grown[2]), (branch.points[0], branch.points[1]), "between the two");
        let node = [grown[1].x, grown[1].y, grown[1].z];
        let off = road.iter().map(|c| ((c[0] - node[0]).powi(2) + (c[1] - node[1]).powi(2) + (c[2] - node[2]).powi(2)).sqrt()).fold(f32::MAX, f32::min);
        assert!(off < 0.01, "on the road as it was: {off}");
        assert_eq!(tab.doc.history().len(), 2, "one undo step");
        // After the last node: towards the merge.
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        tab.doc.select_route_point(0, n);
        tab.run_command("road.add_node").unwrap();
        assert_eq!(tab.doc.layout.branches[0].points.len(), n + 2, "{}", tab.status);
    }

    #[test]
    fn a_boost_pad_drags_from_the_lap_road_onto_a_branch_road_and_back() {
        let (ctx, mut tab) = branch_tab();
        // A pad on the lap road, clear of the control points.
        let nodes = tab.preview.markers.points.clone();
        let home = (nodes[3] + nodes[4]) / 2.0;
        tab.doc.add_dash_at(home);
        tab.doc.select_effect(None);
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        frame(&ctx, &mut tab, vec![]);
        let steps = tab.doc.history().len();
        assert_eq!((tab.doc.layout.effects.dash.len(), tab.doc.layout.branches[0].effects.dash.len()), (1, 0));
        // From the lap road onto route B, clear of its nodes.
        let (from, to) = (road_px(&tab, home), route_px(&tab, 0, 0.3));
        drag(&ctx, &mut tab, from, to, NONE);
        assert_eq!((tab.doc.layout.effects.dash.len(), tab.doc.layout.branches[0].effects.dash.len()), (0, 1), "{}", tab.status);
        assert_eq!(tab.doc.effect(), Some(EffectRef::RouteDash(0, 0)));
        assert_eq!(tab.doc.history().len(), steps + 1, "one undo step");
        let length = tab.route_length(0).unwrap();
        let at = tab.doc.layout.branches[0].effects.dash[0].at;
        assert!((at - length * 0.3).abs() < length * 0.15, "where it was dropped: {at} of {length}");
        // And back onto the lap road (the pointer over it while the pad is held).
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let over = road_px(&tab, home);
        let start = tab.doc.layout.branches[0].effects.dash[0].clone();
        tab.drag = Some(Drag::Dash { id: EffectRef::RouteDash(0, 0), start, grab: RoadPosition { distance: at, lateral: 0.0 } });
        tab.carry_pad_across([over.x - view.min.x, over.y - view.min.y], [view.width(), view.height()]);
        assert!(matches!(tab.drag, Some(Drag::Dash { id: EffectRef::Dash(0), .. })), "the drag carries on with the pad on the lap road");
        tab.drag = None;
        assert_eq!((tab.doc.layout.effects.dash.len(), tab.doc.layout.branches[0].effects.dash.len()), (1, 0), "{}", tab.status);
        assert!((tab.doc.layout.effects.dash[0].at - home).abs() < 60.0, "{}", tab.doc.layout.effects.dash[0].at);
    }

    fn key_down(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }
    }

    #[test]
    fn the_side_panel_keeps_its_width_with_item_fields_open() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.select_effects(vec![EffectRef::Dash(0), EffectRef::Recover(0)]);
        let mut widths = Vec::new();
        for _ in 0..6 {
            frame(&ctx, &mut tab, vec![]);
            widths.push(tab.view_rect.unwrap().min.x);
        }
        assert!(widths[2..].windows(2).all(|w| w[0] == w[1]), "the panel must not grow frame by frame: {widths:?}");
        assert!(widths[5] < 420.0, "{widths:?}");
    }

    #[test]
    fn the_assets_group_lists_textures_and_scenery_without_widening_the_panel() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.set_road_texture_ref(Some(TextureRef::Png("road.png".into()))).unwrap();
        tab.doc.set_barrier_texture_ref(Some(TextureRef::Png("missing/barrier.png".into()))).unwrap();
        tab.doc.add_scenery(gx_track::layout::Scenery { model: "tree.glb".into(), position: [80.0, 0.0, -120.0], yaw: 30.0, pitch: 0.0, roll: 0.0, scale: 2.0, scale_xyz: None, bake_collision: false, behavior: Default::default() }).unwrap();
        tab.doc.add_scenery(gx_track::layout::Scenery { model: "/abs/rock.glb".into(), position: [-80.0, 0.0, -120.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, bake_collision: false, behavior: Default::default() }).unwrap();
        std::fs::write(tab.workspace.root().join("road.png"), [0u8; 2048]).unwrap();
        let mut widths = Vec::new();
        for _ in 0..6 {
            frame(&ctx, &mut tab, vec![]);
            widths.push(tab.view_rect.unwrap().min.x);
        }
        assert!(widths[2..].windows(2).all(|w| w[0] == w[1]), "the panel must not grow frame by frame: {widths:?}");
        assert!(widths[5] < 420.0, "{widths:?}");
        // The status line tells found files from missing ones.
        let root = tab.workspace.root().to_path_buf();
        assert!(asset_status(&root, "road.png").text().starts_with("found"));
        assert!(asset_status(&root, "missing/barrier.png").text().contains("not found"));
        assert!(asset_status(&root, "/nonexistent/x.glb").text().contains("not in the track folder"));
        assert!(asset_status(&root, ".").text().contains("not a file"));
        // The layout the panel edits builds (asset problems are not errors here).
        assert!(tab.doc.layout.asset_problems().is_empty());
        assert!(!tab.has_errors());
    }

    #[test]
    fn wasd_orbits_until_a_or_d_then_flies_and_home_resets() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let centre = tab.view_rect.unwrap().center();
        let rmb = |pressed| egui::Event::PointerButton { pos: centre, button: egui::PointerButton::Secondary, pressed, modifiers: NONE };
        // Hold RMB + D strafes right and enters free camera; W flies forward; E rises; Q sinks.
        let (eye, (_, right, _)) = (tab.camera.eye(), tab.camera.basis());
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(centre), rmb(true), key_down(egui::Key::D, true)]);
        for _ in 0..5 {
            frame(&ctx, &mut tab, vec![]);
        }
        frame(&ctx, &mut tab, vec![key_down(egui::Key::D, false), rmb(false)]);
        assert!(tab.free_camera);
        assert!(crate::camera::dot(crate::camera::sub(tab.camera.eye(), eye), right) > 0.0, "RMB+D strafes right");
        let (eye, (forward, _, _)) = (tab.camera.eye(), tab.camera.basis());
        frame(&ctx, &mut tab, vec![rmb(true), key_down(egui::Key::W, true)]);
        for _ in 0..5 {
            frame(&ctx, &mut tab, vec![]);
        }
        frame(&ctx, &mut tab, vec![key_down(egui::Key::W, false), rmb(false)]);
        assert!(crate::camera::dot(crate::camera::sub(tab.camera.eye(), eye), forward) > 0.0, "RMB+W flies forward");
        let y = tab.camera.eye()[1];
        frame(&ctx, &mut tab, vec![rmb(true), key_down(egui::Key::E, true)]);
        for _ in 0..5 {
            frame(&ctx, &mut tab, vec![]);
        }
        frame(&ctx, &mut tab, vec![key_down(egui::Key::E, false), rmb(false)]);
        assert!(tab.camera.eye()[1] > y, "RMB+E rises");
        // Right-mouse drag turns the view about the eye.
        let eye = tab.camera.eye();
        let yaw = tab.camera.yaw;
        let from = tab.view_rect.unwrap().center() + egui::vec2(-200.0, 100.0);
        let rmb_at = |p, pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed, modifiers: NONE };
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), rmb_at(from, true)]);
        for k in 1..=6 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from + egui::vec2(10.0 * k as f32, 0.0))]);
        }
        frame(&ctx, &mut tab, vec![rmb_at(from + egui::vec2(60.0, 0.0), false)]);
        assert_ne!(tab.camera.yaw, yaw);
        assert!(crate::camera::norm_len(crate::camera::sub(tab.camera.eye(), eye)) < 1.0, "free look keeps the eye");
        // Home frames the whole track and orbits again.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(centre), key(egui::Key::Home)]);
        let (min, max) = tab.preview.scene.as_ref().unwrap().bounds.unwrap();
        assert_eq!(tab.camera, Camera::framing(min, max));
        assert!(!tab.free_camera);
    }

    /// Screen position of the road centre at lap distance `d`.
    fn road_px(tab: &TrackTab, d: f32) -> egui::Pos2 {
        let rect = tab.view_rect.unwrap();
        let track = tab.samples().unwrap();
        let s = track.1.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap();
        let (px, _) = tab.camera.project(s.centre, [rect.width(), rect.height()]).unwrap();
        rect.min + egui::vec2(px[0], px[1])
    }

    fn right_click(ctx: &egui::Context, tab: &mut TrackTab, pos: egui::Pos2) {
        let right = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        frame(ctx, tab, vec![egui::Event::PointerMoved(pos), right(true)]);
        frame(ctx, tab, vec![right(false)]);
        frame(ctx, tab, vec![key(egui::Key::Escape)]);
    }

    #[test]
    fn the_goal_and_the_start_go_where_they_are_put() {
        use gx_track::goal::Goal;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        assert!(tab.run_command("goal.here").is_err() && tab.run_command("goal.start_here").is_err(), "nothing says where");
        tab.timeline.cursor = Some(1000.0);
        tab.run_command("goal.here").unwrap();
        assert_eq!(tab.doc.layout.goal, Some(Goal::Line { at: 1000.0 }));
        assert_eq!(tab.doc.history().last().unwrap(), "moved the goal");
        tab.run_command("goal.window").unwrap();
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Start line and goals") && text.contains("One goal is 1 lap"), "{text}");
        // The start line goes to a place with no point: one is put there, and the goal stays where it is on the road.
        let (steps, before) = (tab.doc.history().len(), tab.doc.layout.clone());
        tab.timeline.cursor = Some(400.0);
        tab.run_command("goal.start_here").unwrap();
        assert_eq!(tab.doc.history().len(), steps + 1, "one undo step");
        assert_eq!(tab.doc.layout.points.len(), before.points.len() + 1);
        tab.doc.layout.check_grid_start().unwrap();
        let Some(Goal::Line { at }) = tab.doc.layout.goal else { panic!("{:?}", tab.doc.layout.goal) };
        assert!((at - 600.0).abs() < 8.0, "{at}");
        assert!(tab.doc.undo() && tab.doc.layout == before);
        // A road beside the lap: its end.
        let p = |x, z| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None };
        tab.doc.add_road(vec![p(5000.0, 0.0), p(5000.0, -900.0)]).unwrap();
        tab.doc.select_road_point(0, 0);
        tab.run_command("goal.here").unwrap();
        assert!(tab.doc.layout.goal.is_none() && tab.doc.layout.goal_road() == Some(0));
        // What is shown stays the lap without that road.
        let shown = compute_preview(2, &tab.doc.layout, None, &[]);
        let plain = compute_preview(3, &before, None, &[]);
        let lap = |r: &PreviewResult| r.track.as_ref().map(|t| t.1.last().unwrap().distance);
        assert!(lap(&shown).is_some(), "{:?}", shown.issues);
        assert_eq!(lap(&shown), lap(&plain));
        tab.no_goal().unwrap();
        assert!(!tab.doc.layout.is_one_way());
        // In an in-game course the start stays.
        tab.doc.layout.course = Some(gx_track::course::CourseStart { stage: 7, road: None, converted: None, objects: Vec::new(), known: Default::default() });
        tab.doc.select_point(Some(3));
        assert!(tab.run_command("goal.start_here").unwrap_err().contains("in-game course"));
    }

    #[test]
    fn an_imported_road_takes_the_place_of_the_whole_road_only() {
        let mut mine = layout();
        mine.scenery.push(gx_track::layout::Scenery { model: "rock.glb".into(), position: [1.0, 2.0, 3.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, bake_collision: false, behavior: Default::default() });
        mine.goal = Some(gx_track::goal::Goal::Line { at: 900.0 });
        mine.gaps.push(gx_track::generate::GapSection { from: 700.0, to: 800.0 });
        let mut road = crate::new_track::loop_layout(1600.0, 2600.0, 77.0);
        road.looks.push(gx_track::layout::RoadLook { stage: 25, source_from: 300.0, source_to: 900.0, at: 0.0, reversed: false, hidden: false, laid: None, marks: Vec::new() });
        road.max_nodes = Some(19);
        road.course = Some(gx_track::course::CourseStart { stage: 25, road: None, converted: None, objects: Vec::new(), known: Default::default() });
        let next = road_import::with_road_of(&mine, road.clone(), true);
        assert_eq!((&next.points, next.width, next.looks.len()), (&road.points, 77.0, 1));
        assert_eq!(next.max_nodes, None, "the limit of the slot it came from");
        assert!(next.gaps.is_empty() && next.goal.is_none() && next.course.is_none() && next.effects.is_empty());
        assert_eq!(next.scenery, mine.scenery);
        assert!(road_import::with_road_of(&mine, road.clone(), false).looks.is_empty());
        // A chapter that ends elsewhere brings its goal; one without road
        // models has no look to bring.
        let mut chapter = road.clone();
        chapter.goal = Some(gx_track::goal::Goal::Line { at: 2000.0 });
        chapter.looks[0].stage = 49;
        let next = road_import::with_road_of(&mine, chapter.clone(), true);
        assert!(next.goal == chapter.goal && next.looks.is_empty());
        mine.course = Some(gx_track::course::CourseStart { stage: 7, road: None, converted: None, objects: Vec::new(), known: Default::default() });
        assert_eq!(road_import::with_road_of(&mine, road, true).course.unwrap().stage, 7, "it stands in the surroundings it was in");
    }

    #[test]
    fn clicking_the_road_in_3d_marks_stretches_selects_and_opens_menus() {
        let ctx = egui::Context::default();
        let mut l = layout();
        l.effects = Default::default();
        let mut tab = test_tab(l);
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Recover, 2200.0, 0)).unwrap();
        tab.doc.select_effect(None);
        frame(&ctx, &mut tab, vec![]);
        // Clicks land between control points (they take clicks first).
        // Click: the cursor; Shift+click: a stretch from it.
        let at = road_px(&tab, 900.0);
        click(&ctx, &mut tab, at, NONE);
        assert!(tab.timeline.cursor.is_some_and(|c| (c - 900.0).abs() < 30.0), "{:?}", tab.timeline.cursor);
        pause(&ctx, &mut tab);
        let at = road_px(&tab, 1850.0);
        click(&ctx, &mut tab, at, egui::Modifiers::SHIFT);
        let (from, to) = tab.timeline.range.expect("a stretch");
        assert!((from - 900.0).abs() < 30.0 && (to - 1850.0).abs() < 30.0, "{from} {to}");
        // Right-click inside the stretch: its menu; elsewhere on the road: the road menu.
        let at = road_px(&tab, 1350.0);
        right_click(&ctx, &mut tab, at);
        assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Range(..))), "{:?}", tab.timeline.menu);
        pause(&ctx, &mut tab);
        let at = road_px(&tab, 3000.0);
        right_click(&ctx, &mut tab, at);
        assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Road(d)) if (d - 3000.0).abs() < 30.0), "{:?}", tab.timeline.menu);
        // Ctrl+click the road on the recover strip: selects it. Pick a spot
        // on the strip well clear of every control point on screen.
        pause(&ctx, &mut tab);
        let points: Vec<egui::Pos2> = tab.preview.markers.points.clone().into_iter().map(|d| road_px(&tab, d)).collect();
        let rect = tab.view_rect.unwrap();
        let size = [rect.width(), rect.height()];
        let track = tab.samples().unwrap();
        let on_strip = |p: &egui::Pos2| {
            road_under(&tab.camera, size, [p.x - rect.min.x, p.y - rect.min.y], &track.1).is_some_and(|r| (2205.0..2345.0).contains(&r.distance))
        };
        let at = (0..15)
            .map(|k| road_px(&tab, 2210.0 + 10.0 * k as f32))
            .filter(on_strip)
            .max_by(|a, b| {
                let clear = |p: &egui::Pos2| points.iter().map(|q| q.distance(*p)).fold(f32::INFINITY, f32::min);
                clear(a).total_cmp(&clear(b))
            })
            .unwrap();
        click(&ctx, &mut tab, at, egui::Modifiers::COMMAND);
        assert!(tab.doc.is_selected(EffectRef::Recover(0)), "{:?} {:?}", tab.doc.selected(), tab.hover);
        // "Make this stretch ice" is add_clip of Make::Surface over it.
        let make = timeline_ui::Make::Surface(gx_formats::coli_layout::SURFACE_SLIP);
        tab.doc.add_clip(make.clip(from, to, tab.doc.layout.width)).unwrap();
        let patch = tab.doc.layout.effects.surfaces.last().unwrap();
        assert_eq!((patch.from, patch.to, patch.width), (from, to, tab.doc.layout.width));
    }

    #[test]
    fn ctrl_slows_the_keyboard_camera_to_a_third() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        tab.free_camera = true;
        let centre = tab.view_rect.unwrap().center();
        let over = egui::Event::PointerMoved(centre);
        let rmb = |pressed, modifiers| egui::Event::PointerButton { pos: centre, button: egui::PointerButton::Secondary, pressed, modifiers };
        let mut flown = |modifiers| {
            let eye = tab.camera.eye();
            frame_with(&ctx, &mut tab, vec![over.clone(), rmb(true, modifiers), key_down(egui::Key::W, true)], modifiers);
            for _ in 0..5 {
                frame_with(&ctx, &mut tab, vec![], modifiers);
            }
            frame_with(&ctx, &mut tab, vec![key_down(egui::Key::W, false), rmb(false, modifiers)], modifiers);
            crate::camera::norm_len(crate::camera::sub(tab.camera.eye(), eye))
        };
        let normal = flown(NONE);
        let slow = flown(egui::Modifiers::CTRL);
        let fast = flown(egui::Modifiers::SHIFT);
        assert!((slow / normal - view3d::SLOW).abs() < 0.05, "{normal} vs {slow}");
        assert!((fast / normal - view3d::FAST).abs() < 0.10, "{normal} vs {fast}");
    }

    #[test]
    fn space_rises_shift_sinks_and_ctrl_shortcuts_do_not_fly() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let centre = tab.view_rect.unwrap().center();
        let rmb = |pressed| egui::Event::PointerButton { pos: centre, button: egui::PointerButton::Secondary, pressed, modifiers: NONE };
        let before = tab.camera;
        // Bare Shift or Ctrl+S never moves the camera.
        for _ in 0..10 {
            frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(centre)], egui::Modifiers::SHIFT);
        }
        assert_eq!(tab.camera, before, "bare Shift never sinks the camera");
        frame_with(&ctx, &mut tab, vec![key_down(egui::Key::S, true)], egui::Modifiers::CTRL);
        for _ in 0..10 {
            frame_with(&ctx, &mut tab, vec![], egui::Modifiers::CTRL);
        }
        frame_with(&ctx, &mut tab, vec![key_down(egui::Key::S, false)], egui::Modifiers::CTRL);
        assert_eq!(tab.camera, before, "Ctrl+S is a shortcut, not a move");
        // Hold RMB + E rises straight up, Hold RMB + Q sinks straight down.
        let eye = tab.camera.eye();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(centre), rmb(true), key_down(egui::Key::E, true)]);
        for _ in 0..10 {
            frame(&ctx, &mut tab, vec![]);
        }
        frame(&ctx, &mut tab, vec![key_down(egui::Key::E, false)]);
        let up = tab.camera.eye();
        assert!(tab.free_camera);
        assert!(up[1] > eye[1] + 1.0 && (up[0] - eye[0]).abs() < 1e-3 && (up[2] - eye[2]).abs() < 1e-3, "{eye:?} → {up:?}");
        frame(&ctx, &mut tab, vec![key_down(egui::Key::Q, true)]);
        for _ in 0..10 {
            frame(&ctx, &mut tab, vec![]);
        }
        frame(&ctx, &mut tab, vec![key_down(egui::Key::Q, false), rmb(false)]);
        assert!(tab.camera.eye()[1] < up[1], "RMB+Q sinks");
    }

    #[test]
    fn play_drives_the_lap_and_views_can_be_bookmarked() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let over = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
        // P drives from the cursor; the cursor follows; Esc stops, flying free.
        tab.timeline.cursor = Some(500.0);
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::P)]);
        for _ in 0..30 {
            frame(&ctx, &mut tab, vec![]);
        }
        let d = tab.timeline.cursor.unwrap();
        assert!(d > 500.0 + 0.3 * view3d::PLAY_SPEED, "half a second of driving: {d}");
        let track = tab.samples().unwrap();
        assert_eq!(Some(tab.camera), view3d::chase_camera(&track.1, d, tab.camera.fov_y), "chase camera at the cursor");
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::Escape)]);
        assert!(tab.view3d.play.is_none() && tab.free_camera);
        // Ctrl+1 saves, T goes top-down and back, 1 recalls.
        let saved = tab.camera;
        frame_with(&ctx, &mut tab, vec![over.clone(), key(egui::Key::Num1)], egui::Modifiers::COMMAND);
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::T)]);
        assert!(tab.camera.pitch > 1.5, "looking straight down");
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::T)]);
        assert_eq!(tab.camera, saved, "T again restores");
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::Home)]);
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::Num1)]);
        assert_eq!(tab.camera, saved, "bookmark 1 recalled");
        // The wheel sets the flying speed while free.
        tab.free_camera = true;
        let distance = tab.camera.distance;
        frame(&ctx, &mut tab, vec![over, egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 3.0), modifiers: Default::default() }]);
        pause(&ctx, &mut tab);
        assert!(tab.view3d.fly_speed > 1.0 && tab.camera.distance == distance, "{}", tab.view3d.fly_speed);
    }

    /// Screen position of control point `i`.
    fn point_px(tab: &TrackTab, i: usize) -> egui::Pos2 {
        let rect = tab.view_rect.unwrap();
        let p = tab.doc.layout.points[i];
        let (px, _) = tab.camera.project([p.x, p.y, p.z], [rect.width(), rect.height()]).unwrap();
        rect.min + egui::vec2(px[0], px[1])
    }

    fn drag(ctx: &egui::Context, tab: &mut TrackTab, from: egui::Pos2, to: egui::Pos2, modifiers: egui::Modifiers) {
        frame_with(ctx, tab, vec![egui::Event::PointerMoved(from), button(from, true)], modifiers);
        for k in 1..=8 {
            frame_with(ctx, tab, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))], modifiers);
        }
        frame_with(ctx, tab, vec![button(to, false)], modifiers);
    }

    #[test]
    fn points_drag_on_the_ground_rise_with_alt_and_snap() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let before = tab.doc.layout.points[3];
        let from = point_px(&tab, 3);
        drag(&ctx, &mut tab, from, from + egui::vec2(60.0, 0.0), NONE);
        let after = tab.doc.layout.points[3];
        assert_eq!(tab.doc.selection(), Some(3));
        assert_eq!(after.y, before.y, "a plain drag keeps the height");
        assert!((after.x - before.x).abs() + (after.z - before.z).abs() > 5.0, "moved on the ground: {before:?} → {after:?}");
        assert!(tab.doc.undo() && tab.doc.layout.points[3] == before, "one undo step");
        // Alt+drag up raises it.
        pause(&ctx, &mut tab);
        drag(&ctx, &mut tab, from, from + egui::vec2(0.0, -60.0), egui::Modifiers::ALT);
        let raised = tab.doc.layout.points[3];
        assert!(raised.y > before.y && raised.x == before.x && raised.z == before.z, "{raised:?}");
        tab.doc.undo();
        // With a grid, the dragged point lands on it.
        tab.view3d.point_grid = Some(25.0);
        pause(&ctx, &mut tab);
        drag(&ctx, &mut tab, from, from + egui::vec2(47.0, 13.0), NONE);
        let snapped = tab.doc.layout.points[3];
        assert!(snapped.x % 25.0 == 0.0 && snapped.z % 25.0 == 0.0, "{snapped:?}");
        // Point 0 only rises: it stays on the start line.
        pause(&ctx, &mut tab);
        let start = point_px(&tab, 0);
        drag(&ctx, &mut tab, start, start + egui::vec2(50.0, -40.0), NONE);
        let p0 = tab.doc.layout.points[0];
        assert!(p0.x == 0.0 && p0.z == 0.0);
    }

    #[test]
    fn ctrl_arrows_stand_the_work_plane_up_and_points_drag_on_the_wall() {
        use crate::work_plane::Plane;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let from = point_px(&tab, 3);
        click(&ctx, &mut tab, from, NONE);
        assert_eq!(tab.doc.selection(), Some(3));
        let before = tab.doc.layout.points[3];
        // Ctrl+Up over the view: a wall ahead, through the selected point.
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), key(egui::Key::ArrowUp)], egui::Modifiers::COMMAND);
        let plane = tab.view3d.plane;
        assert_ne!(plane, Plane::Floor);
        let (_, to, _) = tab.view3d.swing.take().expect("the camera swings to face the wall");
        tab.camera = to;
        assert_eq!(tab.camera.target, [before.x, before.y, before.z], "it turns about the selected point");
        let n = plane.normal();
        assert!(tab.camera.basis().0[n].abs() > 0.95, "the camera faces the wall");
        frame(&ctx, &mut tab, vec![]);
        // A drag moves the point on the wall: up the screen is up.
        let from = point_px(&tab, 3);
        drag(&ctx, &mut tab, from, from + egui::vec2(40.0, -60.0), NONE);
        let after = tab.doc.layout.points[3];
        let (at, was) = ([after.x, after.y, after.z], [before.x, before.y, before.z]);
        assert_eq!(at[n], was[n], "off the wall it stays put: {before:?} → {after:?}");
        assert!(after.y > before.y + 5.0, "rose up the wall: {before:?} → {after:?}");
        tab.doc.undo();
        // Alt+drag moves it in and out of the wall instead.
        pause(&ctx, &mut tab);
        drag(&ctx, &mut tab, from, from + egui::vec2(0.0, -60.0), egui::Modifiers::ALT);
        let out = tab.doc.layout.points[3];
        assert_eq!(out.y, before.y);
        assert_ne!([out.x, out.y, out.z][n], was[n], "{out:?}");
        tab.doc.undo();
        // The arrow keys nudge it up the wall.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), key(egui::Key::ArrowUp)]);
        assert_eq!(tab.doc.layout.points[3].y, before.y + 1.0);
        // Ctrl+Down lays the plane back down as the floor.
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), key(egui::Key::ArrowDown)], egui::Modifiers::COMMAND);
        assert_eq!(tab.view3d.plane, Plane::Floor);
    }

    #[test]
    fn shift_click_selects_a_range_and_ctrl_click_one_point() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let before = tab.doc.layout.points.clone();
        let (p2, p5, p8) = (point_px(&tab, 2), point_px(&tab, 5), point_px(&tab, 8));
        click(&ctx, &mut tab, p2, NONE);
        pause(&ctx, &mut tab);
        click(&ctx, &mut tab, p5, egui::Modifiers::SHIFT);
        assert_eq!(tab.group.as_ref().map(|g| g.points.clone()), Some(vec![2, 3, 4, 5]), "{}", tab.status);
        pause(&ctx, &mut tab);
        click(&ctx, &mut tab, p8, egui::Modifiers::COMMAND);
        assert_eq!(tab.group.as_ref().map(|g| g.points.clone()), Some(vec![2, 3, 4, 5, 8]));
        pause(&ctx, &mut tab);
        click(&ctx, &mut tab, p8, egui::Modifiers::COMMAND);
        assert_eq!(tab.group.as_ref().map(|g| g.points.clone()), Some(vec![2, 3, 4, 5]), "Ctrl+click again takes it out");
        pause(&ctx, &mut tab);
        let from = point_px(&tab, 3);
        drag(&ctx, &mut tab, from, from + egui::vec2(60.0, 0.0), NONE);
        let after = tab.doc.layout.points.clone();
        let moved = |i: usize| [after[i].x - before[i].x, after[i].z - before[i].z];
        assert!(moved(2)[0].abs() + moved(2)[1].abs() > 5.0, "{:?}", moved(2));
        assert!((moved(2)[0] - moved(5)[0]).abs() < 1e-2 && (moved(2)[1] - moved(5)[1]).abs() < 1e-2, "all by the same amount");
        assert_eq!(after[1], before[1], "the others stay");
        assert!(tab.doc.undo() && tab.doc.layout.points == before, "one undo step");
        tab.run_command("edit.delete").unwrap();
        assert_eq!(tab.doc.layout.points.len(), before.len() - 4);
        assert!(tab.doc.undo() && tab.doc.layout.points == before, "deleting them is one undo step");
    }

    #[test]
    fn the_shapes_window_previews_then_applies_between_two_points() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let before = tab.doc.layout.clone();
        tab.select_group(gx_track::roads::RoadId::Lap, vec![2, 3, 4, 5]);
        tab.run_command("track.shapes").unwrap();
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.shapes_ghost(tab.shapes_preview).is_empty(), "nothing set: no preview");
        // A piece and a raise: previewed, nothing changed yet.
        tab.shapes.preset = Some(7);
        tab.shapes.piece = gx_track::maneuver::Maneuver::SBend { offset: 300.0, length: 1200.0 };
        tab.shapes.delta = [0.0, 40.0, 0.0];
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.shapes_preview, Some(shapes::Which::All));
        assert!(tab.shapes_ghost(Some(shapes::Which::All)).len() > 20);
        assert_eq!(tab.doc.layout, before, "the preview changes nothing");
        // Apply all: the points between 2 and 5 are the piece, 5 stays put (raised 40).
        tab.apply_shapes(shapes::Which::All).unwrap();
        let after = &tab.doc.layout.points;
        let g = tab.group.clone().unwrap();
        let last = *g.points.last().unwrap();
        assert_eq!((after[last].x, after[last].z), (before.points[5].x, before.points[5].z), "ends on the second point");
        assert_eq!(after[last].y, before.points[5].y + 40.0);
        assert_eq!(after[last + 1], before.points[6], "the rest stays");
        assert!(!tab.shapes.pending(shapes::Which::All), "applied values go back to doing nothing");
        assert!(tab.doc.undo() && tab.doc.layout == before, "one undo step");
        // The starter lap previews from its own section and replaces the lap.
        tab.shapes.lap_touched = true;
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.shapes_preview, Some(shapes::Which::Lap));
        assert!(!tab.shapes_ghost(Some(shapes::Which::Lap)).is_empty());
        tab.apply_shapes(shapes::Which::Lap).unwrap();
        assert_eq!(tab.doc.layout.points, gx_track::maneuver::Template::Oval.points(6000.0, before.width, before.points[0].y));
    }

    #[test]
    fn guides_draw_and_toggle_from_their_commands() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("grid y"), "the grid says its height and spacing: {text}");
        assert!(text.contains("START"), "the start line is marked");
        tab.doc.select_point(Some(2));
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("point 2 · x"), "the selected point's place: {text}");
        tab.run_command("view.grid").unwrap();
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(!text.contains("grid y"), "the grid is off");
        tab.run_command("view.grid").unwrap();
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.guides.grid);
    }

    #[test]
    fn double_clicks_add_points_and_ctrl_drag_boxes_items() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let n = tab.doc.layout.points.len();
        let markers = tab.preview.markers.points.clone();
        // Ctrl+double-click the road between points 2 and 3 inserts point 3 there.
        let mid = (markers[2] + markers[3]) / 2.0;
        let at = road_px(&tab, mid);
        click(&ctx, &mut tab, at, egui::Modifiers::COMMAND);
        click(&ctx, &mut tab, at, egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout.points.len(), n + 1, "inserted");
        assert_eq!(tab.doc.selection(), Some(3), "between 2 and 3, selected");
        assert!(tab.doc.undo());
        // Double-click empty ground: a point after the selected one.
        pause(&ctx, &mut tab);
        tab.doc.select_point(Some(1));
        let corner = tab.view_rect.unwrap().left_bottom() + egui::vec2(40.0, -40.0);
        click(&ctx, &mut tab, corner, NONE);
        click(&ctx, &mut tab, corner, NONE);
        assert_eq!(tab.doc.layout.points.len(), n + 1, "{}", tab.status);
        assert_eq!(tab.doc.selection(), Some(2));
        assert!(tab.doc.undo());
        // Ctrl+drag across the whole view boxes every visible item.
        pause(&ctx, &mut tab);
        tab.doc.select_effect(None);
        let r = tab.view_rect.unwrap();
        drag(&ctx, &mut tab, r.left_top() + egui::vec2(2.0, 40.0), r.right_bottom() - egui::vec2(2.0, 2.0), egui::Modifiers::COMMAND);
        assert!(tab.doc.selected().len() >= 2, "{:?}", tab.doc.selected());
    }

    #[test]
    fn hover_is_shared_and_3d_selections_scroll_the_timeline() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let strip = tab.doc.layout.effects.recover[0].clone();
        let over = on(&tab, EffectRef::Recover(0), (strip.from + strip.to) / 2.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(over)]);
        assert_eq!(tab.view3d.timeline_hover, Some(EffectRef::Recover(0)), "the timeline's hover reaches 3D");
        // Zoomed far from dash plate 0, clicking it in 3D brings it into view.
        tab.timeline.view = Some((3000.0, 3500.0));
        let tris = tab.effect_groups()[0].1.clone();
        let sum = tris.iter().flat_map(|t| t.v).fold([0.0; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]);
        let centre = sum.map(|c| c / (3 * tris.len()) as f32);
        let rect = tab.view_rect.unwrap();
        let (px, _) = tab.camera.project(centre, [rect.width(), rect.height()]).unwrap();
        click(&ctx, &mut tab, rect.min + egui::vec2(px[0], px[1]), NONE);
        assert_eq!(tab.doc.effect(), Some(EffectRef::Dash(0)));
        let at = tab.doc.layout.effects.dash[0].at;
        let view = tab.timeline.view.unwrap();
        assert!(view.0 <= at && at <= view.1, "{view:?} shows {at}");
    }

    #[test]
    fn shift_clicking_the_ruler_marks_a_stretch_from_the_cursor() {
        let (ctx, mut tab) = timeline_tab();
        let at = ruler(&tab, 1000.0);
        click(&ctx, &mut tab, at, NONE);
        pause(&ctx, &mut tab);
        let at = ruler(&tab, 1800.0);
        click(&ctx, &mut tab, at, egui::Modifiers::SHIFT);
        let (from, to) = tab.timeline.range.expect("a stretch");
        assert!((from - 1000.0).abs() < 10.0 && (to - 1800.0).abs() < 10.0);
        pause(&ctx, &mut tab);
        let at = ruler(&tab, 3000.0);
        click(&ctx, &mut tab, at, NONE);
        assert_eq!(tab.timeline.range, None, "a plain click clears it");
    }

    #[test]
    fn the_timeline_zooms_scrolls_and_edits_at_the_cursor() {
        let (ctx, mut tab) = timeline_tab();
        let lap = strip(&tab).axis.lap;
        let pointer = bare(&tab, 1, 2000.0);
        // The wheel zooms in about the pointer.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(pointer), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, 120.0), modifiers: NONE }]);
        pause(&ctx, &mut tab); // egui smooths the zoom over a few frames
        let view = tab.timeline.view.expect("zoomed");
        assert!(view.1 - view.0 < lap && view.0 < 2000.0 && view.1 > 2000.0, "{view:?}");
        frame(&ctx, &mut tab, vec![]);
        assert!((strip(&tab).axis.x(2000.0) - pointer.x).abs() < 3.0, "2000 stays under the pointer");
        // Z with nothing selected shows the whole lap again.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(pointer), key(egui::Key::Z)]);
        assert_eq!(tab.timeline.view, None);
        // Click the ruler to place the cursor; split and duplicate act there.
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Recover, 1000.0, 0)).unwrap();
        frame(&ctx, &mut tab, vec![]);
        let at = ruler(&tab, 1075.0);
        click(&ctx, &mut tab, at, NONE);
        assert!(tab.timeline.cursor.is_some_and(|c| (c - 1075.0).abs() < 10.0), "{:?}", tab.timeline.cursor);
        assert_eq!(tab.doc.selected(), [EffectRef::Recover(0)], "the ruler keeps the selection");
        let over = bare(&tab, 0, 500.0);
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), key(egui::Key::E)], egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout.effects.recover.len(), 2, "split at the cursor");
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), key(egui::Key::D)], egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout.effects.recover.len(), 4, "both halves duplicated");
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), key(egui::Key::Z)], egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout.effects.recover.len(), 2, "Ctrl+Z undoes the layout");
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), key(egui::Key::A)], egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.selected().len(), 2, "Ctrl+A");
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), egui::Event::Copy], NONE);
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), egui::Event::Paste(String::new())], NONE);
        assert_eq!(tab.doc.layout.effects.recover.len(), 4, "pasted at the cursor");
        // F points the 3D camera at the selection.
        let before = tab.camera;
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), key(egui::Key::F)], NONE);
        assert_ne!(tab.camera, before);
    }

    #[test]
    fn a_small_dash_plate_drags_from_where_it_was_pressed() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        // Two frames: egui sizes the panels on the first.
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let rect = tab.view_rect.expect("the view was laid out");
        let size = [rect.width(), rect.height()];
        // Centre of dash plate 0 on screen.
        let tris = tab.effect_groups()[0].1.clone();
        let sum = tris.iter().flat_map(|t| t.v).fold([0.0; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]);
        let centre = sum.map(|c| c / (3 * tris.len()) as f32);
        let (px, _) = tab.camera.project(centre, size).unwrap();
        let press = rect.min + egui::vec2(px[0], px[1]);
        let before = tab.doc.layout.effects.dash[0].clone();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(press), button(press, true)]);
        // Move in small steps past the drag threshold, off the tiny plate.
        for step in 1..=8 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(press + egui::vec2(0.0, 4.0 * step as f32))]);
        }
        frame(&ctx, &mut tab, vec![button(press + egui::vec2(0.0, 32.0), false)]);
        let after = &tab.doc.layout.effects.dash[0];
        assert_ne!(after.at, before.at, "the plate moved with the drag (it had orbited the camera instead)");
        assert!(tab.doc.can_undo());
    }

    #[test]
    fn the_timeline_drags_a_section_and_collapses() {
        let ctx = egui::Context::default();
        let mut l = layout();
        l.sections = vec![gx_track::generate::ShapeSection {
            from: 1500.0,
            to: 3200.0,
            shape: gx_track::generate::Shape::Pipe { radius: 60.0 },
            transition: 150.0,
            hidden: false,
            sizes: Vec::new(),
        }];
        let mut tab = test_tab(l);
        // Two frames: egui sizes the panels on the first.
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let axis = strip(&tab).axis;
        let start = on(&tab, EffectRef::Section(0), 2300.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(start), button(start, true)]);
        let to = on(&tab, EffectRef::Section(0), 2400.0);
        for k in 1..=10 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(start + (to - start) * (k as f32 / 10.0))]);
        }
        frame(&ctx, &mut tab, vec![button(to, false)]);
        let s = tab.doc.layout.sections[0].clone();
        let grid = axis.grid();
        assert!((s.from - 1600.0).abs() <= grid / 2.0 + 10.0, "moved by about 100: {s:?}");
        assert_eq!(s.from % grid, 0.0, "snapped to the {grid} grid: {s:?}");
        assert_eq!(tab.doc.effect(), Some(EffectRef::Section(0)));
        assert!(tab.doc.undo() && !tab.doc.can_undo(), "one undo step");
        // Folded away, only its arrow is left.
        tab.set_strip_open(&ctx, false);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.timeline_geometry.is_none());
        tab.set_strip_open(&ctx, true);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.timeline_geometry.is_some());
    }

    #[test]
    fn the_timeline_drags_a_rail_stretch_and_the_preview_follows() {
        let ctx = egui::Context::default();
        let l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-rails.json")).unwrap();
        let mut tab = test_tab(l);
        tab.timeline.snap = false;
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.preview.issues.iter().all(|i| i.severity != Severity::Error), "{:?}", tab.preview.issues);
        let start = on(&tab, EffectRef::Rail(1), 2100.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(start), button(start, true)]);
        let to = on(&tab, EffectRef::Rail(1), 2300.0);
        for k in 1..=10 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(start + (to - start) * (k as f32 / 10.0))]);
        }
        frame(&ctx, &mut tab, vec![button(to, false)]);
        let r = tab.doc.layout.rails[1];
        assert!((r.from - 2000.0).abs() < 15.0 && (r.to - 2600.0).abs() < 15.0, "moved by about 200: {r:?}");
        assert_eq!(tab.doc.effect(), Some(EffectRef::Rail(1)));
        assert!(tab.doc.undo() && !tab.doc.can_undo(), "one undo step");
    }

    #[test]
    fn without_a_preview_the_timeline_takes_no_input() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.preview.track = None;
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.timeline_geometry.is_none());
    }

    #[test]
    fn every_numeric_field_explains_itself() {
        for key in ["kind", "start", "end", "radius", "ramp", "at", "across", "side", "surface", "width", "rails", "branch", "route_width"] {
            let tip = field_help(key);
            assert!(tip.len() > 20, "{key}: {tip}");
        }
        assert!(field_help("ramp").contains("0 = no ramp"));
        assert!(field_help("start").contains("lap"));
    }

    #[test]
    fn the_preview_places_points_and_nodes_along_the_lap() {
        let l = layout();
        let result = compute_preview(1, &l, None, &[]);
        let lap = result.track.as_ref().unwrap().1.last().unwrap().distance;
        let m = &result.markers;
        assert_eq!(m.points.len(), l.points.len());
        assert_eq!(m.points[0], 0.0);
        assert!(m.points.windows(2).all(|w| w[0] < w[1]) && *m.points.last().unwrap() < lap);
        assert!(m.nodes.len() > 10 && m.nodes[0] == 0.0 && m.nodes.windows(2).all(|w| w[0] < w[1]));
        // Each point's distance puts the road centre on that point.
        let track = result.track.as_ref().unwrap();
        for (p, &d) in l.points.iter().zip(&m.points) {
            let near = track.1.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap();
            let miss = ((near.centre[0] - p.x).powi(2) + (near.centre[2] - p.z).powi(2)).sqrt();
            assert!(miss < 12.0, "{p:?}: {miss}");
        }
    }

    #[test]
    fn previews_follow_a_drag_live_and_wait_for_typing_to_pause() {
        let ms = Duration::from_millis;
        assert!(preview_due(false, true, true, ms(0)), "a drag previews every change at once");
        assert!(!preview_due(true, true, true, ms(0)), "one preview at a time");
        assert!(!preview_due(false, false, true, ms(500)), "nothing new");
        assert!(!preview_due(false, true, false, ms(20)), "typing: wait for a pause");
        assert!(preview_due(false, true, false, ms(200)));
    }

    #[test]
    fn preview_keeps_last_good_scene_on_error() {
        let mut state = PreviewState::default();
        apply_preview(&mut state, compute_preview(1, &layout(), None, &[]));
        assert!(state.scene.is_some());
        let good = state.scene.as_ref().unwrap().tris.len();
        let mut broken = layout();
        broken.points.truncate(2);
        apply_preview(&mut state, compute_preview(2, &broken, None, &[]));
        assert_eq!(state.scene.as_ref().unwrap().tris.len(), good);
        assert!(state.issues.iter().any(|i| i.severity == Severity::Error));
        // A stale result (older revision) is ignored.
        apply_preview(&mut state, compute_preview(1, &layout(), None, &[]));
        assert!(state.issues.iter().any(|i| i.severity == Severity::Error));
    }

    #[test]
    fn the_running_race_is_stopped_only_after_a_successful_build() {
        let log = std::cell::RefCell::new(Vec::new());
        let failed = build_then_launch(
            || Err::<u32, String>("patch refused".into()),
            Some("old session"),
            |s| log.borrow_mut().push(format!("stop {s}")),
            |_| Ok("new session"),
        );
        assert_eq!(failed.unwrap_err(), ("patch refused".to_string(), Some("old session")));
        assert!(log.borrow().is_empty(), "a failed build must not stop the race");

        let done = build_then_launch(
            || Ok(7u32),
            Some("old session"),
            |s| log.borrow_mut().push(format!("stop {s}")),
            |build| {
                log.borrow_mut().push(format!("launch {build}"));
                Ok("new session")
            },
        );
        assert_eq!(done.unwrap(), (7, "new session"));
        assert_eq!(*log.borrow(), vec!["stop old session".to_string(), "launch 7".to_string()]);
    }

    #[test]
    fn unsaved_edits_are_written_before_the_track_is_closed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("template")).unwrap();
        std::fs::write(dir.path().join("template/project.json"), "{}").unwrap();
        std::fs::write(dir.path().join("layout.json"), serde_json::to_string(&layout()).unwrap()).unwrap();
        let workspace = TrackWorkspace::open(dir.path()).unwrap();
        let mut doc = LayoutDoc::new(workspace.load_layout().unwrap());
        assert_eq!(save_if_dirty(&workspace, &mut doc), Ok(false));
        doc.set_point(2, [123.0, 640.0, -900.0]).unwrap();
        assert_eq!(save_if_dirty(&workspace, &mut doc), Ok(true));
        assert!(!doc.dirty);
        assert_eq!(workspace.load_layout().unwrap().points[2].x, 123.0);
    }

    #[test]
    fn edits_are_autosaved_and_a_clean_close_removes_the_autosave() {
        let mut tab = test_tab(layout());
        tab.doc.set_point(2, [123.0, 640.0, -900.0]).unwrap();
        tab.autosave();
        assert!(!tab.workspace.autosave_path().exists(), "not before 20 s");
        tab.autosaved.0 -= Duration::from_secs(21);
        tab.autosave();
        let autosaved = tab.workspace.load_autosave().unwrap().expect("autosaved");
        assert_eq!(autosaved.points[2].x, 123.0);
        assert_ne!(tab.workspace.load_layout().unwrap().points[2].x, 123.0, "layout.json is only written by Save");
        tab.close().unwrap();
        assert!(!tab.workspace.autosave_path().exists());
        assert_eq!(tab.workspace.load_layout().unwrap().points[2].x, 123.0, "closing saved the edit");
    }

    fn free_px(tab: &TrackTab, r: usize, i: usize) -> egui::Pos2 {
        let rect = tab.view_rect.unwrap();
        let p = tab.doc.layout.roads[r].points[i];
        let (px, _) = tab.camera.project([p.x, p.y, p.z], [rect.width(), rect.height()]).unwrap();
        rect.min + egui::vec2(px[0], px[1])
    }

    #[test]
    fn cutting_the_lap_draws_it_plain_and_closing_brings_the_track_back() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let original = tab.doc.layout.clone();
        // Right-click the road: its menu offers the cut at that spot.
        let spot = road_px(&tab, 1000.0);
        right_click(&ctx, &mut tab, spot);
        let Some(timeline_ui::MenuTarget::Road(at)) = tab.timeline.menu else { panic!("{:?}", tab.timeline.menu) };
        let span = tab.preview.markers.points.iter().rposition(|&p| p <= at).unwrap();
        tab.cut_road(RoadId::Lap, span).unwrap();
        assert!(tab.doc.layout.open && tab.doc.layout.points.len() == original.points.len());
        assert_eq!(tab.doc.history().last().map(String::as_str), Some("split the lap road"));
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(tab.preview.track.is_none(), "no generated lap while it is open");
        assert_eq!(tab.preview.plain.iter().map(|p| p.road).collect::<Vec<_>>(), [RoadId::Lap], "drawn plain");
        assert!(tab.preview.scene.as_ref().is_some_and(|s| !s.tris.is_empty()));
        assert!(!tab.has_errors(), "an open lap is raced with gaps: {:?}", tab.preview.issues);
        assert!(tab.notices().iter().any(|i| i.severity == Severity::Warning && i.message.contains("not a closed lap")));
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Lap road open"), "the timeline shows the open lap: {text}");
        assert_eq!(tab.ends().len(), 2);
        // Right-click the plain road: a cut there; a second cut splits it.
        frame(&ctx, &mut tab, vec![]);
        let rect = tab.view_rect.unwrap();
        let size = [rect.width(), rect.height()];
        // Between two cross-sections and off the centre line (not on a triangle edge).
        let samples = &tab.preview.plain[0].path.samples;
        let (m, next) = (samples[samples.len() / 2], samples[samples.len() / 2 + 1]);
        let middle: V3 = std::array::from_fn(|k| (m.position[k] * 2.0 + next.position[k]) / 3.0 + m.right[k] * 10.0);
        let (px, _) = tab.camera.project(middle, size).unwrap();
        right_click(&ctx, &mut tab, rect.min + egui::vec2(px[0], px[1]));
        assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Plain(RoadId::Lap, ..))), "{:?}", tab.timeline.menu);
        // The end's menu closes the road again: the track is back, items too.
        let end = point_px(&tab, 0);
        right_click(&ctx, &mut tab, end);
        assert_eq!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Point(0)));
        assert_eq!(tab.end_of(RoadId::Lap, 0), Some(End::First));
        tab.doc.close_road(RoadId::Lap).unwrap();
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert_eq!(tab.doc.layout.points, original.points);
        assert!(tab.preview.track.is_some() && tab.preview.plain.is_empty() && !tab.has_errors(), "{:?}", tab.preview.issues);
        assert!(tab.doc.undo() && tab.doc.undo());
        assert_eq!(tab.doc.layout, original, "two undo steps");
    }

    /// The Road look panel marks a part by itself, a look goes on that part
    /// only, and the view shows it in the other modes too.
    #[test]
    fn a_part_of_the_road_gets_a_look_of_its_own() {
        let mut tab = test_tab(crate::presets::demo());
        assert!(!tab.road_is_textured());
        tab.set_mode(commands::Mode::Texture);
        let ctx = egui::Context::default();
        frame(&ctx, &mut tab, vec![]);
        let whole = tab.look_target().unwrap();
        assert!(whole.2);
        let at = text_at(&ctx, &mut tab, "One part");
        click(&ctx, &mut tab, at, NONE);
        let (from, to, all) = tab.look_target().unwrap();
        assert!(!all && to - from > 100.0 && to < whole.1, "{from} {to}");
        assert!(crate::camera::norm_len(crate::camera::sub(tab.camera.eye(), tab.samples().unwrap().1[0].centre)) < 200.0, "the camera is there");
        let design = tab.road_design().unwrap();
        let name = tab.draw_stretch(Some(design), from, to).unwrap();
        assert!(name.is_some());
        let used = &tab.doc.layout.design_uses;
        assert_eq!((used.len(), used[0].from, used[0].to), (1, from, to));
        tab.set_mode(commands::Mode::Track);
        assert!(tab.road_is_textured(), "seen in Track mode too");
        tab.run_command("view.textured_road").unwrap();
        assert!(!tab.road_is_textured(), "and can be switched off");
    }

    #[test]
    fn the_first_lap_goes_from_an_open_field_to_a_race() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(crate::presets::Starter::draw_your_own().layout);
        frame(&ctx, &mut tab, vec![]);
        assert!(!frame_text(&ctx, &mut tab, vec![]).contains("Your first lap"), "a track that was raced has no guide");
        // Help → First lap guide.
        tab.run_command("help.first_lap").unwrap();
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Your first lap") && text.contains("Draw the road"), "{text}");
        let press = |ctx: &egui::Context, tab: &mut TrackTab, label: &str| {
            let at = text_at(ctx, tab, label);
            click(ctx, tab, at, NONE);
            pause(ctx, tab);
        };
        // Its button goes on from the road's end, seen from above.
        press(&ctx, &mut tab, "✏ Draw");
        assert_eq!(tab.road_draw.as_ref().and_then(|d| d.from), Some((RoadId::Lap, End::Last)), "{}", tab.status);
        let steps = tab.doc.history().len();
        let px = |tab: &TrackTab, x: f32, z: f32| {
            let view = tab.view_rect.unwrap();
            let (p, _) = tab.camera.project([x, 600.0, z], [view.width(), view.height()]).unwrap();
            view.min + egui::vec2(p[0], p[1])
        };
        for (x, z) in [(300.0, -900.0), (800.0, -900.0), (1000.0, -300.0), (800.0, 400.0), (300.0, 600.0)] {
            let at = px(&tab, x, z);
            click(&ctx, &mut tab, at, NONE);
            pause(&ctx, &mut tab);
        }
        assert_eq!(tab.road_draw.as_ref().unwrap().points.len(), 5, "{}", tab.status);
        // A click on the road's other end closes the lap: one undo step for all of it.
        let end = px(&tab, 0.0, 300.0);
        click(&ctx, &mut tab, end, NONE);
        assert!(tab.road_draw.is_none() && !tab.doc.layout.open && tab.doc.layout.points.len() == 8, "{}", tab.status);
        assert_eq!(tab.doc.history().len(), steps + 1);
        assert_eq!((tab.doc.layout.points[0].x, tab.doc.layout.points[0].z), (0.0, 0.0), "the start line stays");
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
        frame(&ctx, &mut tab, vec![]);
        // The next steps, each known from the track.
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("Give it some speed"));
        press(&ctx, &mut tab, "Add them");
        assert_eq!((tab.doc.layout.effects.dash.len(), tab.doc.layout.effects.recover.len(), tab.doc.history().len()), (2, 1, steps + 2), "{}", tab.status);
        press(&ctx, &mut tab, "Show me");
        assert_eq!(tab.mode, commands::Mode::Texture);
        press(&ctx, &mut tab, "Later");
        press(&ctx, &mut tab, "Show me");
        assert!(tab.studio_open);
        press(&ctx, &mut tab, "Later");
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("Race it"));
        // Raced: a last word, then it is gone.
        tab.first_lap.race_started();
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("your own track, raced"));
        press(&ctx, &mut tab, "×");
        assert!(!frame_text(&ctx, &mut tab, vec![]).contains("Your first lap"));
    }

    #[test]
    fn the_guide_is_for_tracks_that_begin_empty() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(crate::presets::Starter::draw_your_own().layout);
        tab.first_lap.raced = false;
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.first_lap_shown(&ctx));
        tab.doc.layout.course = Some(gx_track::course::CourseStart { stage: 5, road: None, converted: None, objects: Vec::new(), known: Default::default() });
        assert!(!tab.first_lap_shown(&ctx), "made from an in-game course");
        // The Help menu still shows it.
        tab.run_command("help.first_lap").unwrap();
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.first_lap_shown(&ctx));
    }

    #[test]
    fn what_could_not_be_done_reads_as_such() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.fail("no such road");
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("⚠ no such road"));
        tab.status = "road 1 added".into();
        assert!(!frame_text(&ctx, &mut tab, vec![]).contains("⚠ road 1 added"));
    }

    #[test]
    fn a_drawing_put_away_comes_back_with_undo() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(view.center()), key(egui::Key::N)]);
        for k in 0..4 {
            click(&ctx, &mut tab, view.left_bottom() + egui::vec2(60.0 + 70.0 * k as f32, -60.0), NONE);
            pause(&ctx, &mut tab);
        }
        let low = tab.doc.layout.points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        assert!(tab.road_draw.as_ref().unwrap().points.iter().all(|p| (p.y - low).abs() < 1e-3), "as high as the track's floor");
        // Undo while drawing takes the last point, not an edit of the track.
        tab.run_command("edit.undo").unwrap();
        let drawn = tab.road_draw.clone().unwrap();
        assert_eq!(drawn.points.len(), 3);
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        assert!(tab.road_draw.is_none() && tab.status.contains("Ctrl+Z brings its 3 points back"), "{}", tab.status);
        tab.run_command("edit.undo").unwrap();
        assert_eq!(tab.road_draw.as_ref(), Some(&drawn));
        // Not once the track was changed: then undo is that change's.
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        tab.doc.set_width(77.0).unwrap();
        tab.run_command("edit.undo").unwrap();
        assert!(tab.road_draw.is_none() && tab.doc.layout.width != 77.0);
    }

    #[test]
    fn a_road_of_its_own_is_picked_whole_from_the_list_and_is_as_wide_as_its_points_say() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        let point = |x: f32| LayoutPoint { x, y: 0.0, z: 900.0, bank: 0.0, width: None, pitch: None, turn: None };
        let r = tab.doc.add_road(vec![point(0.0), point(200.0), point(400.0)]).unwrap();
        tab.doc.select_point(None);
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let row = text_at(&ctx, &mut tab, "Road 1 · 400 · 2 ends");
        click(&ctx, &mut tab, row, NONE);
        assert_eq!(tab.whole_road, Some(r), "{}", tab.status);
        tab.doc.set_road_point_width(r, 1, Some(210.0)).unwrap();
        assert_eq!(tab.doc.layout.roads[r].points.iter().map(|p| p.width).collect::<Vec<_>>(), [None, Some(210.0), None]);
        assert!(tab.doc.set_road_point_width(r, 1, Some(-4.0)).is_err() && tab.doc.set_road_point_width(r, 9, None).is_err());
        assert_eq!(tab.doc.layout.roads[r].points[1].width, Some(210.0));
    }

    #[test]
    fn a_road_is_drawn_with_n_and_its_points_drag_and_delete() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let original = tab.doc.layout.clone();
        let view = tab.view_rect.unwrap();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(view.center()), key(egui::Key::N)]);
        assert!(tab.road_draw.is_some(), "{}", tab.status);
        let corner = view.left_bottom() + egui::vec2(60.0, -60.0);
        for k in 0..3 {
            click(&ctx, &mut tab, corner + egui::vec2(70.0 * k as f32, -10.0 * k as f32), NONE);
            pause(&ctx, &mut tab);
        }
        assert_eq!(tab.road_draw.as_ref().unwrap().points.len(), 3, "{}", tab.status);
        frame(&ctx, &mut tab, vec![key(egui::Key::Backspace)]);
        assert_eq!(tab.road_draw.as_ref().unwrap().points.len(), 2);
        frame(&ctx, &mut tab, vec![key(egui::Key::Enter)]);
        assert!(tab.road_draw.is_none());
        assert_eq!(tab.doc.layout.roads.len(), 1, "{}", tab.status);
        assert_eq!(tab.doc.layout.roads[0].points.len(), 2);
        assert_eq!(tab.doc.history().last().map(String::as_str), Some("added a road"));
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(tab.preview.track.is_some(), "the lap still previews");
        assert!(!tab.has_errors() && tab.preview.issues.iter().any(|i| i.message.contains("left out of the race")), "a loose road is a caution: {:?}", tab.preview.issues);
        assert_eq!(tab.preview.plain.len(), 1);
        // The caution sign opens the notices; red problems stay in the strip.
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains('⚠') && !text.contains("left out of the race"), "cautions are behind the sign: {text}");
        tab.notices_open = true;
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("left out of the race") && text.contains("Track notices"), "{text}");
        tab.notices_open = false;
        // Hidden: nothing to caution about.
        tab.doc.set_road_hidden(0, true).unwrap();
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.preview.issues.iter().any(|i| i.message.contains("left out")), "{:?}", tab.preview.issues);
        tab.doc.undo();
        // Its point drags on the ground as one undo step.
        let before = tab.doc.layout.roads[0].points[1];
        let from = free_px(&tab, 0, 1);
        drag(&ctx, &mut tab, from, from + egui::vec2(60.0, 0.0), NONE);
        let after = tab.doc.layout.roads[0].points[1];
        assert!((after.x, after.z) != (before.x, before.z) && after.y == before.y, "{before:?} -> {after:?} ({})", tab.status);
        assert_eq!(tab.doc.road_point(), Some((0, 1)));
        assert_eq!(tab.doc.history().last().map(String::as_str), Some("changed a road"));
        // Double-click the ground: the road grows past the selected point.
        let grow = view.left_bottom() + egui::vec2(400.0, -40.0);
        click(&ctx, &mut tab, grow, NONE);
        click(&ctx, &mut tab, grow, NONE);
        assert_eq!(tab.doc.layout.roads[0].points.len(), 3, "{}", tab.status);
        pause(&ctx, &mut tab);
        // Delete removes the picked point, then (two left) the whole road.
        let at = free_px(&tab, 0, 2);
        click(&ctx, &mut tab, at, NONE);
        assert_eq!(tab.doc.road_point(), Some((0, 2)));
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at), key(egui::Key::Delete)]);
        assert_eq!(tab.doc.layout.roads[0].points.len(), 2, "{}", tab.status);
        frame(&ctx, &mut tab, vec![key(egui::Key::Delete)]);
        assert!(tab.doc.layout.roads.is_empty(), "{}", tab.status);
        while tab.doc.undo() {}
        assert_eq!(tab.doc.layout, original);
    }

    #[test]
    fn dragging_an_end_onto_another_end_joins_the_roads() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // Open the lap at its closing span and put a road beside its last end.
        tab.doc.cut(RoadId::Lap, tab.doc.layout.points.len() - 1).unwrap();
        let end = *tab.doc.layout.points.last().unwrap();
        let far = LayoutPoint { x: end.x + 300.0, y: end.y, z: end.z + 500.0, bank: 0.0, width: None, pitch: None, turn: None };
        let near = LayoutPoint { x: end.x + 150.0, y: end.y, z: end.z + 200.0, bank: 0.0, width: None, pitch: None, turn: None };
        tab.doc.add_road(vec![far, near]).unwrap();
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        // The timeline shrinks to the open-lap strip: let the view settle.
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let lap_points = tab.doc.layout.points.len();
        let steps = tab.doc.history().len();
        let (from, to) = (free_px(&tab, 0, 1), point_px(&tab, lap_points - 1));
        // Held over the lap's end: both ends are lit, nothing joined yet.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for k in 1..=8 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 8.0))]);
        }
        assert_eq!(tab.join, Some(((RoadId::Free(0), End::Last), (RoadId::Lap, End::Last))), "{}", tab.status);
        assert_eq!(tab.doc.layout.roads.len(), 1);
        frame(&ctx, &mut tab, vec![button(to, false)]);
        assert!(tab.doc.layout.roads.is_empty(), "{}", tab.status);
        assert_eq!(tab.doc.layout.points.len(), lap_points + 1, "the two ends became one point");
        assert_eq!(tab.doc.layout.points[lap_points - 1], end, "at the lap's end");
        assert_eq!((tab.doc.layout.points[lap_points].x, tab.doc.layout.points[lap_points].z), (far.x, far.z));
        assert!(tab.join.is_none());
        assert_eq!(tab.doc.history().len(), steps + 1, "the drag and the join are one undo step");
        tab.doc.undo();
        assert_eq!(tab.doc.layout.roads[0].points, [far, near], "undo puts the road back where it was");
    }

    #[test]
    fn an_imported_stretch_continues_the_selected_end_or_starts_a_road() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let p = |x, y, z, bank| LayoutPoint { x, y, z, bank, width: None, pitch: None, turn: None };
        // An L: 300 along +x, then 300 along +z, climbing 40, banked at the corner.
        let stretch = || gx_track::refit::Stretch { points: vec![p(5000.0, 10.0, 5000.0, 0.0), p(5300.0, 20.0, 5000.0, 15.0), p(5300.0, 50.0, 5300.0, 0.0)], width: 60.0, length: 600.0 };
        // Nothing selected, dropped at a spot: a new road there, same shape and heading, its own width.
        let look = || Some(gx_track::layout::RoadLook { stage: 25, source_from: 300.0, source_to: 900.0, at: 0.0, reversed: false, hidden: false, laid: None, marks: Vec::new() });
        tab.add_stretch(stretch(), Some([200.0, 700.0, -100.0]), look()).unwrap();
        assert_eq!(tab.whole_road, Some(0), "selected whole, ready to move");
        let road = tab.doc.layout.roads[0].clone();
        assert_eq!((road.points[0].x, road.points[0].y, road.points[0].z), (200.0, 700.0, -100.0));
        assert!((road.points[1].x - 500.0).abs() < 0.01 && (road.points[1].y - 710.0).abs() < 0.01 && (road.points[2].z - 200.0).abs() < 0.01, "{:?}", road.points);
        assert_eq!((road.width, road.points[1].bank), (Some(60.0), 15.0));
        // Its last end selected: the stretch carries on from it, turned to the road's heading (+z).
        tab.doc.select_road_point(0, 2);
        let length = |tab: &TrackTab| gx_track::layout::point_distances(&tab.doc.layout.roads[0].points, false, tab.doc.layout.spline).unwrap().1 as f32;
        let first_length = length(&tab);
        assert_eq!(tab.doc.layout.roads[0].items.looks, [look().unwrap()], "the new road is drawn as its course's road from its first point");
        tab.add_stretch(stretch(), None, look()).unwrap();
        let looks = tab.doc.layout.roads[0].items.looks.clone();
        assert!(looks.len() == 2 && (looks[1].at - first_length).abs() < 0.5, "the new part's look starts where the road ended: {looks:?}");
        let grown = &tab.doc.layout.roads[0].points;
        assert_eq!(grown.len(), 5, "the end point is shared");
        assert_eq!(grown[..3], road.points[..]);
        assert!((grown[3].x - 500.0).abs() < 0.01 && (grown[3].z - 500.0).abs() < 0.01 && (grown[3].y - 750.0).abs() < 0.01, "300 on along +z: {:?}", grown[3]);
        assert!((grown[4].x - 200.0).abs() < 0.01 && (grown[4].z - 500.0).abs() < 0.01, "then its own left turn: {:?}", grown[4]);
        // Its first end selected: the stretch leads into it.
        tab.doc.select_road_point(0, 0);
        let second_length = length(&tab);
        tab.add_stretch(stretch(), None, look()).unwrap();
        let looks = tab.doc.layout.roads[0].items.looks.clone();
        let led = length(&tab) - second_length;
        assert!(looks.len() == 3 && looks[2].at == 0.0 && (looks[0].at - led).abs() < 0.5 && (looks[1].at - first_length - led).abs() < 0.5, "the part leading in starts the road; the others moved on by its length ({led}): {looks:?}");
        let grown = &tab.doc.layout.roads[0].points;
        assert_eq!(grown.len(), 7);
        assert_eq!((grown[2].x, grown[2].y, grown[2].z), (200.0, 700.0, -100.0), "the old first end is where the stretch arrives");
        assert!((grown[1].x + 100.0).abs() < 0.01 && (grown[1].z + 100.0).abs() < 0.01 && (grown[1].y - 670.0).abs() < 0.01, "its last leg arrives along the road's heading (+x): {:?}", &grown[..3]);
        assert!((grown[0].x + 100.0).abs() < 0.01 && (grown[0].z - 200.0).abs() < 0.01, "after its own turn: {:?}", grown[0]);
        assert_eq!(tab.doc.history().len(), 3, "the new road with its width, and one step per extension");
        // The window shows a reason when the course cannot be read (no ISO here).
        tab.import = Some(Default::default());
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Import road from a course") && text.contains("cannot be read"), "{text}");
    }

    #[test]
    fn texture_mode_is_entered_and_left_by_hand_and_holds_the_designs() {
        use commands::Mode;
        use gx_track::layout::{Design, DesignPart, MaterialRef, SectionPoint};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![key(egui::Key::F4)]);
        assert_eq!(tab.mode, Mode::Texture);
        // Selecting things does not leave it (in any other mode a point brings up Track).
        tab.doc.select_point(Some(1));
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Texture);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("TEXTURE") && text.contains("Looks like") && text.contains("The whole lap") && text.contains("On the road · 0"), "{text}");
        // It opens on Inspect with the preview of what the road is drawn with.
        assert!(tab.side == SideTab::Inspect && text.contains("Preview · this road") && text.contains("Driving surface · Left barrier"), "{text}");
        // A design, used on a marked stretch: outlined, listed, one undo step each.
        let point = |across: f32| SectionPoint { across, above: 0.0, normal: [0.0, 1.0, 0.0], tail: vec![across, 0.0] };
        let design = Design { name: "Plain".into(), parts: vec![DesignPart { name: "surface".into(), material: MaterialRef { stage: 1, model: "C01_ROAD01".into(), submesh: 1 }, points: vec![point(-0.5), point(0.5)], along: vec![0.0, 0.03], textures: Vec::new(), adjust: Vec::new(), barrier: false, hidden: false }] };
        tab.doc.add_design(design.clone()).unwrap();
        assert!(tab.doc.add_design(design).is_err(), "a design needs a name of its own");
        tab.timeline.range = Some((1000.0, 1400.0));
        let kept = tab.doc.layout.designs[0].clone();
        tab.draw_stretch(Some(kept), 1000.0, 1400.0).unwrap();
        assert_eq!((tab.look_target(), tab.designer.piece), (Ok((1000.0, 1400.0, false)), Some(sections::Piece::Use(0))));
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        assert!(tab.doc.layout.design_uses.len() == 1 && !tab.design_lines().is_empty());
        let text = frame_text_in(&ctx, &mut tab, vec![], 2400.0);
        assert!(text.contains("Preview · Plain") && text.contains("One part") && text.contains("1000") && text.contains("1400") && text.contains("This track's looks · 1"), "{text}");
        // A picked mesh shows its fields; a change is one undo step.
        assert!(text.contains("Click a mesh to change it") && !text.contains("Texture along"), "{text}");
        tab.designer.mesh = Some((0, 0));
        let text = frame_text_in(&ctx, &mut tab, vec![], 2400.0);
        assert!(text.contains("Across") && text.contains("Width") && text.contains("Texture along") && text.contains("Texture across"), "{text}");
        let steps = tab.doc.history().len();
        tab.doc.edit_design_part(0, 0, |p| p.place(0.25, 0.5)).unwrap();
        assert_eq!((tab.doc.layout.designs[0].parts[0].span(), tab.doc.history().len()), ((0.25, 0.5), steps + 1));
        assert!(tab.doc.undo() && tab.doc.layout.designs[0].parts[0].span() == (0.0, 1.0));
        // Its texture is adjusted there (hue, saturation, …): kept with the mesh, one
        // undo step, drawn by the preview with the colours changed, and reset.
        let text = frame_text_in(&ctx, &mut tab, vec![], 2400.0);
        assert!(text.contains("Adjust its texture") && text.contains("Hue") && text.contains("Saturation") && text.contains("Brightness") && text.contains("Contrast") && text.contains("Tint") && text.contains("Invert"), "{text}");
        let red = gx_formats::texture::RgbaImage { width: 1, height: 1, rgba: vec![200, 40, 40, 255] };
        tab.designer.images.insert(format!("{:?} {:?}", tab.doc.layout.designs[0].parts[0].material, None::<&Option<gx_track::layout::TextureRef>>), Some(red));
        let steps = tab.doc.history().len();
        tab.doc.edit_design_part(0, 0, |p| p.set_adjustment(0, gx_track::layout::Adjust { hue: 120.0, ..Default::default() })).unwrap();
        assert_eq!(tab.doc.history().len(), steps + 1);
        let part = tab.doc.layout.designs[0].parts[0].clone();
        let drawn = tab.drawn_texture(&part).unwrap().rgba;
        assert!(drawn[1] > 190 && drawn[0] < 50 && drawn[3] == 255, "red turned green: {drawn:?}");
        assert_eq!(tab.part_texture(&part).unwrap().rgba, [200, 40, 40, 255], "the texture itself is as it was");
        assert!(tab.doc.edit_design_part(0, 0, |p| p.set_adjustment(0, gx_track::layout::Adjust { hue: 999.0, ..Default::default() })).is_err(), "out of range");
        assert!(tab.doc.undo() && tab.doc.layout.designs[0].parts[0].adjust.is_empty());
        tab.designer.mesh = None;
        // Sections: everything that textures the road is listed, picked (in the list
        // or by a click's spot), recoloured on its own, duplicated and deleted.
        use sections::Piece;
        tab.doc.add_paint(vec![(None, gx_track::layout::Paint { from: 1100.0, to: 1200.0, left: 0.0, right: 1.0, texture: gx_track::layout::TextureRef::Png("stripe.png".into()), tile: None, adjust: None, hidden: false })]).unwrap();
        assert_eq!(tab.pieces(), [Piece::Use(0), Piece::Paint(None, 0)]);
        assert_eq!(tab.piece_at(None, 1150.0, 0.5), Some(Piece::Paint(None, 0)), "the painted area lies on top");
        assert_eq!(tab.piece_at(None, 1150.0, -0.5), Some(Piece::Use(0)), "beside it: the design drawn there");
        assert_eq!(tab.piece_at(None, 3000.0, 0.0), None, "plain road");
        tab.select_piece(Some(Piece::Paint(None, 0)));
        assert!(!tab.piece_lines().is_empty(), "the picked section is outlined");
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("On the road · 2") && text.contains("Painted area · stripe.png") && text.contains("Look · Plain") && text.contains("Colours of this area") && text.contains("Repeats every") && text.contains("Duplicate") && text.contains("The plain road everywhere else"), "{text}");
        // Its colours are its own (the texture file and other areas are untouched); out of range is refused.
        tab.doc.edit_paint(None, 0, |p| p.adjust = Some(gx_track::layout::Adjust { hue: 90.0, ..Default::default() })).unwrap();
        assert!(tab.doc.edit_paint(None, 0, |p| p.adjust = Some(gx_track::layout::Adjust { hue: 900.0, ..Default::default() })).is_err());
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("recoloured"), "{text}");
        // A copy lies right after it and is the one picked; a texture dropped with an area picked replaces its texture.
        tab.duplicate_piece(Piece::Paint(None, 0)).unwrap();
        assert_eq!((tab.designer.piece, tab.doc.layout.paint[1].from, tab.doc.layout.paint[1].adjust.map(|a| a.hue)), (Some(Piece::Paint(None, 1)), 1200.0, Some(90.0)));
        tab.retexture_piece(&gx_track::layout::TextureRef::Png("other.png".into())).unwrap().unwrap();
        assert_eq!((tab.doc.layout.paint[1].texture.png(), tab.doc.layout.paint[0].texture.png()), (Some("other.png"), Some("stripe.png")));
        // Delete acts on the picked section in Texture mode.
        tab.run_command("edit.delete").unwrap();
        assert!(tab.doc.layout.paint.len() == 1 && tab.designer.piece.is_none());
        // A design's stretch: resized, recoloured for that stretch alone, not over another use.
        tab.select_piece(Some(Piece::Use(0)));
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Colours on this stretch"), "{text}");
        tab.doc.edit_design_use(0, |u| (u.to, u.adjust) = (1300.0, Some(gx_track::layout::Adjust { saturation: 0.0, ..Default::default() }))).unwrap();
        tab.duplicate_piece(Piece::Use(0)).unwrap();
        assert_eq!(tab.doc.layout.design_uses[1].from, 1300.0);
        assert!(tab.doc.edit_design_use(1, |u| u.from = 1200.0).is_err(), "two designs do not share road");
        tab.delete_piece(Piece::Use(1)).unwrap();
        tab.doc.edit_design_use(0, |u| (u.to, u.adjust) = (1400.0, None)).unwrap();
        tab.delete_piece(Piece::Paint(None, 0)).unwrap();
        assert!(tab.pieces() == [Piece::Use(0)] && tab.doc.layout.design_uses[0].to == 1400.0);
        tab.select_piece(None);
        // A stretch marked on a design: the Inspect module stays, says what is drawn
        // there and shows that design (elsewhere a stretch brings up the Outliner).
        tab.designer.selected = None;
        tab.side = SideTab::Inspect;
        tab.doc.select_point(None);
        tab.timeline.cursor = Some(1100.0);
        tab.timeline.range = Some((1100.0, 1200.0));
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert_eq!((tab.side, tab.designer.selected, tab.mode), (SideTab::Inspect, Some(0), Mode::Texture));
        assert!(text.contains("One part") && text.contains("1100") && text.contains("1200") && text.contains("Looks like") && text.contains("Plain"), "{text}");
        // Off the design: the plain road, with its texture fields.
        tab.timeline.cursor = Some(3000.0);
        tab.timeline.range = None;
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("The whole lap") && text.contains("Preview · this road"), "{text}");
        // The Textures module is its own tab; the mesh is named for what it is.
        assert!(dock::Place::Right == tab.dock.of(tab.mode).place(SideTab::Textures));
        assert_eq!(tab.doc.layout.designs[0].parts[0].describe(), "Driving surface");
        tab.doc.rename_design(0, "Bare").unwrap();
        assert_eq!(tab.doc.layout.design_uses[0].design, "Bare", "its uses follow the name");
        tab.doc.set_design_part_hidden(0, 0, true).unwrap();
        assert!(tab.doc.layout.designs[0].parts[0].hidden);
        tab.doc.remove_design(0).unwrap();
        assert!(tab.doc.layout.designs.is_empty() && tab.doc.layout.design_uses.is_empty(), "a deleted design comes off the road");
        // Only an F key leaves the mode.
        frame(&ctx, &mut tab, vec![key(egui::Key::F1)]);
        assert_eq!(tab.mode, Mode::Track);
    }

    #[test]
    fn a_roads_look_is_outlined_found_under_a_spot_and_removed() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let p = |x, y, z| LayoutPoint { x, y, z, bank: 0.0, width: None, pitch: None, turn: None };
        let stretch = gx_track::refit::Stretch { points: vec![p(9000.0, 10.0, 9000.0), p(9300.0, 10.0, 9000.0), p(9600.0, 10.0, 9000.0)], width: 60.0, length: 600.0 };
        tab.add_stretch(stretch, None, Some(gx_track::layout::RoadLook { stage: 25, source_from: 300.0, source_to: 900.0, at: 0.0, reversed: false, hidden: false, laid: None, marks: Vec::new() })).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        assert!(tab.look_lines().len() > 4, "{}", tab.look_lines().len());
        assert_eq!((tab.look_at(RoadId::Free(0), 300.0), tab.look_at(RoadId::Free(0), 700.0), tab.look_at(RoadId::Lap, 300.0)), (Some(0), None, None), "600 of look on the road's first 600");
        tab.doc.remove_look(RoadId::Free(0), 0).unwrap();
        assert!(tab.doc.layout.roads[0].items.looks.is_empty() && tab.look_lines().is_empty());
        assert!(tab.doc.remove_look(RoadId::Free(0), 0).is_err());
        assert!(tab.doc.undo() && tab.doc.layout.roads[0].items.looks.len() == 1, "removing it is one undo step");
    }

    #[test]
    fn an_imported_road_lands_beside_the_track_selected_whole_and_moves_as_one() {
        use crate::gizmo::Gizmo;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let p = |x, y, z| LayoutPoint { x, y, z, bank: 0.0, width: None, pitch: None, turn: None };
        // A stretch in its course's own far-away coordinates.
        let stretch = gx_track::refit::Stretch { points: vec![p(9000.0, 10.0, 9000.0), p(9300.0, 10.0, 9000.0), p(9600.0, 10.0, 9000.0)], width: 60.0, length: 600.0 };
        tab.add_stretch(stretch, None, None).unwrap();
        assert!(tab.doc.layout.roads[0].items.looks.is_empty(), "no look unless asked for");
        let road = tab.doc.layout.roads[0].points.clone();
        let track = tab.doc.layout.points.clone();
        let nearest = road.iter().flat_map(|a| track.iter().map(move |b| (a.x - b.x).hypot(a.z - b.z))).fold(f32::MAX, f32::min);
        let gap = tab.doc.layout.width.max(60.0) * 2.0;
        assert!(nearest >= gap - 1.0 && nearest < gap + 700.0, "beside the track, not on it and not far off: {nearest} (gap {gap})");
        assert_eq!((tab.whole_road, tab.doc.picked(), tab.doc.history().len()), (Some(0), None, 1), "selected whole; one undo step");
        frame(&ctx, &mut tab, vec![]);
        assert_eq!((tab.focus(), tab.mode), (commands::Focus::WholeRoad(0), commands::Mode::Track), "open and free roads belong to Track mode");
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Road 1 · whole · 3 points") && text.contains("the ring turns it"), "{text}");
        let view = tab.view_rect.unwrap();
        let size = [view.width(), view.height()];
        let px = |tab: &TrackTab, at: V3| view.min + egui::Vec2::from(tab.camera.project(at, size).unwrap().0);
        let handles = |tab: &TrackTab| {
            let pivot = roads_ui::road_pivot(&tab.doc.layout.roads[0].points).unwrap();
            (pivot, Gizmo { ring: 1.3, ..Gizmo::new(&tab.camera, pivot, [0.0, 1.0, 0.0], size).unwrap() })
        };
        assert!(view.contains(px(&tab, handles(&tab).0)), "the camera shows it");
        let same_shape = |now: &[LayoutPoint]| ((now[2].x - now[0].x).hypot(now[2].z - now[0].z) - 600.0).abs() < 0.5 && ((now[1].x - now[0].x).hypot(now[1].z - now[0].z) - 300.0).abs() < 0.5;
        // The x arrow: every point goes the same way along x only.
        let (pivot, gizmo) = handles(&tab);
        let (from, to) = (px(&tab, pivot).lerp(px(&tab, gizmo.axis_end(0)), 0.6), px(&tab, [pivot[0] + gizmo.length * 2.0, pivot[1], pivot[2]]).lerp(px(&tab, gizmo.axis_end(0)), 0.0));
        drag(&ctx, &mut tab, from, to, NONE);
        let now = tab.doc.layout.roads[0].points.clone();
        let dx = now[0].x - road[0].x;
        assert!(dx.abs() > 5.0, "moved: {dx} ({})", tab.status);
        assert!(now.iter().zip(&road).all(|(a, b)| (a.x - b.x - dx).abs() < 0.01 && a.z == b.z && a.y == b.y), "as one, along x: {now:?}");
        assert_eq!((tab.whole_road, tab.doc.history().len()), (Some(0), 2), "still selected; the drag is one undo step");
        // The ring: a quarter of the way round turns the road a quarter turn about its middle.
        pause(&ctx, &mut tab);
        let (pivot, gizmo) = handles(&tab);
        let ring = gizmo.ring_points(48);
        let angle = |q: V3| (q[2] - pivot[2]).atan2(q[0] - pivot[0]).to_degrees();
        let swept = (angle(ring[12]) - angle(ring[0]) + 180.0).rem_euclid(360.0) - 180.0;
        let before = tab.doc.layout.roads[0].points.clone();
        let (from, to) = (px(&tab, ring[0]), px(&tab, ring[12]));
        drag(&ctx, &mut tab, from, to, NONE);
        let now = tab.doc.layout.roads[0].points.clone();
        let heading = |r: &[LayoutPoint]| (r[2].z - r[0].z).atan2(r[2].x - r[0].x).to_degrees();
        let turned = (heading(&now) - heading(&before) + 180.0).rem_euclid(360.0) - 180.0;
        assert!((turned - swept).abs() < 3.0 && swept.abs() > 80.0, "turned {turned}, ring swept {swept} ({})", tab.status);
        let middle = roads_ui::road_pivot(&now).unwrap();
        assert!((middle[0] - pivot[0]).abs() < 0.5 && (middle[2] - pivot[2]).abs() < 0.5 && same_shape(&now), "about its middle, shape kept: {now:?}");
        // The road's own body drags it over the ground; the preview follows while it moves.
        pause(&ctx, &mut tab);
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        let body = |tab: &TrackTab| {
            let r = &tab.doc.layout.roads[0].points;
            px(tab, [(r[0].x + r[1].x) / 2.0, (r[0].y + r[1].y) / 2.0, (r[0].z + r[1].z) / 2.0])
        };
        let (before, from) = (now, body(&tab));
        drag(&ctx, &mut tab, from, from + egui::vec2(-90.0, 40.0), NONE);
        let now = tab.doc.layout.roads[0].points.clone();
        let (dx, dz) = (now[0].x - before[0].x, now[0].z - before[0].z);
        assert!(dx.hypot(dz) > 20.0, "dragged by its body: {dx}, {dz} ({})", tab.status);
        assert!(now.iter().zip(&before).all(|(a, b)| (a.x - b.x - dx).abs() < 0.01 && (a.z - b.z - dz).abs() < 0.01 && a.y == b.y), "as one over the ground");
        assert!(preview_due(false, true, true, Duration::ZERO), "a drag previews live");
        // Insert into the lap: refused with nothing whole selected; with the road whole it
        // replaces the lap between the points nearest its ends, in one undo step.
        tab.whole_road = None;
        assert!(tab.command_state("road.splice").unwrap_err().contains("whole"));
        tab.whole_road = Some(0);
        let lap = tab.doc.layout.points.clone();
        let plan = tab.splice_of(0).unwrap();
        assert!(plan.from > 0.0 && plan.from < plan.to, "the start line stays: {plan:?}");
        let steps = tab.doc.history().len();
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Split") && text.contains("Draw") && (text.contains("F1 Track") || text.contains("F1Track")), "the toolbar is clean, compact, with F1–F4 mode switcher: {text}");
        let over = body(&tab);
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(over), key(egui::Key::J)], egui::Modifiers::SHIFT);
        let joined = tab.doc.layout.points.clone();
        assert!(tab.doc.layout.roads.is_empty() && tab.whole_road.is_none(), "{}", tab.status);
        assert_eq!((joined[0], tab.doc.history().len()), (lap[0], steps + 1));
        for q in &now {
            assert!(joined.contains(q), "the road's points are lap points, where they were: {q:?}");
        }
        assert!(tab.doc.layout.check().is_ok() && tab.doc.layout.clone().track().is_ok(), "the lap builds");
        assert!(tab.status.contains("part of the lap"), "{}", tab.status);
        tab.doc.undo();
        assert_eq!((tab.doc.layout.points.clone(), tab.doc.layout.roads.len()), (lap, 1));
        frame(&ctx, &mut tab, vec![]);
        // Clicking away lets go of it; clicking its body takes it whole again; Delete removes it.
        pause(&ctx, &mut tab);
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        click(&ctx, &mut tab, view.left_top() + egui::vec2(6.0, 6.0), NONE);
        assert_eq!(tab.whole_road, None);
        pause(&ctx, &mut tab);
        let at = body(&tab);
        click(&ctx, &mut tab, at, NONE);
        assert_eq!(tab.whole_road, Some(0), "{}", tab.status);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at), key(egui::Key::Delete)]);
        assert!(tab.doc.layout.roads.is_empty() && tab.whole_road.is_none());
    }

    #[test]
    fn the_status_bar_spans_the_window_and_alone_names_the_mode() {
        use commands::{Entry, FILE, MENUS, Mode, fit, toolbar_groups};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        // The mode once (the badge); when it was saved; the lap's size; Build & Test.
        assert_eq!(text.matches("TRACK").count(), 1, "{text}");
        assert!(!text.contains("SURFACE") && !text.contains("DECORATE"), "no mode chips: {text}");
        assert!(text.contains("saved") && text.contains("Build & Test") && text.contains("nodes") && text.contains("lap "), "{text}");
        // The bar and the toolbar run under and over the side panel too.
        let view = tab.view_rect.unwrap();
        assert!(view.left() > 250.0 && view.top() > 20.0 && view.bottom() < 890.0, "{view:?}");
        tab.doc.set_width(tab.doc.layout.width + 1.0).unwrap();
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("● unsaved"));
        tab.save_layout();
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("saved just now") && !text.contains("unsaved"), "{text}");
        // The toolbar is the mode's tools; undo, redo and save stay.
        assert!(text.contains("Draw") && text.contains("F1 Track"), "{text}");
        tab.set_mode(Mode::Decorate);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Stamp") && text.contains("Pick") && (text.contains("F3 Decorate") || text.contains("F3Decorate")) && !text.contains("Drawn"), "{text}");
        assert_eq!((commands::short_key("Ctrl+D"), commands::short_key("Delete"), commands::short_key("B"), commands::short_key("Ctrl+Shift+Z")), ("Ctrl+d".into(), "Del".into(), "b".into(), "Ctrl+Shift+z".into()));
        // Every menu and toolbar entry is a command; a command has one home menu.
        let mut homes: Vec<&str> = FILE.to_vec();
        for (_, entries) in MENUS {
            for entry in *entries {
                match entry {
                    Entry::Run(id) => homes.push(id),
                    Entry::More(_, ids) => homes.extend(ids.iter()),
                    Entry::Line => {}
                }
            }
        }
        for command in commands::COMMANDS {
            assert_eq!(homes.iter().filter(|id| **id == command.id).count(), 1, "{}", command.id);
        }
        assert_eq!(homes.len(), commands::COMMANDS.len());
        assert!(Mode::ALL.iter().all(|&mode| toolbar_groups(mode).iter().flat_map(|group| group.1).all(|id| commands::find(id).is_some())));
        // What does not fit goes into "more", whose button needs room too.
        assert_eq!(fit(&[50.0, 50.0, 50.0], 170.0, 10.0, 40.0), 3);
        assert_eq!(fit(&[50.0, 50.0, 50.0], 169.0, 10.0, 40.0), 2);
        assert_eq!(fit(&[50.0, 50.0, 50.0], 99.0, 10.0, 40.0), 0);
    }

    #[test]
    fn a_stretch_of_a_retail_course_is_read_from_the_iso_and_joined() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required when GX_REQUIRE_RETAIL=1");
            return;
        };
        let mut tab = test_tab(serde_json::from_str(include_str!("../../../examples/layouts/demo-gaps.json")).unwrap());
        tab.doc.layout.roads.clear();
        // Multiplex's first 2,500 units onto the lap road's last end.
        let (map, outline) = roads_ui::read_course(std::path::Path::new(&iso), 5).unwrap();
        assert!(outline.len() > 200 && map.length() > 10_000.0);
        let stretch = map.stretch(0.0, 2500.0, gx_track::refit::IMPORT_SPACING).unwrap();
        let before = tab.doc.layout.points.clone();
        tab.doc.select_point(Some(before.len() - 1));
        tab.add_stretch(stretch.clone(), None, None).unwrap();
        let points = &tab.doc.layout.points;
        assert_eq!(points[..before.len()], before[..], "nothing before it changed");
        assert_eq!(points.len(), before.len() + stretch.points.len() - 1);
        let length = |p: &[LayoutPoint]| gx_track::layout::point_distances(p, false, SplineKind::Cubic).unwrap().1;
        let added = length(points) - length(&before);
        assert!((added - 2500.0).abs() < 25.0, "the road grew by the stretch's length: {added}");
        assert!(tab.doc.layout.check().is_ok() && tab.doc.layout.drivable().is_ok(), "and it is still a track that can be raced");
        // A Road model of Mute City's stage lies along a stretch of its lap,
        // and dropping it brings that stretch in as road on the lap's end.
        let files = gx_project::scenery::StageFiles::read(std::path::Path::new(&iso), 1).unwrap();
        let (map1, _) = roads_ui::read_course(std::path::Path::new(&iso), 1).unwrap();
        let mut found = 0;
        for model in files.catalog().unwrap().iter().filter(|m| crate::categories::is_road(&m.name)) {
            let vertices: Vec<[f32; 3]> = files.preview(&model.name).unwrap().iter().flat_map(|t| t.0).collect();
            if let Some((from, to)) = roads_ui::model_stretch(&map1, &vertices) {
                found += 1;
                assert!(to > from && f64::from(to - from) <= map1.length(), "{}: {from}..{to}", model.name);
                if found == 1 {
                    tab.retail_iso = std::path::PathBuf::from(&iso);
                    let lap_points = tab.doc.layout.points.len();
                    tab.doc.select_point(Some(lap_points - 1));
                    let done = tab.drop_road_model(1, &vertices, [0.0, 600.0, 0.0]).unwrap();
                    assert!(tab.doc.layout.points.len() > lap_points, "{done}");
                }
            }
        }
        assert!(found >= 3, "{found} of stage 1's road models lie along its lap");
        if let Some(path) = std::env::var_os("GX_DUMP_LAYOUT") {
            std::fs::write(path, serde_json::to_string(&tab.doc.layout).unwrap()).unwrap();
        }
    }

    #[test]
    fn objects_drag_rise_turn_and_copy_and_have_their_own_menu() {
        use crate::objects::{Asset, ObjectId};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // A slab beside the track, seen from above.
        let slab: Vec<gx_project::scenery::PreviewTriangle> = vec![([[-60.0, 0.0, -60.0], [60.0, 0.0, -60.0], [0.0, 0.0, 60.0]], [9, 9, 9])];
        let rock = Asset::Glb("rock.glb".into());
        tab.test_meshes(&[(rock.clone(), slab)]);
        let home = [-900.0, 400.0, 900.0];
        tab.doc.add_object(&rock, home).unwrap();
        tab.camera = Camera::looking([home[0], home[1] + 900.0, home[2] + 200.0], home, 0.8);
        let px = |tab: &TrackTab, p: V3| {
            let rect = tab.view_rect.unwrap();
            let (at, _) = tab.camera.project(p, [rect.width(), rect.height()]).unwrap();
            rect.min + egui::vec2(at[0], at[1])
        };
        let at = |tab: &TrackTab, k: usize| tab.doc.layout.scenery[k].clone();
        let steps = tab.doc.history().len();
        // Drag: it moves over the ground at its own height, selected, one undo step.
        let from = px(&tab, [home[0], home[1], home[2] - 10.0]);
        drag(&ctx, &mut tab, from, from + egui::vec2(120.0, 0.0), NONE);
        let moved = at(&tab, 0);
        assert!(moved.position[0] > home[0] + 50.0 && moved.position[1] == home[1], "{:?} ({})", moved.position, tab.status);
        assert_eq!(tab.objects, vec![ObjectId::Glb(0)]);
        assert_eq!(tab.doc.history().len(), steps + 1);
        // Alt+drag up: it rises and stays where it was on the ground.
        let from = px(&tab, [moved.position[0], moved.position[1], moved.position[2] - 10.0]);
        drag(&ctx, &mut tab, from, from + egui::vec2(0.0, -80.0), egui::Modifiers::ALT);
        let raised = at(&tab, 0);
        assert!(raised.position[1] > moved.position[1] + 10.0 && raised.position[0] == moved.position[0], "{:?}", raised.position);
        // Shift+drag: it turns.
        tab.doc.edit_objects(&[ObjectId::Glb(0)], |p, _, _| p[1] = home[1]).unwrap();
        let here = at(&tab, 0).position;
        let from = px(&tab, [here[0], here[1], here[2] - 10.0]);
        drag(&ctx, &mut tab, from, from + egui::vec2(50.0, 0.0), egui::Modifiers::SHIFT);
        assert!(at(&tab, 0).yaw > 20.0 && at(&tab, 0).position == here, "{:?}", at(&tab, 0));
        // Ctrl+drag: the original stays, a copy goes with the pointer.
        let from = px(&tab, [here[0], here[1], here[2] - 10.0]);
        drag(&ctx, &mut tab, from, from + egui::vec2(-150.0, 0.0), egui::Modifiers::COMMAND);
        assert_eq!(tab.doc.layout.scenery.len(), 2, "{}", tab.status);
        assert_eq!(at(&tab, 0).position, here, "the original did not move");
        assert!(at(&tab, 1).position[0] < here[0] - 50.0 && at(&tab, 1).yaw == at(&tab, 0).yaw);
        assert_eq!(tab.objects, vec![ObjectId::Glb(1)], "the copy is selected");
        // Right-click: the object's own menu, for the selection.
        let on = at(&tab, 1).position;
        let spot = px(&tab, [on[0], on[1], on[2] - 10.0]);
        right_click(&ctx, &mut tab, spot);
        assert_eq!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Object(ObjectId::Glb(1))));
        // What the menu's entries do.
        tab.doc.edit_objects(&[ObjectId::Glb(1)], |_, yaw, scale| {
            *yaw += 90.0;
            *scale *= 2.0;
        })
        .unwrap();
        assert_eq!(at(&tab, 1).scale, 2.0);
        let copies = tab.doc.duplicate_objects(&[ObjectId::Glb(1)], [96.0, 0.0, 0.0]).unwrap();
        assert_eq!((copies, tab.doc.layout.scenery[2].position[0]), (vec![ObjectId::Glb(2)], on[0] + 96.0));
        assert!(tab.road_height_near(on).is_some(), "there is a road to level with");
    }

    #[test]
    fn camera_views_save_with_alt_and_show_which_one_is_current() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let hover = egui::Event::PointerMoved(view.center());
        let first = tab.camera;
        frame_with(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::Num2)], egui::Modifiers::ALT);
        assert_eq!((tab.view3d.bookmarks[1], tab.view3d.current_bookmark), (Some(first), Some(1)), "{}", tab.status);
        // The view is in the project: opening the track again has it in its slot.
        let root = tab.workspace.root().to_path_buf();
        let stored = view3d::load_views(&root);
        assert_eq!(stored.iter().filter(|v| v.is_some()).count(), 1);
        let back = stored[1].unwrap();
        assert!((back.yaw - first.yaw).abs() < 1e-5 && (back.distance - first.distance).abs() < 1e-2 && back.target == first.target, "{back:?}");
        std::fs::write(view3d::views_path(&root), "not json").unwrap();
        assert_eq!(view3d::load_views(&root), [None; 9], "an unreadable file is no views, not an error");
        // Its box sits in the view's top right corner, as far from the top as from the side.
        frame(&ctx, &mut tab, vec![hover.clone()]);
        let (slot, shown) = tab.view3d.bookmark_boxes[0];
        assert_eq!(slot, 1);
        assert!((shown.top() - view.top() - 10.0).abs() < 4.0 && (view.right() - shown.right() - 10.0).abs() < 4.0, "{shown:?} in {view:?}");
        // Clicking the box goes there; Alt+Shift+2 deletes the view (so does its right-click menu).
        tab.camera.orbit(9.0, 0.0);
        click(&ctx, &mut tab, shown.center(), NONE);
        assert_eq!((tab.camera, tab.view3d.current_bookmark), (first, Some(1)));
        assert!(tab.command_state("view.forget").is_ok());
        frame_with(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::Num2)], egui::Modifiers::ALT | egui::Modifiers::SHIFT);
        assert_eq!((tab.view3d.bookmarks[1], tab.view3d.current_bookmark), (None, None), "{}", tab.status);
        assert!(tab.command_state("view.forget").is_err());
        frame(&ctx, &mut tab, vec![hover.clone()]);
        assert!(tab.view3d.bookmark_boxes.is_empty() && view3d::load_views(&root)[1].is_none(), "gone from the project too");
        frame_with(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::Num2)], egui::Modifiers::ALT);
        // Moving away, however little, leaves the view.
        tab.camera.orbit(3.0, 0.0);
        frame(&ctx, &mut tab, vec![hover.clone()]);
        assert_eq!(tab.view3d.current_bookmark, None);
        frame_with(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::Num5)], egui::Modifiers::ALT);
        assert_eq!(tab.view3d.current_bookmark, Some(4));
        // 2 returns to the first view and becomes the current one.
        frame(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::Num2)]);
        frame(&ctx, &mut tab, vec![hover]);
        assert_eq!((tab.camera, tab.view3d.current_bookmark), (first, Some(1)));
        // The box of a number: a 5 x 7 grid with the digit's cells left out, rounded at its corners.
        let cells = view3d::number_box(egui::pos2(100.0, 50.0), 3.0, 5);
        assert_eq!(cells.len(), 35 - 11, "the 5 has 11 cells");
        assert!(cells.iter().all(|(r, _)| !r.contains(egui::pos2(100.0 + 3.0 * 1.5, 50.0 + 3.0 * 1.5))), "its top-left stroke shows the view");
        assert!(cells.iter().any(|(r, _)| r.contains(egui::pos2(100.0 + 3.0 * 2.5, 50.0 + 3.0 * 2.5))), "the gap right of it is box");
        assert_eq!(cells.iter().filter(|(_, radius)| *radius != egui::CornerRadius::ZERO).count(), 4);
    }

    #[test]
    fn the_command_bar_finds_runs_and_explains_commands() {
        use commands::{COMMANDS, find, search};
        // The list itself: unique ids, a label and a description each.
        let mut ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len(), "command ids are unique");
        assert!(COMMANDS.iter().all(|c| !c.label.is_empty() && !c.about.is_empty() && c.id.contains('.')));
        assert_eq!(search("boost").first().map(|c| c.id), Some("add.boost"));
        assert_eq!(search("draw").iter().take(2).map(|c| c.id).collect::<Vec<_>>(), ["road.draw", "road.draw_branch"], "labels that start with the words come first");
        assert!(search("camera view").iter().any(|c| c.id == "view.save") && search("zzz").is_empty());
        assert!(search("").len() == COMMANDS.len() && find("track.build").is_some());

        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // Every command either runs or says why not; none is unknown.
        for command in COMMANDS {
            if let Err(reason) = tab.command_state(command.id) {
                assert!(!reason.is_empty() && reason != "There is no such command", "{}", command.id);
            }
        }
        assert_eq!(tab.command_state("road.gap").unwrap_err(), "Click the road first: the cursor says where it goes");
        assert_eq!(tab.command_state("object.bigger").unwrap_err(), "Select an object first");
        // `;` opens the bar; typing filters; Enter runs the picked command.
        let pads = tab.doc.layout.effects.dash.len();
        tab.timeline.cursor = Some(1500.0);
        frame(&ctx, &mut tab, vec![key(egui::Key::Semicolon), egui::Event::Text(";".into())]);
        assert_eq!(tab.bar.as_ref().map(|b| b.query.as_str()), Some(""), "the bar is open and the ; is not typed into it");
        frame(&ctx, &mut tab, vec![egui::Event::Text("boost".into())]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Add boost pad") && tab.bar.as_ref().is_some_and(|b| b.query == "boost"), "{text}");
        assert!(commands::search("boost").iter().all(|c| c.id != "add.ice"), "typing filters the list");
        frame(&ctx, &mut tab, vec![key(egui::Key::Enter)]);
        assert!(tab.bar.is_none(), "{}", tab.status);
        assert_eq!(tab.doc.layout.effects.dash.len(), pads + 1);
        assert!(tab.doc.layout.effects.dash.iter().any(|d| d.at == 1500.0));
        // A command that cannot run says why and the bar stays open; Esc closes it.
        frame(&ctx, &mut tab, vec![key(egui::Key::Semicolon)]);
        frame(&ctx, &mut tab, vec![egui::Event::Text("bigger".into())]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Select an object first"), "{text}");
        frame(&ctx, &mut tab, vec![key(egui::Key::Enter)]);
        assert!(tab.bar.is_some() && tab.status == "Select an object first");
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        assert!(tab.bar.is_none());
        // Arrow keys pick: "draw" then down then Enter starts a branch.
        frame(&ctx, &mut tab, vec![key(egui::Key::Semicolon)]);
        frame(&ctx, &mut tab, vec![egui::Event::Text("draw".into())]);
        frame(&ctx, &mut tab, vec![key(egui::Key::ArrowDown)]);
        frame(&ctx, &mut tab, vec![key(egui::Key::Enter)]);
        assert!(tab.draw.is_some() && tab.road_draw.is_none(), "{}", tab.status);
        // Commands run directly too.
        tab.draw = None;
        tab.run_command("view.save").unwrap();
        assert_eq!(tab.view3d.current_bookmark, Some(0));
        tab.run_command("road.jump_plates").unwrap();
        assert!(tab.doc.layout.jump_at_ends);
        tab.run_command("edit.undo").unwrap();
        assert!(!tab.doc.layout.jump_at_ends);
    }

    #[test]
    fn modes_switch_with_function_keys_and_have_their_own_keys_and_picks() {
        use commands::{Mode, key_for, mode_keys};
        // Keymaps: every bound id is a command; no key twice in a mode.
        for mode in Mode::ALL {
            let keys = mode_keys(mode);
            assert!(keys.iter().all(|b| commands::find(b.id).is_some()), "{mode:?}");
            let mut chords: Vec<&str> = keys.iter().map(|b| b.chord).collect();
            chords.sort_unstable();
            chords.dedup();
            assert_eq!(chords.len(), keys.len(), "{mode:?}: a key is bound twice");
        }
        assert_eq!((key_for(Mode::Track, "road.cut"), key_for(Mode::Surface, "track.build"), key_for(Mode::Decorate, "file.save")), ("K", "F5", "Ctrl+S"));
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Track);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("TRACK"), "the badge names the mode: {text}");
        // B in Track mode draws a branch.
        let view = tab.view_rect.unwrap();
        let on_road = road_px(&tab, 1000.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(on_road), key(egui::Key::B)]);
        assert!(tab.draw.is_some());
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        // F2: Surface. Shift+A opens Quick-Add, and pressing 1 adds a boost pad at the pointer.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(on_road), key(egui::Key::F2)]);
        assert_eq!(tab.mode, Mode::Surface);
        let pads = tab.doc.layout.effects.dash.len();
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(on_road), key(egui::Key::A)], egui::Modifiers::SHIFT);
        assert!(tab.view3d.quick_add_at.is_some());
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(on_road), key(egui::Key::Num1)]);
        assert!(tab.draw.is_none(), "no branch drawing in Surface mode");
        assert_eq!(tab.doc.layout.effects.dash.len(), pads + 1, "{}", tab.status);
        let added = tab.doc.layout.effects.dash.last().unwrap().at;
        assert!((added - 1000.0).abs() < 60.0, "at the pointer: {added}");
        // The bar shows the key of the mode you are in.
        frame(&ctx, &mut tab, vec![key(egui::Key::Semicolon)]);
        frame(&ctx, &mut tab, vec![egui::Event::Text("level objects".into())]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Level objects with the road"), "{text}");
        // Another mode's key is shown too, marked as not working here.
        assert_eq!(commands::key_anywhere(Mode::Decorate, "object.level"), Some(("L", Mode::Decorate)));
        assert_eq!(commands::key_anywhere(Mode::Track, "object.level"), Some(("L", Mode::Decorate)), "another mode's key, in that mode's colour");
        assert_eq!(commands::key_anywhere(Mode::Decorate, "file.save"), Some(("Ctrl+S", Mode::Decorate)));
        assert_eq!(commands::key_anywhere(Mode::Track, "file.import_road"), None);
        assert_eq!(commands::brief("A boost pad at the cursor"), "A boost pad at ⌖");
        assert_eq!(commands::brief("Cut at the selected point, else the control point nearest the cursor"), "Cut at the selected ⏺, else the ⏺ nearest ⌖");
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        // E in Track mode adds a node after the selected one, on the road.
        frame(&ctx, &mut tab, vec![key(egui::Key::F1)]);
        tab.doc.select_point(Some(2));
        frame(&ctx, &mut tab, vec![]);
        let points = tab.doc.layout.points.len();
        frame(&ctx, &mut tab, vec![key(egui::Key::E)]);
        assert_eq!((tab.doc.layout.points.len(), tab.doc.selection()), (points + 1, Some(3)), "{}", tab.status);
        assert!(tab.status.contains("node 3 added"), "{}", tab.status);
        tab.doc.undo();
        // With Track chosen: a point or a spot on the road → Track; a pad or a
        // marked stretch → Surface; an object → Decorate.
        tab.doc.select_point(Some(2));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Track);
        tab.doc.select_effect(Some(EffectRef::Dash(0)));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Surface);
        tab.doc.select_effect(Some(EffectRef::Branch(0)));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Track, "a branch is road shape");
        tab.doc.select_effect(None);
        tab.timeline.cursor = Some(432.0);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.mode == Mode::Track && tab.tab_shown(SideTab::Inspect), "clicking the road");
        // A stretch: Surface, and the Outliner comes up by itself with what lies on it.
        tab.timeline.range = Some((400.0, 1300.0));
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.mode == Mode::Surface && tab.tab_shown(SideTab::Filter), "marking a stretch");
        tab.timeline.range = None;
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.mode == Mode::Track && tab.tab_shown(SideTab::Inspect), "back to the spot, and the tab it came from");
        tab.doc.add_object(&crate::objects::Asset::Glb("tree.glb".into()), [0.0, 600.0, 300.0]).unwrap();
        tab.objects = vec![crate::objects::ObjectId::Glb(0)];
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Decorate);
        // A mode chosen by hand stays while the selection does not change.
        frame(&ctx, &mut tab, vec![key(egui::Key::F2)]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Surface, "Surface tools for the selected object");
        // Modes never change what a click takes: a pad over a control point, the point wins as always.
        tab.objects.clear();
        let p = tab.doc.layout.points[2];
        let rect = tab.view_rect.unwrap();
        let size = [rect.width(), rect.height()];
        let points = tab.points();
        let (centre, _) = tab.camera.project([p.x, p.y, p.z], size).unwrap();
        let beside = [centre[0] + 6.0, centre[1]];
        for mode in Mode::ALL {
            tab.mode = mode;
            assert_eq!(tab.hover_at(None, &points, beside, size), Some(Hover::Point(PointRef::Main(2))), "{mode:?}");
        }
        // F4: Test; clicking the badge is not needed for keys. F1 goes back.
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(view.center()), key(egui::Key::F4)]);
        assert_eq!(tab.mode, Mode::Texture);
        frame(&ctx, &mut tab, vec![key(egui::Key::F1)]);
        assert_eq!(tab.mode, Mode::Track);
        assert!(!tab.view3d.help_open, "F1 no longer opens the shortcuts");
    }

    #[test]
    fn a_click_on_the_road_stays_in_the_mode_that_was_chosen() {
        use commands::Mode;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![key(egui::Key::F2)]);
        // The road's body, clicked again and again: the pads stay at hand.
        for at in [900.0, 1500.0] {
            let pos = road_px(&tab, at);
            click(&ctx, &mut tab, pos, egui::Modifiers::NONE);
            let text = frame_text(&ctx, &mut tab, vec![]);
            assert!(tab.mode == Mode::Surface && text.contains("Add boost pad") && !text.contains("Split road here"), "{at}: {:?} {text}", tab.mode);
        }
        // A point: pads go there.
        tab.doc.select_point(Some(3));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!((tab.mode, tab.timeline.cursor), (Mode::Surface, tab.doc.lap_distance_of(3)));
        let pads = tab.doc.layout.effects.dash.len();
        tab.run_command("add.boost").unwrap();
        assert!(tab.doc.layout.effects.dash.len() == pads + 1 && (tab.doc.layout.effects.dash.iter().any(|p| (p.at - tab.timeline.cursor.unwrap()).abs() < 60.0)));
        // A branch and a stretch are road too.
        tab.doc.select_effect(Some(EffectRef::Branch(0)));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Surface);
        // An object brings its own tools, and the road brings Surface back.
        tab.doc.add_object(&crate::objects::Asset::Glb("tree.glb".into()), [0.0, 600.0, 300.0]).unwrap();
        tab.objects = vec![crate::objects::ObjectId::Glb(0)];
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Decorate);
        tab.objects.clear();
        tab.doc.select_effect(None);
        tab.timeline.cursor = Some(700.0);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Surface);
        // Track chosen: a pad shows Surface for as long as it is selected.
        tab.set_mode(Mode::Track);
        tab.doc.select_effect(Some(EffectRef::Dash(0)));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Surface);
        tab.doc.select_effect(None);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Track);
    }

    #[test]
    fn the_inspector_shows_the_selection_and_the_modes_tools_for_it() {
        use commands::Mode;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Nothing selected") && text.contains("Draw road") && text.contains("Import road from a course"), "{text}");
        // A spot on the road: Track mode by itself, with the road-shape tools.
        tab.timeline.cursor = Some(900.0);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Road · at 900") && text.contains("Split road here") && text.contains("Add pipe section") && !text.contains("Add ice"), "{text}");
        // The same spot in Surface mode: the pads to add there.
        tab.set_mode(Mode::Surface);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Add boost pad") && text.contains("Add ice") && !text.contains("Split road here"), "{text}");
        // In Decorate mode: what models do; the road's look is Texture mode's.
        tab.set_mode(Mode::Decorate);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Drag a model from Assets") && !text.contains("Add ice"), "{text}");
        // A pad: named with its span, with what can be done to it.
        tab.doc.select_effect(Some(EffectRef::Dash(0)));
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Boost pad ·") && text.contains("Hide or show selection") && text.contains("Delete selection"), "{text}");
        // An object.
        tab.doc.add_object(&crate::objects::Asset::Glb("tree.glb".into()), [0.0, 600.0, 300.0]).unwrap();
        tab.objects = vec![crate::objects::ObjectId::Glb(0)];
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("tree.glb") && text.contains("Make objects bigger") && text.contains("Level objects with the road"), "{text}");
    }

    #[test]
    fn outline_keeps_only_boundary_edges() {
        let tri = |v: [V3; 3]| Tri { v, color: [0; 4], decal: false };
        let (a, b, c, d) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        let edges = outline(&[tri([a, b, c]), tri([a, c, d])]);
        assert_eq!(edges.len(), 4, "the shared diagonal is dropped: {edges:?}");
        assert!(!edges.iter().any(|&(p, q)| (p, q) == (a, c) || (p, q) == (c, a)));
    }

    #[test]
    fn slot_label_names_the_course() {
        assert_eq!(slot_label(9), "9 · Half Pipe — Emerald Cup");
        assert_eq!(slot_label(49), "49");
    }

    #[test]
    fn build_stamp_is_filesystem_safe() {
        let stamp = build_stamp(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000));
        assert!(stamp.chars().all(|c| c.is_ascii_digit() || c == '-'), "{stamp}");
    }

    #[test]
    fn dropped_assets_are_placed_selected_replaced_and_drawn() {
        use crate::library::LibraryDrag;
        use crate::objects::{Asset, ObjectId};
        let mut tab = test_tab(layout());
        let gate = Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() };
        let tree = Asset::Glb("tree.glb".into());
        let wall: Vec<gx_project::scenery::PreviewTriangle> = vec![([[-5.0, 0.0, 0.0], [5.0, 0.0, 0.0], [0.0, 10.0, 0.0]], [9, 9, 9])];
        tab.test_meshes(&[(gate.clone(), wall.clone()), (tree.clone(), wall)]);
        let before = tab.object_tris().len();
        tab.drop_asset(LibraryDrag::model(gate.clone(), false), Some([0.0, 0.0, -300.0]), None);
        assert_eq!(tab.objects, vec![ObjectId::Retail(0)]);
        assert_eq!(tab.object_tris().len(), before + 1);
        // Right-drop replaces the selection, never adds.
        tab.drop_asset(LibraryDrag::model(tree.clone(), true), Some([500.0, 0.0, 0.0]), None);
        assert!(tab.doc.layout.retail_scenery.is_empty());
        assert_eq!(tab.doc.layout.scenery[0].position, [0.0, 0.0, -300.0]);
        assert_eq!(tab.objects, vec![ObjectId::Glb(0)]);
        // Nothing selected and nothing under the cursor: no change.
        tab.objects.clear();
        let layout_before = tab.doc.layout.clone();
        tab.drop_asset(LibraryDrag::model(gate.clone(), true), Some([900.0, 0.0, 0.0]), None);
        assert_eq!(tab.doc.layout, layout_before);
        // Nothing selected, an object under the cursor: that one is replaced.
        tab.drop_asset(LibraryDrag::model(gate.clone(), true), None, Some(ObjectId::Glb(0)));
        assert_eq!(tab.doc.layout.retail_scenery.len(), 1);
        // Dropped outside the view (no position): cancelled.
        let layout_before = tab.doc.layout.clone();
        tab.drop_asset(LibraryDrag::model(tree, false), None, None);
        assert_eq!(tab.doc.layout, layout_before);
        // Undo leaves no stale selection.
        tab.objects = vec![ObjectId::Retail(0)];
        while tab.doc.undo() {}
        tab.prune_objects();
        assert!(tab.objects.is_empty());
    }

    #[test]
    fn the_inspect_tab_shows_the_selection_alone_and_the_outliner_everything() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let pads = tab.doc.layout.effects.dash.len();
        assert!(pads > 1);
        let view = tab.view_rect.unwrap();
        // Nothing selected: the track's settings, no lists.
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Nothing selected") && text.contains("Node spacing") && !text.contains("Boost pads ·") && !text.contains("History"), "{text}");
        // A pad: its own row and fields, not its siblings; the view does not move.
        tab.doc.select_effect(Some(EffectRef::Dash(0)));
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert_eq!(text.matches("·  across").count(), 1, "{text}");
        assert!(text.contains("Across") && !text.contains("Node spacing"), "{text}");
        assert_eq!(tab.view_rect.unwrap(), view, "the panel keeps its width");
        // A point: its fields.
        tab.doc.select_point(Some(2));
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Height") && text.contains("Bank") && !text.contains("·  across"), "{text}");
        assert_eq!(tab.view_rect.unwrap(), view);
        // The Outliner: every list and the history.
        tab.side = SideTab::Filter;
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains(&format!("Boost pads · {pads}")) && text.contains("Points ·") && !text.contains("Tubes ·") && !text.contains("Nothing selected"), "empty kinds are left out: {text}");
        assert_eq!(text.matches("·  across").count(), pads, "{text}");
        assert_eq!(tab.view_rect.unwrap(), view);
    }

    #[test]
    fn a_marked_stretch_filters_the_lists_to_what_lies_on_it() {
        use filter::Group;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let pads = tab.doc.layout.effects.dash.clone();
        // A stretch holding some of the boost pads but not all.
        let (from, to) = (400.0, 1300.0);
        let inside = pads.iter().filter(|p| (from..=to).contains(&p.at)).count();
        assert!(inside > 0 && inside < pads.len(), "{inside} of {}", pads.len());
        tab.timeline.cursor = Some(from);
        tab.timeline.range = Some((from, to));
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.side, SideTab::Filter);
        let on_it = tab.stretch_items();
        assert_eq!(on_it.iter().filter(|id| matches!(id, EffectRef::Dash(_))).count(), inside);
        // Groups with something there are open, the others closed.
        for group in Group::ALL {
            assert_eq!(tab.filter.is_open(group), on_it.iter().any(|id| group.holds(id)), "{group:?}");
        }
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("On the stretch 400 – 1300") && text.contains(&format!("Boost pads · {inside} of {}", pads.len())), "{text}");
        assert_eq!(text.matches("·  across").count(), inside, "only the pads on the stretch are listed: {text}");
        assert_eq!(tab.view_rect.unwrap(), view, "the panel keeps its width");
        // Pinned open, a group stays open when a stretch has nothing of its kind.
        tab.filter.pinned = vec![Group::Boosts];
        tab.timeline.range = Some((5600.0, 5650.0));
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.stretch_items().iter().all(|id| !matches!(id, EffectRef::Dash(_))));
        let on_it = tab.stretch_items();
        assert!(tab.filter.is_open(Group::Boosts));
        assert!(Group::ALL.into_iter().filter(|g| *g != Group::Boosts).all(|g| tab.filter.is_open(g) == on_it.iter().any(|id| g.holds(id))), "{on_it:?} {:?}", tab.filter.open);
        // The arrangement goes into the project with the camera views.
        tab.filter.order = filter::reordered(&tab.filter.order, &[], Group::Roads, Some(Group::Course));
        tab.filter.placed = vec![Group::Roads];
        frame(&ctx, &mut tab, vec![]);
        let back = view3d::load_filter(tab.workspace.root());
        assert_eq!((back.order[0], back.placed, back.pinned), (Group::Roads, vec![Group::Roads], vec![Group::Boosts]));
        // No stretch: everything again.
        tab.timeline.range = None;
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.side, SideTab::Inspect, "the tab it came from");
        tab.side = SideTab::Filter;
        tab.filter.open.push(Group::Boosts);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert_eq!(text.matches("·  across").count(), pads.len(), "{text}");
    }

    #[test]
    fn open_mode_comes_up_with_a_cut_lap_and_walks_its_ends() {
        use commands::Mode;
        use gx_track::roads::End;
        let ctx = egui::Context::default();
        let mut l = layout();
        l.effects = Default::default();
        (l.sections, l.rails, l.profiles, l.branches) = Default::default();
        let mut tab = test_tab(l);
        let p3 = |x: f32, y: f32, z: f32| LayoutPoint { x, y, z, bank: 0.0, width: None, pitch: None, turn: None };
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.command_state("road.next_end").is_err() && tab.end_gaps().is_empty(), "a closed lap has no ends");
        // Cutting the lap opens it right inside Track mode, and its ends are listed.
        tab.doc.select_point(Some(2));
        tab.run_command("road.cut").unwrap();
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.doc.layout.open && tab.mode == Mode::Track, "{:?}", tab.mode);
        let gaps = tab.end_gaps();
        assert_eq!(gaps.len(), 2);
        assert!(gaps.iter().all(|gap| gap.away <= 1.0 && gap.to != gap.at), "a cut removes no road: the ends touch ({gaps:?})");
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Ends and gaps") && text.contains("Lap road first") && text.contains("touches"), "{text}");
        // . and , go round the ends.
        let view = tab.view_rect.unwrap();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(view.center()), key(egui::Key::Period)]);
        let first = tab.doc.picked().unwrap();
        assert_eq!(tab.end_of(first.0, first.1), Some(End::First), "{}", tab.status);
        frame(&ctx, &mut tab, vec![key(egui::Key::Period)]);
        let second = tab.doc.picked().unwrap();
        assert!(second != first && tab.end_of(second.0, second.1) == Some(End::Last), "{first:?} {second:?} {} {:?}", tab.status, tab.mode);
        frame(&ctx, &mut tab, vec![key(egui::Key::Comma)]);
        assert_eq!(tab.doc.picked(), Some(first));
        // O closes the lap.
        frame(&ctx, &mut tab, vec![key(egui::Key::O)]);
        frame(&ctx, &mut tab, vec![]);
        assert!(!tab.doc.layout.open && tab.mode == Mode::Track, "{} {:?}", tab.status, tab.mode);
        // A road beside the lap: hidden, selected whole, and deleted via commands.
        tab.doc.add_road(vec![p3(3000.0, 0.0, 3000.0), p3(3300.0, 0.0, 3000.0), p3(3600.0, 0.0, 3100.0)]).unwrap();
        tab.doc.pick(RoadId::Free(0), 1);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Track, "a point of a road with ends belongs to Track mode");
        tab.run_command("road.hide").unwrap();
        assert!(tab.doc.layout.roads[0].hidden, "{}", tab.status);
        tab.run_command("road.whole").unwrap();
        assert_eq!(tab.whole_road, Some(0));
        tab.run_command("road.delete").unwrap();
        assert!(tab.doc.layout.roads.is_empty(), "{}", tab.status);
    }

    #[test]
    fn preferences_rebind_a_key_by_pressing_it_and_place_the_panels() {
        use commands::Mode;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        let dir = tempfile::tempdir().unwrap();
        tab.settings = Some(dir.path().join("settings.json"));
        frame(&ctx, &mut tab, vec![]);
        tab.run_command("edit.preferences").unwrap();
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Preferences") && text.contains("Build & Test opens the course in") && text.contains("Keyboard"), "{text}");
        // Keys: the list, then a command waits for its key and takes the next one pressed.
        tab.prefs.page = prefs::Page::Keys;
        tab.prefs.scope = Some(Mode::Track);
        tab.prefs.find = "split".into();
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Split road here") && !text.contains("Add boost pad") && text.contains("Reset all keys"), "{text}");
        tab.prefs.capture = Some("road.gap");
        let before = tab.doc.revision();
        frame_with(&ctx, &mut tab, vec![key(egui::Key::C)], egui::Modifiers { shift: true, ..Default::default() });
        assert_eq!(tab.prefs.capture, None);
        assert_eq!(tab.key_of(Mode::Track, "road.gap"), "Shift+C", "{}", tab.status);
        assert_eq!(tab.doc.revision(), before, "the key pressed to choose it runs nothing");
        let stored = crate::settings::load(tab.settings.as_ref().unwrap());
        assert_eq!(stored["keys"]["track"]["road.gap"], "Shift+C");
        assert_eq!(commands::user_keys(&stored["keys"]).0, tab.user_keys, "read back as written");
        // Esc leaves a key as it is; ⟲ (clear) gives the command its own key back.
        tab.prefs.capture = Some("road.cut");
        frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
        assert!(tab.prefs.capture.is_none() && tab.key_of(Mode::Track, "road.cut") == "K" && tab.prefs.open);
        tab.clear_user_key(Some(Mode::Track), "road.gap").unwrap();
        assert!(tab.key_of(Mode::Track, "road.gap") == "G" && crate::settings::load(tab.settings.as_ref().unwrap())["keys"]["track"]["road.gap"].is_null());
        // Panels: every mode and module is there.
        tab.prefs.page = prefs::Page::Panels;
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(Mode::ALL.iter().all(|mode| text.contains(mode.name())) && text.contains("Everything on the left"), "{text}");
        tab.prefs.page = prefs::Page::View;
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("Free camera speed"));
    }

    #[test]
    fn a_cut_at_a_point_leaves_touching_ends_that_still_race_as_a_lap() {
        let ctx = egui::Context::default();
        let mut l = layout();
        // Nothing on the lap that a cut could strand.
        l.effects = Default::default();
        (l.sections, l.rails, l.profiles, l.branches) = Default::default();
        let mut tab = test_tab(l.clone());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.command_state("road.cut").is_err(), "it needs to know where");
        // The selected point: the loop becomes one road whose two ends touch there.
        tab.doc.select_point(Some(3));
        tab.run_command("road.cut").unwrap();
        let cut = tab.doc.layout.clone();
        assert!(cut.open && cut.points.len() == l.points.len() + 1 && cut.points[0] == l.points[3] && cut.points.last() == Some(&l.points[3]), "{}", tab.status);
        assert!(tab.status.contains("touch"), "{}", tab.status);
        // Again further on: two roads.
        let at = cut.points.iter().position(|p| *p == l.points[1]).unwrap();
        tab.doc.select_point(Some(at));
        tab.run_command("road.cut").unwrap();
        assert_eq!(tab.doc.layout.roads.len(), 1, "{}", tab.status);
        // Raced, nothing is missing: no gap, the same lap as before the cuts.
        let (race, notes) = tab.doc.layout.drivable().unwrap();
        assert!(race.gaps.is_empty() && race.points == l.points, "{notes:?}");
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
        // Two undo steps bring the loop back.
        tab.doc.undo();
        tab.doc.undo();
        assert_eq!(tab.doc.layout, l);
    }

    #[test]
    fn every_icon_the_shell_draws_is_in_the_font() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |_| {});
        let font = egui::FontId::proportional(14.0);
        for icon in "⌖⏺🔒🔓⏷⏵⟲⟳💾🎮⚠✔▶■…".chars() {
            assert!(ctx.fonts_mut(|fonts| fonts.has_glyph(&font, icon)), "{icon} (U+{:X}) would draw as a box", icon as u32);
        }
    }

    #[test]
    fn a_mode_can_keep_a_module_on_the_right_and_the_layout_follows_the_mode() {
        use commands::Mode;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let wide = tab.view_rect.unwrap();
        // In Surface mode the Filter goes to the right: both panels are up there.
        tab.dock.of_mut(Mode::Surface).put(SideTab::Filter, dock::Place::Right);
        tab.timeline.cursor = Some(400.0);
        tab.timeline.range = Some((400.0, 1300.0));
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.mode, Mode::Surface);
        let between = tab.view_rect.unwrap();
        assert!(between.left() == wide.left() && between.right() < wide.right() - 250.0, "{between:?} in {wide:?}");
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("On the stretch 400 – 1300") && text.contains("Road · 400 – 1300"), "the Filter and the inspector side by side: {text}");
        assert!(tab.tab_shown(SideTab::Filter) && tab.tab_shown(SideTab::Inspect));
        // Track mode keeps its own arrangement: everything on the left again.
        tab.timeline.range = None;
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!((tab.mode, tab.view_rect.unwrap()), (Mode::Track, wide));
        // Hidden everywhere on the left: the view takes the room; the menu brings it back.
        for module in SideTab::ALL {
            tab.dock.of_mut(Mode::Track).put(module, dock::Place::Hidden);
        }
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.view_rect.unwrap().left() < 20.0, "{:?}", tab.view_rect);
        tab.dock.of_mut(Mode::Track).put(SideTab::Inspect, dock::Place::Left);
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.view_rect.unwrap(), wide);
    }

    #[test]
    fn the_owners_keys_replace_a_modes_keys_and_run_any_command() {
        use commands::{Mode, parse_chord, user_keys};
        let (keys, problems) = user_keys(&serde_json::json!({
            "track": { "road.add_node": "k", "nonsense.command": "q" },
            "global": { "view.top": "Ctrl+Shift+T", "edit.select_all": "not a key" },
            "sideways": { "road.cut": "x" },
        }));
        assert_eq!(keys.len(), 2, "{keys:?}");
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("nonsense.command")) && problems.iter().any(|p| p.contains("sideways")) && problems.iter().any(|p| p.contains("not a key")));
        assert_eq!(parse_chord("ctrl+shift+t").map(|c| c.4), Some("Ctrl+Shift+T".to_string()));
        assert_eq!(parse_chord("Delete").map(|c| c.0), Some(egui::Key::Delete));
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.user_keys = keys;
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // Shown wherever keys are shown.
        assert_eq!((tab.key_of(Mode::Track, "road.add_node"), tab.key_of(Mode::Surface, "view.top"), tab.key_of(Mode::Track, "road.gap")), ("K".to_string(), "Ctrl+Shift+T".to_string(), "G".to_string()));
        // K adds the node; the old key (E) no longer does.
        tab.doc.select_point(Some(2));
        frame(&ctx, &mut tab, vec![]);
        let points = tab.doc.layout.points.len();
        frame(&ctx, &mut tab, vec![key(egui::Key::E)]);
        assert_eq!(tab.doc.layout.points.len(), points, "E was moved away");
        frame(&ctx, &mut tab, vec![key(egui::Key::K)]);
        assert_eq!(tab.doc.layout.points.len(), points + 1, "{}", tab.status);
        // A chord for every mode: Ctrl+Shift+T is the top view; T with Ctrl alone is not.
        let before = tab.camera;
        frame_with(&ctx, &mut tab, vec![key(egui::Key::T)], egui::Modifiers::CTRL);
        assert_eq!(tab.camera, before);
        frame_with(&ctx, &mut tab, vec![key(egui::Key::T)], egui::Modifiers::CTRL | egui::Modifiers::SHIFT);
        assert_ne!(tab.camera, before, "{}", tab.status);
        // The keymap runs the global keys too, and a rebound one leaves its old key: T over the view is no longer the top view.
        let over = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
        let before = tab.camera;
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::T)]);
        frame(&ctx, &mut tab, vec![over.clone()]);
        assert_eq!(tab.camera, before, "T was moved to Ctrl+Shift+T");
        frame(&ctx, &mut tab, vec![over.clone(), key(egui::Key::P)]);
        assert!(tab.view3d.play.is_some(), "P drives the lap through the keymap");
        frame(&ctx, &mut tab, vec![over, key(egui::Key::P)]);
        assert!(tab.view3d.play.is_none());
    }

    #[test]
    fn the_author_opens_edits_and_closes_gaps_on_the_closed_lap() {
        use crate::layout_doc::{gap_anchors, lap_point_distances};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let lap = tab.lap_length();
        let near = |a: f32, b: f32| (a - b).abs() < 6.0;
        assert!(tab.command_state("road.gap").is_err(), "it needs to know where");
        assert!(tab.command_state("road.gap_node").is_err(), "and there is no gap yet");
        // 250 units from the cursor. Its two road ends are nodes of the road.
        let points = tab.doc.layout.points.len();
        tab.timeline.cursor = Some(3000.0);
        tab.run_command("road.gap").unwrap();
        let gap = tab.doc.layout.gaps[0];
        assert!(tab.doc.layout.gaps.len() == 1 && near(gap.from, 3000.0) && near(gap.to, 3250.0), "{gap:?} {}", tab.status);
        assert_eq!((tab.doc.layout.points.len(), gap_anchors(&tab.doc.layout).len(), tab.doc.history().len()), (points + 2, 2, 1), "two nodes, one undo step");
        // Over a marked stretch; kept in lap order.
        tab.timeline.range = Some((1500.0, 1800.0));
        tab.run_command("road.gap").unwrap();
        let froms: Vec<f32> = tab.doc.layout.gaps.iter().map(|g| g.from).collect();
        assert!(froms.len() == 2 && near(froms[0], 1500.0) && near(froms[1], 3000.0), "{froms:?}");
        // The lap still previews and builds; the road is thin there.
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.has_errors() && tab.preview.track.is_some(), "{:?}", tab.preview.issues);
        // Refused: over another gap, too short, on the grid.
        assert!(tab.doc.add_gap(3200.0, 3400.0, lap).unwrap_err().contains("overlap"));
        assert!(tab.doc.add_gap(4000.0, 4040.0, lap).unwrap_err().contains("at least"));
        assert!(tab.doc.add_gap(lap - 300.0, lap - 100.0, lap).unwrap_err().contains("grid"));
        assert!(tab.doc.add_gap(10.0, 200.0, lap).unwrap_err().contains("start line"));
        // Refused, with the reason, where the track could no longer be built
        // (the view would keep the old road and the gap would seem to do
        // nothing); nothing of it is left behind.
        tab.doc.add_clip(crate::items::Clip::Section(gx_track::generate::ShapeSection { from: 3600.0, to: 5000.0, shape: gx_track::generate::Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() })).unwrap();
        let before = tab.doc.layout.clone();
        let refused = tab.doc.add_gap(4000.0, 4300.0, lap).unwrap_err();
        assert!(refused.contains("no gap there") && tab.doc.layout == before, "{refused}");
        assert!(tab.doc.set_gap(1, 4000.0, 4300.0, lap).unwrap_err().contains("no gap there"));
        tab.doc.undo();
        // Lap distances of the control points, as the preview has them.
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        frame(&ctx, &mut tab, vec![]);
        let (lap_points, _) = lap_point_distances(&tab.doc.layout).unwrap();
        assert!(lap_points.iter().zip(&tab.preview.markers.points).all(|(a, b)| (a - b).abs() < 3.0), "{lap_points:?} vs {:?}", tab.preview.markers.points);
        // Every end is a control point: none has a node of its own.
        let anchors = gap_anchors(&tab.doc.layout);
        assert!(anchors.len() == 4 && tab.loose_gap_ends().is_empty(), "{anchors:?}");
        let end = |tab: &TrackTab, k: usize, far: bool| gap_anchors(&tab.doc.layout).into_iter().find(|a| (a.0, a.1) == (k, far)).unwrap().2;
        let view = tab.view_rect.unwrap();
        let size = [view.width(), view.height()];
        let on_screen = |tab: &TrackTab, p: V3| tab.camera.project(p, size).map(|(px, _)| view.min + egui::vec2(px[0], px[1])).unwrap();
        let place = |tab: &TrackTab, i: usize| {
            let p = tab.doc.layout.points[i];
            [p.x, p.y, p.z]
        };
        // Dragged, an end follows the road: the gap's end goes with it and the road keeps its points.
        let node = end(&tab, 0, true);
        let path = tab.slide_path(node).expect("a gap's end slides");
        let target = path[path.len() * 3 / 4];
        let (grab, drop) = (on_screen(&tab, place(&tab, node)), on_screen(&tab, target.1));
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(grab)]);
        assert_eq!(tab.hover, Some(Hover::Point(PointRef::Main(node))));
        let (steps, was) = (tab.doc.history().len(), tab.doc.layout.gaps[0]);
        frame(&ctx, &mut tab, vec![button(grab, true)]);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(drop)]);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(drop)]);
        assert!(matches!(tab.drag, Some(Drag::Slide { .. })), "{}", tab.status);
        frame(&ctx, &mut tab, vec![button(drop, false)]);
        let (now, at) = (tab.doc.layout.gaps[0], place(&tab, node));
        let off = ((at[0] - target.1[0]).powi(2) + (at[1] - target.1[1]).powi(2) + (at[2] - target.1[2]).powi(2)).sqrt();
        assert!(off < 30.0, "on the road as it was, near where it was dropped: {off} away · {}", tab.status);
        assert!((now.from - was.from).abs() < 1.0 && now.to > was.to + 20.0 && now.to == lap_point_distances(&tab.doc.layout).unwrap().0[node], "{was:?} → {now:?}");
        assert_eq!(tab.doc.history().len(), steps + 1, "one undo step");
        tab.doc.undo();
        assert_eq!(tab.doc.layout.gaps[0], was);
        // Alt+drag raises it; the gap's other end keeps its height.
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        frame(&ctx, &mut tab, vec![]);
        let (other, grab) = (place(&tab, end(&tab, 0, false)), on_screen(&tab, place(&tab, node)));
        let y = place(&tab, node)[1];
        let alt = egui::Modifiers { alt: true, ..Default::default() };
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(grab)], alt);
        frame_with(&ctx, &mut tab, vec![button(grab, true)], alt);
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(grab - egui::vec2(0.0, 40.0))], alt);
        frame_with(&ctx, &mut tab, vec![egui::Event::PointerMoved(grab - egui::vec2(0.0, 40.0))], alt);
        frame_with(&ctx, &mut tab, vec![button(grab - egui::vec2(0.0, 40.0), false)], alt);
        assert!(place(&tab, node)[1] > y + 10.0 && place(&tab, end(&tab, 0, false)) == other, "{}", tab.status);
        // Moved freely (the arrows, the fields) the end goes with its node.
        let p = place(&tab, node);
        tab.doc.set_point(node, [p[0] + 20.0, p[1] + 30.0, p[2]]).unwrap();
        assert_eq!(tab.doc.layout.gaps[0].to, lap_point_distances(&tab.doc.layout).unwrap().0[node]);
        // A node in the gap: no road at it; it bends the way across and the ends stay.
        tab.doc.select_point(Some(node));
        let (count, ends) = (tab.doc.layout.points.len(), (place(&tab, end(&tab, 0, false)), place(&tab, end(&tab, 0, true))));
        let already = tab.doc.gap_nodes(0).len();
        tab.run_command("road.gap_node").unwrap();
        let (inside, Some((RoadId::Lap, added))) = (tab.doc.gap_nodes(0), tab.doc.picked()) else { panic!("the new node is selected") };
        assert!(tab.doc.layout.points.len() == count + 1 && inside.len() == already + 1 && inside.contains(&added), "{}", tab.status);
        let shaped = tab.doc.layout.gaps[0];
        let at = lap_point_distances(&tab.doc.layout).unwrap().0[added];
        assert!(at > shaped.from + 30.0 && at < shaped.to - 30.0, "{at} in {shaped:?}");
        let p = place(&tab, added);
        tab.doc.set_point(added, [p[0], p[1] + 80.0, p[2] + 60.0]).unwrap();
        assert_eq!((place(&tab, end(&tab, 0, false)), place(&tab, end(&tab, 0, true))), ends, "the ends are where they were");
        assert_eq!(gap_anchors(&tab.doc.layout).len(), 4, "and still the gap's ends");
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
        // An end dropped on the gap's other end closes it.
        frame(&ctx, &mut tab, vec![]);
        let (grab, other) = (on_screen(&tab, place(&tab, end(&tab, 1, false))), on_screen(&tab, place(&tab, end(&tab, 1, true))));
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(grab)]);
        frame(&ctx, &mut tab, vec![button(grab, true)]);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(other)]);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(other)]);
        assert_eq!(tab.gap_closing, Some(1), "{}", tab.status);
        frame(&ctx, &mut tab, vec![button(other, false)]);
        assert_eq!(tab.doc.layout.gaps.len(), 1, "{}", tab.status);
        tab.doc.undo();
        assert_eq!(tab.doc.layout.gaps.len(), 2, "one undo step brings it back");
        // Jump plates: one before each gap in the raced layout.
        let plain = tab.doc.layout.drivable().unwrap().0.effects.surfaces.len();
        tab.doc.set_jump_at_ends(true).unwrap();
        let (race, notes) = tab.doc.layout.drivable().unwrap();
        assert_eq!(race.effects.surfaces.len(), plain + 2, "{notes:?}");
        assert!(race.effects.surfaces.iter().any(|p| (p.to - 1495.0).abs() < 6.0));
        // The Outliner lists them; editing and closing.
        tab.side = SideTab::Filter;
        tab.filter.open = vec![filter::Group::Gaps];
        tab.filter.started = true;
        tab.timeline.range = None;
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Gaps · 2") && text.contains(" long") && text.contains("Jump plate before each gap"), "{text}");
        tab.doc.set_gap(1, 3100.0, 3500.0, lap).unwrap();
        assert_eq!(tab.doc.layout.gaps[1].to, 3500.0);
        tab.doc.remove_gap(0).unwrap();
        assert_eq!(tab.doc.layout.gaps.len(), 1);
        // An open lap has its own gaps.
        tab.doc.select_point(Some(3));
        tab.run_command("road.cut").unwrap_or(());
        if tab.doc.layout.open {
            assert!(tab.command_state("road.gap").is_err());
        }
    }

    #[test]
    fn the_inspector_has_forms_for_objects_whole_roads_and_several_items() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        // Two objects: one form; the placed list is folded away under it.
        tab.doc.add_object(&crate::objects::Asset::Glb("tree.glb".into()), [0.0, 600.0, 300.0]).unwrap();
        tab.doc.add_object(&crate::objects::Asset::Glb("tree.glb".into()), [50.0, 600.0, 300.0]).unwrap();
        tab.objects = vec![ObjectId::Glb(0), ObjectId::Glb(1)];
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("tree.glb and 1 more") && text.contains("Position") && text.contains("Turned") && text.contains("Size"), "{text}");
        // A whole road: its size and width.
        tab.objects.clear();
        let p = |x, z| LayoutPoint { x, y: 600.0, z, bank: 0.0, width: None, pitch: None, turn: None };
        let road = tab.doc.add_road(vec![p(3000.0, 0.0), p(3300.0, 0.0), p(3600.0, 100.0)]).unwrap();
        tab.select_whole_road(road);
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("3 nodes") && text.contains("Width") && text.contains("Left out of builds"), "{text}");
        // Several pads: one form to slide, hide and remove them together, then each one's own row.
        tab.whole_road = None;
        tab.doc.select_effects(vec![EffectRef::Dash(0), EffectRef::Dash(1)]);
        frame(&ctx, &mut tab, vec![]);
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("All 2 together") && text.contains("Slide all") && text.contains("Hide all"), "{text}");
        assert_eq!(text.matches("·  across").count(), 2, "{text}");
        let before: Vec<f32> = tab.doc.layout.effects.dash.iter().take(2).map(|d| d.at).collect();
        let lap = tab.lap_length();
        tab.doc.nudge_selected(40.0, lap);
        let after: Vec<f32> = tab.doc.layout.effects.dash.iter().take(2).map(|d| d.at).collect();
        assert!((after[0] - before[0] - 40.0).abs() < 0.01 && (after[1] - before[1] - 40.0).abs() < 0.01, "{before:?} → {after:?}");
    }

    #[test]
    fn a_lap_with_pads_is_cut_into_pieces_that_keep_them_and_is_drawn_as_raced() {
        let ctx = egui::Context::default();
        let mut l = layout();
        // Branches cannot leave the lap road yet; the rest of the demo's items stay.
        l.branches.clear();
        // Pads all round the lap.
        let pad = l.effects.dash[0].clone();
        l.effects.dash.extend([600.0, 1500.0, 2400.0, 3300.0, 4200.0, 5000.0].map(|at| gx_track::generate::DashPlate { at, ..pad.clone() }));
        let mut tab = test_tab(l.clone());
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let items = l.lap_item_spans().len();
        let whole = tab.preview.scene.as_ref().unwrap().tris.len();
        // Cut the loop at point 4, then find a second node whose cut no item lies across.
        tab.doc.select_point(Some(4));
        tab.run_command("road.cut").unwrap();
        let n = tab.doc.layout.points.len();
        let second = (2..n - 2).find(|&at| {
            let mut trial = tab.doc.layout.clone();
            trial.split(RoadId::Lap, at).is_ok_and(|made| made.is_some()) && !trial.roads[0].items.is_empty()
        });
        let at = second.expect("a node between items, with items beyond it");
        tab.doc.select_point(Some(at));
        tab.run_command("road.cut").unwrap();
        let cut = tab.doc.layout.clone();
        assert_eq!(cut.roads.len(), 1);
        assert!(tab.status.contains("item(s) that lie on it"), "{}", tab.status);
        assert_eq!(cut.lap_item_spans().len() + cut.roads[0].items.len(), items, "every item is on one piece or the other");
        // Drawn as raced: the pieces' pads and tubes are in the scene, as on the whole lap.
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
        let pieces = tab.preview.scene.as_ref().unwrap().tris.len();
        assert!(pieces as f32 > whole as f32 * 0.8, "the raced road with its items: {pieces} triangles against {whole}");
        let (race, notes) = cut.drivable().unwrap();
        assert!(race.gaps.is_empty() && race.lap_item_spans().len() == items, "{notes:?}");
        // Joined again and closed: one loop, every item back on it.
        tab.doc.join((RoadId::Free(0), End::First), (RoadId::Lap, End::Last)).or_else(|_| tab.doc.join((RoadId::Free(0), End::Last), (RoadId::Lap, End::First))).unwrap();
        tab.doc.close_road(RoadId::Lap).unwrap();
        let back = &tab.doc.layout;
        assert!(!back.open && back.roads.is_empty() && back.points.len() == l.points.len(), "{} points", back.points.len());
        assert_eq!(back.lap_item_spans().len(), items);
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        assert!(!tab.has_errors() && tab.preview.track.is_some(), "{:?}", tab.preview.issues);
    }

    #[test]
    fn a_cut_laps_timeline_edits_the_raced_lap_and_each_item_stays_on_its_road() {
        let ctx = egui::Context::default();
        let mut l = layout();
        l.branches.clear();
        let pad = l.effects.dash[0].clone();
        l.effects.dash.extend([600.0, 1500.0, 2400.0, 3300.0, 4200.0, 5000.0].map(|at| gx_track::generate::DashPlate { at, ..pad.clone() }));
        let mut tab = test_tab(l.clone());
        frame(&ctx, &mut tab, vec![]);
        tab.doc.select_point(Some(4));
        tab.run_command("road.cut").unwrap();
        let n = tab.doc.layout.points.len();
        let at = (2..n - 2)
            .find(|&at| {
                let mut trial = tab.doc.layout.clone();
                trial.split(RoadId::Lap, at).is_ok_and(|made| made.is_some()) && !trial.roads[0].items.effects.dash.is_empty()
            })
            .expect("a node with pads beyond it");
        tab.doc.select_point(Some(at));
        tab.run_command("road.cut").unwrap();
        let revision = tab.doc.revision();
        repreview(&mut tab, revision);
        frame(&ctx, &mut tab, vec![]);
        let cut = tab.doc.layout.clone();
        let steps = tab.doc.history().len();
        // The raced lap holds every pad of both pieces.
        let view = tab.lens.as_mut().expect("the cut lap has a timeline");
        let pads = cut.effects.dash.len() + cut.roads[0].items.effects.dash.len();
        assert_eq!(view.doc.layout.effects.dash.len(), pads);
        assert!(!view.doc.layout.open && view.doc.layout.roads.is_empty());
        // A pad of the free road (they come last in the raced lap), nudged along: it changes on that road only.
        let k = pads - 1;
        let was = cut.roads[0].items.effects.dash.last().unwrap().at;
        let plate = view.doc.layout.effects.dash[k].clone();
        view.doc.set_dash(k, gx_track::generate::DashPlate { at: plate.at + 40.0, ..plate.clone() }).unwrap();
        frame(&ctx, &mut tab, vec![]);
        let now = &tab.doc.layout;
        assert!(now.open && now.points == cut.points && now.roads[0].points == cut.roads[0].points);
        assert_eq!(now.effects, cut.effects, "the lap road's pads are as they were");
        let moved = now.roads[0].items.effects.dash.last().unwrap().at - was;
        assert!((moved - 40.0).abs() < 4.0, "moved {moved}");
        assert_eq!(tab.doc.history().len(), steps + 1);
        assert!(tab.lens.as_ref().unwrap().refused.is_none());
        // A drag over several frames is one undo step.
        for step in 1..=3 {
            let view = tab.lens.as_mut().unwrap();
            view.doc.set_dash_live(k, gx_track::generate::DashPlate { at: plate.at + 40.0 + 10.0 * step as f32, ..plate.clone() }).unwrap();
            frame(&ctx, &mut tab, vec![]);
        }
        tab.lens.as_mut().unwrap().doc.end_gesture();
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.doc.history().len(), steps + 2);
        assert!(tab.doc.undo() && tab.doc.undo());
        assert_eq!(tab.doc.layout, cut);
        // The roads are not edited through it: put back, with the reason shown.
        frame(&ctx, &mut tab, vec![]);
        let view = tab.lens.as_mut().unwrap();
        view.doc.set_point(2, [50.0, 600.0, 50.0]).unwrap_or(());
        let bent = view.doc.layout.points != view.lens.lap.points;
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.doc.layout, cut);
        assert!(!bent || tab.lens.as_ref().unwrap().refused.as_deref().is_some_and(|r| r.contains("3D view")));
        // In the window: the strip is laid out on the raced lap, and a pad
        // pasted at a click over the free road goes there.
        tab.timeline.snap = false;
        tab.timeline_geometry = None;
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Lap road open") && !text.contains("no lap yet"), "{text}");
        let over_road = tab.lens.as_ref().unwrap().doc.layout.effects.dash[k].at + 80.0;
        tab.lens.as_mut().unwrap().doc.select_effect(Some(EffectRef::Dash(k)));
        tab.lens.as_mut().unwrap().doc.copy_selected();
        let spot = ruler(&tab, over_road);
        click(&ctx, &mut tab, spot, NONE);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(spot), egui::Event::Paste(String::new())]);
        frame(&ctx, &mut tab, vec![]);
        let now = &tab.doc.layout;
        assert_eq!((now.effects.dash.len(), now.roads[0].items.effects.dash.len()), (cut.effects.dash.len(), cut.roads[0].items.effects.dash.len() + 1), "{}", tab.status);
        assert!(tab.doc.undo());
        assert_eq!(tab.doc.layout, cut);
        frame(&ctx, &mut tab, vec![]);
        // Closed again: the ordinary timeline, no lens.
        tab.doc.join((RoadId::Free(0), End::First), (RoadId::Lap, End::Last)).or_else(|_| tab.doc.join((RoadId::Free(0), End::Last), (RoadId::Lap, End::First))).unwrap();
        tab.doc.close_road(RoadId::Lap).unwrap();
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.lens.is_none());
    }

    #[test]
    fn an_end_is_connected_to_the_nearest_end_by_a_smooth_road() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let p = |x, z| LayoutPoint { x, y: 600.0, z, bank: 0.0, width: None, pitch: None, turn: None };
        // Two roads off to the side: one heading +x, the other further on, heading +z, 30 higher.
        let a = tab.doc.add_road(vec![p(4000.0, 0.0), p(4300.0, 0.0)]).unwrap();
        let b = tab.doc.add_road(vec![LayoutPoint { y: 630.0, ..p(4900.0, 400.0) }, LayoutPoint { y: 630.0, ..p(4900.0, 800.0) }]).unwrap();
        tab.doc.select_point(None);
        assert!(tab.command_state("road.connect").is_err(), "an end must be selected");
        tab.doc.select_road_point(a, 1);
        let steps = tab.doc.history().len();
        tab.run_command("road.connect").unwrap();
        // One road now: a's two points, the connector's three, b's two.
        assert_eq!(tab.doc.layout.roads.len(), b, "{}", tab.status);
        let road = &tab.doc.layout.roads[a].points;
        assert_eq!(road.len(), 7, "{road:?}");
        assert_eq!((road[1], road[5].z, road[6].z), (p(4300.0, 0.0), 400.0, 800.0));
        // It leaves along a's heading, arrives along b's, and climbs evenly between.
        assert!(road[2].x > 4300.0 && road[2].z.abs() < 80.0, "leaves heading +x: {:?}", road[2]);
        assert!((road[4].x - 4900.0).abs() < 80.0 && road[4].z < 400.0, "arrives heading +z: {:?}", road[4]);
        assert!(road[2].y > 600.0 && road[2].y < road[3].y && road[3].y < road[4].y && road[4].y < 630.0);
        assert_eq!(tab.doc.history().len(), steps + 1, "one undo step");
        assert!(tab.status.contains("connected"), "{}", tab.status);
        // A road's own two ends: it becomes a loop.
        let own = tab.doc.add_road(vec![p(6700.0, 300.0), p(7400.0, 0.0), p(7400.0, 400.0), p(7000.0, 400.0)]).unwrap();
        tab.doc.select_road_point(own, 3);
        tab.run_command("road.connect").unwrap();
        assert!(tab.doc.layout.roads[own].closed, "{}", tab.status);
    }

    #[test]
    fn the_side_panel_has_track_and_assets_tabs() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        assert_eq!(tab.side, SideTab::Inspect);
        tab.side = SideTab::Assets;
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.library.is_some(), "the Assets tab opens the library");
    }
    #[test]
    fn arrow_keys_over_the_view_nudge_objects_then_points_and_skip_text_fields() {
        use crate::objects::{Asset, ObjectId};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let hover = egui::Event::PointerMoved(view.center());
        let key = |key: egui::Key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        tab.camera = Camera::looking([0.0, 100.0, 500.0], [0.0, 0.0, 0.0], 0.8);
        tab.doc.add_object(&Asset::Glb("tree.glb".into()), [10.0, 0.0, 10.0]).unwrap();
        tab.objects = vec![ObjectId::Glb(0)];
        frame(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::ArrowUp), key(egui::Key::PageUp), key(egui::Key::CloseBracket)]);
        let s = &tab.doc.layout.scenery[0];
        assert_eq!((s.position, s.yaw), ([10.0, 1.0, 9.0], 1.0), "] alone turns 1°");
        let shift_key = egui::Event::Key { key: egui::Key::CloseBracket, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT };
        frame_with(&ctx, &mut tab, vec![hover.clone(), shift_key], egui::Modifiers::SHIFT);
        assert_eq!(tab.doc.layout.scenery[0].yaw, 16.0, "Shift+] turns 15°, like the ring's steps");
        // A selected point moves when no object is selected.
        tab.objects.clear();
        tab.doc.select_point(Some(2));
        let p = tab.doc.layout.points[2];
        frame(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::ArrowRight)]);
        assert_eq!(tab.doc.layout.points[2].x, p.x + 1.0);
        // Presses in quick succession are one undo step.
        let depth = tab.doc.history().len();
        frame(&ctx, &mut tab, vec![hover.clone(), key(egui::Key::ArrowRight)]);
        tab.nudge_at = Some(Instant::now() - Duration::from_secs(1));
        frame(&ctx, &mut tab, vec![hover]);
        assert!(tab.doc.history().len() <= depth + 1);
        // Over the timeline the arrows keep nudging timeline items, not the point.
        let x = tab.doc.layout.points[2].x;
        let below = egui::Event::PointerMoved(egui::pos2(view.center().x, view.max.y + 30.0));
        frame(&ctx, &mut tab, vec![below, key(egui::Key::ArrowRight)]);
        assert_eq!(tab.doc.layout.points[2].x, x);
    }

    /// Where the top of object 0 leans, and where its front points.
    fn top_and_front(tab: &TrackTab) -> [V3; 2] {
        let mut pose = crate::objects::object_pose(&tab.doc.layout, crate::objects::ObjectId::Glb(0), None).unwrap();
        (pose.position, pose.scale) = ([0.0; 3], [1.0; 3]);
        let put = pose.transform();
        [put([0.0, 1.0, 0.0]), put([0.0, 0.0, -1.0])]
    }

    #[test]
    fn alt_arrows_tip_and_lean_objects_as_the_camera_sees_them() {
        use crate::objects::{Asset, ObjectId};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let hover = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
        let press = |tab: &mut TrackTab, key: egui::Key, modifiers: egui::Modifiers| {
            let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
            frame_with(&ctx, tab, vec![hover.clone(), event], modifiers);
        };
        let (alt, big) = (egui::Modifiers::ALT, egui::Modifiers::ALT | egui::Modifiers::SHIFT);
        tab.doc.add_object(&Asset::Glb("tree.glb".into()), [10.0, 0.0, 10.0]).unwrap();
        tab.objects = vec![ObjectId::Glb(0)];
        let (s, c) = 15f32.to_radians().sin_cos();
        let near = |a: V3, b: V3| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3);
        // From the south and from the east; whichever way the object is turned.
        for (eye, ahead, right) in [([0.0, 100.0, 500.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]), ([500.0, 100.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, -1.0])] {
            tab.camera = Camera::looking(eye, [0.0; 3], 0.8);
            for yaw in [0.0, 37.0, 90.0, 180.0, 250.0] {
                for (key, way) in [(egui::Key::ArrowUp, ahead), (egui::Key::ArrowDown, ahead.map(|v: f32| -v)), (egui::Key::ArrowRight, right), (egui::Key::ArrowLeft, right.map(|v: f32| -v))] {
                    tab.doc.edit_objects(&[ObjectId::Glb(0)], |_, y, _| *y = yaw).unwrap();
                    let before = tab.doc.layout.scenery[0].clone();
                    press(&mut tab, key, big);
                    let top = top_and_front(&tab)[0];
                    assert!(near(top, [way[0] * s, c, way[2] * s]), "{key:?} at yaw {yaw}: the top goes to {top:?}");
                    assert_eq!(tab.doc.layout.scenery[0].position, before.position, "it stays where it is");
                    // Back again: as it was.
                    let back = match key { egui::Key::ArrowUp => egui::Key::ArrowDown, egui::Key::ArrowDown => egui::Key::ArrowUp, egui::Key::ArrowRight => egui::Key::ArrowLeft, _ => egui::Key::ArrowRight };
                    press(&mut tab, back, big);
                    let [top, front] = top_and_front(&tab);
                    let (sy, cy) = yaw.to_radians().sin_cos();
                    assert!(near(top, [0.0, 1.0, 0.0]) && near(front, [-sy, 0.0, -cy]), "{key:?} at yaw {yaw}: {front:?}");
                    tab.doc.edit_objects_pitch(&[(ObjectId::Glb(0), 0.0)]).unwrap();
                    tab.doc.edit_objects_roll(&[(ObjectId::Glb(0), 0.0)]).unwrap();
                }
            }
        }
        // Alone 1 degree, a round number; a tipped object still turns about the vertical.
        tab.camera = Camera::looking([0.0, 100.0, 500.0], [0.0; 3], 0.8);
        tab.doc.edit_objects(&[ObjectId::Glb(0)], |_, y, _| *y = 0.0).unwrap();
        press(&mut tab, egui::Key::ArrowUp, alt);
        assert_eq!((tab.doc.layout.scenery[0].pitch, tab.doc.layout.scenery[0].roll), (-1.0, 0.0));
        press(&mut tab, egui::Key::ArrowLeft, big);
        let height = top_and_front(&tab)[0][1];
        press(&mut tab, egui::Key::CloseBracket, egui::Modifiers::SHIFT);
        assert!((top_and_front(&tab)[0][1] - height).abs() < 1e-4, "turning does not change how far it leans");
    }

    #[test]
    fn buttons_nudge_an_objects_turn_tip_and_lean() {
        use crate::objects::{Asset, ObjectId};
        let mut tab = test_tab(layout());
        tab.camera = Camera::looking([0.0, 100.0, 500.0], [0.0; 3], 0.8);
        tab.doc.add_object(&Asset::Glb("tree.glb".into()), [10.0, 0.0, 10.0]).unwrap();
        tab.objects = vec![ObjectId::Glb(0)];
        for (id, angles) in [("object.tip_away", [-15.0, 0.0, 0.0]), ("object.tip_toward", [0.0; 3]), ("object.lean_right", [0.0, 0.0, -15.0]), ("object.lean_left", [0.0; 3]), ("object.turn_right", [0.0, 15.0, 0.0]), ("object.turn_left", [0.0; 3])] {
            tab.run_command(id).unwrap();
            let s = &tab.doc.layout.scenery[0];
            assert_eq!([s.pitch, s.yaw, s.roll], angles, "{id}");
        }
    }

    #[test]
    fn a_right_drag_released_outside_the_view_changes_nothing() {
        use crate::library::LibraryDrag;
        use crate::objects::{Asset, ObjectId};
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        tab.doc.add_object(&Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() }, [0.0, 0.0, -300.0]).unwrap();
        tab.objects = vec![ObjectId::Retail(0)];
        let before = tab.doc.layout.clone();
        tab.asset_drag = Some(LibraryDrag::model(Asset::Glb("tree.glb".into()), true));
        let outside = egui::pos2(view.min.x - 40.0, view.center().y);
        let release = egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Secondary, pressed: false, modifiers: Default::default() };
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(outside), release]);
        assert!(tab.asset_drag.is_none());
        assert_eq!(tab.doc.layout, before, "released on the panel: cancelled");
    }

    #[test]
    fn arrows_over_the_view_still_nudge_a_selected_pad() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        tab.doc.select_effect(Some(EffectRef::Dash(0)));
        let at = tab.doc.layout.effects.dash[0].at;
        let key = egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(view.center()), key]);
        assert_ne!(tab.doc.layout.effects.dash[0].at, at, "no object or point selected: the timeline nudge still applies");
    }

    #[test]
    fn undo_clears_the_object_selection() {
        use crate::library::LibraryDrag;
        use crate::objects::{Asset, ObjectId};
        let mut tab = test_tab(layout());
        let gate = Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() };
        tab.doc.add_object(&gate, [0.0, 0.0, -300.0]).unwrap();
        tab.doc.add_object(&gate, [100.0, 0.0, -300.0]).unwrap();
        tab.objects = vec![ObjectId::Retail(0)];
        tab.drop_asset(LibraryDrag::model(Asset::Retail { stage: 15, model: "FIR_GROCK01".into() }, true), None, None);
        assert_eq!(tab.objects, vec![ObjectId::Retail(1)]);
        tab.doc.undo();
        tab.prune_objects();
        assert!(tab.objects.is_empty(), "after undo the old ids name other objects");
    }

    #[test]
    fn an_object_under_the_road_is_not_picked_through_it() {
        use crate::objects::Asset;
        let mut tab = test_tab(layout());
        let sample = tab.samples().unwrap().1[40].clone();
        let c = sample.centre;
        let floor: Vec<gx_project::scenery::PreviewTriangle> = vec![([[-200.0, 0.0, -200.0], [200.0, 0.0, -200.0], [0.0, 0.0, 200.0]], [9, 9, 9])];
        let rock = Asset::Glb("rock.glb".into());
        tab.test_meshes(&[(rock.clone(), floor)]);
        tab.doc.add_object(&rock, [c[0], c[1] - 150.0, c[2]]).unwrap();
        tab.camera = Camera::looking([c[0], c[1] + 300.0, c[2] + 60.0], c, 0.8);
        let size = [1000.0, 800.0];
        let (mouse, _) = tab.camera.project(c, size).unwrap();
        let points = tab.points();
        let hover = tab.hover_at(None, &points, mouse, size);
        assert!(!matches!(hover, Some(Hover::Object(_))), "the road is in front: {hover:?}");
    }

    #[test]
    fn a_model_dropped_from_a_place_is_copied_into_the_track() {
        use crate::library::LibraryDrag;
        use crate::objects::Asset;
        let mut tab = test_tab(layout());
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("rock.glb");
        std::fs::write(&file, b"glTF not really").unwrap();
        tab.drop_asset(LibraryDrag::model(Asset::Glb(file.display().to_string()), false), Some([10.0, 0.0, -20.0]), None);
        assert_eq!(tab.doc.layout.scenery[0].model, "assets/rock.glb");
        assert_eq!(std::fs::read(tab.workspace.root().join("assets/rock.glb")).unwrap(), b"glTF not really");
    }
    #[test]
    fn textures_drop_onto_the_road_or_barriers_and_clear() {
        use crate::library::TextureDrag;
        use crate::scene::Surface;
        use gx_track::layout::TextureRef;
        let mut tab = test_tab(layout());
        let outside = tempfile::tempdir().unwrap();
        let png = outside.path().join("asphalt.png");
        std::fs::write(&png, b"not really a png").unwrap();
        // Outside Texture mode a drop changes nothing and says where texturing is done.
        tab.drop_texture(TextureDrag::Png(png.clone()), Some(Surface::Road));
        assert!(tab.doc.layout.road_texture.is_none() && tab.status.contains("Texture mode"), "{}", tab.status);
        tab.set_mode(commands::Mode::Texture);
        tab.drop_texture(TextureDrag::Png(png), Some(Surface::Road));
        assert_eq!(tab.doc.layout.road_texture, Some(TextureRef::Png("assets/asphalt.png".into())), "copied into the track");
        assert!(tab.workspace.root().join("assets/asphalt.png").is_file());
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 7 }, Some(Surface::Barrier));
        assert_eq!(tab.doc.layout.barrier_texture, Some(TextureRef::Retail { stage: 25, texture: 7 }));
        let before = tab.doc.layout.clone();
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 8 }, None);
        assert_eq!(tab.doc.layout, before, "over neither surface: nothing changes");
        assert!(tab.doc.undo());
        assert_eq!(tab.doc.layout.barrier_texture, None, "each drop is one undo step");
        // With areas marked on the road, a texture dropped on it paints those areas only.
        let road = tab.doc.layout.road_texture.clone();
        tab.areas = vec![
            area::Area { route: None, from: 3000.0, to: 3200.0, left: 0.0, right: 1.0 },
            area::Area { route: None, from: 3300.0, to: 3340.0, left: -0.5, right: 0.2 },
        ];
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 9 }, Some(Surface::Road));
        let paint = tab.doc.layout.paint.clone();
        assert!(paint.len() == 2 && paint[1].left == -0.5 && paint.iter().all(|p| p.texture == TextureRef::Retail { stage: 25, texture: 9 }), "{paint:?} {}", tab.status);
        assert_eq!(tab.doc.layout.road_texture, road, "the road's own texture is as it was");
        assert_eq!(tab.paint_in(&tab.areas[1]), [(None, 1)]);
        assert!(tab.doc.undo() && tab.doc.layout.paint.is_empty(), "one undo step for all the areas");
        assert!(tab.doc.redo());
        tab.doc.remove_paint(&[(None, 0)]).unwrap();
        assert!(tab.doc.layout.paint.len() == 1 && tab.doc.layout.paint[0].from == 3300.0);
        // With no area but a stretch marked, the stretch is painted over its whole width.
        tab.areas.clear();
        tab.timeline.range = Some((1000.0, 1200.0));
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 9 }, Some(Surface::Road));
        let last = tab.doc.layout.paint.last().unwrap();
        assert!(tab.doc.layout.paint.len() == 2 && (last.from, last.to, last.left, last.right) == (1000.0, 1200.0, -1.0, 1.0));
        assert_eq!(tab.doc.layout.road_texture, road);
    }

    #[test]
    fn a_texture_dropped_with_an_area_marked_on_a_branchs_road_paints_that_road() {
        use crate::library::TextureDrag;
        use crate::scene::Surface;
        use gx_track::layout::TextureRef;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.add_branch_at(1000.0).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        frame(&ctx, &mut tab, vec![]);
        // One area on the branch's road and one on the lap's: each road gets its own.
        tab.areas = vec![
            area::Area { route: Some(0), from: 100.0, to: 180.0, left: -0.5, right: 0.5 },
            area::Area { route: None, from: 3000.0, to: 3100.0, left: 0.0, right: 1.0 },
        ];
        assert_eq!(tab.paint_targets().len(), 2);
        tab.set_mode(commands::Mode::Texture);
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 9 }, Some(Surface::Road));
        let on_branch = tab.doc.layout.branches[0].paint.clone();
        assert!(on_branch.len() == 1 && (on_branch[0].from, on_branch[0].to, on_branch[0].left) == (100.0, 180.0, -0.5) && on_branch[0].texture == TextureRef::Retail { stage: 25, texture: 9 }, "{on_branch:?} {}", tab.status);
        assert_eq!(tab.doc.layout.paint.len(), 1);
        assert_eq!(tab.doc.layout.road_texture, None, "the road's own texture is as it was");
        assert_eq!(tab.paint_in(&tab.areas[0]), [(Some(0), 0)]);
        assert!(!tab.paint_lines().is_empty());
        assert!(tab.doc.undo() && tab.doc.layout.branches[0].paint.is_empty() && tab.doc.layout.paint.is_empty(), "one undo step");
        assert!(tab.doc.redo());
        tab.doc.remove_paint(&[(Some(0), 0)]).unwrap();
        assert!(tab.doc.layout.branches[0].paint.is_empty() && tab.doc.layout.paint.len() == 1);
        // No area, a stretch marked on the branch's road: its whole width there.
        tab.areas.clear();
        let fork = tab.doc.layout.branches[0].from;
        tab.timeline.route = Some(0);
        tab.timeline.route_range = Some((fork + 200.0, fork + 260.0));
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 9 }, Some(Surface::Road));
        let last = tab.doc.layout.branches[0].paint.last().expect("painted").clone();
        assert!((last.from - 200.0).abs() < 0.01 && (last.to - 260.0).abs() < 0.01 && (last.left, last.right) == (-1.0, 1.0), "{last:?}");
        // A branch that is not there is refused.
        assert!(tab.doc.add_paint(vec![(Some(7), last)]).is_err());
    }

    /// Marked with a building in front: a texture let go over the building
    /// goes on the marked part, not on the area picked before it, and
    /// nowhere else.
    #[test]
    fn a_texture_let_go_over_a_building_goes_on_the_marked_part() {
        use crate::library::TextureDrag;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        tab.set_mode(commands::Mode::Texture);
        let old = gx_track::layout::Paint { from: 100.0, to: 200.0, left: -1.0, right: 1.0, texture: gx_track::layout::TextureRef::Retail { stage: 1, texture: 1 }, tile: None, adjust: None, hidden: false };
        tab.doc.add_paint(vec![(None, old.clone())]).unwrap();
        tab.designer.piece = Some(sections::Piece::Paint(None, 0));
        tab.timeline.range = Some((1000.0, 1200.0));
        // The pointer is over the sky: neither road nor barrier under it.
        tab.camera = Camera::looking([0.0, 5000.0, 0.0], [0.0, 9000.0, 1.0], 0.8);
        let at = tab.view_rect.unwrap().center();
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(at)]);
        let target = tab.texture_target(&ctx).expect("over the view");
        assert_eq!(target, Some(crate::scene::Surface::Road));
        tab.drop_texture(TextureDrag::Retail { stage: 25, texture: 9 }, target);
        let paint = &tab.doc.layout.paint;
        assert_eq!((paint.len(), &paint[0]), (2, &old), "{}", tab.status);
        assert_eq!((paint[1].from, paint[1].to), (1000.0, 1200.0));
        // And it is there to be seen: drawn with its texture.
        let green = gx_formats::texture::RgbaImage { width: 1, height: 1, rgba: vec![0, 255, 0, 255] };
        tab.designer.images.insert(format!("paint {:?}", paint[1].texture), Some(green));
        let drawn = |tab: &mut TrackTab| tab.road_meshes().iter().any(|m| m.textures.iter().flatten().any(|t| t.rgba == [0, 255, 0, 255]) && !m.triangles.is_empty());
        assert!(drawn(&mut tab));
        assert!(tab.doc.layout.gaps.is_empty() && tab.road_is_textured());
        // On a branch's road too.
        tab.doc.add_branch_at(1000.0).unwrap();
        let on_branch = tab.doc.layout.paint[1].clone();
        tab.doc.remove_paint(&[(None, 1)]).unwrap();
        tab.doc.add_paint(vec![(Some(0), gx_track::layout::Paint { from: 100.0, to: 180.0, ..on_branch })]).unwrap();
        apply_preview(&mut tab.preview, compute_preview(1, &tab.doc.layout, None, &[]));
        assert!(drawn(&mut tab), "{:?}", tab.preview.routes.len());
        tab.doc.layout.branches.clear();
        assert!(!drawn(&mut tab));
    }

    #[test]
    fn a_texture_over_an_object_has_no_surface() {
        use crate::objects::Asset;
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let sample = tab.samples().unwrap().1[40].clone();
        let c = sample.centre;
        let floor: Vec<gx_project::scenery::PreviewTriangle> = vec![([[-200.0, 0.0, -200.0], [200.0, 0.0, -200.0], [0.0, 0.0, 200.0]], [9, 9, 9])];
        let slab = Asset::Glb("slab.glb".into());
        tab.test_meshes(&[(slab.clone(), floor)]);
        tab.camera = Camera::looking([c[0], c[1] + 300.0, c[2] + 60.0], c, 0.8);
        let (mouse, _) = tab.camera.project(c, [view.width(), view.height()]).unwrap();
        let pointer = egui::pos2(view.min.x + mouse[0], view.min.y + mouse[1]);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(pointer)]);
        assert_eq!(tab.drop_target_surface(&ctx), Some(Some(crate::scene::Surface::Road)), "the road under the pointer");
        tab.doc.add_object(&slab, [c[0], c[1] + 50.0, c[2]]).unwrap();
        assert_eq!(tab.drop_target_surface(&ctx), Some(None), "an object above the road is in the way");
    }

    #[test]
    fn a_look_takes_the_place_of_what_was_there_in_one_undo_step() {
        use gx_track::layout::{Design, DesignPart, MaterialRef, SectionPoint};
        let look = |above: f32, from: f32, to: f32| {
            let point = |across: f32| SectionPoint { across, above, normal: [0.0, 1.0, 0.0], tail: vec![0.0, 0.0] };
            let part = DesignPart { name: "surface".into(), material: MaterialRef { stage: 1, model: "C01_ROAD01".into(), submesh: 1 }, points: vec![point(-0.5), point(0.5)], along: vec![0.0, 0.03], textures: Vec::new(), adjust: Vec::new(), barrier: false, hidden: false };
            designer::CourseLook { design: Design { name: "Aero Dive".into(), parts: vec![part] }, stage: 8, at: 200.0 + above, from, to }
        };
        let spans = |tab: &TrackTab| tab.doc.layout.design_uses.iter().map(|u| (u.design.clone(), u.from, u.to)).collect::<Vec<_>>();
        let named = |name: &str, from: f32, to: f32| (name.to_string(), from, to);
        let mut tab = test_tab(layout());
        let before = tab.doc.layout.clone();
        let steps = tab.doc.history().len();
        tab.draw_course_look(look(0.0, 100.0, 400.0)).unwrap();
        assert_eq!((tab.doc.history().len(), spans(&tab)), (steps + 1, vec![named("Aero Dive", 100.0, 400.0)]));
        // Another over the middle of it: the first stays on both sides.
        tab.draw_course_look(look(5.0, 200.0, 300.0)).unwrap();
        assert_eq!(spans(&tab), [named("Aero Dive", 100.0, 200.0), named("Aero Dive", 300.0, 400.0), named("Aero Dive 2", 200.0, 300.0)]);
        assert_eq!(tab.doc.history().len(), steps + 2, "one undo step each");
        // Trying another there: the one tried before is not left in the track's looks.
        tab.draw_course_look(look(7.0, 200.0, 300.0)).unwrap();
        assert_eq!(tab.doc.layout.designs.iter().map(|d| (d.name.as_str(), d.parts[0].points[0].above)).collect::<Vec<_>>(), [("Aero Dive", 0.0), ("Aero Dive 2", 7.0)]);
        // One that was changed is kept, used or not.
        tab.doc.edit_design_part(1, 0, |p| p.raise(1.0)).unwrap();
        tab.draw_stretch(None, 0.0, 1000.0).unwrap();
        assert!(spans(&tab).is_empty() && tab.designer.piece.is_none(), "the plain road again");
        assert_eq!(tab.doc.layout.designs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Aero Dive 2"]);
        // The same look elsewhere is not added twice; too short a stretch changes nothing.
        let changed = tab.doc.layout.designs[0].clone();
        tab.draw_stretch(Some(changed), 500.0, 600.0).unwrap();
        assert_eq!((tab.doc.layout.designs.len(), spans(&tab)), (1, vec![named("Aero Dive 2", 500.0, 600.0)]));
        let drawn = tab.doc.layout.clone();
        assert!(tab.draw_course_look(look(9.0, 500.0, 502.0)).is_err() && tab.doc.layout == drawn);
        // The picked look's stretch is what the next choice is for.
        tab.designer.piece = Some(sections::Piece::Use(0));
        tab.timeline.range = None;
        if tab.lap_length() > 600.0 {
            assert_eq!(tab.look_target(), Ok((500.0, 600.0, false)));
        }
        while tab.doc.history().len() > steps {
            tab.doc.undo();
        }
        assert_eq!(tab.doc.layout, before);
    }

    #[test]
    fn the_textures_group_shows_a_retail_source_and_clear_empties_it() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.doc.set_road_texture_ref(Some(TextureRef::Retail { stage: 25, texture: 7 })).unwrap();
        tab.side = SideTab::Assets;
        ctx.data_mut(|d| d.insert_persisted(egui::Id::new("Road and barrier textures").with("collapsing"), true));
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.library.is_some());
        // Clear is `set_road_texture_ref(None)`: one undo step back to nothing.
        let depth = tab.doc.history().len();
        tab.doc.set_road_texture_ref(None).unwrap();
        assert_eq!((tab.doc.layout.road_texture.clone(), tab.doc.history().len()), (None, depth + 1));
    }

    /// Every module in every mode, with each kind of thing selected, keeps
    /// to its panel: nothing is cut off at the panel's edge.
    fn panels_hold_their_contents(mode: commands::Mode) {
        use crate::objects::Asset;
        let selections: [(&str, fn(&mut TrackTab)); 9] = [
            ("nothing", |_| {}),
            ("nothing (the lap open, the guide shown)", |tab| {
                tab.doc = LayoutDoc::new(crate::presets::Starter::draw_your_own().layout);
                tab.first_lap.raced = false;
            }),
            ("a point", |tab| tab.doc.select_point(Some(2))),
            ("points together", |tab| {
                tab.run_command("edit.lap_points").unwrap();
            }),
            ("a pad", |tab| tab.doc.select_effect(Some(EffectRef::Dash(0)))),
            ("a model", |tab| {
                let id = tab.doc.add_object(&Asset::Retail { stage: 25, model: "SAN_BIG_GATE_WITH_A_LONG_NAME_INDEED".into() }, [10.0, 0.0, 10.0]).unwrap();
                tab.objects = vec![id];
            }),
            ("a file's model", |tab| {
                let id = tab.doc.add_object(&Asset::Glb("assets/a_rather_long_file_name_for_a_model_of_a_tree.glb".into()), [10.0, 0.0, 10.0]).unwrap();
                tab.objects = vec![id];
            }),
            ("a branch", |tab| {
                tab.doc.add_branch_at(1000.0).unwrap();
            }),
            ("a stretch", |tab| tab.timeline.range = Some((1000.0, 1200.0))),
        ];
        let mut over: Vec<String> = Vec::new();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::fonts());
        crate::theme::apply(&ctx);
        for (what, select) in selections {
            for module in SideTab::ALL {
                let mut tab = test_tab(layout());
                tab.dock = dock::Dock::all_left();
                frame(&ctx, &mut tab, vec![]);
                select(&mut tab);
                tab.set_mode(mode);
                for _ in 0..4 {
                    (tab.side, tab.side_was_auto) = (module, false);
                    frame(&ctx, &mut tab, vec![]);
                }
                crate::kit::overflow::take(&ctx);
                frame(&ctx, &mut tab, vec![]);
                for (place, by) in crate::kit::overflow::take(&ctx) {
                    over.push(format!("{} · {} with {what} selected: {by:.0} too wide ({place})", mode.name(), module.name()));
                }
            }
        }
        assert!(over.is_empty(), "{} panels cut their contents off:\n{}", over.len(), over.join("\n"));
    }

    #[test]
    fn panels_hold_their_contents_in_track_mode() {
        panels_hold_their_contents(commands::Mode::Track);
    }

    #[test]
    fn panels_hold_their_contents_in_surface_mode() {
        panels_hold_their_contents(commands::Mode::Surface);
    }

    #[test]
    fn panels_hold_their_contents_in_decorate_mode() {
        panels_hold_their_contents(commands::Mode::Decorate);
    }

    #[test]
    fn panels_hold_their_contents_in_texture_mode() {
        panels_hold_their_contents(commands::Mode::Texture);
    }

    /// The Studio's cards hold their contents too, in a small window as in a
    /// large one.
    #[test]
    fn studio_cards_hold_their_contents() {
        use crate::objects::Asset;
        let mut over = Vec::new();
        for width in [1100.0, 1400.0, 1900.0] {
            for section in studio::Section::ALL {
                let ctx = egui::Context::default();
                ctx.set_fonts(crate::theme::fonts());
                crate::theme::apply(&ctx);
                // (With the cards for what is not in a built track too.)
                crate::settings::set(&ctx, studio::UNBUILT, true).unwrap();
                let mut tab = test_tab(layout());
                tab.doc.add_object(&Asset::Retail { stage: 5, model: "TOW_BUILDING03_A_LOD".into() }, [10.0, 0.0, 10.0]).unwrap();
                (tab.studio_open, tab.studio_section) = (true, section);
                for _ in 0..4 {
                    crate::kit::overflow::take(&ctx);
                    let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0)));
                    let _ = ctx.run(egui::RawInput { screen_rect, ..Default::default() }, |ctx| tab.ui(ctx));
                }
                over.extend(crate::kit::overflow::take(&ctx).into_iter().map(|(card, by)| format!("{width}: {by:.0} too wide ({card})")));
            }
        }
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// The sky's layers are changed in the Studio, each change one step back.
    #[test]
    fn a_sky_layer_is_raised_in_one_undo_step_and_back_to_the_venues() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::theme::fonts());
        crate::theme::apply(&ctx);
        let mut tab = test_tab(layout());
        let mut sky = tab.doc.layout.atmosphere.clone();
        sky.venue = gx_track::atmosphere::Venue::PhantomRoad;
        tab.doc.set_atmosphere(sky.clone()).unwrap();
        (tab.studio_open, tab.studio_section) = (true, studio::Section::World);
        (0..3).for_each(|_| frame(&ctx, &mut tab, vec![]));
        // (Looking at the panel changes nothing.)
        assert_eq!(tab.doc.layout.atmosphere, sky);
        drag_field(&ctx, &mut tab, "up 0");
        let layers = tab.doc.layout.atmosphere.sky.clone().expect("its own layers now");
        assert!(layers[0].offset[1] > 0.0 && layers[1..] == sky.layers(tab.slot)[1..], "{layers:?}");
        tab.doc.undo();
        assert_eq!(tab.doc.layout.atmosphere, sky);
    }

    /// Drag the field that reads `value` in the side panel by 40 px over
    /// ten frames, and let go.
    fn drag_field(ctx: &egui::Context, tab: &mut TrackTab, value: &str) {
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        // (High enough for a whole panel.)
        let mut frame = |events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 1800.0)));
            ctx.run(egui::RawInput { screen_rect, events, ..Default::default() }, |ctx| tab.ui(ctx)).shapes
        };
        (0..3).for_each(|_| drop(frame(vec![])));
        let at = frame(vec![]).iter().find_map(|s| find(&s.shape, value)).unwrap_or_else(|| panic!("no field reads {value}"));
        frame(vec![egui::Event::PointerMoved(at)]);
        frame(vec![button(at, true)]);
        for step in 1..=10 {
            frame(vec![egui::Event::PointerMoved(at + egui::vec2(4.0 * step as f32, 0.0))]);
        }
        frame(vec![button(at + egui::vec2(40.0, 0.0), false)]);
        frame(vec![]);
    }

    #[test]
    fn dragging_a_field_is_one_undo_step() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        tab.dock = dock::Dock::all_left();
        for _ in 0..3 {
            frame(&ctx, &mut tab, vec![]);
        }
        let (width, steps) = (tab.doc.layout.width, tab.doc.history().len());
        drag_field(&ctx, &mut tab, &format!("{width} u"));
        assert!(tab.doc.layout.width > width, "it moved");
        assert_eq!(tab.doc.history().len(), steps + 1, "one step for one drag");
        // A slider that previews as it moves: a step of its own, closed when
        // it is let go, so that the next edit is another.
        (tab.studio_open, tab.studio_section) = (true, studio::Section::World);
        let near = tab.doc.layout.atmosphere.resolve(tab.slot).fog_start;
        drag_field(&ctx, &mut tab, &format!("near {near}"));
        assert!(tab.doc.layout.atmosphere.fog_start.is_some_and(|v| v > near));
        assert_eq!(tab.doc.history().len(), steps + 2);
        tab.doc.set_node_spacing(77.0).unwrap();
        assert_eq!(tab.doc.history().len(), steps + 3);
        for _ in 0..3 {
            tab.doc.undo();
        }
        assert_eq!((tab.doc.layout.width, tab.doc.layout.atmosphere.fog_start), (width, None));
    }

    #[test]
    fn the_studio_keeps_undo_and_leaves_the_selection_alone() {
        let ctx = egui::Context::default();
        let mut tab = test_tab(layout());
        frame(&ctx, &mut tab, vec![]);
        let before = tab.doc.layout.clone();
        tab.doc.select_effect(Some(EffectRef::Dash(0)));
        tab.studio_open = true;
        tab.doc.set_width(123.0).unwrap();
        let press = |ctx: &egui::Context, tab: &mut TrackTab, key: egui::Key, modifiers: egui::Modifiers| {
            for pressed in [true, false] {
                frame_with(ctx, tab, vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
            }
        };
        press(&ctx, &mut tab, egui::Key::H, egui::Modifiers::NONE);
        assert_eq!(tab.doc.undo_depth(), 1, "H hides nothing behind the Studio");
        press(&ctx, &mut tab, egui::Key::Z, egui::Modifiers::COMMAND | egui::Modifiers::CTRL);
        assert_eq!(tab.doc.layout, before);
        assert!(tab.studio_open);
        press(&ctx, &mut tab, egui::Key::F3, egui::Modifiers::NONE);
        assert!(!tab.studio_open && tab.mode == commands::Mode::Decorate);
        press(&ctx, &mut tab, egui::Key::F6, egui::Modifiers::NONE);
        assert!(tab.studio_open);
    }

    /// A box of 80 × 16 × 52 round the origin.
    fn box_mesh() -> Vec<gx_project::scenery::PreviewTriangle> {
        let (x, y, z) = (40.0_f32, 8.0_f32, 26.0_f32);
        let c = [[-x, -y, -z], [x, -y, -z], [x, y, -z], [-x, y, -z], [-x, -y, z], [x, -y, z], [x, y, z], [-x, y, z]];
        [[3, 2, 6, 7], [0, 4, 5, 1], [0, 1, 2, 3], [4, 7, 6, 5], [0, 3, 7, 4], [1, 5, 6, 2]]
            .into_iter()
            .flat_map(|[p, q, r, s]| [([c[p], c[q], c[r]], [95, 200, 255]), ([c[p], c[r], c[s]], [95, 200, 255])])
            .collect()
    }

    /// A tab with the Studio open and a box of 40 at `at` that rises by 100
    /// after half of its 120 frames, its mesh loaded.
    fn studio_tab(at: V3) -> TrackTab {
        use gx_track::stage_studio::{AnimKeyframe, ObjectAnimation};
        let mut tab = test_tab(layout());
        let asset = Asset::Retail { stage: 5, model: "TOW_BUILDING03_A_LOD".into() };
        tab.doc.add_object(&asset, at).unwrap();
        let mut item = tab.doc.layout.retail_scenery[0].clone();
        let key = |frame, y| AnimKeyframe { frame, offset: [0.0, y, 0.0], ..Default::default() };
        item.behavior.animation = ObjectAnimation { enabled: true, duration_frames: 120.0, looping: true, keyframes: vec![key(0.0, 0.0), key(60.0, 100.0), key(120.0, 0.0)] };
        tab.doc.set_retail_scenery(0, item).unwrap();
        tab.meshes.insert(asset, Arc::new(box_mesh()));
        tab.set_studio(Some(studio::Section::Zones));
        tab.studio.playing = false;
        tab
    }

    /// Where `at` is on the screen.
    fn on_screen(tab: &TrackTab, at: V3) -> egui::Pos2 {
        let rect = tab.view_rect.unwrap();
        let (px, _) = tab.camera.project(at, [rect.width(), rect.height()]).unwrap();
        rect.min + egui::vec2(px[0], px[1])
    }

    #[test]
    fn a_click_in_the_view_picks_what_the_studio_animates() {
        let ctx = egui::Context::default();
        let far = [900.0, 60.0, 900.0];
        let mut tab = studio_tab(far);
        frame(&ctx, &mut tab, vec![]);
        tab.camera.target = far;
        tab.camera.distance = 600.0;
        frame(&ctx, &mut tab, vec![]);
        // Half way through its motion it is picked where it is drawn, not where it was put.
        tab.studio.clock = 60.0;
        let (rest, now) = (on_screen(&tab, far), on_screen(&tab, [far[0], far[1] + 100.0, far[2]]));
        click(&ctx, &mut tab, rest, Default::default());
        assert!(tab.objects.is_empty(), "it is not there now");
        click(&ctx, &mut tab, now, Default::default());
        assert_eq!(tab.studio_target(), Some(studio::Target::Object(ObjectId::Retail(0))));
        assert_eq!(tab.studio_section, studio::Section::Animate);
        assert!(tab.studio_open);
        // What is drawn moved with it.
        let top = |tab: &mut TrackTab| tab.object_tris().iter().flat_map(|t| t.v).map(|v| v[1]).fold(f32::MIN, f32::max);
        let high = top(&mut tab);
        tab.studio.clock = 0.0;
        assert_eq!(high - top(&mut tab), 100.0);
        let layout = tab.doc.layout.clone();
        assert_eq!(layout.retail_scenery[0].position, far, "looking at a motion moves nothing");
    }

    #[test]
    fn a_zones_marker_is_dragged_in_the_view_in_one_step() {
        let ctx = egui::Context::default();
        let mut tab = studio_tab([900.0, 60.0, 900.0]);
        let mut studio = tab.doc.layout.studio.clone();
        let at = [-700.0, 0.0, -700.0];
        studio.gates.push(gx_track::stage_studio::CourseGateDef { name: "g".into(), position: at, angles_deg: [0.0; 3], width: 120.0, height: 60.0, round: 1 });
        tab.doc.set_studio(studio).unwrap();
        frame(&ctx, &mut tab, vec![]);
        tab.camera.target = at;
        tab.camera.distance = 900.0;
        frame(&ctx, &mut tab, vec![]);
        let (from, steps, points) = (on_screen(&tab, at), tab.doc.history().len(), tab.doc.layout.points.clone());
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from)]);
        frame(&ctx, &mut tab, vec![button(from, true)]);
        for step in 1..=8 {
            frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(from + egui::vec2(10.0 * step as f32, 0.0))]);
        }
        frame(&ctx, &mut tab, vec![button(from + egui::vec2(80.0, 0.0), false)]);
        frame(&ctx, &mut tab, vec![]);
        let moved = tab.doc.layout.studio.gates[0].position;
        let end = on_screen(&tab, moved);
        assert!((end - (from + egui::vec2(80.0, 0.0))).length() < 2.0, "it follows the pointer: {end:?} from {from:?}");
        assert_eq!(tab.doc.history().len(), steps + 1);
        assert_eq!(tab.doc.layout.points, points, "no road is edited in the Studio");
        assert_eq!(tab.studio.picked, Some(studio::Item::Gate(0)));
        for pressed in [true, false] {
            frame(&ctx, &mut tab, vec![egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed, repeat: false, modifiers: Default::default() }]);
        }
        assert!(tab.doc.layout.studio.gates.is_empty());
    }

    #[test]
    fn fog_over_time_plays_in_the_studio_and_stands_at_its_first_key_elsewhere() {
        use gx_track::stage_studio::FogKeyframe;
        let mut tab = studio_tab([0.0; 3]);
        let mut studio = tab.doc.layout.studio.clone();
        let key = |frame, end| FogKeyframe { frame, start: 100.0, end, color: [10, 20, 30] };
        studio.fog_curves.keyframes = vec![key(0.0, 1000.0), key(100.0, 3000.0)];
        studio.fog_curves.enabled = true;
        tab.doc.set_studio(studio).unwrap();
        tab.studio.clock = 50.0;
        let sky = tab.live_atmosphere().unwrap();
        assert_eq!((sky.fog_end, sky.fog_type), (2000.0, 4));
        tab.set_studio(None);
        assert_eq!(tab.live_atmosphere().unwrap().fog_end, 1000.0);
    }

    #[test]
    fn a_courses_road_is_offered_normal_points_and_takes_what_was_asked_for() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else { return };
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace::create_from_course(&iso, &dir.path().join("track"), 15).unwrap();
        let mut tab = TrackTab::new(workspace, iso).unwrap();
        let ctx = egui::Context::default();
        let until = |tab: &mut TrackTab, done: &dyn Fn(&TrackTab) -> bool| {
            for _ in 0..1500 {
                frame(&ctx, tab, vec![]);
                if done(tab) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("{} {:?}", tab.status, tab.course.problem);
        };
        until(&mut tab, &|tab| tab.course.is_as_built() && tab.preview.track.is_some());
        let own = tab.doc.layout.clone();
        tab.timeline.cursor = Some(500.0);
        tab.run_command("add.boost").unwrap();
        assert_eq!(tab.doc.layout, own, "nothing changes before the answer");
        until(&mut tab, &|tab| tab.to_normal.as_ref().is_some_and(|offer| offer.is_ready()));
        let text = frame_text(&ctx, &mut tab, vec![]);
        assert!(text.contains("Add boost pad") && text.contains("goes without") && text.contains("Use normal points"), "{text}");
        let pads = tab.to_normal.as_ref().unwrap().pads();
        tab.answer_normal_points(true);
        until(&mut tab, &|tab| tab.to_normal.is_none());
        assert!(!tab.doc.layout.is_course_road() && tab.doc.layout.course.is_some(), "{}", tab.status);
        assert_eq!(tab.doc.layout.effects.dash.len(), pads + 1, "and the pad is on it: {}", tab.status);
        assert!(tab.command_state("road.normal_points").is_err());
        // Only the road round the pad is new; the rest is the course's.
        until(&mut tab, &|tab| tab.preview_rx.is_none() && tab.preview.revision == tab.doc.revision());
        assert!((0.5..0.99).contains(&tab.preview.own.share), "{} {:?}", tab.preview.own.share, tab.preview.issues);
        // Its surroundings are still drawn and can be changed.
        until(&mut tab, &|tab| tab.course.is_as_built() && tab.preview_rx.is_none());
        assert!(tab.doc.layout.course.as_ref().unwrap().known.0.len() > 100);
        // The pad is one step, the road another.
        assert!(tab.doc.undo() && tab.doc.undo());
        assert_eq!(tab.doc.layout, own);
        // The answer may be no; and an edit that the road cannot take asks too.
        until(&mut tab, &|tab| tab.preview_rx.is_none());
        let refused = tab.doc.add_rail_at(500.0, gx_track::generate::Rails::None).map(|_| ());
        tab.edited(refused);
        assert!(tab.to_normal.is_some(), "{}", tab.status);
        tab.answer_normal_points(false);
        assert!(tab.to_normal.is_none());
        assert_eq!(tab.doc.layout, own);
    }

    #[test]
    fn a_courses_own_object_is_clicked_deleted_put_back_and_copied() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else { return };
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace::create_from_course(&iso, &dir.path().join("track"), 15).unwrap();
        let mut tab = TrackTab::new(workspace, iso).unwrap();
        let ctx = egui::Context::default();
        let settle = |tab: &mut TrackTab| {
            for _ in 0..600 {
                frame(&ctx, tab, vec![]);

                if tab.course.is_as_built() && tab.preview_rx.is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(tab.course.is_as_built(), "{:?}", tab.course.problem);
        };
        settle(&mut tab);
        let untouched = tab.doc.layout.clone();
        // A spot in the view with one of the course's objects under it.
        let spot = |tab: &TrackTab| {
            let rect = tab.view_rect.unwrap();
            (0..400)
                .map(|n| rect.min + egui::vec2(rect.width() * ((n % 20) as f32 + 0.5) / 20.0, rect.height() * ((n / 20) as f32 + 0.5) / 20.0))
                .find(|&at| {
                    let (size, mouse) = ([rect.width(), rect.height()], [at.x - rect.min.x, at.y - rect.min.y]);
                    matches!(tab.studio_hit(mouse, size).0, Some(ObjectId::Course(_)))
                })
                .expect("something of the course is in the view")
        };
        let at = spot(&tab);
        click(&ctx, &mut tab, at, Default::default());
        let [picked @ ObjectId::Course(k)] = tab.objects[..] else { panic!("{:?}", tab.objects) };
        tab.run_command("edit.delete").unwrap();
        assert!(tab.doc.layout.course_object(k).unwrap().1.hidden && tab.objects.is_empty());
        settle(&mut tab);
        pause(&ctx, &mut tab);
        assert!(tab.doc.undo());
        assert_eq!(tab.doc.layout, untouched);
        settle(&mut tab);
        let at = spot(&tab);
        click(&ctx, &mut tab, at, Default::default());
        assert!(matches!(tab.objects[..], [ObjectId::Course(_)]), "it can be chosen again: {:?}", tab.objects);
        // Moved and put back; a copy is a placed model in the same pose.
        tab.doc.nudge_objects(&[picked], [50.0, 0.0, 0.0], 30.0).unwrap();
        assert!(tab.doc.layout.course_object_changed(k));
        tab.doc.end_gesture();
        tab.doc.put_back_objects(&[picked]).unwrap();
        assert_eq!(tab.doc.layout, untouched);
        let copy = tab.doc.duplicate_objects(&[picked], [0.0; 3]).unwrap()[0];
        let (own, copied) = (crate::objects::object_pose(&tab.doc.layout, picked, None).unwrap(), crate::objects::object_pose(&tab.doc.layout, copy, None).unwrap());
        assert_eq!((own.angles, own.scale), (copied.angles, copied.scale));
        // Replaced: the course keeps it hidden, another stands there.
        let made = tab.doc.replace_objects(&[picked], &Asset::Retail { stage: 15, model: "FIR_ELV_A_LOD".into() }).unwrap();
        assert!(tab.doc.layout.course_object(k).unwrap().1.hidden);
        assert_eq!(crate::objects::object_asset(&tab.doc.layout, made[0]).unwrap().1, own.position);
    }
}
