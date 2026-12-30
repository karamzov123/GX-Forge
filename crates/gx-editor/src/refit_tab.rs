//! Reshape a retail course through control points (Milestone 4 step 3,
//! `gx_track::refit`): the fitted lens's points are dragged in 3D (on the
//! ground, Alt for height) or typed in the side panel (position, bank,
//! width). The preview shows the reshaped road the game will drive, with
//! the lens's warnings (folds, turns the road could not take, refusals).
//! Build & Test applies the lens to the project (from retail every time),
//! saves it, patches a copy of the Source ISO into `<project>-builds/` and
//! races it in Dolphin.

use crate::camera::{Camera, V3};
use crate::dolphin::{Controls, LaunchConfig, Session, foreign_dolphins};
use crate::pick::{ground_hit, pick_point};
use crate::scene::{Line, Scene, Tri};
use eframe::egui;
use gx_formats::coli_layout::TrackGraph;
use crate::asset_browser::{AssetBrowser, Pick, placed_tris, stage_label};
use gx_project::scenery::PreviewTriangle;
use gx_project::{PlacedModel, ProjectFolder};
use std::collections::HashMap;
use std::sync::Arc;
use gx_track::layout::LayoutPoint;
use gx_track::refit::{Lens, LapMap};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant, SystemTime};

const ROAD: [u8; 4] = [120, 124, 136, 255];
const EDGE: [u8; 4] = [235, 40, 130, 255];
const GHOST: [u8; 4] = [120, 120, 120, 150];
const POINT: egui::Color32 = egui::Color32::from_rgb(255, 200, 40);
const SELECTED: egui::Color32 = egui::Color32::from_rgb(80, 220, 255);
const MOVED: egui::Color32 = egui::Color32::from_rgb(255, 120, 40);

/// Everything an undo step restores: both lenses (adding or removing a
/// point changes both) and the placed scenery.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    fitted: Lens,
    edited: Lens,
    scenery: Vec<PlacedModel>,
}

/// The edited lens and placed scenery, with selection and undo.
#[derive(Debug, Clone)]
pub struct LensDoc {
    pub fitted: Lens,
    pub edited: Lens,
    pub selection: Option<usize>,
    /// Retail models from other stages placed in the course.
    pub scenery: Vec<PlacedModel>,
    pub scenery_selection: Option<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    gesture: Option<Snapshot>,
    /// The pointer is down: what is edited until it is let go is one step.
    held: bool,
    /// The gesture was opened by an edit under a held pointer.
    held_gesture: bool,
    revision: u64,
    scenery_revision: u64,
}

impl LensDoc {
    pub fn new(fitted: Lens, edited: Lens) -> Self {
        Self {
            fitted,
            edited,
            selection: None,
            scenery: Vec::new(),
            scenery_selection: None,
            undo: Vec::new(),
            redo: Vec::new(),
            gesture: None,
            held: false,
            held_gesture: false,
            revision: 0,
            scenery_revision: 0,
        }
    }

    pub fn scenery_revision(&self) -> u64 {
        self.scenery_revision
    }

    /// Place a model; selects it.
    pub fn add_scenery(&mut self, item: PlacedModel) -> usize {
        self.record();
        self.scenery.push(item);
        self.scenery_revision += 1;
        self.scenery_selection = Some(self.scenery.len() - 1);
        self.scenery.len() - 1
    }

    /// Change placement `i`; false when refused (not finite, scale not
    /// positive) or unchanged.
    pub fn set_scenery(&mut self, i: usize, item: PlacedModel) -> bool {
        let valid = item.position.iter().all(|v| v.is_finite()) && item.yaw.is_finite() && item.scale.is_finite() && item.scale > 0.0;
        if !valid || self.scenery.get(i).is_none_or(|old| *old == item) {
            return false;
        }
        self.record();
        self.scenery[i] = item;
        self.scenery_revision += 1;
        true
    }

