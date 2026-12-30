//! Spatial guides in the 3D view: a light grid on a working plane, height
//! stems from the control points down to it, distance markers along the
//! lap road, an across-the-road ruler under the pointer, an axis compass,
//! and coordinate read-outs.

use crate::kit::Choices as _;
use super::TrackTab;
use crate::camera::{Camera, V3, add, cross, dot, norm, scale};
use crate::work_plane::{Plane, axis_name};
use eframe::egui;
use gx_track::generate::RoadSample;

const GUIDES: crate::settings::Pref = crate::settings::Pref { name: "guides", legacy: "gx_view_guides" };

/// Which guides are drawn (View menu and the toolbar's Guides list;
/// remembered between sessions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Guides {
    /// The grid on the working plane, with its coordinates.
    pub grid: bool,
    /// A line from each control point down to the grid, and its height.
    pub stems: bool,
    /// Lap distance every so often along the lap road, and the start line.
    pub markers: bool,
    /// Coordinates by the pointer, the selected point and a dragged point.
    pub coords: bool,
    /// The X / Y / Z compass at the view's bottom left.
    pub compass: bool,
}

impl Default for Guides {
    fn default() -> Self {
        Guides { grid: true, stems: true, markers: true, coords: true, compass: true }
    }
}

impl Guides {
    pub fn get(ctx: &egui::Context) -> Guides {
        match crate::settings::get::<[bool; 5]>(ctx, GUIDES) {
            Some([grid, stems, markers, coords, compass]) => Guides { grid, stems, markers, coords, compass },
            None => Guides::default(),
        }
    }

    pub fn set(self, ctx: &egui::Context) {
        let Guides { grid, stems, markers, coords, compass } = self;
        let _ = crate::settings::set(ctx, GUIDES, [grid, stems, markers, coords, compass]);
    }

    /// The guides by name, for the menus: (command id, label, on).
    pub fn rows(&mut self) -> [(&'static str, &'static str, &mut bool); 5] {
        [
            ("view.grid", "Grid", &mut self.grid),
            ("view.stems", "Height stems", &mut self.stems),
            ("view.markers", "Distance markers", &mut self.markers),
            ("view.coords", "Coordinates", &mut self.coords),
            ("view.compass", "Compass", &mut self.compass),
        ]
    }

    /// Turn the guide of command `id` on or off; its new state.
    pub fn toggle(&mut self, id: &str) -> Option<bool> {
        self.rows().into_iter().find(|row| row.0 == id).map(|row| {
            *row.2 = !*row.2;
            *row.2
        })
    }
}

/// Screen pixels per world unit at the camera's target.
pub fn pixels_per_unit(camera: &Camera, size: [f32; 2]) -> f32 {
    (size[1] / 2.0) / ((camera.fov_y / 2.0).tan() * camera.distance.max(1.0))
}

/// The smallest "nice" step (1, 2 or 5 × 10ⁿ world units) that is at least
/// `min_px` pixels on screen at `ppu` pixels per unit.
pub fn nice_step(ppu: f32, min_px: f32) -> f32 {
    let want = (min_px / ppu.max(1e-6)).max(1.0);
    let mut decade = 10f32.powf(want.log10().floor());
    loop {
        for m in [1.0, 2.0, 5.0] {
            if m * decade >= want {
                return m * decade;
            }
        }
        decade *= 10.0;
    }
}

/// The major spacing for a minor `step`: 1 → 5, 2 → 10, 5 → 10 (× 10ⁿ).
pub fn major_of(step: f32) -> f32 {
    let lead = step / 10f32.powf(step.log10().floor());
    if (lead - 5.0).abs() < 0.01 { step * 2.0 } else { step * 5.0 }
}

/// One grid line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLine {
    pub a: V3,
    pub b: V3,
    /// On a major spacing.
    pub major: bool,
    /// On a world axis: which one it runs along (the x axis is z = 0 on
    /// the floor).
    pub axis: Option<usize>,
    /// Its coordinate across (x for a line along z on the floor) and which
    /// axis that is.
    pub value: (usize, f32),
}

