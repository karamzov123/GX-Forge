//! Open tracks in the Track tab: free roads, road ends, cut / close / join
//! and drawing a road (working notes "2026-10-06-open-tracks-design").

use super::{PlainRoad, TrackTab, fields, group};
use crate::camera::V3;
use crate::pick::ray_triangle;
use eframe::egui;
use gx_track::layout::LayoutPoint;
use gx_track::roads::{End, RoadId};

/// Screen distance within which a dragged end snaps to another end.
pub(super) const JOIN_SNAP: f32 = 18.0;

pub(super) const ROAD_DRAW_KEYS: &str = "Click: add a point (Alt+drag: height)   ·   Enter or double-click: finish   ·   Backspace: undo last point   ·   Esc: cancel";

/// A road being drawn in the 3D view (N or "Draw road"): its points so
/// far, and the end it continues from when the first click was on one.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct DrawRoad {
    pub points: Vec<LayoutPoint>,
    pub from: Option<(RoadId, End)>,
}

/// A course's main route and its top-view outline (x, z).
type Course = (gx_track::refit::LapMap, Vec<[f32; 2]>);

/// The "Import road" window: a stretch of a retail course's lap.
pub(super) struct ImportRoad {
    pub stage: u8,
    pub from: f32,
    pub to: f32,
    /// Bring the course's own road models (trim, walls, lines) with the curve.
    pub look: bool,
    /// On a closed lap with no road end selected: put the stretch into the
    /// lap, starting at the cursor, instead of beside the track.
    pub into_lap: bool,
    /// The course read for `stage`: its lap map and a top-view outline
    /// (x, z every 1/240 of the lap), or why it could not be read.
    course: Option<(u8, Result<Course, String>)>,
}

impl Default for ImportRoad {
    fn default() -> Self {
        Self { stage: 1, from: 0.0, to: 1500.0, look: true, into_lap: true, course: None }
    }
}

/// Stages with a course (the retail slots).
pub(super) const COURSE_STAGES: [u8; 37] = [1, 3, 5, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 21, 24, 25, 26, 27, 28, 29, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 49, 50];

/// The main route of course `stage`, read from the retail ISO.
pub(super) fn read_course(iso: &std::path::Path, stage: u8) -> Result<Course, String> {
    let disc = gx_formats::disc::Disc::open(iso).map_err(|e| format!("reading the source ISO: {e}"))?;
    let packed = disc.read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes()).map_err(|e| e.to_string())?;
    let coli = gx_formats::lz::decompress(&packed).map_err(|e| e.to_string())?;
    let graph = gx_formats::coli_layout::read_track_graph(&coli).map_err(|e| e.to_string())?;
    let map = gx_track::refit::LapMap::new(&graph).map_err(|e| e.to_string())?;
    let outline = (0..=240).filter_map(|k| map.frame(map.length() * f64::from(k) / 240.0)).map(|f| [f.origin[0] as f32, f.origin[2] as f32]).collect();
    Ok((map, outline))
}

/// The stretch of a course's lap that a road model lies along: lap
/// distances `(from, to)` (`to` may pass the lap's length when the model
/// spans the start line). Each vertex is matched to the nearest sample of
/// the main route within the road's width; the stretch is the shortest
/// arc of the lap holding every match. `None` when the model is not on the
/// main route.
pub(super) fn model_stretch(map: &gx_track::refit::LapMap, vertices: &[[f32; 3]]) -> Option<(f32, f32)> {
    let lap = map.length();
    let count = ((lap / 20.0) as usize).clamp(16, 4000);
    let samples: Vec<(f64, [f64; 3], f64)> = (0..count).filter_map(|k| {
        let s = lap * k as f64 / count as f64;
        map.frame(s).map(|f| (s, f.origin, f.width))
    }).collect();
    let mut on: Vec<f64> = Vec::new();
    for v in vertices {
        let nearest = samples
            .iter()
            .map(|&(s, o, width)| (s, (f64::from(v[0]) - o[0]).hypot(f64::from(v[2]) - o[2]), (f64::from(v[1]) - o[1]).abs(), width))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        if nearest.1 <= nearest.3 * 0.75 + 30.0 && nearest.2 <= 80.0 {
            on.push(nearest.0);
        }
    }
    // Most of the model has to lie on the road.
    if on.len() < 3 || on.len() * 2 < vertices.len() {
        return None;
    }
    on.sort_by(f64::total_cmp);
    on.dedup();
    // The widest empty stretch of lap is what the model does not cover.
    let (mut gap, mut after) = (lap - on[on.len() - 1] + on[0], 0);
    for i in 1..on.len() {
        if on[i] - on[i - 1] > gap {
            (gap, after) = (on[i] - on[i - 1], i);
        }
    }
    let from = on[after];
    let length = lap - gap;
    (length >= 20.0).then_some((from as f32, (from + length) as f32))
}

/// `points` turned `turn` degrees about the vertical through `pivot` (from
/// +x toward +z), then moved by `delta`. Banks are kept: they are relative
/// to the road's own heading.
pub(super) fn moved(points: &[LayoutPoint], pivot: V3, turn: f32, delta: V3) -> Vec<LayoutPoint> {
    let (sin, cos) = turn.to_radians().sin_cos();
    points
        .iter()
        .map(|p| {
            let (x, z) = (p.x - pivot[0], p.z - pivot[2]);
            LayoutPoint { x: pivot[0] + x * cos - z * sin + delta[0], y: p.y + delta[1], z: pivot[2] + x * sin + z * cos + delta[2], bank: p.bank }
        })
        .collect()
}

/// The middle of a road's points: where its move handles sit and what it
/// turns about.
pub(super) fn road_pivot(points: &[LayoutPoint]) -> Option<V3> {
    let n = points.len() as f32;
    (!points.is_empty()).then(|| [points.iter().map(|p| p.x).sum::<f32>() / n, points.iter().map(|p| p.y).sum::<f32>() / n, points.iter().map(|p| p.z).sum::<f32>() / n])
}

/// Put a new road's `points` beside the track: `gap` outside the track's
/// outline on the side nearest `near` (where the camera looks), lying along
/// that side, level with the track there. With no track yet it is centred
/// on `near`.
pub(super) fn place_beside(layout: &gx_track::layout::Layout, points: &mut Vec<LayoutPoint>, near: V3, gap: f32) {
    let Some(own) = road_pivot(points) else { return };
    let existing: Vec<V3> = layout.points.iter().chain(layout.roads.iter().flat_map(|r| &r.points)).map(|p| [p.x, p.y, p.z]).collect();
    let flat = |a: V3, b: V3| (a[0] - b[0]).hypot(a[2] - b[2]);
    let Some(&anchor) = existing.iter().min_by(|a, b| flat(**a, near).total_cmp(&flat(**b, near))) else {
        *points = moved(points, own, 0.0, [near[0] - own[0], near[1] - own[1], near[2] - own[2]]);
        return;
    };
    let n = existing.len() as f32;
    let centre = [existing.iter().map(|p| p[0]).sum::<f32>() / n, 0.0, existing.iter().map(|p| p[2]).sum::<f32>() / n];
    // Outward: from the track's middle through the point nearest the camera's target.
    let reach = flat(anchor, centre);
    let out = if reach < 1.0 { [1.0, 0.0] } else { [(anchor[0] - centre[0]) / reach, (anchor[2] - centre[2]) / reach] };
    let along = [-out[1], out[0]];
    // Lie along the track's side: first point to last runs across `out`.
    let (first, last) = (points[0], points[points.len() - 1]);
    let chord = [last.x - first.x, last.z - first.z];
    if chord[0].hypot(chord[1]) > 1.0 {
        let turn = (along[1].atan2(along[0]) - chord[1].atan2(chord[0])).to_degrees();
        *points = moved(points, own, turn, [0.0; 3]);
    }
    let outward = |p: V3| (p[0] - centre[0]) * out[0] + (p[2] - centre[2]) * out[1];
    let sideways = |p: V3| (p[0] - centre[0]) * along[0] + (p[2] - centre[2]) * along[1];
    let edge = existing.iter().map(|&p| outward(p)).fold(f32::MIN, f32::max);
    let nearest = points.iter().map(|p| outward([p.x, p.y, p.z])).fold(f32::MAX, f32::min);
    let (push, slide) = (edge + gap - nearest, sideways(anchor) - sideways(own));
    *points = moved(points, own, 0.0, [out[0] * push + along[0] * slide, anchor[1] - own[1], out[1] * push + along[1] * slide]);
}

/// A spot on a plain road (an open lap road or a free road).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PlainSpot {
    pub road: RoadId,
    /// Distance along the road from its first point.
    pub distance: f32,
    /// The span (index of the control point it starts at).
    pub span: usize,
    pub centre: V3,
    /// How far along the ray.
    pub t: f32,
}