    pub fn remove_scenery(&mut self, i: usize) -> bool {
        if i >= self.scenery.len() {
            return false;
        }
        self.record();
        self.scenery.remove(i);
        self.scenery_revision += 1;
        self.scenery_selection = None;
        true
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Point 0 is the start line, where the game places the grid.
    pub fn editable(&self, point: usize) -> bool {
        point != 0 && point < self.edited.points.len()
    }

    fn changed(&mut self) {
        self.revision += 1;
    }

    /// Start a drag: one undo step for everything until [`Self::end_gesture`].
    pub fn begin_gesture(&mut self) {
        if self.gesture.is_none() {
            self.gesture = Some(self.snapshot());
        }
    }

    /// The pointer is down (or was let go just now): see `LayoutDoc::hold`.
    pub fn hold(&mut self) {
        self.held = true;
    }

    pub fn release(&mut self) {
        self.held = false;
        if std::mem::take(&mut self.held_gesture) {
            self.end_gesture();
        }
    }

    pub fn end_gesture(&mut self) {
        self.held_gesture = false;
        if let Some(before) = self.gesture.take()
            && before != self.snapshot()
        {
            self.undo.push(before);
            self.redo.clear();
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { fitted: self.fitted.clone(), edited: self.edited.clone(), scenery: self.scenery.clone() }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        let scenery_changed = snapshot.scenery != self.scenery;
        (self.fitted, self.edited, self.scenery) = (snapshot.fitted, snapshot.edited, snapshot.scenery);
        if scenery_changed {
            self.scenery_revision += 1;
        }
        if self.scenery_selection.is_some_and(|i| i >= self.scenery.len()) {
            self.scenery_selection = None;
        }
    }

    fn record(&mut self) {
        if self.held && self.gesture.is_none() {
            self.begin_gesture();
            self.held_gesture = true;
        }
        if self.gesture.is_none() {
            self.undo.push(self.snapshot());
            self.redo.clear();
        }
    }

    /// Add a control point at lap distance `s` of the retail course
    /// (`retail`), keeping the edited shape; selects it.
    pub fn insert(&mut self, retail: &TrackGraph, s: f64) -> Result<usize, String> {
        let (fitted, edited, i) = gx_track::refit::insert_point(retail, &self.fitted, &self.edited, s).map_err(|e| e.to_string())?;
        self.record();
        (self.fitted, self.edited) = (fitted, edited);
        self.selection = Some(i);
        self.changed();
        Ok(i)
    }

    /// Remove control point `i` (not the start point).
    pub fn remove(&mut self, retail: &TrackGraph, i: usize) -> Result<(), String> {
        let (fitted, edited) = gx_track::refit::remove_point(retail, &self.fitted, &self.edited, i).map_err(|e| e.to_string())?;
        self.record();
        (self.fitted, self.edited) = (fitted, edited);
        self.selection = Some(i - 1);
        self.changed();
        Ok(())
    }

    /// Set a point (not point 0); false when refused.
    pub fn set_point(&mut self, point: usize, value: LayoutPoint) -> bool {
        let finite = [value.x, value.y, value.z, value.bank].iter().all(|v| v.is_finite());
        if !self.editable(point) || !finite || self.edited.points[point] == value {
            return false;
        }
        self.record();
        self.edited.points[point] = value;
        self.changed();
        true
    }

    pub fn set_width(&mut self, point: usize, width: f32) -> bool {
        if !self.editable(point) || !(width.is_finite() && width > 1.0 && width <= 1000.0) || self.edited.widths[point] == width {
            return false;
        }
        self.record();
        self.edited.widths[point] = width;
        self.changed();
        true
    }

    /// Put a point (position, bank, width) back where it was fitted.
    pub fn reset_point(&mut self, point: usize) -> bool {
        if point >= self.edited.points.len() || (self.edited.points[point] == self.fitted.points[point] && self.edited.widths[point] == self.fitted.widths[point]) {
            return false;
        }
        self.record();
        self.edited.points[point] = self.fitted.points[point];
        self.edited.widths[point] = self.fitted.widths[point];
        self.changed();
        true
    }

    pub fn reset_all(&mut self) -> bool {
        if self.edited == self.fitted {
            return false;
        }
        self.record();
        self.edited = self.fitted.clone();
        self.changed();
        true
    }

    pub fn moved(&self, point: usize) -> bool {
        self.edited.points.get(point) != self.fitted.points.get(point) || self.edited.widths.get(point) != self.fitted.widths.get(point)
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else { return false };
        let now = self.snapshot();
        self.restore(before);
        self.redo.push(now);
        self.fix_selection();
        self.changed();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else { return false };
        let now = self.snapshot();
        self.restore(after);
        self.undo.push(now);
        self.fix_selection();
        self.changed();
        true
    }

    fn fix_selection(&mut self) {
        if self.selection.is_some_and(|i| i >= self.edited.points.len()) {
            self.selection = None;
        }
    }
}

/// The reshaped road for one lens revision.
#[derive(Default)]
pub struct LensPreview {
    pub revision: u64,
    pub scene: Option<Scene>,
    /// Folds, turns not followed, roots bent and how.
    pub notes: Vec<String>,
    /// Why the lens was refused (the scene keeps the last good road).
    pub error: Option<String>,
    /// Centre of the reshaped main route by lap distance (for picking the
    /// road and drawing folds).
    pub route: Vec<(f64, V3)>,
    /// Lap stretches where the road folds over (drawn red).
    pub folds: Vec<(f32, f32)>,
}

/// Road quads and edge lines along the main route of `graph`, every `step`
/// units of lap.
pub fn route_scene(graph: &TrackGraph, step: f64, road: [u8; 4], edge: [u8; 4]) -> Result<Scene, String> {
    let map = LapMap::new(graph).map_err(|e| e.to_string())?;
    let n = ((map.length() / step).ceil() as usize).clamp(8, 20_000);
    let mut sides: Vec<Option<(V3, V3)>> = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let s = map.length() * i as f64 / n as f64;
        sides.push(map.frame(s).map(|f| {
            let half = f.width / 2.0;
            let at = |k: f64| -> V3 { std::array::from_fn(|c| (f.origin[c] + f.right[c] * half * k) as f32) };
            (at(-1.0), at(1.0))
        }));
    }
    let mut scene = Scene::default();
    for pair in sides.windows(2) {
        let (Some((l0, r0)), Some((l1, r1))) = (pair[0], pair[1]) else { continue };
        scene.tris.push(Tri { v: [l0, r0, r1], color: road, decal: false });
        scene.tris.push(Tri { v: [l0, r1, l1], color: road, decal: false });
        scene.lines.push(Line { a: l0, b: l1, color: edge });
        scene.lines.push(Line { a: r0, b: r1, color: edge });
    }
    for (l, r) in sides.iter().flatten() {
        for p in [l, r] {
            scene.bounds = Some(match scene.bounds {
                None => (*p, *p),
                Some((lo, hi)) => (std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k]))),
            });
        }
    }
    Ok(scene)
}

/// Bend `retail` by the lens and mesh it (pure; run on a worker thread).
pub fn compute_preview(revision: u64, retail: &TrackGraph, fitted: &Lens, edited: &Lens) -> LensPreview {
    let mut preview = LensPreview { revision, ..Default::default() };
    match gx_track::refit::apply(retail, fitted, edited) {
        Ok(bent) => {
            let [kept, free, moved] = bent.roots;
            if kept + free + moved > 0 {
                preview.notes.push(format!("{} roots bent ({kept} keeping rz, {free} all angles, {moved} position only)", kept + free + moved));
            }
            if bent.unfollowed_turn > 0.5 {
                preview.notes.push(format!("the road keeps its retail angle where the bend asked {:.1}° more", bent.unfollowed_turn));
            }
            for (from, to) in &bent.folds {
                preview.notes.push(format!("folds at lap {from:.0}..{to:.0} (red): turn tighter than half the road (spread the move over more points)"));
            }
            preview.folds = bent.folds.clone();
            if let Ok(map) = LapMap::new(&bent.graph) {
                let n = ((map.length() / 8.0).ceil() as usize).clamp(8, 20_000);
                preview.route = (0..=n)
                    .filter_map(|i| {
                        let s = map.length() * i as f64 / n as f64;
                        map.frame(s).map(|f| (s, f.origin.map(|v| v as f32)))
                    })
                    .collect();
            }
            match route_scene(&bent.graph, 12.0, ROAD, EDGE) {
                Ok(mut scene) => {
                    if bent.graph != *retail
                        && let Ok(ghost) = route_scene(retail, 24.0, ROAD, GHOST)
                    {
                        scene.lines.extend(ghost.lines);
                    }
                    preview.scene = Some(scene);
                }
                Err(error) => preview.error = Some(error),
            }
        }
        Err(error) => preview.error = Some(error.to_string()),
    }
    preview
}

enum Drag {
    Orbit,
    Pan,
    Ground { point: usize, offset: [f32; 2], y: f32 },
    Height { point: usize, y0: f32, press_y: f32, per_px: f32 },
    /// A placed scenery model moved on the ground at its height.
    Scenery { index: usize, offset: [f32; 2], y: f32 },
}