/// The grid's lines on `plane` around `centre`, at `centre`'s coordinate
/// off the plane: `count` steps each way, each line cut into one-step
/// pieces (so a line behind the camera still draws in front of it).
pub fn grid_lines(plane: Plane, centre: V3, step: f32, count: i32) -> Vec<GridLine> {
    let major = major_of(step);
    let [u, v] = plane.axes();
    let (cu, cv) = ((centre[u] / step).round() as i32, (centre[v] / step).round() as i32);
    let on = |x: f32, m: f32| (x / m - (x / m).round()).abs() < 1e-3;
    let point = |a: f32, b: f32| {
        let mut p = centre;
        (p[u], p[v]) = (a, b);
        p
    };
    let mut out = Vec::new();
    for k in -count..=count {
        let a = (cu + k) as f32 * step;
        let b = (cv + k) as f32 * step;
        for j in -count..count {
            let (b0, b1) = ((cv + j) as f32 * step, (cv + j + 1) as f32 * step);
            out.push(GridLine { a: point(a, b0), b: point(a, b1), major: on(a, major), axis: (a.abs() < 1e-3).then_some(v), value: (u, a) });
            let (a0, a1) = ((cu + j) as f32 * step, (cu + j + 1) as f32 * step);
            out.push(GridLine { a: point(a0, b), b: point(a1, b), major: on(b, major), axis: (b.abs() < 1e-3).then_some(u), value: (v, b) });
        }
    }
    out
}

/// Lap distances of the markers: every `step` from 0 up to `lap`.
pub fn marker_distances(lap: f32, step: f32) -> Vec<f32> {
    if !(lap > 0.0 && step > 0.0) {
        return Vec::new();
    }
    (0..).map(|k| k as f32 * step).take_while(|&d| d < lap - step * 0.25).collect()
}

/// A coordinate as the guides write it: whole units, a sign for negatives.
pub fn coord(v: f32) -> String {
    let v = if v.abs() < 0.5 { 0.0 } else { v };
    format!("{v:.0}").replace('-', "−")
}

/// "x 120  y 640  z −800".
pub fn xyz(p: V3) -> String {
    format!("x {}  y {}  z {}", coord(p[0]), coord(p[1]), coord(p[2]))
}

/// The screen direction (x right, y down) of world direction `d`.
pub fn screen_direction(camera: &Camera, d: V3) -> [f32; 2] {
    let (_, right, up) = camera.basis();
    [dot(d, right), -dot(d, up)]
}

const AXIS_X: egui::Color32 = egui::Color32::from_rgb(230, 80, 80);
const AXIS_Y: egui::Color32 = egui::Color32::from_rgb(110, 220, 110);
const AXIS_Z: egui::Color32 = egui::Color32::from_rgb(90, 150, 255);
const AXES: [egui::Color32; 3] = [AXIS_X, AXIS_Y, AXIS_Z];

fn faint(alpha: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(200, 210, 230, alpha)
}

/// `rect` moved so that it lies inside `bounds`.
pub(super) fn kept_in(rect: egui::Rect, bounds: egui::Rect) -> egui::Rect {
    let min = egui::pos2(rect.min.x.min(bounds.max.x - rect.width()).max(bounds.min.x), rect.min.y.min(bounds.max.y - rect.height()).max(bounds.min.y));
    egui::Rect::from_min_size(min, rect.size())
}

fn label(painter: &egui::Painter, at: egui::Pos2, align: egui::Align2, text: impl ToString, colour: egui::Color32) -> egui::Rect {
    let font = crate::theme::small(painter.ctx());
    let galley = painter.layout_no_wrap(text.to_string(), font, colour);
    let rect = kept_in(align.anchor_size(at, galley.size()).expand(2.0), painter.clip_rect());
    painter.rect_filled(rect, 3.0, egui::Color32::from_rgba_unmultiplied(12, 14, 20, 170));
    painter.galley(rect.min + egui::vec2(2.0, 2.0), galley, colour);
    rect
}

impl TrackTab {
    /// A point the work plane lies through: the selected point (or the
    /// selected group's or road's middle); else on the floor the lowest
    /// control point (the track's floor), on a wall where the camera looked
    /// when the plane was shifted.
    pub(super) fn plane_through(&self) -> V3 {
        if let Some(p) = self.anchor_now() {
            return p;
        }
        match self.view3d.plane {
            Plane::Floor => {
                let layout = &self.doc.layout;
                let low = layout.points.iter().chain(layout.roads.iter().flat_map(|r| &r.points)).map(|p| p.y).fold(f32::INFINITY, f32::min).clamp(-1e6, 1e6);
                [self.camera.target[0], low, self.camera.target[2]]
            }
            _ => self.view3d.plane_at,
        }
    }