/// The nearest plain road the ray meets.
pub(super) fn plain_hit(roads: &[PlainRoad], origin: V3, direction: V3) -> Option<PlainSpot> {
    let mut best: Option<PlainSpot> = None;
    for plain in roads {
        let half = plain.path.width / 2.0;
        let edge = |s: &gx_track::layout::PathSample, side: f32| -> V3 { std::array::from_fn(|k| s.position[k] + s.right[k] * half * side) };
        for pair in plain.path.samples.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let quad = [edge(a, -1.0), edge(a, 1.0), edge(b, -1.0), edge(b, 1.0)];
            for tri in [[quad[0], quad[1], quad[2]], [quad[1], quad[3], quad[2]]] {
                if let Some(t) = ray_triangle(origin, direction, tri)
                    && best.is_none_or(|spot| t < spot.t)
                {
                    let distance = (a.distance + b.distance) / 2.0;
                    best = Some(PlainSpot { road: plain.road, distance, span: plain.path.span_at(distance), centre: a.position, t });
                }
            }
        }
    }
    best
}

/// `text` with its first letter in upper case.
fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

/// The name the editor shows for `road`.
/// The longest gap raced so far (2026-10-06: 250 units, to a road 55 lower, with a jump plate).
pub(super) const RACED_GAP: f32 = 250.0;

/// A road end and the end nearest to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct EndGap {
    pub at: (RoadId, End),
    pub to: (RoadId, End),
    /// Over the ground.
    pub away: f32,
    /// How much higher the other end is.
    pub rise: f32,
}