#[derive(Debug, Clone, Copy)]
enum MenuTarget {
    Point(usize),
    /// The road at this lap distance.
    Road(f64),
}

type BuildOutcome = Result<(PathBuf, Session), (String, Option<Session>)>;

pub struct RefitTab {
    project_path: PathBuf,
    iso: PathBuf,
    retail: TrackGraph,
    pub doc: LensDoc,
    camera: Camera,
    gl: crate::gl_view::GlView,
    preview: LensPreview,
    preview_rx: Option<Receiver<LensPreview>>,
    requested: u64,
    last_edit: Instant,
    drag: Option<Drag>,
    controls: Controls,
    build_rx: Option<Receiver<BuildOutcome>>,
    session: Option<Session>,
    pub status: String,
    framed: bool,
    /// What a right-click menu acts on.
    menu_target: Option<MenuTarget>,
    /// Scenery from other stages: the browser window, a chosen model waiting
    /// for a click in 3D, and preview meshes by (stage, model).
    browser: Option<AssetBrowser>,
    placing: Option<Pick>,
    meshes: HashMap<(u8, String), Arc<Vec<PreviewTriangle>>>,
    /// (lens preview revision, scenery revision) last sent to the GL view.
    gl_key: (u64, u64),
    /// A or D left the orbit for the free camera (drags turn the view).
    free_camera: bool,
    /// When Ctrl went down, and whether it was used as a modifier since.
    /// The keyboard camera's held keys.
    keys: crate::track_tab::view3d::KeyCamera,
    /// The last scrolling was a trackpad's.
    trackpad: bool,
    /// Set when the user asks to leave the tab.
    pub close_requested: bool,
}

impl RefitTab {
    /// Open the lens of the retail project saved at `project_path` (the one
    /// last applied, else a fresh fit every 200 units).
    pub fn open(project_path: PathBuf, iso: PathBuf) -> Result<RefitTab, String> {
        let project = ProjectFolder::load(&project_path).map_err(|e| e.to_string())?;
        let retail = gx_formats::coli_layout::read_track_graph(&project.retail_coli().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        // The lens last applied (points may have been added or removed:
        // refit the retail course at its anchors), else a fresh fit.
        let stored = project.stored_lens().map_err(|e| e.to_string())?;
        let (fitted, edited) = match stored.and_then(|lens| project.lens_baseline(&lens).ok().map(|fitted| (fitted, lens))) {
            Some(pair) => pair,
            None => {
                let fitted = project.fitted_lens(gx_track::refit::DEFAULT_SPACING).map_err(|e| e.to_string())?;
                (fitted.clone(), fitted)
            }
        };
        // Placed scenery and its preview meshes from the project library.
        let scenery = project.scenery().map_err(|e| e.to_string())?;
        let mut meshes = HashMap::new();
        for item in &scenery {
            let key = (item.stage, item.model.clone());
            if !meshes.contains_key(&key)
                && let Ok(library) = project.library_model(item.stage, &item.model)
                && let Ok(mesh) = gx_project::scenery::preview_mesh(&library.model, &library.tpl)
            {
                meshes.insert(key, Arc::new(mesh));
            }
        }
        let mut doc = LensDoc::new(fitted, edited);
        doc.scenery = scenery;
        Ok(RefitTab {
            project_path,
            iso,
            retail,
            doc,
            camera: Camera::framing([-1000.0, -200.0, -1000.0], [1000.0, 400.0, 1000.0]),
            gl: Default::default(),
            preview: LensPreview::default(),
            preview_rx: None,
            requested: u64::MAX,
            last_edit: Instant::now(),
            drag: None,
            controls: Controls::Adapter,
            build_rx: None,
            session: None,
            status: "Drag the yellow points (Alt+drag: height); Ctrl+double-click the road adds one, Delete removes; the start point stays. WASD fly, Space/Shift up and down, Ctrl slower, Home frames".into(),
            framed: false,
            menu_target: None,
            browser: None,
            placing: None,
            meshes,
            gl_key: (u64::MAX, u64::MAX),
            free_camera: false,
            trackpad: false,
            keys: Default::default(),
            close_requested: false,
        })
    }

    /// Stop this tab's Dolphin.
    pub fn close(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.stop();
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(result) = crate::jobs::poll(&mut self.preview_rx).and_then(crate::jobs::Ended::answer)
            && result.revision >= self.preview.revision {
                let scene = result.scene.or(self.preview.scene.take());
                let route = if result.route.is_empty() { std::mem::take(&mut self.preview.route) } else { result.route };
                self.preview = LensPreview { scene, route, ..result };
                if let Some(scene) = &self.preview.scene
                    && !self.framed
                    && let Some((lo, hi)) = scene.bounds
                {
                    self.camera = Camera::framing(lo, hi);
                    self.framed = true;
                }
            }
        let revision = self.doc.revision();
        let due = self.preview_rx.is_none() && self.requested != revision && (self.drag.is_some() || self.last_edit.elapsed() >= Duration::from_millis(120));
        if due {
            self.requested = revision;
            let (retail, fitted, edited) = (self.retail.clone(), self.doc.fitted.clone(), self.doc.edited.clone());
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(compute_preview(revision, &retail, &fitted, &edited));
                ctx.request_repaint();
            });
            self.preview_rx = Some(rx);
        }
        if self.preview_rx.is_some() || self.requested != revision {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        if let Some(ended) = crate::jobs::poll(&mut self.build_rx) {
            match ended.answer().unwrap_or_else(|| Err(("the build stopped unexpectedly".into(), None))) {
                Ok((iso, session)) => {
                    self.session = Some(session);
                    self.status = format!("Racing {}", iso.display());
                }
                Err((error, previous)) => {
                    self.session = previous;
                    self.status = format!("Build & Test failed: {error}");
                }
            }
        }
    }

    /// Lap distance of the reshaped road under `mouse` (within 15 px of its
    /// centre line).
    fn road_at(&self, size: [f32; 2], mouse: [f32; 2]) -> Option<f64> {
        self.preview
            .route
            .iter()
            .filter_map(|&(s, p)| self.camera.project(p, size).map(|(q, _)| (s, (q[0] - mouse[0]).hypot(q[1] - mouse[1]))))
            .filter(|&(_, d)| d <= 15.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(s, _)| s)
    }

    fn add_point(&mut self, s: f64) {
        match self.doc.insert(&self.retail, s) {
            Ok(i) => {
                self.status = format!("added point {i} at lap {s:.0}");
                self.edited();
            }
            Err(error) => self.status = format!("cannot add a point there: {error}"),
        }
    }