    /// Where the pointer meets the work plane through `through` (unsnapped).
    pub(super) fn plane_hit(&self, size: [f32; 2], mouse: [f32; 2], through: V3) -> Option<V3> {
        crate::work_plane::hit(&self.camera, size, mouse, self.view3d.plane, through)
    }

    /// The same, snapped to the point grid on the plane.
    pub(super) fn plane_spot(&self, size: [f32; 2], mouse: [f32; 2], through: V3) -> Option<V3> {
        self.plane_hit(size, mouse, through).map(|hit| self.view3d.plane.snap(hit, self.view3d.point_grid))
    }

    /// Shift the work plane (Ctrl+arrows): it turns to the next plane that
    /// way and the camera swings round the selection (else what it looks
    /// at) to face it.
    pub(super) fn shift_plane(&mut self, dir: crate::work_plane::Shift) {
        let (plane, yaw, pitch) = crate::work_plane::shift(self.view3d.plane, &self.camera, dir);
        self.set_plane(plane, yaw, pitch);
    }

    /// Make `plane` the work plane, the camera facing it.
    pub(super) fn face_plane(&mut self, plane: Plane) {
        let (yaw, pitch) = crate::work_plane::facing_turn(plane, &self.camera);
        self.set_plane(plane, yaw, pitch);
    }

    fn set_plane(&mut self, plane: Plane, yaw: f32, pitch: f32) {
        let centre = self.anchor_now().unwrap_or(self.camera.target);
        self.view3d.plane = plane;
        self.view3d.plane_at = centre;
        self.view3d.play = None;
        self.free_camera = false;
        let to = Camera { target: centre, yaw, pitch, ..self.camera };
        self.view3d.swing = Some((self.camera, to, std::time::Instant::now()));
        self.status = format!("work plane: {} · Ctrl+arrows shift it", plane.name());
    }

    /// Move the camera on along its swing to a shifted plane (a quarter
    /// second); true while it is still swinging.
    pub(super) fn step_swing(&mut self) -> bool {
        let Some((from, to, began)) = self.view3d.swing else { return false };
        let t = began.elapsed().as_secs_f32() / 0.25;
        self.camera = crate::work_plane::swing(&from, &to, t);
        if t >= 1.0 {
            self.view3d.swing = None;
        }
        t < 1.0
    }

    /// The grid and its coordinates (drawn first: the road covers it).
    pub(super) fn paint_grid(&self, painter: &egui::Painter, rect: egui::Rect, guides: Guides) {
        if !guides.grid {
            // A wall is named even without its grid.
            if self.view3d.plane != Plane::Floor {
                self.paint_plane_label(painter, rect, None);
            }
            return;
        }
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let plane = self.view3d.plane;
        let [u, v] = plane.axes();
        let n = plane.normal();
        let through = self.plane_through();
        let ppu = pixels_per_unit(&self.camera, size);
        let step = nice_step(ppu, 28.0);
        let count = 30;
        // The camera's target, brought onto the plane.
        let mut centre = self.camera.target;
        centre[n] = through[n];
        let reach = step * count as f32;
        for line in grid_lines(plane, centre, step, count) {
            let (Some((a, _)), Some((b, _))) = (self.camera.project(line.a, size), self.camera.project(line.b, size)) else { continue };
            // Fades toward the grid's edge.
            let mid = [(line.a[u] + line.b[u]) / 2.0 - centre[u], (line.a[v] + line.b[v]) / 2.0 - centre[v]];
            let fade = (1.0 - mid[0].hypot(mid[1]) / reach).clamp(0.0, 1.0);
            let (colour, width) = match line.axis {
                Some(axis) => (AXES[axis].gamma_multiply(0.35 + 0.45 * fade), 1.5_f32),
                None if line.major => (faint((70.0 * fade) as u8), 1.0),
                None => (faint((30.0 * fade) as u8), 1.0),
            };
            if colour.a() == 0 {
                continue;
            }
            painter.line_segment([at(a), at(b)], egui::Stroke::new(width, colour));
        }
        // Coordinates on the major lines through the middle of the view.
        let major = major_of(step);
        let (mu, mv) = ((centre[u] / major).round() * major, (centre[v] / major).round() * major);
        let mut taken: Vec<egui::Rect> = Vec::new();
        let mut put = |p: V3, text: String, colour: egui::Color32| {
            if let Some((px, _)) = self.camera.project(p, size) {
                let pos = at(px);
                if rect.shrink(20.0).contains(pos) && !taken.iter().any(|r| r.expand(4.0).contains(pos)) {
                    let galley = painter.layout_no_wrap(text.clone(), crate::theme::small(painter.ctx()), colour);
                    let r = egui::Align2::CENTER_CENTER.anchor_size(pos, galley.size());
                    painter.galley(r.min, galley, colour);
                    taken.push(r);
                }
            }
        };
        for k in -6..=6 {
            let (a, b) = (mu + k as f32 * major, mv + k as f32 * major);
            let mut along_u = centre;
            (along_u[u], along_u[v]) = (a, mv);
            let mut along_v = centre;
            (along_v[u], along_v[v]) = (mu, b);
            put(along_u, format!("{} {}", axis_name(u), coord(a)), AXES[u].gamma_multiply(0.8));
            put(along_v, format!("{} {}", axis_name(v), coord(b)), AXES[v].gamma_multiply(0.8));
        }
        self.paint_plane_label(painter, rect, Some(step));
    }