fn distance(a: V3, b: V3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

pub(super) fn road_name(road: RoadId) -> String {
    match road {
        RoadId::Lap => "lap road".into(),
        RoadId::Free(i) => format!("road {}", i + 1),
    }
}

impl TrackTab {
    /// Every free road's points as (road, index, position).
    pub(super) fn road_points(&self) -> Vec<(usize, usize, V3)> {
        self.doc.layout.roads.iter().enumerate().flat_map(|(r, road)| road.points.iter().enumerate().map(move |(i, p)| (r, i, [p.x, p.y, p.z]))).collect()
    }

    /// Which end of `road` its point `i` is, when the road has ends.
    pub(super) fn end_of(&self, road: RoadId, i: usize) -> Option<End> {
        let (points, closed) = self.doc.layout.road(road)?;
        match i {
            _ if closed => None,
            0 => Some(End::First),
            i if i + 1 == points.len() => Some(End::Last),
            _ => None,
        }
    }

    /// Every road end and where it is.
    pub(super) fn ends(&self) -> Vec<((RoadId, End), V3)> {
        let layout = &self.doc.layout;
        layout
            .road_ids()
            .filter_map(|road| {
                let (points, closed) = layout.road(road)?;
                let (first, last) = (points.first()?, points.last()?);
                (!closed).then_some([((road, End::First), [first.x, first.y, first.z]), ((road, End::Last), [last.x, last.y, last.z])])
            })
            .flatten()
            .collect()
    }

    /// The end nearest `mouse` on screen within `radius`, other than `not`.
    pub(super) fn end_near(&self, mouse: [f32; 2], size: [f32; 2], radius: f32, not: Option<(RoadId, End)>) -> Option<(RoadId, End)> {
        self.ends()
            .into_iter()
            .filter(|(end, _)| Some(*end) != not)
            .filter_map(|(end, at)| {
                let (px, _) = self.camera.project(at, size)?;
                let d = (px[0] - mouse[0]).hypot(px[1] - mouse[1]);
                (d <= radius).then_some((end, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(end, _)| end)
    }

    /// The plain road under `mouse`.
    pub(super) fn plain_spot(&self, mouse: [f32; 2], size: [f32; 2]) -> Option<PlainSpot> {
        let (origin, direction) = self.camera.ray(mouse, size);
        plain_hit(&self.preview.plain, origin, direction)
    }

    /// While an end point is dragged: the other end it would join when
    /// released here.
    pub(super) fn update_join(&mut self, road: RoadId, i: usize, mouse: [f32; 2], size: [f32; 2]) {
        self.join = self.end_of(road, i).and_then(|end| Some(((road, end), self.end_near(mouse, size, JOIN_SNAP, Some((road, end)))?)));
        if let Some((_, (other, _))) = self.join {
            self.status = format!("release to join the {}", road_name(other));
        }
    }

    /// Start drawing a free road (N over the view, or "Draw road").
    pub(super) fn start_road_drawing(&mut self) {
        if self.doc.layout.roads.len() >= gx_track::layout::MAX_ROADS {
            self.status = format!("a track holds at most {} roads", gx_track::layout::MAX_ROADS);
            return;
        }
        self.doc.select_point(None);
        self.doc.select_effect(None);
        self.objects.clear();
        self.draw = None;
        self.road_draw = Some(DrawRoad::default());
        self.status = "click the ground for the road's first point, or a road end to continue it".into();
    }

    /// A click while drawing a road: the first on a road end continues that
    /// road; otherwise a point on the ground at the last point's height.
    pub(super) fn road_draw_click(&mut self, mouse: [f32; 2], size: [f32; 2]) {
        let Some(mut draw) = self.road_draw.take() else { return };
        if draw.points.is_empty()
            && draw.from.is_none()
            && let Some(end) = self.end_near(mouse, size, 12.0, None)
        {
            draw.from = Some(end);
            self.status = format!("continuing the {}: click the ground for its next point", road_name(end.0));
            self.road_draw = Some(draw);
            return;
        }
        // On the work plane through the last point (else the end continued; on a wall, the wall).
        let through = draw.points.last().map(|p| [p.x, p.y, p.z]).or_else(|| draw.from.and_then(|from| self.ends().into_iter().find(|(end, _)| *end == from)).map(|(_, at)| at));
        let through = through.unwrap_or_else(|| if self.view3d.plane == crate::work_plane::Plane::Floor { [0.0; 3] } else { self.plane_through() });
        match self.plane_spot(size, mouse, through) {
            Some(hit) => {
                draw.points.push(LayoutPoint { x: hit[0], y: hit[1], z: hit[2], bank: 0.0 });
                self.status = format!("{} point(s) — Enter or double-click finishes", draw.points.len());
            }
            None => self.status = "aim at the ground to place a point".into(),
        }
        self.road_draw = Some(draw);
    }

    /// End road drawing, keeping what was drawn when it makes a road.
    pub(super) fn finish_road(&mut self) {
        let Some(draw) = self.road_draw.take() else { return };
        let result = match draw.from {
            Some((road, end)) if !draw.points.is_empty() => self.doc.extend_road(road, end, draw.points).map(|()| format!("extended the {}", road_name(road))),
            None if draw.points.len() >= 2 => self.doc.add_road(draw.points).map(|i| format!("road {} added", i + 1)),
            _ => Err("a road needs two points: nothing added".into()),
        };
        match result {
            Ok(done) => {
                self.status = done;
                self.last_edit = std::time::Instant::now();
            }
            Err(error) => self.status = error,
        }
    }

    /// Keys while a road is drawn: Enter finishes, Esc cancels, Backspace
    /// drops the last point.
    pub(super) fn road_draw_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        // (N starts a road through the keymap: `commands::GLOBAL_KEYS`.)
        let (enter, esc, back) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::Delete),
            )
        });
        if self.road_draw.is_some() && enter {
            self.finish_road();
        } else if self.road_draw.is_some() && esc {
            self.road_draw = None;
            self.status = "road drawing cancelled".into();
        } else if back && let Some(draw) = &mut self.road_draw {
            if draw.points.pop().is_none() {
                draw.from = None;
            }
            self.status = format!("{} point(s)", draw.points.len());
        }
    }

    /// Put `stretch` into the track: continuing the road whose end is
    /// selected (turned and moved so it carries on from that end), else as
    /// a new road, selected whole so it can be moved and turned into place:
    /// starting at `at` (where it was dropped), or beside the track.
    pub(super) fn add_stretch(&mut self, stretch: gx_track::refit::Stretch, at: Option<V3>, look: Option<gx_track::layout::RoadLook>) -> Result<String, String> {
        let mut points = stretch.points;
        let last = points.len() - 1;
        let end = self.doc.picked().and_then(|(road, i)| Some((road, self.end_of(road, i)?)));
        if let Some((road, end)) = end {
            let own = self.doc.layout.road(road).map(|(own, _)| own.to_vec()).ok_or("no such road")?;
            let n = own.len();
            match end {
                End::Last => {
                    let (a, b) = (own[n - 2], own[n - 1]);
                    gx_track::refit::place(&mut points, 0, [b.x, b.y, b.z], [b.x - a.x, b.z - a.z]);
                    self.doc.extend_road_with(road, End::Last, points[1..].to_vec(), look)?;
                }
                End::First => {
                    let (a, b) = (own[0], own[1]);
                    gx_track::refit::place(&mut points, last, [a.x, a.y, a.z], [b.x - a.x, b.z - a.z]);
                    // Nearest the end first (see `extend_road`).
                    self.doc.extend_road_with(road, End::First, points[..last].iter().rev().copied().collect(), look)?;
                }
            }
            return Ok(format!("{:.0} units of road added to the {}", stretch.length, road_name(road)));
        }
        match at {
            Some(at) => {
                let heading = [points[1].x - points[0].x, points[1].z - points[0].z];
                gx_track::refit::place(&mut points, 0, at, heading);
            }
            None => place_beside(&self.doc.layout, &mut points, self.camera.target, self.doc.layout.width.max(stretch.width) * 2.0),
        }
        // One undo step for the road with its width.
        self.doc.begin_gesture();
        let added = self.doc.add_road(points).and_then(|index| {
            if stretch.width >= 20.0 && (stretch.width - self.doc.layout.width).abs() > 0.5 {
                self.doc.set_road_width(index, Some(stretch.width))?;
            }
            if let Some(look) = look {
                self.doc.set_road_look(index, look)?;
            }
            Ok(index)
        });
        self.doc.end_gesture();
        let index = added?;
        self.select_whole_road(index);
        Ok(format!("road {} added beside the track, selected whole: drag it, an arrow or the ring to put it in place, then press I to make it part of the lap where it lies", index + 1))
    }

    /// Where an imported stretch would start on the closed lap: the
    /// timeline's cursor, else the lap spot nearest the camera's target —
    /// its lap distance, position and heading on the ground. `None` on an
    /// open lap or before the lap is previewed.
    pub(super) fn lap_entry(&self) -> Option<(f32, V3, [f32; 2])> {
        if self.doc.layout.open {
            return None;
        }
        let track = self.samples()?;
        let samples = &track.1;
        let target = self.camera.target;
        let flat = |s: &gx_track::generate::RoadSample| (s.centre[0] - target[0]).hypot(s.centre[2] - target[2]);
        let i = match self.timeline.cursor.filter(|_| self.timeline.route.is_none()) {
            Some(cursor) => (0..samples.len()).min_by(|&a, &b| (samples[a].distance - cursor).abs().total_cmp(&(samples[b].distance - cursor).abs()))?,
            None => (0..samples.len()).min_by(|&a, &b| flat(&samples[a]).total_cmp(&flat(&samples[b])))?,
        };
        let (a, b) = (&samples[i.saturating_sub(1)], &samples[(i + 1).min(samples.len() - 1)]);
        let d = [b.centre[0] - a.centre[0], b.centre[2] - a.centre[2]];
        let length = d[0].hypot(d[1]);
        (length > 1e-3).then(|| (samples[i].distance, samples[i].centre, [d[0] / length, d[1] / length]))
    }

    /// Put `stretch` into the closed lap: its first point on the lap at
    /// `at`, heading along the lap there, then inserted where it lies
    /// (`Layout::insert_into_lap`). One undo step; when it cannot go in,
    /// the road is left beside the lap with the reason.
    pub(super) fn add_stretch_into_lap(&mut self, stretch: gx_track::refit::Stretch, at: V3, heading: [f32; 2], look: Option<gx_track::layout::RoadLook>) -> Result<String, String> {
        let mut points = stretch.points;
        gx_track::refit::place(&mut points, 0, at, heading);
        self.doc.begin_gesture();
        let done = self.doc.add_road(points).and_then(|index| {
            if let Some(look) = look {
                self.doc.set_road_look(index, look)?;
            }
            Ok(index)
        });
        let result = match done {
            Ok(index) => match self.doc.insert_road_into_lap(index) {
                Ok(plan) => Ok(format!("{:.0} units of road are now part of the lap: they replaced the lap from {:.0} to {:.0}", stretch.length, plan.from, plan.to)),
                Err(error) => {
                    self.select_whole_road(index);
                    Ok(format!("the road could not go into the lap ({error}); it is beside it, selected whole: move it and press I"))
                }
            },
            Err(error) => Err(error),
        };
        self.doc.end_gesture();
        result
    }

    /// How free road `r` would go into the lap road, or why it cannot.
    pub(super) fn splice_of(&self, r: usize) -> Result<gx_track::roads::Insertion, String> {
        self.doc.layout.insertion(r).map_err(|e| e.to_string())
    }

    /// Make free road `r` part of the lap road where it lies
    /// (`Layout::insert_into_lap`): the lap leaves its road at the spot
    /// nearest one end, runs through the road and comes back at the spot
    /// nearest the other, with a curve at each end.
    pub(super) fn splice_road(&mut self, r: usize) -> Result<(), String> {
        let plan = self.doc.insert_road_into_lap(r)?;
        self.whole_road = None;
        self.status = format!("road {} is now part of the lap: it replaced the lap from {:.0} to {:.0}{}", r + 1, plan.from, plan.to, if plan.reversed { " (driven from its last point to its first)" } else { "" });
        Ok(())
    }

    /// Select free road `r` as one thing (every point): it moves and turns
    /// together. The camera frames the track with it when it is out of view.
    pub(super) fn select_whole_road(&mut self, r: usize) {
        let Some(pivot) = self.doc.layout.roads.get(r).and_then(|road| road_pivot(&road.points)) else { return };
        self.doc.select_point(None);
        self.doc.select_effect(None);
        self.objects.clear();
        self.whole_road = Some(r);
        let Some(rect) = self.view_rect else { return };
        let size = [rect.width(), rect.height()];
        let seen = self.camera.project(pivot, size).is_some_and(|(px, _)| (0.0..=size[0]).contains(&px[0]) && (0.0..=size[1]).contains(&px[1]));
        if !seen {
            let layout = &self.doc.layout;
            let all = layout.points.iter().chain(layout.roads.iter().flat_map(|road| &road.points));
            let (min, max) = all.fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| ([lo[0].min(p.x), lo[1].min(p.y), lo[2].min(p.z)], [hi[0].max(p.x), hi[1].max(p.y), hi[2].max(p.z)]));
            self.camera = crate::camera::Camera::framing(min, max);
            self.free_camera = false;
        }
    }

    /// The "Import road" window (Roads group): pick a course and a
    /// stretch of its lap, see it from above, add it.
    pub(super) fn import_window(&mut self, ctx: &egui::Context) {
        let Some(mut import) = self.import.take() else { return };
        if import.course.as_ref().map(|c| c.0) != Some(import.stage) {
            import.course = Some((import.stage, read_course(&self.retail_iso, import.stage)));
        }
        let mut open = true;
        let mut add = false;
        egui::Window::new("Import road from a course").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            egui::ComboBox::from_id_salt("import_stage").selected_text(crate::asset_browser::stage_label(import.stage)).height(360.0).show_ui(ui, |ui| {
                for stage in COURSE_STAGES {
                    ui.selectable_value(&mut import.stage, stage, crate::asset_browser::stage_label(stage));
                }
            });
            let Some((_, course)) = &import.course else { return };
            let (map, outline) = match course {
                Ok(course) => course,
                Err(error) => {
                    ui.colored_label(egui::Color32::from_rgb(230, 80, 80), format!("This course cannot be read: {error}"));
                    return;
                }
            };
            let lap = map.length() as f32;
            import.from = import.from.clamp(0.0, lap - 1.0);
            import.to = import.to.clamp(import.from + 20.0, import.from + lap);
            ui.horizontal(|ui| {
                ui.label("From");
                crate::fields::resettable(ui, &mut import.from, |v| egui::DragValue::new(v).range(0.0..=lap - 1.0).speed(10.0)).on_hover_text("Lap distance where the stretch starts");
                ui.label("to");
                crate::fields::resettable(ui, &mut import.to, |v| egui::DragValue::new(v).range(import.from + 20.0..=import.from + lap).speed(10.0)).on_hover_text("Where it ends; past the lap's length it runs on over the start line");
                ui.weak(format!("of {lap:.0} · {:.0} long", import.to - import.from));
                if ui.small_button("whole lap").clicked() {
                    (import.from, import.to) = (0.0, lap - 1.0);
                }
            });
            // Top view: the lap in grey, the stretch lit, its start a dot.
            let (response, painter) = ui.allocate_painter(egui::vec2(340.0, 260.0), egui::Sense::hover());
            let rect = response.rect.shrink(8.0);
            painter.rect_filled(response.rect, 4.0, egui::Color32::from_rgb(18, 20, 26));
            let (lo, hi) = outline.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
            let scale = (rect.width() / (hi[0] - lo[0]).max(1.0)).min(rect.height() / (hi[1] - lo[1]).max(1.0));
            let px = |p: [f32; 2]| rect.center() + egui::vec2((p[0] - (lo[0] + hi[0]) / 2.0) * scale, (p[1] - (lo[1] + hi[1]) / 2.0) * scale);
            painter.add(egui::Shape::line(outline.iter().map(|&p| px(p)).collect(), egui::Stroke::new(1.5_f32, egui::Color32::from_gray(90))));
            let lit: Vec<egui::Pos2> = (0..=120)
                .filter_map(|k| map.frame(f64::from(import.from + (import.to - import.from) * k as f32 / 120.0)))
                .map(|f| px([f.origin[0] as f32, f.origin[2] as f32]))
                .collect();
            if let Some(&first) = lit.first() {
                painter.add(egui::Shape::line(lit, egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(120, 220, 255))));
                painter.circle_filled(first, 4.0, egui::Color32::from_rgb(90, 230, 120));
            }
            let end = self.doc.picked().and_then(|(road, i)| Some((road, self.end_of(road, i)?)));
            let spot = self.lap_entry();
            if end.is_none() && spot.is_some() {
                ui.checkbox(&mut import.into_lap, "Put it into the lap (replaces part of it)").on_hover_text("The stretch starts on the lap road at the cursor (click the road first; without a cursor, where the lap is nearest the middle of the view), follows its own path from there and curves back onto the lap where its end comes nearest. Untick to get it as a loose road beside the track instead");
            }
            let target = match (end, spot) {
                (Some((road, End::Last)), _) => format!("It will carry on from the selected end of the {}.", road_name(road)),
                (Some((road, End::First)), _) => format!("It will lead into the selected first end of the {}.", road_name(road)),
                (None, Some((at, _, _))) if import.into_lap => format!("It will leave the lap at {at:.0} and curve back onto it where its end comes nearest; the lap between is replaced. Undo takes it out again."),
                (None, _) => "It becomes a loose road beside the track, selected whole: drag and turn it into place, then press I (Insert into the lap) to make it part of the lap where it lies.".to_string(),
            };
            ui.add(egui::Label::new(target).wrap());
            ui.checkbox(&mut import.look, "With the road's own look").on_hover_text("The course's road models are drawn along it in the game: its surface, edge trim, side walls and painted lines. It stays with the road when you move, cut, join or turn it. The 3D view here keeps flat colours");
            ui.weak("The road keeps the course's exact path, hills and banks (within about 2 units). Width is the stretch's usual width; tubes, rails, pads and barriers are not brought over.");
            add = ui.button("Add to the track").clicked();
        });
        if add && let Some((_, Ok((map, _)))) = &import.course {
            let result = map.stretch(f64::from(import.from), f64::from(import.to), gx_track::refit::IMPORT_SPACING).map_err(|e| e.to_string()).and_then(|stretch| {
                let look = import.look.then_some(gx_track::layout::RoadLook { stage: import.stage, source_from: import.from, source_to: import.to, at: 0.0, reversed: false, hidden: false });
                let end = self.doc.picked().and_then(|(road, i)| self.end_of(road, i));
                match self.lap_entry() {
                    Some((_, at, heading)) if import.into_lap && end.is_none() => self.add_stretch_into_lap(stretch, at, heading, look),
                    _ => self.add_stretch(stretch, None, look),
                }
            });
            match result {
                Ok(done) => {
                    self.status = done;
                    self.last_edit = std::time::Instant::now();
                }
                Err(error) => self.status = error,
            }
        }
        if open {
            self.import = Some(import);
        }
    }

    /// A Road model dropped from the library: the stretch of its course
    /// that it lies along comes in as road, onto the road end nearest the
    /// pointer (else the selected end, else as a new road where it was
    /// dropped). `Err` says why it cannot (the caller places scenery).
    pub(super) fn drop_road_model(&mut self, stage: u8, vertices: &[[f32; 3]], at: [f32; 3]) -> Result<String, String> {
        let (map, _) = read_course(&self.retail_iso, stage)?;
        let (from, to) = model_stretch(&map, vertices).ok_or("this model does not lie along its course's main road")?;
        let stretch = map.stretch(f64::from(from), f64::from(to), gx_track::refit::IMPORT_SPACING).map_err(|e| e.to_string())?;
        // Snap to an end near where it was dropped.
        let size = self.view_rect.map_or([1.0, 1.0], |r| [r.width(), r.height()]);
        if let Some(pointer) = self.pointer
            && let Some((road, end)) = self.end_near(pointer, size, 70.0, None)
        {
            let index = match end {
                End::First => 0,
                End::Last => self.doc.layout.road(road).map_or(0, |(points, _)| points.len().saturating_sub(1)),
            };
            self.doc.pick(road, index);
        } else if self.doc.picked().and_then(|(road, i)| self.end_of(road, i)).is_none() {
            self.doc.select_point(None);
        }
        let look = gx_track::layout::RoadLook { stage, source_from: from, source_to: to, at: 0.0, reversed: false, hidden: false };
        self.add_stretch(stretch, Some(at), Some(look))
    }

    pub fn open_import(&mut self) {
        self.import.get_or_insert_with(Default::default);
    }

    /// The height of the nearest road centre to `at` (lap road, route or plain road).
    pub(super) fn road_height_near(&self, at: V3) -> Option<f32> {
        let flat = |p: V3| (p[0] - at[0]).hypot(p[2] - at[2]);
        let lap = self.preview.track.as_ref().into_iter().flat_map(|t| t.1.iter().map(|s| s.centre));
        let plain = self.preview.plain.iter().flat_map(|p| p.path.samples.iter().map(|s| s.position));
        lap.chain(plain).min_by(|a, b| flat(*a).total_cmp(&flat(*b))).map(|p| p[1])
    }

    /// The context menu of a placed object (acts on the whole selection).
    pub(super) fn object_menu(&mut self, ui: &mut egui::Ui, id: crate::objects::ObjectId, result: &mut Option<Result<(), String>>) {
        use crate::objects::{ObjectId, object_asset, object_ids};
        let Some((asset, position, yaw, scale, hidden)) = object_asset(&self.doc.layout, id) else { return };
        let ids = if self.objects.contains(&id) { self.objects.clone() } else { vec![id] };
        let many = if ids.len() > 1 { format!(" · {} selected", ids.len()) } else { String::new() };
        ui.strong(format!("{}{many}", asset.label()));
        ui.weak(format!("turned {yaw:.0}° · size ×{scale:.2}"));
        ui.separator();
        if ui.button("Duplicate").on_hover_text("A copy beside it, selected (Ctrl+drag an object also copies it)").clicked() {
            let step = self.doc.layout.width.max(40.0);
            match self.doc.duplicate_objects(&ids, [step, 0.0, 0.0]) {
                Ok(copies) => {
                    self.objects = copies;
                    *result = Some(Ok(()));
                }
                Err(error) => *result = Some(Err(error)),
            }
        }
        ui.menu_button("Turn", |ui| {
            for (label, turn) in [("90° left", -90.0), ("90° right", 90.0), ("Half turn", 180.0), ("15° left", -15.0), ("15° right", 15.0)] {
                if ui.button(label).clicked() {
                    *result = Some(self.doc.edit_objects(&ids, |_, yaw, _| *yaw += turn));
                }
            }
            if ui.button("Back to 0°").clicked() {
                *result = Some(self.doc.edit_objects(&ids, |_, yaw, _| *yaw = 0.0));
            }
        })
        .response
        .on_hover_text("Shift+drag an object turns it freely; [ and ] turn the selection");
        ui.menu_button("Size", |ui| {
            for (label, factor) in [("Half", 0.5), ("Smaller (×0.8)", 0.8), ("Bigger (×1.25)", 1.25), ("Double", 2.0)] {
                if ui.button(label).clicked() {
                    *result = Some(self.doc.edit_objects(&ids, |_, _, scale| *scale = (*scale * factor).clamp(0.01, 1000.0)));
                }
            }
            if ui.button("Original size").clicked() {
                *result = Some(self.doc.edit_objects(&ids, |_, _, scale| *scale = 1.0));
            }
        });
        ui.menu_button("Height", |ui| {
            if let Some(y) = self.road_height_near(position)
                && ui.button(format!("Level with the nearest road ({y:.0})")).clicked()
            {
                *result = Some(self.doc.edit_objects(&ids, |p, _, _| p[1] = y));
            }
            for (label, lift) in [("Up 50", 50.0), ("Down 50", -50.0), ("Up 10", 10.0), ("Down 10", -10.0)] {
                if ui.button(label).clicked() {
                    *result = Some(self.doc.edit_objects(&ids, |p, _, _| p[1] += lift));
                }
            }
        })
        .response
        .on_hover_text("Alt+drag an object raises and lowers it; PgUp / PgDn nudge");
        ui.separator();
        if ui.button("Look at it").on_hover_text("Orbit the camera around this object").clicked() {
            self.camera.target = position;
            self.free_camera = false;
            *result = Some(Ok(()));
        }
        if ui.button("Select every copy of this model").clicked() {
            let same: Vec<ObjectId> = object_ids(&self.doc.layout).into_iter().filter(|&other| object_asset(&self.doc.layout, other).is_some_and(|o| o.0 == asset)).collect();
            self.objects = same;
            *result = Some(Ok(()));
        }
        if matches!(id, ObjectId::Retail(_)) && ui.button(if hidden { "Show in builds" } else { "Hide from builds" }).on_hover_text("A hidden model stays in the track but is left out of the race").clicked() {
            *result = Some(self.doc.set_objects_hidden(&ids, !hidden));
        }
        ui.separator();
        if ui.button(if ids.len() > 1 { "Delete these" } else { "Delete" }).clicked() {
            *result = Some(self.doc.remove_objects(&ids));
            self.objects.clear();
        }
    }

    /// Cut `road` at `span` from a menu.
    pub(super) fn cut_road(&mut self, road: RoadId, span: usize) -> Result<(), String> {
        let made = self.doc.cut(road, span)?;
        self.status = match made {
            Some(new) => format!("split: the far part is now {}", road_name(new)),
            None => format!("the {} now has two ends", road_name(road)),
        };
        Ok(())
    }

    /// Cut `road` at its control point `at`: no road is removed, the two
    /// sides keep the point and their ends touch.
    pub(super) fn cut_at(&mut self, road: RoadId, at: usize) -> Result<(), String> {
        let made = self.doc.split(road, at)?;
        self.status = match made {
            Some(new) => {
                let carried = match new {
                    RoadId::Free(r) => self.doc.layout.roads.get(r).map_or(0, |road| road.items.len()),
                    RoadId::Lap => 0,
                };
                let items = if carried > 0 { format!(", with the {carried} item(s) that lie on it") } else { String::new() };
                format!("split at point {at}: the far part is now {}{items}; the two ends touch", road_name(new))
            }
            None => format!("the {} is cut at point {at}: its two ends touch there", road_name(road)),
        };
        Ok(())
    }

    /// Split `road` at a spot of it, `along` from its first point (on the
    /// closed lap: `lap`, from the start line): a node is put on the curve
    /// there if there is none, and the road is split at it.
    pub(super) fn split_here(&mut self, road: RoadId, along: f32, lap: bool) -> Result<(), String> {
        let (at, made) = if lap { self.doc.split_at_lap_distance(along)? } else { self.doc.split_at_road_distance(road, along)? };
        let node = "a node is there, the road keeps its shape";
        self.status = match made {
            Some(new) => format!("split at point {at} ({node}): the far part is now {}; the two ends touch", road_name(new)),
            None => format!("the {} is split at point {at} ({node}): its two ends touch there", road_name(road)),
        };
        Ok(())
    }

    /// Add a node on `road` after its point `after`, on the road as it is.
    pub(super) fn add_node(&mut self, road: RoadId, after: usize) -> Result<(), String> {
        let (at, moved) = self.doc.insert_on_curve(road, after)?;
        self.status = if moved < 0.5 {
            format!("node {at} added on the {}: the road is unchanged", road_name(road))
        } else {
            format!("node {at} added on the {}: the road moved by at most {moved:.1} units", road_name(road))
        };
        Ok(())
    }

    /// Add a node on branch `k`'s route B after its point `i`, on the road
    /// as it is (halfway to the next point, or to the merge after the last).
    pub(super) fn add_route_node(&mut self, k: usize, i: usize) -> Result<(), String> {
        let branch = self.doc.layout.branches.get(k).ok_or("no such branch")?;
        let here = *branch.points.get(i).ok_or("no such route point")?;
        let next = branch.points.get(i + 1).copied();
        let route = crate::branch_edit::live_routes(&self.preview.routes, &self.doc.layout).find(|route| route.k == k).ok_or("route B is not drawn yet: wait for the preview")?;
        let apart = |s: &gx_track::generate::RoadSample, p: [f32; 3]| ((s.centre[0] - p[0]).powi(2) + (s.centre[1] - p[1]).powi(2) + (s.centre[2] - p[2]).powi(2)).sqrt();
        let nearest = |p: [f32; 3]| (0..route.samples.len()).min_by(|&a, &b| apart(&route.samples[a], p).total_cmp(&apart(&route.samples[b], p)));
        let from = nearest([here.x, here.y, here.z]).ok_or("route B has no road yet")?;
        let to = match next {
            Some(next) => nearest([next.x, next.y, next.z]).unwrap_or(from),
            None => route.samples.len() - 1,
        };
        if to <= from + 1 {
            return Err("these two nodes are too close for another between them".into());
        }
        let at = route.samples[(from + to) / 2].centre;
        let bank = next.map_or(here.bank / 2.0, |next| (here.bank + next.bank) / 2.0);
        let index = self.doc.add_route_point(k, i + 1, gx_track::generate::RoutePoint { x: at[0], y: at[1], z: at[2], bank })?;
        self.doc.select_route_point(k, index);
        self.status = format!("node {} added on branch {k}'s route B, on the road as it was", index + 1);
        Ok(())
    }

    /// "Resolve cleanly": join the selected road end to the nearest other
    /// end ahead of it (else the nearest of all) with a generated road that leaves along this road's heading and
    /// arrives along the other's, climbing evenly. One undo step.
    pub(super) fn connect_end(&mut self) -> Result<(), String> {
        let (road, i) = self.doc.picked().ok_or("Select a road end first")?;
        let end = self.end_of(road, i).ok_or("Select a road end first (a ringed point)")?;
        let ends = self.ends();
        let here = ends.iter().find(|(at, _)| *at == (road, end)).map(|(_, p)| *p).ok_or("no such end")?;
        let flat = |a: V3, b: V3| (a[0] - b[0]).hypot(a[2] - b[2]);
        // Unit headings on the ground: out of this end, and into the other road.
        let heading = |layout: &gx_track::layout::Layout, (road, end): (RoadId, End), outward: bool| -> Option<[f32; 2]> {
            let (points, _) = layout.road(road)?;
            let n = points.len();
            let (tip, inner) = if end == End::Last { (points[n - 1], points[n - 2]) } else { (points[0], points[1]) };
            let d = if outward { [tip.x - inner.x, tip.z - inner.z] } else { [inner.x - tip.x, inner.z - tip.z] };
            let length = d[0].hypot(d[1]);
            (length > 1e-3).then(|| [d[0] / length, d[1] / length])
        };
        let out = heading(&self.doc.layout, (road, end), true).ok_or("this road has no heading at its end")?;
        // The nearest end ahead of this one; failing that, the nearest of all.
        let ahead = |p: V3| (p[0] - here[0]) * out[0] + (p[2] - here[2]) * out[1] > 1.0;
        let others = || ends.iter().filter(|(at, _)| *at != (road, end));
        let nearest = |any: bool| others().filter(|(_, p)| any || ahead(*p)).min_by(|a, b| flat(a.1, here).total_cmp(&flat(b.1, here))).map(|(at, p)| (*at, *p));
        let (target, there) = nearest(false).or_else(|| nearest(true)).ok_or("there is no other road end to connect to")?;
        let into = heading(&self.doc.layout, target, false).ok_or("that road has no heading at its end")?;
        let reach = flat(here, there);
        if reach < 20.0 {
            return Err("the two ends already touch: drag one onto the other to join them".into());
        }
        // A cubic from end to end with both headings (a Hermite curve), three nodes along it.
        let between: Vec<LayoutPoint> = [0.25f32, 0.5, 0.75]
            .into_iter()
            .map(|t| {
                let (t2, t3) = (t * t, t * t * t);
                let (h00, h10, h01, h11) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
                let smooth = 3.0 * t2 - 2.0 * t3;
                LayoutPoint {
                    x: h00 * here[0] + h10 * out[0] * reach + h01 * there[0] + h11 * into[0] * reach,
                    y: here[1] + (there[1] - here[1]) * smooth,
                    z: h00 * here[2] + h10 * out[1] * reach + h01 * there[2] + h11 * into[1] * reach,
                    bank: 0.0,
                }
            })
            .collect();
        // The connector grows from this end and its last node is then joined onto the other end.
        let mut grown = between.clone();
        grown.push(LayoutPoint { x: there[0], y: there[1], z: there[2], bank: 0.0 });
        self.doc.begin_gesture();
        let done = self.doc.extend_road(road, end, grown).and_then(|()| self.doc.join((road, end), target));
        self.doc.end_gesture();
        let kept = done?;
        self.status = format!("connected: {:.0} units of road to the {} (now part of the {})", reach, road_name(target.0), road_name(kept));
        Ok(())
    }

    /// The context menu of a spot on a plain road.
    pub(super) fn plain_road_menu(&mut self, ui: &mut egui::Ui, road: RoadId, span: usize, along: f32, result: &mut Option<Result<(), String>>) {
        super::timeline_ui::menu_title(ui, format!("{} · between points {span} and {}", capital(&road_name(road)), span + 1));
        if ui.button("Split here").on_hover_text("Split the road at this spot: a node is added on the curve here (the road keeps its shape), nothing is removed and the two ends touch").clicked() {
            *result = Some(self.split_here(road, along, false));
        }
        if ui.button(format!("Split at point {}", span + 1)).on_hover_text("Split the road at that control point: nothing is removed, the two parts keep the point and their ends touch").clicked() {
            *result = Some(self.cut_at(road, span + 1));
        }
        if ui.button("Remove this span (leaves a gap)").on_hover_text("Remove the road between these two points; the far part becomes its own road").clicked() {
            *result = Some(self.cut_road(road, span));
        }
        self.road_actions(ui, road, result);
        self.look_menu(ui, road, along, result);
    }

    /// Menu entries for a whole road.
    fn road_actions(&mut self, ui: &mut egui::Ui, road: RoadId, result: &mut Option<Result<(), String>>) {
        let closed = self.doc.layout.road(road).is_some_and(|(_, closed)| closed);
        if !closed && ui.button("Close road").on_hover_text("Join this road's two ends with a new stretch").clicked() {
            *result = Some(self.doc.close_road(road));
        }
        if let RoadId::Free(r) = road {
            let plan = self.splice_of(r);
            let hint = "Make this road part of the lap where it lies: the lap leaves its road at the spot nearest one end of this road and comes back at the spot nearest the other, with a smooth curve at each end; the lap between the two spots is replaced (select the road whole to see it, in red)";
            if ui.add_enabled(plan.is_ok(), egui::Button::new("Insert into the lap road")).on_hover_text(hint).on_disabled_hover_text(plan.clone().err().unwrap_or_default()).clicked() {
                *result = Some(self.splice_road(r));
            }
            if ui.button("Select whole road").on_hover_text("Every point at once: drag the road, an arrow or the ring to move and turn it").clicked() {
                self.select_whole_road(r);
                *result = Some(Ok(()));
            }
            let hidden = self.doc.layout.roads.get(r).is_some_and(|road| road.hidden);
            if ui.button(if hidden { "Show road" } else { "Hide road" }).on_hover_text("A hidden road stays in the track but is left out of builds").clicked() {
                *result = Some(self.doc.set_road_hidden(r, !hidden));
            }
            ui.separator();
            if ui.button("Delete road").clicked() {
                *result = Some(self.doc.remove_road(r));
            }
        }
    }

    /// The context menu of a free road's point.
    pub(super) fn road_point_menu(&mut self, ui: &mut egui::Ui, r: usize, i: usize, result: &mut Option<Result<(), String>>) {
        let Some(point) = self.doc.layout.roads.get(r).and_then(|road| road.points.get(i)).copied() else { return };
        let end = self.end_of(RoadId::Free(r), i);
        super::timeline_ui::menu_title(ui, format!("Road {} · point {i}{}", r + 1, if end.is_some() { " · end" } else { "" }));
        ui.menu_button(format!("Bank ({:.0}°)", point.bank), |ui| {
            for bank in [-180.0, -90.0, -45.0, -30.0, -15.0, 0.0, 15.0, 30.0, 45.0, 90.0, 180.0] {
                if ui.selectable_label(point.bank == bank, if bank == 0.0 { "level".to_string() } else { format!("{bank:+.0}°") }).clicked() {
                    *result = Some(self.doc.set_road_bank(RoadId::Free(r), i, bank));
                }
            }
        });
        if end != Some(End::Last) && ui.button("Add node after").on_hover_text("A new node halfway to the next one, on the road as it is: the road keeps its shape").clicked() {
            *result = Some(self.add_node(RoadId::Free(r), i));
        }
        if end.is_some() && ui.button("Connect to the nearest end").on_hover_text("A generated road from this end to the nearest other end, leaving and arriving along the roads' headings").clicked() {
            self.doc.select_road_point(r, i);
            *result = Some(self.connect_end());
        }
        if end.is_none() && ui.button("Split here").on_hover_text("Split the road at this point: nothing is removed, both parts keep the point and their ends touch").clicked() {
            *result = Some(self.cut_at(RoadId::Free(r), i));
        }
        if ui.button("Delete point").clicked() {
            *result = Some(self.doc.delete_road_point(r, i));
        }
        ui.separator();
        self.road_actions(ui, RoadId::Free(r), result);
    }

    /// The index of `end`'s point in `road`.
    fn end_index(&self, (road, end): (RoadId, End)) -> usize {
        match end {
            End::First => 0,
            End::Last => self.doc.layout.road(road).map_or(0, |(points, _)| points.len().saturating_sub(1)),
        }
    }

    /// Select road end `at` and look at it.
    pub(super) fn go_to_end(&mut self, at: (RoadId, End)) {
        let i = self.end_index(at);
        self.whole_road = None;
        self.doc.select_effect(None);
        self.doc.pick(at.0, i);
        if let Some((_, p)) = self.ends().into_iter().find(|(end, _)| *end == at) {
            self.camera.target = p;
            self.free_camera = false;
        }
        self.status = format!("{} · {} end", capital(&road_name(at.0)), if at.1 == End::First { "first" } else { "last" });
    }

    /// Go to the road end after (or before) the selected one, round and round.
    pub(super) fn step_end(&mut self, forward: bool) -> Result<(), String> {
        let ends: Vec<(RoadId, End)> = self.ends().into_iter().map(|(end, _)| end).collect();
        if ends.is_empty() {
            return Err("No road has ends: split the lap road, or draw a road".into());
        }
        let here = self.doc.picked().and_then(|(road, i)| Some((road, self.end_of(road, i)?))).and_then(|at| ends.iter().position(|end| *end == at));
        let n = ends.len();
        let next = match (here, forward) {
            (Some(k), true) => (k + 1) % n,
            (Some(k), false) => (k + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        self.go_to_end(ends[next]);
        Ok(())
    }

    /// Each road end with the end nearest to it: how far and how much
    /// higher or lower, which is the gap a race would have there.
    pub(super) fn end_gaps(&self) -> Vec<EndGap> {
        let ends = self.ends();
        ends.iter()
            .filter_map(|&(at, p)| {
                let (to, q) = ends.iter().copied().filter(|(other, _)| *other != at).min_by(|a, b| distance(a.1, p).total_cmp(&distance(b.1, p)))?;
                Some(EndGap { at, to, away: (q[0] - p[0]).hypot(q[2] - p[2]), rise: q[1] - p[1] })
            })
            .collect()
    }

    /// Open mode's list of road ends: where each would lead, with Go and Connect.
    pub(super) fn ends_panel(&mut self, ui: &mut egui::Ui) {
        let gaps = self.end_gaps();
        if gaps.is_empty() {
            ui.weak("Every road is a closed loop. Split the lap road (select a point: C) or draw a road (N) to have ends.");
            return;
        }
        let picked = self.doc.picked().and_then(|(road, i)| Some((road, self.end_of(road, i)?)));
        let mut go: Option<(RoadId, End)> = None;
        let mut connect: Option<(RoadId, End)> = None;
        let name = |(road, end): (RoadId, End)| format!("{} {}", capital(&road_name(road)), if end == End::First { "first" } else { "last" });
        for gap in &gaps {
            ui.horizontal(|ui| {
                if ui.selectable_label(picked == Some(gap.at), name(gap.at)).on_hover_text("Select this end and look at it").clicked() {
                    go = Some(gap.at);
                }
                let level = match gap.rise {
                    rise if rise > 1.0 => format!(" · {rise:.0} higher"),
                    rise if rise < -1.0 => format!(" · {:.0} lower", -rise),
                    _ => String::new(),
                };
                let (text, colour) = match gap.away {
                    away if away <= 1.0 => ("touches".to_string(), ui.visuals().weak_text_color()),
                    away if away <= RACED_GAP && gap.rise <= 0.0 => (format!("{away:.0} away{level}"), egui::Color32::from_rgb(120, 220, 140)),
                    away => (format!("{away:.0} away{level}"), egui::Color32::from_rgb(240, 190, 60)),
                };
                ui.colored_label(colour, format!("→ {} · {text}", name(gap.to).to_lowercase())).on_hover_text(format!(
                    "The nearest other end. Raced so far: a {RACED_GAP:.0}-unit gap to a road 55 lower, with a jump plate (green = within that). Touching ends are one road in a race."
                ));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if gap.away > 1.0 && ui.small_button("connect").on_hover_text("A generated road from this end to the nearest end ahead").clicked() {
                        connect = Some(gap.at);
                    }
                });
            });
        }
        if let Some(at) = go {
            self.go_to_end(at);
        }
        if let Some(at) = connect {
            self.go_to_end(at);
            let result = self.connect_end();
            self.edited(result);
        }
        ui.weak(". and , go from end to end · K connects · C cuts at the selected point · O closes the lap");
    }

    /// The side panel's Roads group: every road, its length and ends.
    pub(super) fn roads_panel(&mut self, ui: &mut egui::Ui) {
        let layout = self.doc.layout.clone();
        let length = |road: RoadId| {
            let (points, closed) = layout.road(road)?;
            gx_track::layout::point_distances(points, closed, layout.spline).map(|(_, length)| length)
        };
        let mut action: Option<Result<(), String>> = None;
        for road in layout.road_ids() {
            let Some((points, closed)) = layout.road(road) else { continue };
            let hidden = matches!(road, RoadId::Free(r) if layout.roads[r].hidden);
            ui.horizontal(|ui| {
                let picked = self.doc.picked().is_some_and(|(r, _)| r == road);
                let name = match road {
                    RoadId::Lap => "Lap road".to_string(),
                    RoadId::Free(i) => format!("Road {}", i + 1),
                };
                let shape = if closed { "loop" } else { "2 ends" };
                let text = format!("{name} · {:.0} · {shape}{}", length(road).unwrap_or(0.0), if hidden { " · hidden" } else { "" });
                if ui.selectable_label(picked, text).on_hover_text("Select its first point and look at it").clicked() {
                    self.doc.pick(road, 0);
                    if let Some(p) = points.first() {
                        self.camera.target = [p.x, p.y, p.z];
                        self.free_camera = false;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let RoadId::Free(r) = road {
                        if ui.small_button("🗑").on_hover_text("Delete this road").clicked() {
                            action = Some(self.doc.remove_road(r));
                        }
                        if ui.small_button(if hidden { "show" } else { "hide" }).on_hover_text("A hidden road is left out of builds").clicked() {
                            action = Some(self.doc.set_road_hidden(r, !hidden));
                        }
                    }
                    if !closed && points.len() >= 3 && ui.small_button("close").on_hover_text("Join its two ends with a new stretch").clicked() {
                        action = Some(self.doc.close_road(road));
                    }
                });
            });
        }
        if let Some(result) = action {
            self.edited(result);
        }
        ui.horizontal(|ui| {
            if ui.button("Draw road").on_hover_text("Click points on the ground for a new road (N over the 3D view)").clicked() {
                self.start_road_drawing();
            }
            ui.weak("Right-click a road: Split here");
        });
        if ui.button("Import road from a course…").on_hover_text("Take a stretch of a retail course's lap, with its exact path, as a road: it continues the selected road end, or starts a new road").clicked() {
            self.open_import();
        }
        let mut jumps = layout.jump_at_ends;
        if ui
            .checkbox(&mut jumps, "Jump plates at road ends")
            .on_hover_text("When the track is raced with gaps, put a jump plate across the road just before each gap, so machines can cross it. A 250-unit gap to a road 55 lower was crossed this way; without a plate machines fall.")
            .changed()
        {
            let result = self.doc.set_jump_at_ends(jumps);
            self.edited(result);
        }
        if layout.open {
            ui.colored_label(
                egui::Color32::from_rgb(230, 180, 60),
                "The lap road is open. Build & Test races it with a gap wherever a road ends. Its pads, tubes, rails and profiles are kept and raced; they are drawn again here when the lap is closed.",
            );
        }
    }

    /// The Points group while a free road's point is selected.
    pub(super) fn road_point_panel(&mut self, ui: &mut egui::Ui, r: usize, i: usize) {
        let Some(p) = self.doc.layout.roads.get(r).and_then(|road| road.points.get(i)).copied() else { return };
        let road = RoadId::Free(r);
        let (mut x, mut y, mut z, mut bank) = (p.x, p.y, p.z, p.bank);
        let mut changed = false;
        fields(ui, "road_point_fields", |ui| {
            ui.label("Position");
            ui.horizontal(|ui| {
                changed |= crate::fields::resettable(ui, &mut x, |v| egui::DragValue::new(v).prefix("x ")).changed();
                changed |= crate::fields::resettable(ui, &mut z, |v| egui::DragValue::new(v).prefix("z ")).changed();
            });
            ui.end_row();
            ui.label("Height");
            changed |= crate::fields::resettable(ui, &mut y, |v| egui::DragValue::new(v).prefix("y ")).changed();
            ui.end_row();
            ui.label("Bank");
            let max = gx_track::layout::MAX_BANK;
            if crate::fields::resettable(ui, &mut bank, |v| egui::DragValue::new(v).suffix("°").range(-max..=max)).changed() {
                let result = self.doc.set_road_bank(road, i, bank);
                self.edited(result);
            }
            ui.end_row();
            ui.label("Road width").on_hover_text("This road's width; 0 = the track's width");
            let mut width = self.doc.layout.roads[r].width.unwrap_or(0.0);
            if crate::fields::resettable(ui, &mut width, |v| egui::DragValue::new(v).range(0.0..=1000.0)).changed() {
                let result = self.doc.set_road_width(r, (width > 0.0).then_some(width));
                self.edited(result);
            }
            ui.end_row();
        });
        if changed {
            let result = self.doc.set_road_point(road, i, [x, y, z]);
            self.edited(result);
        }
        if ui.button("Delete point").clicked() {
            let result = self.doc.delete_road_point(r, i);
            self.edited(result);
        }
    }

    /// The timeline while the lap road is open: its ruler from the first
    /// end to the last around the start line, with every lap item where it
    /// lies (red when off the road). Items are edited again once it is closed.
    pub(super) fn open_lap_strip(&mut self, ui: &mut egui::Ui) {
        let layout = &self.doc.layout;
        let Some((before, after)) = layout.lap_extent() else {
            ui.weak("The lap road's points do not make a road yet.");
            return;
        };
        let spans = layout.lap_item_spans();
        let off = layout.items_off_road();
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong("Lap road open");
            close = ui.add_enabled(layout.points.len() >= 3, egui::Button::new("Close road")).on_hover_text("Join the two ends with a new stretch").clicked();
            ui.label(format!("{:.0} before the start line · {:.0} after", before.abs(), after));
            if off > 0 {
                ui.colored_label(egui::Color32::from_rgb(255, 90, 90), format!("{off} off the road")).on_hover_text("Items beyond the road's ends (red): they are kept, and count again once road is back under them");
            }
            ui.weak(format!("{} item(s) kept", spans.len())).on_hover_text("Pads, tubes, rails, profiles and branches are edited again when the lap is closed");
        });
        let width = ui.clip_rect().width().min(ui.available_width());
        let (response, painter) = ui.allocate_painter(egui::vec2(width, 56.0), egui::Sense::hover());
        let rect = response.rect.shrink2(egui::vec2(12.0, 6.0));
        // Wide enough for the items left beyond the ends.
        let lo = spans.iter().flat_map(|&(a, b)| [a, b]).fold(before, f32::min);
        let hi = spans.iter().flat_map(|&(a, b)| [a, b]).fold(after, f32::max);
        let x = |d: f32| rect.left() + rect.width() * (d - lo) / (hi - lo).max(1.0);
        let road = egui::Rect::from_x_y_ranges(x(before)..=x(after), rect.top() + 14.0..=rect.bottom());
        painter.rect_filled(road, 3.0, egui::Color32::from_gray(52));
        let font = egui::FontId::monospace(10.0);
        let orange = egui::Color32::from_rgb(255, 150, 60);
        for (d, label) in [(before, format!("−{:.0}", before.abs())), (after, format!("+{after:.0}"))] {
            painter.line_segment([egui::pos2(x(d), rect.top()), egui::pos2(x(d), rect.bottom())], egui::Stroke::new(2.0_f32, orange));
            let align = if d == before { egui::Align2::LEFT_TOP } else { egui::Align2::RIGHT_TOP };
            painter.text(egui::pos2(x(d), rect.top()) + egui::vec2(if d == before { 4.0 } else { -4.0 }, 0.0), align, format!("end {label}"), font.clone(), orange);
        }
        let green = egui::Color32::from_rgb(90, 230, 120);
        painter.line_segment([egui::pos2(x(0.0), rect.top()), egui::pos2(x(0.0), rect.bottom())], egui::Stroke::new(2.0_f32, green));
        painter.text(egui::pos2(x(0.0) + 4.0, rect.top() + 12.0), egui::Align2::LEFT_TOP, "start line", font, green);
        let on = |d: f32| (before - 1e-3..=after + 1e-3).contains(&d);
        for (from, to) in spans {
            let color = if on(from) && on(to) && from <= to { egui::Color32::from_gray(200) } else { egui::Color32::from_rgb(255, 80, 80) };
            let (a, b) = (x(from.min(to)), x(from.max(to)));
            let bar = egui::Rect::from_x_y_ranges(a - 1.5..=b.max(a) + 1.5, road.center().y - 5.0..=road.center().y + 5.0);
            painter.rect_filled(bar, 2.0, color);
        }
        if close {
            let result = self.doc.close_road(RoadId::Lap);
            self.edited(result);
        }
    }

    /// The Roads group, shown open while the track is not one closed lap.
    pub(super) fn roads_group(&mut self, ui: &mut egui::Ui) {
        let (roads, open) = (self.doc.layout.roads.len(), self.doc.layout.open);
        let title = match (roads, open) {
            (0, false) => "Roads · 1".to_string(),
            (n, false) => format!("Roads · {}", n + 1),
            (n, true) => format!("Roads · {} · lap open", n + 1),
        };
        group(ui, &title, true, |ui| self.roads_panel(ui));
    }

    /// Free roads' control polylines and points, road ends, the join that
    /// releasing would make, and the road being drawn.
    pub(super) fn paint_roads(&self, painter: &egui::Painter, rect: egui::Rect, size: [f32; 2], hover: Option<(usize, usize)>, pointer: Option<[f32; 2]>) {
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let highlight = egui::Color32::from_rgb(255, 210, 60);
        let picked = self.doc.road_point();
        for (r, i, p) in self.road_points() {
            let Some((px, _)) = self.camera.project(p, size) else { continue };
            let selected = picked == Some((r, i)) || self.whole_road == Some(r);
            let hidden = self.doc.layout.roads[r].hidden;
            let color = if hidden { egui::Color32::from_gray(140) } else { egui::Color32::from_rgb(150, 200, 255) };
            painter.circle_filled(at(px), if selected { 7.0 } else { 4.5 }, color);
            if selected {
                painter.circle_stroke(at(px), 10.0, egui::Stroke::new(2.0_f32, highlight));
            } else if hover == Some((r, i)) {
                painter.circle_stroke(at(px), 8.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE));
            }
        }
        // Ends: a ring; the two that would join are lit, and so is the end
        // a road model being dragged in would snap onto.
        let dragging_road = matches!(&self.asset_drag, Some(drag) if matches!(&drag.item, crate::assets_tab::Dragged::Model(crate::objects::Asset::Retail { model, .. }) if crate::categories::CATEGORIES[0].matches(model)));
        let snap_end = if dragging_road { pointer.and_then(|at| self.end_near(at, size, 70.0, None)) } else { None };
        for (end, p) in self.ends() {
            let Some((px, _)) = self.camera.project(p, size) else { continue };
            let joining = self.join.is_some_and(|(a, b)| a == end || b == end) || snap_end == Some(end);
            let (radius, stroke) = if joining { (15.0, egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(120, 255, 160))) } else { (12.0, egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 150, 60))) };
            painter.circle_stroke(at(px), radius, stroke);
        }
        let Some(draw) = &self.road_draw else { return };
        let accent = egui::Color32::from_rgb(120, 220, 255);
        let mut line: Vec<egui::Pos2> = Vec::new();
        if let Some(from) = draw.from
            && let Some((_, p)) = self.ends().into_iter().find(|(end, _)| *end == from)
            && let Some((px, _)) = self.camera.project(p, size)
        {
            line.push(at(px));
        }
        for p in &draw.points {
            if let Some((px, _)) = self.camera.project([p.x, p.y, p.z], size) {
                painter.circle_filled(at(px), 5.0, accent);
                line.push(at(px));
            }
        }
        if let Some(mouse) = pointer {
            line.push(at(mouse));
        }
        painter.add(egui::Shape::line(line, egui::Stroke::new(1.5_f32, accent)));
        let weak = egui::Color32::from_gray(170);
        let lines = [
            ("Drawing a road".to_string(), egui::FontId::proportional(14.0), accent),
            (ROAD_DRAW_KEYS.to_string(), egui::FontId::proportional(11.0), weak),
        ];
        let galleys: Vec<_> = lines.into_iter().map(|(text, font, color)| painter.layout_no_wrap(text, font, color)).collect();
        let width = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max);
        let height: f32 = galleys.iter().map(|g| g.size().y + 2.0).sum();
        let top_left = rect.center_top() + egui::vec2(-width / 2.0, 40.0);
        painter.rect_filled(egui::Rect::from_min_size(top_left, egui::vec2(width, height)).expand(8.0), 4.0, egui::Color32::from_rgba_unmultiplied(20, 22, 28, 230));
        let mut y = top_left.y;
        for galley in galleys {
            let h = galley.size().y + 2.0;
            painter.galley(egui::pos2(top_left.x, y), galley, weak);
            y += h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32, z: f32) -> LayoutPoint {
        LayoutPoint { x, y, z, bank: 5.0 }
    }

    #[test]
    fn a_whole_road_turns_about_its_pivot_and_moves() {
        let road = [p(100.0, 10.0, 0.0), p(200.0, 20.0, 0.0)];
        // A quarter turn from +x toward +z about (100, 0), then 5 up and 7 along z.
        let turned = moved(&road, [100.0, 0.0, 0.0], 90.0, [0.0, 5.0, 7.0]);
        assert!((turned[0].x - 100.0).abs() < 1e-3 && (turned[0].z - 7.0).abs() < 1e-3, "{turned:?}");
        assert!((turned[1].x - 100.0).abs() < 1e-3 && (turned[1].z - 107.0).abs() < 1e-3 && turned[1].y == 25.0 && turned[1].bank == 5.0, "{turned:?}");
        assert_eq!(road_pivot(&road), Some([150.0, 15.0, 0.0]));
        assert_eq!(road_pivot(&[]), None);
    }

    #[test]
    fn a_new_road_lands_just_outside_the_track_on_the_side_looked_at() {
        let mut layout: gx_track::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        layout.roads.clear();
        // A square track, 1000 across, at height 600.
        layout.points = vec![p(0.0, 600.0, 0.0), p(1000.0, 600.0, 0.0), p(1000.0, 600.0, 1000.0), p(0.0, 600.0, 1000.0)];
        // A stretch from far away (a retail course's own coordinates), 400 long.
        let mut road = vec![p(9000.0, 50.0, 9000.0), p(9200.0, 60.0, 9000.0), p(9400.0, 70.0, 9000.0)];
        // Looking at the corner (1000, 0): outward is (+x, -z).
        place_beside(&layout, &mut road, [1010.0, 600.0, -10.0], 80.0);
        let out = [std::f32::consts::FRAC_1_SQRT_2, -std::f32::consts::FRAC_1_SQRT_2];
        let outward = |q: &LayoutPoint| (q.x - 500.0) * out[0] + (q.z - 500.0) * out[1];
        let corner = 500.0 * std::f32::consts::SQRT_2;
        // Every point is past the corner by the gap: nothing overlaps, nothing is far.
        assert!(road.iter().all(|q| (outward(q) - (corner + 80.0)).abs() < 0.5), "it lies along the side, {corner} + 80 out: {road:?}");
        let middle = road_pivot(&road).unwrap();
        assert!((middle[0] - 1000.0 - 80.0 * out[0]).abs() < 0.5 && (middle[2] - 80.0 * out[1]).abs() < 0.5, "centred on the corner: {middle:?}");
        assert!((middle[1] - 600.0).abs() < 1e-3 && (road[2].y - road[0].y - 20.0).abs() < 1e-3, "level with the track, its own slope kept");
        assert!(((road[2].x - road[0].x).hypot(road[2].z - road[0].z) - 400.0).abs() < 0.5, "same shape");
        // No track at all: centred where the camera looks.
        let mut alone = vec![p(9000.0, 50.0, 9000.0), p(9400.0, 50.0, 9000.0)];
        place_beside(&gx_track::layout::Layout { points: Vec::new(), ..layout }, &mut alone, [10.0, 20.0, 30.0], 80.0);
        assert_eq!(road_pivot(&alone), Some([10.0, 20.0, 30.0]));
    }
}