    fn remove_point(&mut self, i: usize) {
        match self.doc.remove(&self.retail, i) {
            Ok(()) => {
                self.status = format!("removed point {i}");
                self.edited();
            }
            Err(error) => self.status = format!("cannot remove point {i}: {error}"),
        }
    }

    /// Add a point halfway between `i` and the next one.
    fn add_after(&mut self, i: usize) {
        let anchors = &self.doc.fitted.anchors;
        let next = anchors.get(i + 1).map_or(f64::from(self.retail.track_length), |&a| f64::from(a));
        self.add_point((f64::from(anchors[i]) + next) / 2.0);
    }

    fn reset_camera(&mut self) {
        self.free_camera = false;
        if let Some((lo, hi)) = self.preview.scene.as_ref().and_then(|scene| scene.bounds) {
            self.camera = Camera::framing(lo, hi);
        }
    }

    /// Keyboard camera over the 3D view, the Track tab's (see
    /// [`crate::track_tab::view3d::KeyCamera`]): the orbit turns about the
    /// selected point; Home frames the course.
    fn camera_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Home)) {
            self.reset_camera();
        }
        let centre = self.doc.selection.and_then(|i| self.doc.edited.points.get(i)).map_or(self.camera.target, |p| [p.x, p.y, p.z]);
        self.keys.fly(ctx, &mut self.camera, &mut self.free_camera, 1.0, centre, self.drag.is_some(), false);
    }

    /// Send the road and the placed scenery to the GL view when either
    /// changed.
    fn upload(&mut self) {
        let key = (self.preview.revision, self.doc.scenery_revision());
        if key == self.gl_key {
            return;
        }
        let Some(scene) = &self.preview.scene else { return };
        let mut tris = scene.tris.clone();
        for (i, item) in self.doc.scenery.iter().enumerate() {
            if let Some(mesh) = self.meshes.get(&(item.stage, item.model.clone())) {
                let tint = (self.doc.scenery_selection == Some(i)).then_some([80, 220, 255]);
                tris.extend(placed_tris(mesh, item.position, item.yaw, item.scale, tint));
            }
        }
        self.gl.set(key.0.wrapping_mul(1_000_003) ^ key.1.wrapping_mul(0x9e37_79b9), &tris);
        self.gl_key = key;
    }

    fn select_scenery(&mut self, i: Option<usize>) {
        if self.doc.scenery_selection != i {
            self.doc.scenery_selection = i;
            // The selected model is tinted.
            self.gl_key.1 = u64::MAX;
        }
    }

    /// Place the model waiting in `placing` at `position`.
    fn place(&mut self, position: [f32; 3]) {
        if let Some(pick) = self.placing.take() {
            let key = (pick.stage, pick.model.clone());
            self.meshes.insert(key, pick.mesh.clone());
            let item = PlacedModel { stage: pick.stage, model: pick.model.clone(), position, yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false };
            let i = self.doc.add_scenery(item);
            self.select_scenery(Some(i));
            self.doc.selection = None;
            self.status = format!("placed {} from {} at {:.0}, {:.0}, {:.0} (visual only)", pick.model, stage_label(pick.stage), position[0], position[1], position[2]);
        }
    }

    fn edited(&mut self) {
        self.last_edit = Instant::now();
    }

    fn build_and_test(&mut self, paths: &crate::paths::Paths, muted: bool) {
        if self.build_rx.is_some() {
            return;
        }
        let config = match LaunchConfig::new(paths, &self.controls, muted) {
            Ok(config) => config,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let own = self.session.as_ref().map(Session::groups).unwrap_or_default();
        let foreign = foreign_dolphins(&config.dolphin, &own);
        if !foreign.is_empty() {
            self.status = format!("close the Dolphin not started by the editor first (PID {foreign:?})");
            return;
        }
        let (path, source, lens, scenery) = (self.project_path.clone(), self.iso.clone(), self.doc.edited.clone(), self.doc.scenery.clone());
        let stamp = crate::track_tab::build_stamp(SystemTime::now());
        // Next to the project: a project folder holds only its own files.
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
        let builds = path.with_file_name(format!("{name}-builds"));
        let previous = self.session.take();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let outcome = crate::track_tab::build_then_launch(
                || -> Result<PathBuf, String> {
                    let mut project = ProjectFolder::load(&path).map_err(|e| e.to_string())?;
                    for item in &scenery {
                        project.add_library_model(&source, item.stage, &item.model).map_err(|e| e.to_string())?;
                    }
                    project.set_scenery(&scenery).map_err(|e| e.to_string())?;
                    project.apply_lens(&lens, gx_track::edit::EditOptions::default()).map_err(|e| e.to_string())?;
                    project.replace_existing(&path).map_err(|e| e.to_string())?;
                    std::fs::create_dir_all(&builds).map_err(|e| format!("{}: {e}", builds.display()))?;
                    let iso = builds.join(format!("refit-{stamp}.iso"));
                    project.patch_iso(&source, &iso).map_err(|e| e.to_string())?;
                    std::fs::canonicalize(&iso).map_err(|e| format!("{}: {e}", iso.display()))
                },
                previous,
                |mut session: Session| session.stop(),
                |iso: &PathBuf| {
                    let log = iso.with_extension("log");
                    let trace = iso.with_extension("jsonl");
                    Session::start_dolphin(&config, iso, &trace, &log)
                },
            );
            let _ = tx.send(outcome);
        });
        self.build_rx = Some(rx);
        self.status = "Applying the lens and patching…".into();
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Reshape course");
        ui.small(self.project_path.display().to_string());
        ui.horizontal(|ui| {
            if ui.add_enabled(self.build_rx.is_none(), egui::Button::new("Build & Test")).on_hover_text("apply to the project, save, patch the Source ISO, race it").clicked() {
                self.build_and_test(&crate::paths::Paths::load(ui.ctx()), crate::settings::get(ui.ctx(), crate::dolphin::MUTED_SETTING).unwrap_or(false));
            }
            if ui.button("Close").clicked() {
                self.close_requested = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Controls");
            for (label, value) in [("As set up in Dolphin", Controls::Adapter), ("Keyboard", Controls::Keyboard)] {
                if ui.selectable_label(self.controls == value, label).clicked() {
                    self.controls = value;
                }
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Undo").clicked() && self.doc.undo() {
                self.edited();
            }
            if ui.button("Redo").clicked() && self.doc.redo() {
                self.edited();
            }
            if ui.button("Reset all").clicked() && self.doc.reset_all() {
                self.edited();
            }
        });
        if let Some(error) = &self.preview.error {
            ui.colored_label(egui::Color32::LIGHT_RED, format!("Refused: {error}"));
        }
        for note in &self.preview.notes {
            ui.small(note);
        }
        ui.separator();
        if let Some(point) = self.doc.selection {
            let fitted = self.doc.fitted.points[point];
            let mut p = self.doc.edited.points[point];
            let mut width = self.doc.edited.widths[point];
            ui.strong(format!("Point {point} (lap {:.0})", self.doc.fitted.anchors[point]));
            let editable = self.doc.editable(point);
            ui.add_enabled_ui(editable, |ui| {
                egui::Grid::new("lens_point").num_columns(2).show(ui, |ui| {
                    let mut changed = false;
                    for (label, value) in [("x", &mut p.x), ("y (height)", &mut p.y), ("z", &mut p.z), ("bank °", &mut p.bank)] {
                        ui.label(label);
                        changed |= crate::fields::resettable(ui, &mut *value, |v| egui::DragValue::new(v).speed(1.0)).changed();
                        ui.end_row();
                    }
                    ui.label("width");
                    let width_changed = crate::fields::resettable(ui, &mut width, |v| egui::DragValue::new(v).speed(1.0).range(2.0..=1000.0)).changed();
                    ui.end_row();
                    if changed && self.doc.set_point(point, p) {
                        self.edited();
                    }
                    if width_changed && self.doc.set_width(point, width) {
                        self.edited();
                    }
                });
            });
            if !editable {
                ui.small("The start point stays where the game places the grid.");
            }
            ui.small(format!("fitted: {:.0}, {:.0}, {:.0}, bank {:.1}°, width {:.0}", fitted.x, fitted.y, fitted.z, fitted.bank, self.doc.fitted.widths[point]));
            ui.horizontal(|ui| {
                if ui.button("Reset point").clicked() && self.doc.reset_point(point) {
                    self.edited();
                }
                if ui.button("Add point after").on_hover_text("halfway to the next point (or Ctrl+double-click the road)").clicked() {
                    self.add_after(point);
                }
                if ui.add_enabled(editable, egui::Button::new("Remove")).on_hover_text("Delete").clicked() {
                    self.remove_point(point);
                }
            });
        } else {
            ui.small("Click a point to edit it.");
        }
        ui.separator();
        let moved: Vec<usize> = (0..self.doc.edited.points.len()).filter(|&i| self.doc.moved(i)).collect();
        ui.small(format!("{} of {} points moved", moved.len(), self.doc.edited.points.len()));
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            for i in moved {
                if ui.selectable_label(self.doc.selection == Some(i), format!("point {i}")).clicked() {
                    self.doc.selection = Some(i);
                }
            }
        });
        ui.separator();
        self.scenery_panel(ui);
        ui.separator();
        ui.small(&self.status);
    }

    /// Scenery from other stages: add through the browser, then position,
    /// turn and scale each placement.
    fn scenery_panel(&mut self, ui: &mut egui::Ui) {
        ui.strong(format!("Scenery from other stages · {}", self.doc.scenery.len()));
        ui.horizontal(|ui| {
            if ui.button("Add from other stages…").on_hover_text("browse every retail stage's models (visual only, no collision)").clicked() {
                match &mut self.browser {
                    Some(browser) => browser.open = true,
                    None if self.iso.is_file() => self.browser = Some(AssetBrowser::new(self.iso.clone())),
                    None => self.status = "Set Source ISO (the retail GFZE01 ISO) first".into(),
                }
            }
            if let Some(pick) = &self.placing {
                ui.colored_label(SELECTED, format!("click to place {}", pick.model));
                if ui.small_button("cancel").clicked() {
                    self.placing = None;
                }
            }
        });
        let mut change = None;
        let mut remove = None;
        egui::ScrollArea::vertical().id_salt("scenery_list").max_height(260.0).show(ui, |ui| {
            for (i, item) in self.doc.scenery.iter().enumerate() {
                let selected = self.doc.scenery_selection == Some(i);
                let title = format!("{}: {} ({})", i + 1, item.model, stage_label(item.stage));
                if ui.selectable_label(selected, title).clicked() {
                    change = Some((i, None));
                }
                if selected {
                    let mut edited = item.clone();
                    egui::Grid::new(("scenery_item", i)).num_columns(2).show(ui, |ui| {
                        let [x, y, z] = &mut edited.position;
                        for (label, value) in [("x", x), ("y (height)", y), ("z", z), ("yaw °", &mut edited.yaw)] {
                            ui.label(label);
                            crate::fields::resettable(ui, &mut *value, |v| egui::DragValue::new(v).speed(1.0));
                            ui.end_row();
                        }
                        ui.label("scale");
                        crate::fields::resettable(ui, &mut edited.scale, |v| egui::DragValue::new(v).speed(0.01).range(0.01..=50.0));
                        ui.end_row();
                    });
                    if edited != *item {
                        change = Some((i, Some(edited)));
                    }
                    if ui.small_button("Remove").on_hover_text("Delete").clicked() {
                        remove = Some(i);
                    }
                }
            }
        });
        match change {
            Some((i, None)) => {
                self.select_scenery(Some(i));
                self.doc.selection = None;
            }
            Some((i, Some(item))) => {
                self.doc.set_scenery(i, item);
            }
            None => {}
        }
        if let Some(i) = remove {
            self.doc.remove_scenery(i);
        }
    }

    /// The placed model whose marker (its position) is under `mouse`.
    fn scenery_at(&self, size: [f32; 2], mouse: [f32; 2]) -> Option<usize> {
        let positions: Vec<V3> = self.doc.scenery.iter().map(|item| item.position).collect();
        pick_point(&self.camera, size, &positions, mouse, 10.0)
    }

    fn view(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let size = [rect.width(), rect.height()];
        let local = |pos: egui::Pos2| [pos.x - rect.min.x, pos.y - rect.min.y];
        ui.painter().add(self.gl.callback(rect, &self.camera));
        let painter = ui.painter_at(rect);
        let project = |p: V3| self.camera.project(p, size).map(|(s, _)| egui::pos2(rect.min.x + s[0], rect.min.y + s[1]));
        if let Some(scene) = &self.preview.scene {
            for line in &scene.lines {
                if let (Some(a), Some(b)) = (project(line.a), project(line.b)) {
                    let c = line.color;
                    painter.line_segment([a, b], egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])));
                }
            }
        }
        // Folds: the reshaped road's centre in red where it folds over.
        let red = egui::Stroke::new(4.0_f32, egui::Color32::from_rgb(235, 50, 50));
        for pair in self.preview.route.windows(2) {
            let s = pair[0].0 as f32;
            if self.preview.folds.iter().any(|&(a, b)| s >= a - 4.0 && s <= b + 4.0)
                && let (Some(a), Some(b)) = (project(pair[0].1), project(pair[1].1))
            {
                painter.line_segment([a, b], red);
            }
        }
        let points: Vec<V3> = self.doc.edited.points.iter().map(|p| [p.x, p.y, p.z]).collect();
        for (i, p) in points.iter().enumerate() {
            if let Some(at) = project(*p) {
                let color = if self.doc.selection == Some(i) { SELECTED } else if self.doc.moved(i) { MOVED } else { POINT };
                painter.circle_filled(at, if i == 0 { 7.0 } else { 5.0 }, color);
                if i == 0 {
                    painter.text(at + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, "start", crate::theme::words(painter.ctx()), color);
                }
            }
        }
        // Placed scenery: a square marker on each pivot.
        for (i, item) in self.doc.scenery.iter().enumerate() {
            if let Some(at) = project(item.position) {
                let color = if self.doc.scenery_selection == Some(i) { SELECTED } else { egui::Color32::from_rgb(120, 230, 140) };
                painter.rect_filled(egui::Rect::from_center_size(at, egui::vec2(9.0, 9.0)), 1.0, color);
            }
        }

        if response.hovered() {
            let (fingers, scroll) = crate::track_tab::view3d::scrolling(ui.ctx(), &mut self.trackpad);
            if scroll != 0.0 {
                self.camera.zoom((-scroll * 0.002).exp());
            }
            for finger in fingers {
                finger.apply(&mut self.camera, self.free_camera, size);
            }
            self.camera_keys(ui.ctx());
        }
        if matches!(self.drag, Some(Drag::Ground { .. } | Drag::Height { .. } | Drag::Scenery { .. })) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if self.drag.is_none()
            && let Some(pos) = response.hover_pos()
            && pick_point(&self.camera, size, &points, local(pos), 10.0).is_some_and(|i| self.doc.editable(i))
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let mouse = local(pos);
            if self.placing.is_some() {
                // On the road where clicked, else on the ground (y = 0).
                let at = self.road_at(size, mouse)
                    .and_then(|s| self.preview.route.iter().min_by(|a, b| (a.0 - s).abs().total_cmp(&(b.0 - s).abs())).map(|r| r.1))
                    .or_else(|| ground_hit(&self.camera, size, mouse, 0.0));
                match at {
                    Some(at) => self.place(at),
                    None => self.status = "click the road or the ground".into(),
                }
            } else {
                self.doc.selection = pick_point(&self.camera, size, &points, mouse, 10.0);
                let scenery = if self.doc.selection.is_none() { self.scenery_at(size, mouse) } else { None };
                self.select_scenery(scenery);
            }
        }
        if response.double_clicked()
            && ui.input(|i| i.modifiers.command)
            && let Some(pos) = response.interact_pointer_pos()
            && pick_point(&self.camera, size, &points, local(pos), 10.0).is_none()
        {
            match self.road_at(size, local(pos)) {
                Some(s) => self.add_point(s),
                None => self.status = "Ctrl+double-click on the road to add a point".into(),
            }
        }
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.menu_target = match pick_point(&self.camera, size, &points, local(pos), 10.0) {
                Some(i) => {
                    self.doc.selection = Some(i);
                    Some(MenuTarget::Point(i))
                }
                None => self.road_at(size, local(pos)).map(MenuTarget::Road),
            };
        }
        let target = self.menu_target;
        response.context_menu(|ui| match target {
            Some(MenuTarget::Point(i)) => {
                ui.label(format!("Point {i}"));
                if ui.button("Add point after").clicked() {
                    self.add_after(i);
                    ui.close();
                }
                if ui.add_enabled(self.doc.editable(i), egui::Button::new("Remove point")).clicked() {
                    self.remove_point(i);
                    ui.close();
                }
                if ui.add_enabled(self.doc.moved(i), egui::Button::new("Reset point")).clicked() {
                    if self.doc.reset_point(i) {
                        self.edited();
                    }
                    ui.close();
                }
            }
            Some(MenuTarget::Road(s)) => {
                ui.label(format!("Road at lap {s:.0}"));
                if ui.button("Add control point here").clicked() {
                    self.add_point(s);
                    ui.close();
                }
            }
            None => {
                ui.label("Right-click a point or the road");
            }
        });
        if response.hovered()
            && !ui.ctx().wants_keyboard_input()
            && ui.input(|i| i.key_pressed(egui::Key::Delete))
        {
            if let Some(i) = self.doc.scenery_selection {
                self.doc.remove_scenery(i);
            } else if let Some(i) = self.doc.selection {
                self.remove_point(i);
            }
        }
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let mouse = local(press);
            let (secondary, middle, alt) = ui.input(|i| {
                (i.pointer.button_down(egui::PointerButton::Secondary), i.pointer.button_down(egui::PointerButton::Middle), i.modifiers.alt)
            });
            self.drag = if secondary {
                Some(Drag::Orbit)
            } else if middle {
                Some(Drag::Pan)
            } else {
                match pick_point(&self.camera, size, &points, mouse, 10.0) {
                    Some(point) if self.doc.editable(point) => {
                        self.doc.selection = Some(point);
                        self.doc.begin_gesture();
                        let p = points[point];
                        match ground_hit(&self.camera, size, mouse, p[1]).filter(|_| !alt) {
                            Some(hit) => Some(Drag::Ground { point, offset: [p[0] - hit[0], p[2] - hit[2]], y: p[1] }),
                            None => self.camera.project(p, size).map(|(_, depth)| Drag::Height {
                                point,
                                y0: p[1],
                                press_y: mouse[1],
                                per_px: self.camera.per_pixel(depth, size[1]),
                            }),
                        }
                    }
                    Some(point) => {
                        self.doc.selection = Some(point);
                        self.status = "The start point stays where the game places the grid".into();
                        Some(Drag::Orbit)
                    }
                    None => match self.scenery_at(size, mouse) {
                        Some(index) => {
                            self.select_scenery(Some(index));
                            self.doc.begin_gesture();
                            let p = self.doc.scenery[index].position;
                            ground_hit(&self.camera, size, mouse, p[1])
                                .map(|hit| Drag::Scenery { index, offset: [p[0] - hit[0], p[2] - hit[2]], y: p[1] })
                                .or(Some(Drag::Orbit))
                        }
                        None => Some(Drag::Orbit),
                    },
                }
            };
        }
        if response.dragged() {
            let delta = response.drag_delta();
            let mouse = response.interact_pointer_pos().map(local);
            let moved = match &self.drag {
                Some(Drag::Orbit) => {
                    if self.free_camera {
                        self.camera.look(delta.x, delta.y);
                    } else {
                        self.camera.orbit(delta.x, delta.y);
                    }
                    false
                }
                Some(Drag::Pan) => {
                    self.camera.pan(delta.x, delta.y, size);
                    false
                }
                Some(Drag::Ground { point, offset, y }) => mouse.and_then(|m| ground_hit(&self.camera, size, m, *y)).is_some_and(|hit| {
                    let mut p = self.doc.edited.points[*point];
                    (p.x, p.z) = (hit[0] + offset[0], hit[2] + offset[1]);
                    self.status = format!("point {point}: x {:.0}, z {:.0}", p.x, p.z);
                    self.doc.set_point(*point, p)
                }),
                Some(Drag::Scenery { index, offset, y }) => {
                    if let Some(hit) = mouse.and_then(|m| ground_hit(&self.camera, size, m, *y))
                        && let Some(mut item) = self.doc.scenery.get(*index).cloned()
                    {
                        item.position = [hit[0] + offset[0], *y, hit[2] + offset[1]];
                        self.status = format!("{}: x {:.0}, z {:.0}", item.model, item.position[0], item.position[2]);
                        self.doc.set_scenery(*index, item);
                    }
                    false
                }
                Some(Drag::Height { point, y0, press_y, per_px }) => mouse.is_some_and(|m| {
                    let mut p = self.doc.edited.points[*point];
                    p.y = y0 - (m[1] - press_y) * per_px;
                    self.status = format!("point {point}: height {:.0}", p.y);
                    self.doc.set_point(*point, p)
                }),
                None => false,
            };
            if moved {
                self.edited();
            }
        }
        if response.drag_stopped() {
            self.drag = None;
            self.doc.end_gesture();
        }
    }

    /// One frame; a drag of a field or a handle is one undo step.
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
        self.poll(ctx);
        self.keys.track(ctx);
        if !ctx.wants_keyboard_input() {
            let (undo, redo) = ctx.input(|i| {
                let m = i.modifiers;
                (m.command && !m.shift && i.key_pressed(egui::Key::Z), m.command && (i.key_pressed(egui::Key::Y) || (m.shift && i.key_pressed(egui::Key::Z))))
            });
            if (undo && self.doc.undo()) || (redo && self.doc.redo()) {
                self.edited();
            }
        }
        if let Some(browser) = &mut self.browser
            && let Some(pick) = browser.show(ctx)
        {
            self.status = format!("click the road or ground to place {}", pick.model);
            self.placing = Some(pick);
        }
        self.upload();
        egui::SidePanel::left("refit_panel").resizable(true).default_width(290.0).show(ctx, |ui| self.side_panel(ui));
        egui::CentralPanel::default().show(ctx, |ui| self.view(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lens() -> Lens {
        let points = (0..8).map(|i| LayoutPoint { x: 0.0, y: 0.0, z: -100.0 * i as f32, bank: 0.0, width: None, pitch: None, turn: None }).collect();
        Lens { anchors: (0..8).map(|i| 100.0 * i as f32).collect(), points, widths: vec![60.0; 8] }
    }

    #[test]
    fn what_is_edited_under_a_held_pointer_is_one_step() {
        let mut doc = LensDoc::new(lens(), lens());
        doc.hold();
        for width in [70.0, 75.0, 80.0] {
            assert!(doc.set_width(4, width));
        }
        doc.release();
        assert!(doc.set_width(4, 90.0), "a step of its own");
        assert!(doc.undo());
        assert_eq!(doc.edited.widths[4], 80.0);
        assert!(doc.undo());
        assert_eq!(doc.edited, doc.fitted);
    }

    #[test]
    fn the_start_point_is_locked_and_edits_undo_as_one_gesture() {
        let mut doc = LensDoc::new(lens(), lens());
        let moved = LayoutPoint { x: 10.0, y: 5.0, z: 0.0, bank: 0.0, width: None, pitch: None, turn: None };
        assert!(!doc.set_point(0, moved), "point 0 stays");
        assert!(!doc.set_width(0, 80.0));
        doc.begin_gesture();
        for dy in 1..=5 {
            assert!(doc.set_point(3, LayoutPoint { y: dy as f32, ..doc.fitted.points[3] }));
        }
        doc.end_gesture();
        assert!(doc.moved(3) && !doc.moved(2));
        assert!(doc.set_width(4, 90.0));
        assert!(!doc.set_width(4, f32::NAN) && !doc.set_width(4, 0.5));
        assert!(doc.undo());
        assert_eq!(doc.edited.widths[4], 60.0);
        assert!(doc.undo(), "the drag is one step");
        assert_eq!(doc.edited, doc.fitted);
        assert!(!doc.undo());
        assert!(doc.redo() && doc.redo());
        assert_eq!(doc.edited.points[3].y, 5.0);
        assert!(doc.reset_point(3) && !doc.reset_point(3));
        assert!(doc.reset_all());
        assert_eq!(doc.edited, doc.fitted);
        assert!(doc.revision() > 0);
    }

    #[test]
    fn a_straight_route_meshes_into_a_road_with_edges() {
        use gx_formats::coli_layout::{TrackGraphNode, TrackSegment};
        let key = |t: f32, v: f32| gx_track::curve::Keyframe { interpolation: 1, time: t, value: v, tangent_in: 0.0, tangent_out: 0.0 }.to_bytes();
        let mut fields = [0u8; 0x50];
        fields[0..4].copy_from_slice(&0x0200_0c00u32.to_be_bytes());
        fields[0x14..0x18].copy_from_slice(&60.0f32.to_be_bytes());
        for k in 1..3 {
            fields[0x14 + 4 * k..0x18 + 4 * k].copy_from_slice(&1.0f32.to_be_bytes());
        }
        let mut channels: [Vec<[u8; 20]>; 9] = Default::default();
        channels[8] = vec![key(0.0, 0.0), key(4.0, -400.0)];
        let nodes = (0..4)
            .map(|i| {
                let mut record = [0u8; 0x50];
                for (at, v) in [(0, i as f32), (4, i as f32 + 1.0), (0x40, 100.0 * i as f32), (0x44, 100.0 * (i + 1) as f32)] {
                    record[at..at + 4].copy_from_slice(&v.to_be_bytes());
                }
                TrackGraphNode { checkpoints: vec![record], root: 0 }
            })
            .collect();
        let graph = TrackGraph { roots: vec![TrackSegment { fields, channels, children: Vec::new(), extra: None }], nodes, grid: Vec::new(), track_length: 400.0 };
        let scene = route_scene(&graph, 10.0, ROAD, EDGE).unwrap();
        assert_eq!(scene.tris.len(), 2 * scene.lines.len() / 2);
        let (lo, hi) = scene.bounds.unwrap();
        assert!((lo[0] + 30.0).abs() < 1e-3 && (hi[0] - 30.0).abs() < 1e-3 && lo[2] < -380.0, "{lo:?} {hi:?}");
        let preview = compute_preview(1, &graph, &gx_track::refit::fit(&graph, 50.0).unwrap(), &gx_track::refit::fit(&graph, 50.0).unwrap());
        assert!(preview.error.is_none() && preview.scene.is_some(), "{:?}", preview.error);
    }

    /// Twist Road from the retail ISO: the tab opens on the fitted lens, a
    /// moved point bends the preview, and frames draw without panicking.
    #[test]
    fn the_tab_reshapes_twist_road() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("course-01");
        ProjectFolder::import_iso(std::path::Path::new(&iso), &path, 1).unwrap();
        let mut tab = RefitTab::open(path, PathBuf::from(&iso)).unwrap();
        assert_eq!(tab.doc.edited.points.len(), 40);
        let mut p = tab.doc.edited.points[10];
        p.z += 150.0;
        assert!(tab.doc.set_point(10, p));
        let preview = compute_preview(tab.doc.revision(), &tab.retail, &tab.doc.fitted, &tab.doc.edited);
        assert!(preview.error.is_none(), "{:?}", preview.error);
        assert!(preview.scene.as_ref().is_some_and(|s| s.tris.len() > 1000));
        let ctx = egui::Context::default();
        let frame = |tab: &mut RefitTab, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0))), events, ..Default::default() };
            let _ = ctx.run(input, |ctx| tab.ui(ctx));
        };
        let start = Instant::now();
        while !tab.framed && start.elapsed() < Duration::from_secs(60) {
            frame(&mut tab, Vec::new());
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(tab.framed && !tab.close_requested, "the preview arrives and frames the course");
        // Keyboard camera over the view: D with the right button held flies free, Home frames again.
        let key = |key: egui::Key, pressed: bool| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let over = egui::Event::PointerMoved(egui::pos2(800.0, 400.0));
        let framed = tab.camera;
        let look = |pressed: bool| egui::Event::PointerButton { pos: egui::pos2(800.0, 400.0), button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        frame(&mut tab, vec![over.clone(), look(true), key(egui::Key::D, true)]);
        for _ in 0..3 {
            frame(&mut tab, Vec::new());
        }
        frame(&mut tab, vec![key(egui::Key::D, false), look(false)]);
        assert!(tab.free_camera && tab.camera.eye() != framed.eye(), "D strafes");
        frame(&mut tab, vec![over, key(egui::Key::Home, true), key(egui::Key::Home, false)]);
        assert!(!tab.free_camera && tab.camera.eye() == framed.eye(), "Home frames the course");

        // Add a point between 12 and 13, undo/redo it, and keep it through
        // a save: the reopened tab refits the retail course at its anchors.
        assert!(!tab.preview.route.is_empty(), "the preview samples the road for picking");
        let s = f64::from(tab.doc.fitted.anchors[12] + tab.doc.fitted.anchors[13]) / 2.0;
        tab.add_point(s);
        assert_eq!((tab.doc.edited.points.len(), tab.doc.selection), (41, Some(13)), "{}", tab.status);
        assert!(tab.doc.undo() && tab.doc.edited.points.len() == 40 && tab.doc.fitted.points.len() == 40);
        assert!(tab.doc.redo() && tab.doc.fitted.anchors.len() == 41);
        tab.remove_point(0);
        assert_eq!(tab.doc.edited.points.len(), 41, "the start point stays");
        let mut project = ProjectFolder::load(&tab.project_path).unwrap();
        project.apply_lens(&tab.doc.edited, gx_track::edit::EditOptions::default()).unwrap();
        project.replace_existing(&tab.project_path).unwrap();
        let again = RefitTab::open(tab.project_path.clone(), PathBuf::from(&iso)).unwrap();
        assert_eq!(again.doc.edited, tab.doc.edited);
        assert_eq!(again.doc.fitted, tab.doc.fitted);
        tab.remove_point(13);
        assert_eq!(tab.doc.edited.points.len(), 40);

        // Scenery from another stage: place, undo/redo, save, reopen.
        let gate = gx_project::scenery::StageFiles::read(std::path::Path::new(&iso), 25).unwrap();
        let mesh = Arc::new(gate.preview("SAN_BIG_GATE").unwrap());
        tab.placing = Some(Pick { stage: 25, model: "SAN_BIG_GATE".into(), mesh });
        tab.place([0.0, 0.0, -120.0]);
        assert_eq!(tab.doc.scenery.len(), 1);
        assert_eq!(tab.doc.scenery_selection, Some(0));
        let mut item = tab.doc.scenery[0].clone();
        item.yaw = 45.0;
        assert!(tab.doc.set_scenery(0, item.clone()));
        assert!(tab.doc.undo() && tab.doc.scenery[0].yaw == 0.0);
        assert!(tab.doc.undo() && tab.doc.scenery.is_empty());
        assert!(tab.doc.redo() && tab.doc.redo() && tab.doc.scenery[0] == item);
        frame(&mut tab, Vec::new());
        assert_eq!(tab.gl_key.1, tab.doc.scenery_revision(), "the scenery went to the 3D view");
        let mut project = ProjectFolder::load(&tab.project_path).unwrap();
        project.add_library_model(std::path::Path::new(&iso), 25, "SAN_BIG_GATE").unwrap();
        project.set_scenery(&tab.doc.scenery).unwrap();
        let report = project.apply_lens(&tab.doc.edited, gx_track::edit::EditOptions::default()).unwrap();
        assert_eq!(report.scenery.objects, 1);
        project.replace_existing(&tab.project_path).unwrap();
        let again = RefitTab::open(tab.project_path.clone(), PathBuf::from(&iso)).unwrap();
        assert_eq!(again.doc.scenery, tab.doc.scenery);
        assert!(again.meshes.contains_key(&(25, "SAN_BIG_GATE".to_string())), "the mesh comes from the project library");
    }
}