    /// Which plane the grid is on and where, at the bottom right of the
    /// view (with the grid's spacing when it is drawn).
    pub(super) fn paint_plane_label(&self, painter: &egui::Painter, rect: egui::Rect, step: Option<f32>) {
        let plane = self.view3d.plane;
        let n = plane.normal();
        let at = self.plane_through()[n];
        let kind = if plane == Plane::Floor { "grid" } else { "wall grid" };
        let spacing = step.map_or(String::new(), |s| format!(" · {} a square", coord(s)));
        let colour = if plane == Plane::Floor { faint(200) } else { AXES[n] };
        label(painter, rect.right_bottom() + egui::vec2(-8.0, -8.0), egui::Align2::RIGHT_BOTTOM, format!("{kind} {} {}{spacing}", axis_name(n), coord(at)), colour);
    }

    /// Height stems: each control point to the grid's plane, the selected
    /// one brighter with its height above the plane.
    pub(super) fn paint_stems(&self, painter: &egui::Painter, rect: egui::Rect, guides: Guides) {
        if !guides.stems {
            return;
        }
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let n = self.view3d.plane.normal();
        let off = self.plane_through()[n];
        let layout = &self.doc.layout;
        let picked = self.doc.selection();
        let group: Vec<usize> = self.group.as_ref().filter(|g| g.road == gx_track::roads::RoadId::Lap).map(|g| g.points.clone()).unwrap_or_default();
        let lap = layout.points.iter().enumerate().map(|(i, p)| ([p.x, p.y, p.z], picked == Some(i) || group.contains(&i)));
        let roads = layout.roads.iter().flat_map(|r| r.points.iter()).map(|p| ([p.x, p.y, p.z], false));
        let routes = layout.branches.iter().flat_map(|b| b.points.iter()).map(|p| ([p.x, p.y, p.z], false));
        for (p, lit) in lap.chain(roads).chain(routes) {
            if (p[n] - off).abs() < 0.5 {
                continue;
            }
            let mut foot = p;
            foot[n] = off;
            let (Some((a, _)), Some((b, _))) = (self.camera.project(p, size), self.camera.project(foot, size)) else { continue };
            let colour = if lit { egui::Color32::from_rgb(255, 210, 60) } else { faint(70) };
            painter.line_segment([at(a), at(b)], egui::Stroke::new(if lit { 1.5_f32 } else { 1.0 }, colour));
            painter.circle_stroke(at(b), if lit { 4.0 } else { 2.5 }, egui::Stroke::new(1.0_f32, colour));
            if lit && guides.coords {
                let mid = egui::pos2((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
                label(painter, rect.min + mid.to_vec2() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, format!("{} {}", if n == 1 { "↕" } else { axis_name(n) }, coord(p[n] - off)), colour);
            }
        }
    }

    /// Distance markers along the lap road: a tick across it every so often
    /// with its lap distance, and the start line.
    pub(super) fn paint_markers(&self, painter: &egui::Painter, rect: egui::Rect, guides: Guides) {
        let Some(track) = self.samples() else { return };
        let samples = &track.1;
        let Some(lap) = samples.last().map(|s| s.distance) else { return };
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let step = nice_step(pixels_per_unit(&self.camera, size), 90.0).max(50.0);
        let colour = egui::Color32::from_rgb(170, 230, 255);
        let mut taken: Vec<egui::Rect> = Vec::new();
        // The goals are shown whether or not the distances are.
        let goals = self.goal_marks();
        let marks = goals.iter().copied().filter(|d| *d < lap).map(|d| (d, true)).chain(guides.markers.then(|| marker_distances(lap, step)).into_iter().flatten().map(|d| (d, false)));
        for (d, goal) in marks {
            let Some((centre, forward, up)) = super::view3d::road_frame(samples, d) else { continue };
            let right = norm(cross(forward, up));
            let half = samples.get(samples.partition_point(|s| s.distance < d).min(samples.len() - 1)).map_or(20.0, |s| s.half_width);
            let lift = scale(up, 1.5);
            let left_edge = add(add(centre, scale(right, -half * 1.15)), lift);
            let right_edge = add(add(centre, scale(right, half * 1.15)), lift);
            let (Some((a, _)), Some((b, _))) = (self.camera.project(left_edge, size), self.camera.project(right_edge, size)) else { continue };
            let start = d == 0.0;
            let tick = if start || goal { egui::Color32::WHITE } else { colour.gamma_multiply(0.7) };
            painter.line_segment([at(a), at(b)], egui::Stroke::new(if start || goal { 3.0_f32 } else { 1.5 }, tick));
            let outside = add(left_edge, scale(right, -half * 0.35));
            if let Some((p, _)) = self.camera.project(outside, size) {
                let pos = at(p);
                if rect.contains(pos) && !taken.iter().any(|r| r.contains(pos)) {
                    let text = if goal { "GOAL".to_string() } else if start { "START".to_string() } else { coord(d) };
                    taken.push(label(painter, pos, egui::Align2::RIGHT_CENTER, text, tick).expand(6.0));
                }
            }
        }
    }

    /// The across-the-road ruler where the pointer is on the road: the
    /// road's width with ticks at the edges, the quarters and the middle.
    pub(super) fn paint_across_ruler(&self, painter: &egui::Painter, rect: egui::Rect, samples: &[RoadSample], d: f32) {
        let Some((centre, forward, up)) = super::view3d::road_frame(samples, d) else { return };
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let right = norm(cross(forward, up));
        let half = samples.get(samples.partition_point(|s| s.distance < d).min(samples.len().saturating_sub(1))).map_or(20.0, |s| s.half_width);
        let colour = egui::Color32::from_rgba_unmultiplied(255, 255, 255, 140);
        let spot = |f: f32, lift: f32| add(add(centre, scale(right, half * f)), scale(up, lift));
        if let (Some((a, _)), Some((b, _))) = (self.camera.project(spot(-1.0, 1.5), size), self.camera.project(spot(1.0, 1.5), size)) {
            painter.line_segment([at(a), at(b)], egui::Stroke::new(1.0_f32, colour));
        }
        for f in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let tall = if f == 0.0 || f32::abs(f) == 1.0 { 8.0 } else { 4.0 };
            if let (Some((a, _)), Some((b, _))) = (self.camera.project(spot(f, 0.0), size), self.camera.project(spot(f, tall), size)) {
                painter.line_segment([at(a), at(b)], egui::Stroke::new(1.0_f32, colour));
            }
        }
    }

    /// The axis compass at the view's bottom left: which way world X, Y and
    /// Z point from here (the start line heads toward −Z).
    pub(super) fn paint_compass(&self, painter: &egui::Painter, rect: egui::Rect, guides: Guides) {
        if !guides.compass {
            return;
        }
        let origin = rect.left_bottom() + egui::vec2(46.0, -46.0);
        painter.circle_filled(origin, 36.0, egui::Color32::from_rgba_unmultiplied(12, 14, 20, 150));
        let mut axes = [([1.0, 0.0, 0.0], "X", AXIS_X), ([0.0, 1.0, 0.0], "Y", AXIS_Y), ([0.0, 0.0, 1.0], "Z", AXIS_Z)];
        // Far axes first, so the near ones draw over them.
        let (forward, _, _) = self.camera.basis();
        axes.sort_by(|a, b| dot(b.0, forward).total_cmp(&dot(a.0, forward)));
        for (d, name, colour) in axes {
            let s = screen_direction(&self.camera, d);
            let tip = origin + egui::vec2(s[0], s[1]) * 26.0;
            painter.line_segment([origin, tip], egui::Stroke::new(2.0_f32, colour));
            painter.circle_filled(tip, 7.0, colour);
            painter.text(tip, egui::Align2::CENTER_CENTER, name, crate::theme::small(painter.ctx()), egui::Color32::BLACK);
            // −Z, the start line's heading.
            if name == "Z" {
                let back = origin - egui::vec2(s[0], s[1]) * 26.0;
                painter.circle_stroke(back, 6.0, egui::Stroke::new(1.0_f32, colour.gamma_multiply(0.7)));
            }
        }
    }

    /// Read-outs: where the pointer is (on the road: lap distance, across
    /// and world place; off it: the place on the grid), the selected
    /// point's place, and how far a dragged point has moved.
    pub(super) fn paint_coords(&self, painter: &egui::Painter, rect: egui::Rect, hover: Option<egui::Pos2>, guides: Guides) {
        if !guides.coords {
            return;
        }
        let size = [rect.width(), rect.height()];
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        let through = self.plane_through();
        // The selected point.
        let layout = &self.doc.layout;
        let distances = crate::layout_doc::lap_point_distances(layout);
        if let Some(i) = self.doc.selection()
            && let Some(p) = layout.points.get(i)
            && let Some((px, _)) = self.camera.project([p.x, p.y, p.z], size)
        {
            let lap = distances.as_ref().and_then(|(d, _)| d.get(i)).map_or(String::new(), |d| format!(" · lap {}", coord(*d)));
            let bank = if p.bank != 0.0 { format!(" · bank {:.0}°", p.bank) } else { String::new() };
            label(painter, at(px) + egui::vec2(14.0, -16.0), egui::Align2::LEFT_BOTTOM, format!("point {i} · {}{bank}{lap}", xyz([p.x, p.y, p.z])), egui::Color32::from_rgb(255, 225, 120));
        } else if let Some((r, i)) = self.doc.road_point()
            && let Some(p) = layout.roads.get(r).and_then(|road| road.points.get(i))
            && let Some((px, _)) = self.camera.project([p.x, p.y, p.z], size)
        {
            label(painter, at(px) + egui::vec2(14.0, -16.0), egui::Align2::LEFT_BOTTOM, format!("road {} point {i} · {}", r + 1, xyz([p.x, p.y, p.z])), egui::Color32::from_rgb(255, 225, 120));
        }
        // How far the dragged point or group has gone.
        if let (Some(from), Some(now)) = (self.guide_anchor, self.anchor_now())
            && let (Some((a, _)), Some((b, _))) = (self.camera.project(from, size), self.camera.project(now, size))
        {
            let delta = [now[0] - from[0], now[1] - from[1], now[2] - from[2]];
            painter.line_segment([at(a), at(b)], egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 160)));
            painter.circle_stroke(at(a), 4.0, egui::Stroke::new(1.0_f32, egui::Color32::WHITE));
            let moved = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
            label(painter, at(b) + egui::vec2(14.0, 14.0), egui::Align2::LEFT_TOP, format!("Δ x {}  y {}  z {} · {} moved", coord(delta[0]), coord(delta[1]), coord(delta[2]), coord(moved)), egui::Color32::WHITE);
            return;
        }
        let Some(pos) = hover else { return };
        if self.drag.is_some() {
            return;
        }
        let mouse = local(pos);
        let text = match self.road_spot(mouse, size) {
            Some(super::RoadAt::Lap(spot)) => {
                if let Some(track) = self.samples() {
                    self.paint_across_ruler(painter, rect, &track.1, spot.distance);
                }
                let world = self.samples().and_then(|t| super::view3d::road_frame(&t.1, spot.distance)).map(|(c, f, u)| add(c, scale(norm(cross(f, u)), spot.lateral * self.doc.layout.width / 2.0)));
                format!("lap {} · across {}{}", coord(spot.distance), crate::kit::across(spot.lateral), world.map_or(String::new(), |w| format!("\n{}", xyz(w))))
            }
            Some(super::RoadAt::Route(k, spot)) => format!("branch B{} {} · across {}", k + 1, coord(spot.distance), crate::kit::across(spot.lateral)),
            None => match self.plane_hit(size, mouse, through) {
                Some(hit) => {
                    let [u, v] = self.view3d.plane.axes();
                    let n = self.view3d.plane.normal();
                    format!("on the grid: {} {}  {} {}  ({} {})", axis_name(u), coord(hit[u]), axis_name(v), coord(hit[v]), axis_name(n), coord(hit[n]))
                }
                None => return,
            },
        };
        label(painter, pos + egui::vec2(14.0, 14.0), egui::Align2::LEFT_TOP, text, egui::Color32::from_gray(220));
    }

    /// Where the dragged point or group is now (see `guide_anchor`).
    pub(super) fn anchor_now(&self) -> Option<V3> {
        if let Some(pivot) = self.group_pivot() {
            return Some(pivot);
        }
        match self.doc.point() {
            Some(point) => self.doc.point_ref_at(point),
            None => self.whole_road.and_then(|r| super::roads_ui::road_pivot(&self.doc.layout.roads.get(r)?.points)),
        }
    }

    /// The guides' switches as a list (the toolbar's Guides button, the
    /// View menu has each as a command).
    pub(super) fn guides_menu(&mut self, ui: &mut egui::Ui) {
        let mut guides = Guides::get(ui.ctx());
        let before = guides;
        for (_, name, on) in guides.rows() {
            ui.check(on, name);
        }
        if guides != before {
            guides.set(ui.ctx());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_nice_numbers_at_least_the_asked_size() {
        assert_eq!(nice_step(1.0, 28.0), 50.0);
        assert_eq!(nice_step(0.1, 28.0), 500.0);
        assert_eq!(nice_step(3.0, 28.0), 10.0);
        assert_eq!(nice_step(0.014, 28.0), 2000.0);
        assert_eq!(major_of(10.0), 50.0);
        assert_eq!(major_of(20.0), 100.0);
        assert_eq!(major_of(50.0), 100.0);
        assert_eq!(major_of(500.0), 1000.0);
    }

    #[test]
    fn the_grid_marks_the_axes_and_its_major_lines() {
        let lines = grid_lines(Plane::Floor, [30.0, 600.0, -20.0], 10.0, 5);
        assert!(lines.iter().all(|l| l.a[1] == 600.0 && l.b[1] == 600.0));
        assert!(lines.iter().any(|l| l.axis == Some(0) && l.a[2] == 0.0), "the x axis at z = 0");
        assert!(lines.iter().any(|l| l.axis == Some(2) && l.a[0] == 0.0), "the z axis at x = 0");
        assert!(lines.iter().filter(|l| l.major).all(|l| (l.value.1 / 50.0).fract().abs() < 1e-3));
        // 11 lines each way, 10 pieces each.
        assert_eq!(lines.len(), 2 * 11 * 10);
        let wall = grid_lines(Plane::WallZ, [30.0, 600.0, -20.0], 10.0, 5);
        assert!(wall.iter().all(|l| l.a[2] == -20.0 && l.b[2] == -20.0), "a wall facing z keeps z");
        assert!(wall.iter().any(|l| l.axis == Some(1) && l.a[0] == 0.0), "the y axis at x = 0");
    }

    #[test]
    fn markers_run_the_lap_and_coordinates_read_cleanly() {
        assert_eq!(marker_distances(1000.0, 250.0), vec![0.0, 250.0, 500.0, 750.0]);
        assert_eq!(marker_distances(1010.0, 250.0).len(), 4, "no marker on top of the start line");
        assert!(marker_distances(0.0, 100.0).is_empty());
        assert_eq!(xyz([12.4, -0.2, -800.0]), "x 12  y 0  z −800");
    }

    #[test]
    fn the_compass_turns_with_the_camera() {
        let camera = Camera { target: [0.0; 3], yaw: 0.0, pitch: 0.0, distance: 100.0, fov_y: 0.8 };
        let x = screen_direction(&camera, [1.0, 0.0, 0.0]);
        assert!(x[0] > 0.99, "looking toward −z, +x is to the right: {x:?}");
        let y = screen_direction(&camera, [0.0, 1.0, 0.0]);
        assert!(y[1] < -0.99, "up is up the screen");
    }
}
