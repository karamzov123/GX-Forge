//! The Track tab's 3D view, step by step: hover and hints, the wheel and
//! keys, drags (start, while dragging, release), clicks and menus, and
//! drawing. `TrackTab::view` runs them in order over a [`ViewFrame`].

use super::*;

/// What every step of the 3D view works from this frame.
pub(super) struct ViewFrame {
    rect: egui::Rect,
    size: [f32; 2],
    /// The lap's control points.
    points: Vec<V3>,
    /// The selected control point.
    picked: Option<PointRef>,
    lap_open: bool,
    /// The start line's point.
    start: usize,
    /// A road selected whole, and its middle.
    whole: Option<(usize, V3)>,
    /// A group of points' middle.
    group_pivot: Option<V3>,
    gizmo: Option<Gizmo>,
}

/// Flat heading at point `i` of a road (its neighbours; ends do not wrap).
pub(super) fn forward_on(road: &[LayoutPoint], closed: bool, i: usize) -> V3 {
    let n = road.len();
    if n < 2 || i >= n {
        return [0.0, 0.0, -1.0];
    }
    let (before, after) = if closed { ((i + n - 1) % n, (i + 1) % n) } else { (i.saturating_sub(1), (i + 1).min(n - 1)) };
    let d = [road[after].x - road[before].x, 0.0, road[after].z - road[before].z];
    let len = d[0].hypot(d[2]);
    if len < 1e-6 { [0.0, 0.0, -1.0] } else { [d[0] / len, 0.0, d[2] / len] }
}

impl TrackTab {
    /// Where the gizmo of control point `point` sits and which way its bank
    /// ring faces (`points`: the lap's control points this frame).
    pub(super) fn gizmo_at(&self, points: &[V3], point: PointRef) -> Option<(V3, V3)> {
        let layout = &self.doc.layout;
        match point {
            PointRef::Main(i) if layout.open => Some((*points.get(i)?, forward_on(&layout.points, false, i))),
            PointRef::Main(i) => Some((*points.get(i)?, point_forward(points, i))),
            PointRef::Road(r, i) => {
                let road = layout.roads.get(r)?;
                let p = road.points.get(i)?;
                Some(([p.x, p.y, p.z], forward_on(&road.points, road.closed, i)))
            }
            PointRef::Route(k, i) => {
                let route = &layout.branches.get(k)?.points;
                let p = route.get(i)?;
                Some(([p.x, p.y, p.z], route_forward(route, i, [0.0, 0.0, -1.0])))
            }
        }
    }

    /// The road selected whole (`whole`), when the pointer is on its body.
    pub(super) fn on_whole_road(&self, whole: Option<(usize, V3)>, mouse: [f32; 2], size: [f32; 2]) -> Option<(usize, V3)> {
        whole.filter(|&(r, _)| self.plain_spot(mouse, size).is_some_and(|spot| spot.road == RoadId::Free(r)))
    }

    /// The 3D view: the frame's shared state, then hover, input, drags,
    /// clicks and drawing, each in its own step below.
    pub(super) fn view(&mut self, ui: &mut egui::Ui) {
        let (response, painter) = ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let rect = response.rect;
        self.view_rect = Some(rect);
        let size = [rect.width(), rect.height()];
        // The camera swinging round to face a shifted work plane (a drag takes over).
        if response.drag_started() {
            self.view3d.swing = None;
        }
        if self.step_swing() {
            ui.ctx().request_repaint();
        }
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(18, 20, 26));
        if self.studio_open {
            self.hover = None;
            let f = ViewFrame { rect, size, points: Vec::new(), picked: None, lap_open: true, start: 0, whole: None, group_pivot: None, gizmo: None };
            self.view_wheel_and_keys(ui, &response);
            self.studio_view_input(ui, &response, rect, size);
            self.view_dragging(ui, &response, &f);
            self.view_release(&response, &f);
            self.view_paint(ui, &response, &f, &painter);
            return;
        }
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        let points = self.points();
        let picked = self.doc.point();
        if picked.is_some() {
            self.view3d.last_picked = picked;
        }
        let lap_open = self.doc.layout.open;
        let start = self.doc.layout.start;
        // A road selected whole: arrows at its middle and a flat ring that turns it.
        let whole = self.whole_road.and_then(|r| Some((r, roads_ui::road_pivot(&self.doc.layout.roads.get(r)?.points)?)));
        // A group of points: arrows and a flat ring at its middle.
        let group_pivot = self.group_pivot();
        let gizmo = match (group_pivot, whole) {
            (Some(pivot), _) => Gizmo::new(&self.camera, pivot, [0.0, 1.0, 0.0], size).map(|gizmo| Gizmo { ring: 1.3, ..gizmo }),
            (None, whole) => match whole {
                // The flat ring would cross the x and z arrows: it goes round them instead.
                Some((_, pivot)) => Gizmo::new(&self.camera, pivot, [0.0, 1.0, 0.0], size).map(|gizmo| Gizmo { ring: 1.3, ..gizmo }),
                None => {
                    if let Some(p) = picked {
                        self.gizmo_at(&points, p).and_then(|(origin, forward)| Gizmo::new(&self.camera, origin, forward, size))
                    } else if !self.objects.is_empty() {
                        let positions: Vec<V3> = self
                            .objects
                            .iter()
                            .filter_map(|&id| object_asset(&self.doc.layout, id).map(|o| o.1))
                            .collect();
                        crate::object_xform::shared_pivot(&positions).and_then(|pivot| {
                            let axes = if self.object_space == crate::object_xform::TransformSpace::RoadRelative {
                                self.samples()
                                    .and_then(|t| crate::object_xform::world_to_road(pivot, 0.0, &t.1))
                                    .map(|rc| rc.basis)
                                    .unwrap_or([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])
                            } else {
                                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
                            };
                            Gizmo::with_axes(&self.camera, pivot, axes[1], axes, size).map(Gizmo::with_object_handles)
                        })
                    } else {
                        None
                    }
                }
            },
        };

        // Hover is tracked only between drags; a drag keeps its own target.
        if self.drag.is_none() {
            self.hover = match response.hover_pos() {
                Some(pos) => self.hover_at(gizmo.as_ref(), &points, local(pos), size),
                None => None,
            };
        }
        // Drawing a branch or a road: nothing is hovered or picked, clicks place.
        if self.draw.is_some() || self.road_draw.is_some() {
            self.hover = None;
        }

        let f = ViewFrame { rect, size, points, picked, lap_open, start, whole, group_pivot, gizmo };
        let on_box = self.view_hints(ui, &response, &f);
        self.view_wheel_and_keys(ui, &response);
        self.view_drag_start(ui, &response, &f);
        self.view_dragging(ui, &response, &f);
        self.view_release(&response, &f);
        self.view_clicks(ui, &response, &f, on_box);
        self.view_paint(ui, &response, &f, &painter);
    }

    /// The pointer's cursor and hover hint (and the saved camera view box under it, returned).
    pub(super) fn view_hints(&mut self, ui: &mut egui::Ui, response: &egui::Response, f: &ViewFrame) -> Option<usize> {
        let ViewFrame { rect, size, whole, .. } = *f;
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        let on_whole = |tab: &Self, mouse: [f32; 2]| tab.on_whole_road(whole, mouse, size);
        // A saved camera view's box under the pointer.
        let on_box = response.hover_pos().and_then(|pos| self.bookmark_at(pos));
        // Pads are draggable: say so where they are.
        if on_box.is_some() {
            self.hover = None;
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            response.clone().on_hover_text_at_pointer("click: go to this camera view · right-click: replace or delete it");
        } else if matches!(self.drag, Some(Drag::Dash { .. } | Drag::Recover { .. } | Drag::Surface { .. } | Drag::OnPlane { .. } | Drag::Lift { .. } | Drag::WholeRoad { .. } | Drag::Group { .. })) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if matches!(self.hover, Some(Hover::Point(_))) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            let hint = if self.view3d.plane == crate::work_plane::Plane::Floor {
                "drag to move (Alt: height) · selected: arrows nudge, PgUp/PgDn height, [ ] bank"
            } else {
                "drag to move on the wall (Alt: in and out) · selected: arrows nudge on it, PgUp/PgDn in and out, [ ] bank"
            };
            response.clone().on_hover_text_at_pointer(hint);
        } else if let Some(Hover::ItemEnd(id, _)) = self.hover {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            let mut words = String::new();
            self.where_items_are(|tab| words = tab.item_words(id));
            response.clone().on_hover_text_at_pointer(format!("{words}\ndrag along the road to move this end"));
        } else if matches!(self.hover, Some(Hover::Effect(_))) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            response.clone().on_hover_text_at_pointer("drag to move · Delete removes");
        } else if self.hover.is_none() && response.hover_pos().is_some_and(|pos| on_whole(self, local(pos)).is_some()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            response.clone().on_hover_text_at_pointer("drag to move the whole road · arrows: one direction · ring: turn (Shift: 15° steps)");
        } else if let Some(Hover::Object(id)) = self.hover {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let name = object_asset(&self.doc.layout, id).map(|o| o.0.label()).unwrap_or_default();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            response.clone().on_hover_text_at_pointer(format!("{name} · drag to move · Alt+drag: height · Shift+drag: turn · Ctrl+drag: copy · right-click: more"));
        }

        on_box
    }
    /// The wheel (zoom, or the free camera's speed) and the keys over the view.
    pub(super) fn view_wheel_and_keys(&mut self, ui: &mut egui::Ui, response: &egui::Response) {
        // Input: the wheel zooms; two fingers on a trackpad orbit, slide
        // (Shift) or zoom (Ctrl); right-drag orbits; middle-drag pans; primary
        // drag on a handle or an effect edits, elsewhere orbits; click
        // selects a point or an effect.
        let rmb_down = ui.input(|i| i.pointer.secondary_down());
        if response.hovered() {
            let (fingers, scroll) = view3d::scrolling(ui.ctx(), &mut self.view3d.trackpad);
            let mut faster = 1.0;
            if scroll != 0.0 {
                if self.free_camera || rmb_down {
                    faster = (scroll * 0.002).exp();
                } else {
                    self.camera.zoom((-scroll * 0.002).exp());
                }
            }
            for finger in fingers {
                if let view3d::Finger::Zoom(nearer) = finger
                    && self.view3d.flying
                {
                    faster *= nearer;
                    continue;
                }
                finger.apply(&mut self.camera, self.free_camera, [response.rect.width(), response.rect.height()]);
                self.view3d.swing = None;
                view3d::camera_moved(ui.ctx());
            }
            if faster != 1.0 {
                self.view3d.fly_speed = (self.view3d.fly_speed * faster).clamp(0.1, 20.0);
                self.view3d.fly_speed_shown = Some(std::time::Instant::now());
            }
        }
        // A drawing's own keys work wherever the pointer is (a menu that is
        // open takes them first).
        if !rmb_down && !self.view3d.flying && !egui::Popup::is_any_open(ui.ctx()) {
            self.draw_keys(ui.ctx());
            self.road_draw_keys(ui.ctx(), response.hovered());
        }
        if response.hovered() {
            if !rmb_down {
                if !self.view3d.flying {
                    self.sim_keys(ui.ctx());
                    self.draw_branch_key(ui.ctx());
                }
                self.view_keys(ui.ctx());
            }
            if self.view3d.play.is_none() {
                self.camera_keys(ui.ctx());
            }
        }
    }
    /// A press starts a drag: of what is under the pointer, else the camera.
    pub(super) fn view_drag_start(&mut self, ui: &mut egui::Ui, response: &egui::Response, f: &ViewFrame) {
        let ViewFrame { rect, size, ref points, picked, whole, group_pivot, ref gizmo, .. } = *f;
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        let gizmo_at = |tab: &Self, point: PointRef| tab.gizmo_at(points, point);
        let on_whole = |tab: &Self, mouse: [f32; 2]| tab.on_whole_road(whole, mouse, size);
        if response.drag_started()
            && let Some(pos) = response.interact_pointer_pos()
        {
            // Hit-test where the button went down: the drag starts only
            // after the pointer moved past egui's threshold (6 px), off
            // anything smaller than that, such as a far dash plate.
            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
            let mouse = local(press);
            if self.draw.is_none() && self.road_draw.is_none() {
                self.hover = self.hover_at(gizmo.as_ref(), points, mouse, size);
            }
            let (secondary, middle, shift_held) = ui.input(|i| {
                (
                    i.pointer.button_down(egui::PointerButton::Secondary),
                    i.pointer.button_down(egui::PointerButton::Middle),
                    i.modifiers.shift,
                )
            });
            self.drag = if secondary {
                Some(Drag::Orbit)
            } else if middle {
                Some(if shift_held { Drag::Orbit } else { Drag::Pan })
            } else if self.view3d.sim.as_ref().is_some_and(|s| s.edit_ai_line) {
                let samples = self.samples();
                let road_samples = samples.as_deref().map_or(&[][..], |t| &t.1);
                if let Some(idx) = crate::simulate::hit_ai_point(
                    &self.camera,
                    size,
                    road_samples,
                    &self.doc.layout.ai_line.points,
                    mouse,
                ) {
                    if let Some(sim) = &mut self.view3d.sim {
                        sim.selected_ai_point = Some(idx);
                        sim.dragging_ai_point = Some(idx);
                    }
                    self.doc.begin_gesture();
                    None
                } else if let Some(RoadAt::Lap(spot)) = self.road_spot(mouse, size) {
                    let lane = self.view3d.sim.as_ref().and_then(|s| s.edit_lane);
                    let mut ai_line = self.doc.layout.ai_line.clone();
                    ai_line.points.push(gx_track::ai_line::AiLinePoint {
                        at: spot.distance,
                        lateral: spot.lateral.clamp(-1.0, 1.0),
                        lane,
                        radius: 160.0,
                    });
                    let idx = ai_line.points.len() - 1;
                    let result = self.doc.set_ai_line(ai_line);
                    self.edited(result);
                    if let Some(sim) = &mut self.view3d.sim {
                        sim.selected_ai_point = Some(idx);
                        sim.dragging_ai_point = Some(idx);
                    }
                    None
                } else {
                    Some(Drag::Orbit)
                }
            } else if let Some(draw) = &self.draw {
                let alt = ui.input(|i| i.modifiers.alt);
                match draw.points.last() {
                    Some(p) if alt => self.camera.project([p.x, p.y, p.z], size).map(|(_, depth)| Drag::DraftHeight {
                        y0: p.y,
                        press_y: mouse[1],
                        per_px: self.camera.per_pixel(depth, size[1]),
                    }),
                    _ => Some(Drag::Orbit),
                }
            } else if self.road_draw.is_some() {
                Some(Drag::Orbit)
            } else {
                let in_group = |tab: &Self, road: RoadId, i: usize| tab.group.as_ref().is_some_and(|g| g.road == road && g.points.len() >= 2 && g.points.contains(&i));
                let group_drag = |tab: &mut Self, how: Option<WholeDrag>| -> Option<Drag> {
                    let g = tab.group.clone()?;
                    let pivot = tab.group_pivot()?;
                    let start = tab.road_points_of(g.road)?.clone();
                    tab.doc.begin_gesture();
                    tab.guide_anchor = Some(pivot);
                    Some(Drag::Group { road: g.road, idx: g.points, start, pivot, how: how? })
                };
                let lift = |tab: &Self, at: V3| tab.camera.project(at, size).map(|(_, depth)| WholeDrag::Lift { press_y: mouse[1], per_px: tab.camera.per_pixel(depth, size[1]) });
                let alt_now = ui.input(|i| i.modifiers.alt);
                match (self.hover, picked) {
                    (Some(Hover::Handle(handle)), _) if group_pivot.is_some() => {
                        let pivot = group_pivot.expect("checked");
                        let how = WholeDrag::on_handle(handle, &self.camera, size, pivot, mouse);
                        group_drag(self, how).or(Some(Drag::Orbit))
                    }
                    (Some(Hover::Point(p)), _) if p.on_road().is_some_and(|(road, i)| in_group(self, road, i)) => {
                        let pivot = group_pivot.unwrap_or([0.0; 3]);
                        let how = if alt_now { lift(self, pivot) } else { self.plane_hit(size, mouse, pivot).map(WholeDrag::Ground) };
                        group_drag(self, how).or(Some(Drag::Orbit))
                    }
                    (Some(Hover::Handle(handle)), None) if whole.is_some() => whole.and_then(|(r, pivot)| {
                        let how = WholeDrag::on_handle(handle, &self.camera, size, pivot, mouse)?;
                        self.doc.begin_gesture();
                        Some(Drag::WholeRoad { r, start: self.doc.layout.roads[r].points.clone(), pivot, how })
                    }),
                    (None, None) if on_whole(self, mouse).is_some() => whole.and_then(|(r, pivot)| {
                        let hit = self.plane_hit(size, mouse, pivot)?;
                        self.doc.begin_gesture();
                        Some(Drag::WholeRoad { r, start: self.doc.layout.roads[r].points.clone(), pivot, how: WholeDrag::Ground(hit) })
                    }).or(Some(Drag::Orbit)),
                    (Some(Hover::Handle(Handle::Axis(axis))), Some(point)) => {
                        self.doc.begin_gesture();
                        gizmo_at(self, point)
                            .and_then(|(origin, forward)| AxisDrag::start(&self.camera, size, origin, forward, axis, mouse))
                            .map(|drag| Drag::Axis { drag, point })
                    }
                    (Some(Hover::Handle(Handle::Bank)), Some(point)) => {
                        self.doc.begin_gesture();
                        let bank = self.doc.point_bank(point).unwrap_or(0.0);
                        gizmo.clone().map(|gizmo| Drag::Bank { gizmo, point, start: mouse, bank })
                    }
                    (Some(Hover::Handle(handle)), None) if !self.objects.is_empty() && whole.is_none() && group_pivot.is_none() => {
                        let m = ui.input(|i| i.modifiers);
                        gizmo.clone().map(|g| {
                            self.doc.begin_gesture();
                            if m.command {
                                match self.doc.duplicate_objects(&self.objects.clone(), [0.0; 3]) {
                                    Ok(copies) => self.objects = copies,
                                    Err(err) => self.fail(err),
                                }
                            }
                            let eff_handle = if m.alt {
                                // Alt+drag: up and down only (with Ctrl: a copy).
                                Handle::Axis(1)
                            } else if m.command && m.shift {
                                // Ctrl+Shift+drag: duplicate and rotate (preserving Pitch if grabbed on the vertical ring).
                                if handle == Handle::Pitch { Handle::Pitch } else { Handle::Bank }
                            } else {
                                handle
                            };
                            let start_states: Vec<(ObjectId, [f32; 3], f32, f32, f32)> = self
                                .objects
                                .iter()
                                .filter_map(|&id| {
                                    let (_, pos, yaw, scale, _) = object_asset(&self.doc.layout, id)?;
                                    let pitch = crate::objects::object_pitch(&self.doc.layout, id);
                                    Some((id, pos, yaw, pitch, scale))
                                })
                                .collect();
                            let pivot = g.origin;
                            Drag::ObjectGizmo { gizmo: g, handle: eff_handle, start_mouse: mouse, start_states, pivot }
                        })
                    }
                    (Some(Hover::Effect(effect)), _) => {
                        self.start_effect_drag(effect, mouse, size).or(Some(Drag::Orbit))
                    }
                    (Some(Hover::Object(id)), _) => {
                        let m = ui.input(|i| i.modifiers);
                        if !self.objects.contains(&id) {
                            self.select_objects(vec![id]);
                        }
                        self.doc.begin_gesture();
                        // Ctrl+drag leaves the originals and drags copies; Alt is height, as for points.
                        if m.command {
                            match self.doc.duplicate_objects(&self.objects.clone(), [0.0; 3]) {
                                Ok(copies) => self.objects = copies,
                                Err(err) => self.fail(err),
                            }
                        }
                        let grabbed = self.objects.first().copied().unwrap_or(id);
                        let at = object_asset(&self.doc.layout, grabbed).map_or([0.0; 3], |o| o.1);
                        if m.shift {
                            Some(Drag::ObjectsTurn { last_x: mouse[0] })
                        } else {
                            match self.plane_hit(size, mouse, at).filter(|_| !m.alt) {
                                Some(hit) => Some(Drag::Objects { through: at, last: hit }),
                                None => self.camera.project(at, size).map(|(_, depth)| Drag::ObjectsHeight {
                                    press_y: mouse[1],
                                    per_px: self.camera.per_pixel(depth, size[1]),
                                    moved: 0.0,
                                }),
                            }
                        }
                    }
                    // Alt: the end becomes a node of the road and is raised or lowered.
                    (Some(Hover::GapEnd(k, far)), _) if ui.input(|i| i.modifiers.alt) => {
                        self.doc.begin_gesture();
                        // Both ends become nodes, so that the other keeps its height exactly.
                        match self.doc.anchor_gap_end(k, !far).and_then(|_| self.doc.anchor_gap_end(k, far)) {
                            Ok(point) => {
                                self.doc.select_point(Some(point));
                                let p = self.doc.layout.points[point];
                                self.camera.project([p.x, p.y, p.z], size).map(|(_, depth)| Drag::Lift {
                                    point: PointRef::Main(point),
                                    axis: 1,
                                    start: p.y,
                                    sign: 1.0,
                                    press_y: mouse[1],
                                    per_px: self.camera.per_pixel(depth, size[1]),
                                })
                            }
                            Err(reason) => {
                                self.status = reason;
                                None
                            }
                        }
                    }
                    (Some(Hover::GapEnd(k, far)), _) => {
                        self.doc.begin_gesture();
                        Some(Drag::GapEnd { k, far })
                    }
                    (Some(Hover::ItemEnd(id, grip)), _) => {
                        let mut start = None;
                        self.where_items_are(|tab| {
                            tab.doc.begin_gesture();
                            start = Some(Box::new(tab.doc.layout.clone()));
                        });
                        start.map(|start| Drag::ItemEnd { id, grip, start })
                    }
                    (Some(Hover::RouteGapEnd(k, i, far)), _) => {
                        self.doc.begin_gesture();
                        Some(Drag::RouteGapEnd { k, i, far })
                    }
                    // A gap's end follows the road when dragged (its arrows move it freely).
                    (Some(Hover::Point(PointRef::Main(point))), _) if !ui.input(|i| i.modifiers.alt) && self.slide_path(point).is_some() => {
                        self.doc.select_point(Some(point));
                        self.doc.begin_gesture();
                        self.slide_path(point).map(|path| Drag::Slide { point, path })
                    }
                    (Some(Hover::Point(point)), _) => {
                        self.doc.select(point);
                        self.point_drag(point, mouse, size, ui.input(|i| i.modifiers.alt))
                    }
                    // Ctrl+drag from the road: an area of it (Shift keeps existing areas).
                    _ if ui.input(|i| i.modifiers.command) && self.road_spot(mouse, size).is_some() => {
                        let base = if ui.input(|i| i.modifiers.shift) { self.areas.clone() } else { Vec::new() };
                        match self.road_spot(mouse, size) {
                            Some(RoadAt::Lap(start)) => Some(Drag::Area { route: None, start, base }),
                            Some(RoadAt::Route(k, start)) => Some(Drag::Area { route: Some(k), start, base }),
                            None => None,
                        }
                    }
                    // Left-drag on empty space: box-select (Shift adds to selection).
                    _ => {
                        let base = if ui.input(|i| i.modifiers.shift) { self.doc.selected().to_vec() } else { Vec::new() };
                        Some(Drag::Marquee { from: press, to: press, base })
                    }
                }
            };
        }
        if response.drag_started() && self.guide_anchor.is_none() && matches!(self.drag, Some(Drag::Axis { .. } | Drag::OnPlane { .. } | Drag::Lift { .. } | Drag::WholeRoad { .. })) {
            self.guide_anchor = self.anchor_now();
        }
    }
    /// While dragging: move what is dragged, or the camera.
    pub(super) fn view_dragging(&mut self, ui: &mut egui::Ui, response: &egui::Response, f: &ViewFrame) {
        let ViewFrame { rect, size, .. } = *f;
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        if response.dragged() {
            let delta = response.drag_delta();
            let mouse = response.interact_pointer_pos().map(local);
            if let Some(idx) = self.view3d.sim.as_ref().and_then(|s| s.dragging_ai_point) {
                if let Some(m) = mouse
                    && let Some(RoadAt::Lap(spot)) = self.road_spot(m, size)
                {
                    let mut ai_line = self.doc.layout.ai_line.clone();
                    if let Some(pt) = ai_line.points.get_mut(idx) {
                        pt.at = spot.distance;
                        pt.lateral = spot.lateral.clamp(-1.0, 1.0);
                        let result = self.doc.set_ai_line(ai_line);
                        self.edited(result);
                    }
                }
                return;
            }
            if let Some(m) = mouse {
                self.carry_pad_across(m, size);
            }
            // A gap's end that is a node: to the place on the road nearest the pointer.
            if let Some(Drag::Slide { point, path }) = self.drag.as_ref()
                && let Some(m) = mouse
                && let Some(&(_, at)) = path
                    .iter()
                    .filter_map(|entry| {
                        let (px, _) = self.camera.project(entry.1, size)?;
                        Some(((px[0] - m[0]).hypot(px[1] - m[1]), entry))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, entry)| entry)
            {
                let point = *point;
                let moved = self.doc.set_point_live(point, at);
                self.status = match moved {
                    _ if self.gap_closing.is_some() => "release to close the gap".to_string(),
                    Ok(()) => format!("point {point}: along the road (its arrows move it freely)"),
                    Err(reason) => reason,
                };
            }
            // An end of a gap slides along the road under the pointer.
            if let Some(&Drag::GapEnd { k, far }) = self.drag.as_ref()
                && let Some(d) = mouse.and_then(|m| self.lap_distance_near(m, size))
                && let Some(gap) = self.doc.layout.gaps.get(k).copied()
            {
                let d = snap_to(d, self.view3d.point_grid);
                let (from, to) = if far { (gap.from, d) } else { (d, gap.to) };
                let lap = self.lap_length();
                // Where it does not fit it stays at the last place that did; the reason is shown.
                let slid = self.doc.set_gap(k, from, to, lap);
                self.status = match slid {
                    _ if self.gap_closing == Some(k) => "release to close the gap".to_string(),
                    Ok(()) => format!("gap {from:.0} – {to:.0} · {:.0} long", to - from),
                    Err(reason) => reason,
                };
            }
            // An end of something selected slides along its road.
            if let (Some(Drag::ItemEnd { id, grip, start }), Some(m)) = (&self.drag, mouse) {
                let (id, grip, start) = (*id, *grip, start.clone());
                self.where_items_are(|tab| {
                    let near = id.branch().map_or_else(|| tab.lap_distance_near(m, size), |k| tab.route_distance_near(k, m, size));
                    let (Some(near), Some((from, to))) = (near, crate::items::clip(&start, id).map(|c| c.span())) else { return };
                    let grab = if grip == timeline::Grip::Start { from } else { to };
                    let result = tab.drag_item_live(&start, id, grip, grab, snap_to(near, tab.view3d.point_grid), tab.lap_length());
                    let words = tab.item_words(id);
                    tab.edited_as(result, words);
                });
                // (On a cut lap: it cannot lie there, across a road's end or in a gap.)
                if let Some(reason) = self.lens.as_ref().and_then(|view| view.refused.clone()) {
                    self.status = reason;
                }
            }
            // An end of a branch road's gap slides along that road; brought
            // onto the gap's other end, releasing closes the gap.
            if let Some(&Drag::RouteGapEnd { k, i, far }) = self.drag.as_ref()
                && let Some(m) = mouse
                && let Some(gap) = self.doc.layout.branches.get(k).and_then(|b| b.gaps.get(i)).copied()
            {
                let ends = self.route_gap_ends();
                let other = ends.iter().find(|end| (end.0, end.1, end.2) == (k, i, !far)).and_then(|end| self.camera.project(end.3, size)).map(|(px, _)| px);
                self.route_gap_closing = other.filter(|other| (other[0] - m[0]).hypot(other[1] - m[1]) < 14.0).map(|_| (k, i));
                if let Some(d) = self.route_distance_near(k, m, size) {
                    let d = snap_to(d, self.view3d.point_grid);
                    let (from, to) = if far { (gap.from, d) } else { (d, gap.to) };
                    let slid = self.doc.set_route_gap(k, i, from, to);
                    self.status = match slid {
                        _ if self.route_gap_closing.is_some() => "release to close the gap".to_string(),
                        Ok(()) => format!("gap on branch B{} {from:.0} – {to:.0} from the fork · {:.0} long", k + 1, to - from),
                        Err(reason) => reason,
                    };
                }
            }
            // An end brought onto the gap's other end: releasing closes the gap.
            self.gap_closing = self.dragged_gap_end().filter(|&(k, far)| {
                let ends = self.gap_ends();
                let at = |far: bool| ends.iter().find(|end| (end.0, end.1) == (k, far)).and_then(|end| self.camera.project(end.2, size)).map(|(px, _)| px);
                match (at(far), at(!far), mouse) {
                    // A sliding end stops short of the other: the pointer says how far it would go.
                    (_, Some(other), Some(m)) if matches!(self.drag, Some(Drag::GapEnd { .. } | Drag::Slide { .. })) => (other[0] - m[0]).hypot(other[1] - m[1]) < 14.0,
                    (Some(this), Some(other), _) => (other[0] - this[0]).hypot(other[1] - this[1]) < 14.0,
                    _ => false,
                }
            }).map(|(k, _)| k);
            let result = match &self.drag {
                Some(Drag::Orbit) => {
                    view3d::camera_moved(ui.ctx());
                    if self.free_camera {
                        self.camera.look(delta.x, delta.y);
                    } else {
                        self.camera.orbit(delta.x, delta.y);
                    }
                    None
                }
                Some(Drag::Pan) => {
                    self.camera.pan(delta.x, delta.y, size);
                    None
                }
                Some(Drag::Axis { drag, point }) => mouse.map(|m| {
                    let mut target = drag.target(&self.camera, size, m);
                    target[drag.axis()] = snap_to(target[drag.axis()], self.view3d.point_grid);
                    self.doc.set_point_ref_live(*point, target)
                }),
                Some(Drag::OnPlane { point, offset, through }) => {
                    let (point, offset, through) = (*point, *offset, *through);
                    mouse.and_then(|m| Some((m, crate::work_plane::hit(&self.camera, size, m, self.view3d.plane, through)?))).map(|(m, hit)| {
                        let at = self.view3d.plane.snap([hit[0] + offset[0], hit[1] + offset[1], hit[2] + offset[2]], self.view3d.point_grid);
                        let [u, v] = self.view3d.plane.axes();
                        self.status = format!("{}: {} {:.0}, {} {:.0}", point_name(point), crate::work_plane::axis_name(u), at[u], crate::work_plane::axis_name(v), at[v]);
                        let result = self.doc.set_point_ref_live(point, at);
                        match point {
                            PointRef::Main(i) => self.update_join(RoadId::Lap, i, m, size),
                            PointRef::Road(r, i) => self.update_join(RoadId::Free(r), i, m, size),
                            PointRef::Route(..) => {}
                        }
                        result
                    })
                }
                Some(Drag::Lift { point, axis, start, sign, press_y, per_px }) => mouse.and_then(|m| {
                    let (point, axis) = (*point, *axis);
                    let mut at = self.doc.point_ref_at(point)?;
                    at[axis] = snap_to(start - (m[1] - press_y) * per_px * sign, self.view3d.point_grid);
                    let what = if axis == 1 { "height".to_string() } else { crate::work_plane::axis_name(axis).to_string() };
                    self.status = format!("{}: {what} {:.0}", point_name(point), at[axis]);
                    Some(self.doc.set_point_ref_live(point, at))
                }),
                Some(Drag::Objects { through, last }) => {
                    let (through, last) = (*through, *last);
                    let snap_s = !self.view3d.flying && ui.input(|i| i.key_down(egui::Key::S) && !i.pointer.secondary_down());
                    mouse.and_then(|m| self.plane_hit(size, m, through)).map(|hit| {
                        let ids = self.objects.clone();
                        let result = self.doc.nudge_objects(&ids, [hit[0] - last[0], hit[1] - last[1], hit[2] - last[2]], 0.0);
                        if result.is_ok() {
                            if snap_s
                                && let Some(road_samples) = self.samples().map(|t| t.1.clone())
                            {
                                let snaps: Vec<(ObjectId, [f32; 3], f32)> = ids
                                    .iter()
                                    .filter_map(|&id| {
                                        let (_, pos, _, _, _) = object_asset(&self.doc.layout, id)?;
                                        let (npos, nyaw) = crate::object_xform::snap_to_surface(
                                            pos,
                                            &road_samples,
                                            crate::object_xform::SnapTarget::RoadSurface,
                                        )?;
                                        Some((id, npos, nyaw))
                                    })
                                    .collect();
                                let result = self.doc.edit_objects_by_id(&snaps, |p, y, _, np, ny| {
                                    *p = np;
                                    *y = ny;
                                });
                                self.edited_as(result, format!("{} object(s) snapped to road", ids.len()));
                            } else {
                                self.status = format!("{} object(s): {}", ids.len(), guides::xyz(hit));
                            }
                            self.drag = Some(Drag::Objects { through, last: hit });
                        }
                        result
                    })
                }
                Some(Drag::ObjectGizmo { gizmo: g, handle, start_mouse, start_states, pivot }) => {
                    let (g, handle, start_mouse, start_states, pivot) =
                        (g.clone(), *handle, *start_mouse, start_states.clone(), *pivot);
                    let snap_s = !self.view3d.flying && ui.input(|i| i.key_down(egui::Key::S) && !i.pointer.secondary_down());
                    mouse.map(|m| {
                        let road_samples = snap_s.then(|| self.samples().map(|t| t.1.clone())).flatten();
                        match handle {
                            Handle::Axis(axis) => {
                                let delta = g.axis_world_delta(&self.camera, size, axis, start_mouse, m);
                                let updates: Vec<(ObjectId, [f32; 3], f32)> = start_states
                                    .iter()
                                    .map(|&(id, pos, yaw, _, _)| {
                                        let mut np = [pos[0] + delta[0], pos[1] + delta[1], pos[2] + delta[2]];
                                        let mut ny = yaw;
                                        if let Some(ref rs) = road_samples
                                            && let Some((sp, sy)) = crate::object_xform::snap_to_surface(
                                                np,
                                                rs,
                                                crate::object_xform::SnapTarget::RoadSurface,
                                            )
                                        {
                                            np = sp;
                                            ny = sy;
                                        }
                                        (id, np, ny)
                                    })
                                    .collect();
                                self.status = format!(
                                    "Move {} object(s){}",
                                    updates.len(),
                                    if snap_s { " [Snap Road]" } else { "" }
                                );
                                self.doc.edit_objects_by_id(&updates, |p, y, _, np, ny| {
                                    *p = np;
                                    *y = ny;
                                })
                            }
                            Handle::Plane(a, b) => {
                                let delta = g.plane_world_delta(&self.camera, size, a, b, start_mouse, m);
                                let updates: Vec<(ObjectId, [f32; 3], f32)> = start_states
                                    .iter()
                                    .map(|&(id, pos, yaw, _, _)| {
                                        let mut np = [pos[0] + delta[0], pos[1] + delta[1], pos[2] + delta[2]];
                                        let mut ny = yaw;
                                        if let Some(ref rs) = road_samples
                                            && let Some((sp, sy)) = crate::object_xform::snap_to_surface(
                                                np,
                                                rs,
                                                crate::object_xform::SnapTarget::RoadSurface,
                                            )
                                        {
                                            np = sp;
                                            ny = sy;
                                        }
                                        (id, np, ny)
                                    })
                                    .collect();
                                self.status = format!(
                                    "Plane move {} object(s){}",
                                    updates.len(),
                                    if snap_s { " [Snap Road]" } else { "" }
                                );
                                self.doc.edit_objects_by_id(&updates, |p, y, _, np, ny| {
                                    *p = np;
                                    *y = ny;
                                })
                            }
                            Handle::Bank => {
                                let mut deg = g.yaw_delta(&self.camera, size, start_mouse, m);
                                if ui.input(|i| i.modifiers.shift && !i.modifiers.command) {
                                    deg = (deg / 15.0).round() * 15.0;
                                }
                                let positions: Vec<V3> = start_states.iter().map(|s| s.1).collect();
                                let yaws: Vec<f32> = start_states.iter().map(|s| s.2).collect();
                                let rotated = crate::object_xform::rotate_around_pivot(
                                    &positions,
                                    &yaws,
                                    pivot,
                                    deg,
                                    self.object_pivot,
                                );
                                let updates: Vec<(ObjectId, [f32; 3], f32)> = start_states
                                    .iter()
                                    .zip(rotated)
                                    .map(|(&(id, ..), (np, ny))| (id, np, ny))
                                    .collect();
                                self.status = format!("Rotate {} object(s): {deg:+.1}°", updates.len());
                                self.doc.edit_objects_by_id(&updates, |p, y, _, np, ny| {
                                    *p = np;
                                    *y = ny;
                                })
                            }
                            Handle::Pitch => {
                                let mut deg = g.pitch_delta(&self.camera, size, start_mouse, m);
                                if ui.input(|i| i.modifiers.shift && !i.modifiers.command) {
                                    deg = (deg / 15.0).round() * 15.0;
                                }
                                let updates: Vec<(ObjectId, f32)> = start_states
                                    .iter()
                                    .map(|&(id, _, _, start_pitch, _)| (id, start_pitch + deg))
                                    .collect();
                                self.status = format!("Tilt {} object(s): {deg:+.1}°", updates.len());
                                self.doc.edit_objects_pitch(&updates)
                            }
                            Handle::Scale => {
                                let factor = (1.0 + (m[0] - start_mouse[0] - (m[1] - start_mouse[1])) * 0.008).clamp(0.05, 20.0);
                                let positions: Vec<V3> = start_states.iter().map(|s| s.1).collect();
                                let scales: Vec<f32> = start_states.iter().map(|s| s.4).collect();
                                let scaled = crate::object_xform::scale_around_pivot(
                                    &positions,
                                    &scales,
                                    pivot,
                                    factor,
                                    self.object_pivot,
                                );
                                let updates: Vec<(ObjectId, [f32; 3], f32)> = start_states
                                    .iter()
                                    .zip(scaled)
                                    .map(|(&(id, ..), (np, ns))| (id, np, ns))
                                    .collect();
                                self.status = format!("Scale {} object(s): ×{factor:.2}", updates.len());
                                self.doc.edit_objects_by_id(&updates, |p, _, sc, np, ns| {
                                    *p = np;
                                    *sc = ns;
                                })
                            }
                        }
                    })
                }
                Some(Drag::ObjectsHeight { press_y, per_px, moved }) => {
                    let (press_y, per_px, moved) = (*press_y, *per_px, *moved);
                    mouse.map(|m| {
                        let target = -(m[1] - press_y) * per_px;
                        let ids = self.objects.clone();
                        let result = self.doc.nudge_objects(&ids, [0.0, target - moved, 0.0], 0.0);
                        if result.is_ok() {
                            self.drag = Some(Drag::ObjectsHeight { press_y, per_px, moved: target });
                            self.status = format!("{} object(s): {target:+.0} up", ids.len());
                        }
                        result
                    })
                }
                Some(Drag::ObjectsTurn { last_x }) => {
                    let last_x = *last_x;
                    mouse.map(|m| {
                        let ids = self.objects.clone();
                        let result = self.doc.nudge_objects(&ids, [0.0; 3], (m[0] - last_x) * 0.6);
                        if result.is_ok() {
                            self.drag = Some(Drag::ObjectsTurn { last_x: m[0] });
                        }
                        result
                    })
                }
                Some(Drag::DraftHeight { y0, press_y, per_px }) => {
                    let (y0, press_y, per_px) = (*y0, *press_y, *per_px);
                    if let (Some(m), Some(draw)) = (mouse, &mut self.draw)
                        && let Some(p) = draw.points.last_mut()
                    {
                        p.y = snap_to(y0 - (m[1] - press_y) * per_px, self.view3d.point_grid);
                        let y = p.y;
                        self.status = format!("route B point {}: height {y:.0}", draw.points.len());
                    }
                    None
                }
                Some(Drag::WholeRoad { r, start, pivot, how }) => mouse.and_then(|m| {
                    let (turn, delta) = how.motion(&self.camera, self.view3d.plane, self.view3d.point_grid, *pivot, m, size, ui.input(|i| i.modifiers.shift))?;
                    self.status = if turn != 0.0 {
                        format!("road {}: turned {:.0}°", r + 1, (turn + 180.0).rem_euclid(360.0) - 180.0)
                    } else {
                        format!("road {}: moved x {:+.0}, y {:+.0}, z {:+.0}", r + 1, delta[0], delta[1], delta[2])
                    };
                    Some(self.doc.set_road_points_live(*r, roads_ui::moved(start, *pivot, turn, delta)))
                }),
                Some(Drag::Group { road, idx, start, pivot, how }) => mouse.and_then(|m| {
                    let (turn, delta) = how.motion(&self.camera, self.view3d.plane, self.view3d.point_grid, *pivot, m, size, ui.input(|i| i.modifiers.shift))?;
                    // The start line's point turns the group about itself.
                    let holds_start = *road == RoadId::Lap && idx.contains(&self.doc.layout.start);
                    let about = if holds_start { start.get(self.doc.layout.start).map_or(*pivot, |p| [p.x, p.y, p.z]) } else { *pivot };
                    if holds_start && (delta[0] != 0.0 || delta[2] != 0.0) {
                        self.status = "the start line's point is in the selection: it stays at x = z = 0 (Alt+drag still raises them; the ring turns them about it)".into();
                        return None;
                    }
                    self.status = if turn != 0.0 {
                        format!("{} points: turned {:.0}°", idx.len(), (turn + 180.0).rem_euclid(360.0) - 180.0)
                    } else {
                        format!("{} points: moved x {:+.0}, y {:+.0}, z {:+.0}", idx.len(), delta[0], delta[1], delta[2])
                    };
                    let next = shapes::changed(start, idx, shapes::Change::Place { pivot: about, turn, scale: 1.0, tall: false, delta });
                    Some(self.doc.set_points_live(*road, next))
                }),
                Some(Drag::GapEnd { .. } | Drag::RouteGapEnd { .. } | Drag::ItemEnd { .. } | Drag::Slide { .. }) => None,
                Some(Drag::Area { route, start, base }) => {
                    let (route, start, base) = (*route, *start, base.clone());
                    // The pointer's place on the same road (off it: the area stays as it was).
                    let now = mouse.and_then(|m| self.road_spot(m, size)).and_then(|spot| match (route, spot) {
                        (None, RoadAt::Lap(at)) => Some(at),
                        (Some(k), RoadAt::Route(r, at)) if r == k => Some(at),
                        _ => None,
                    });
                    if let Some(now) = now {
                        let marked = area::Area::between(route, start, now);
                        self.areas = base;
                        self.areas.extend(marked);
                        if let Some(a) = marked {
                            let more = if self.areas.len() > 1 { format!(" · {} areas", self.areas.len()) } else { String::new() };
                            self.status = format!("area {:.0} – {:.0} · {:.0} long{more} · right-click it to fill it · Ctrl+Shift+drag adds another", a.from, a.to, a.to - a.from);
                        }
                    }
                    None
                }
                Some(Drag::Marquee { .. }) => {
                    if let (Some(Drag::Marquee { to, .. }), Some(pos)) = (&mut self.drag, response.interact_pointer_pos()) {
                        *to = pos;
                    }
                    None
                }
                Some(Drag::Bank { gizmo, point, start, bank }) => mouse.map(|m| {
                    let mut d = gizmo.bank_delta(&self.camera, size, *start, m);
                    if ui.input(|i| i.modifiers.shift) {
                        d = (d / 15.0).round() * 15.0;
                    }
                    let bank = (bank + d).clamp(-gx_track::layout::MAX_BANK, gx_track::layout::MAX_BANK);
                    match *point {
                        PointRef::Main(i) => self.doc.set_bank_live(i, bank),
                        PointRef::Route(k, i) => self.doc.set_route_bank_live(k, i, bank),
                        PointRef::Road(r, i) => self.doc.set_road_bank_live(RoadId::Free(r), i, bank),
                    }
                }),
                Some(Drag::Dash { id, start, grab }) => mouse.and_then(|m| self.pad_road(id.branch(), m, size)).map(|(now, length)| {
                    let plate = drag_dash(start, *grab, now, length);
                    self.status = format!("{}: at {:.0}, lateral {:.2}", pad_name(*id), plate.at, plate.lateral);
                    match *id {
                        EffectRef::Dash(k) => self.doc.set_dash_live(k, plate),
                        id => self.doc.set_item_live(id, Clip::Dash(plate)),
                    }
                }),
                Some(Drag::Recover { id, start, part, grab, grab_lateral }) => mouse.and_then(|m| self.pad_road(id.branch(), m, size)).map(|(now, length)| {
                    let lateral = recover_lateral(start, *grab_lateral, now.lateral);
                    let strip = drag_recover(start, *part, *grab, now.distance, lateral, length);
                    self.status = match strip.lateral {
                        Some(across) => format!("{}: {:.0} – {:.0}, across {across:+.2}", pad_name(*id), strip.from, strip.to),
                        None => format!("{}: {:.0} – {:.0}, {:?}", pad_name(*id), strip.from, strip.to, strip.side),
                    };
                    match *id {
                        EffectRef::Recover(k) => self.doc.set_recover_live(k, strip),
                        id => self.doc.set_item_live(id, Clip::Recover(strip)),
                    }
                }),
                Some(Drag::Surface { id, start, part, grab }) => mouse.and_then(|m| self.pad_road(id.branch(), m, size)).map(|(now, length)| {
                    let patch = drag_patch(start, *part, *grab, now, length);
                    self.status = format!("{}: {:.0} – {:.0}, across {}", pad_name(*id), patch.from, patch.to, crate::kit::across(patch.lateral));
                    match *id {
                        EffectRef::Surface(k) => self.doc.set_surface_live(k, patch),
                        id => self.doc.set_item_live(id, Clip::Surface(patch)),
                    }
                }),
                None => None,
            };
            match result {
                Some(Ok(())) => self.last_edit = Instant::now(),
                Some(Err(error)) => self.fail(error),
                None => {}
            }
        }
    }
    /// A drag ends: joins, boxes and gaps settle, one undo step.
    pub(super) fn view_release(&mut self, response: &egui::Response, f: &ViewFrame) {
        let ViewFrame { rect, size, .. } = *f;
        if response.drag_stopped()
            && let Some((k, i)) = self.route_gap_closing.take()
        {
            self.status = match self.doc.remove_route_gap(k, i) {
                Ok(()) => "gap closed: the branch's road is whole there again".to_string(),
                Err(reason) => reason,
            };
        }
        if response.drag_stopped()
            && let Some(k) = self.gap_closing.take()
        {
            // Still inside the drag's gesture: one undo step.
            self.status = match self.doc.remove_gap(k) {
                Ok(()) => "gap closed: the road is whole there again".to_string(),
                Err(reason) => reason,
            };
        }
        if response.drag_stopped() {
            if self
                .view3d
                .sim
                .as_mut()
                .and_then(|s| s.dragging_ai_point.take())
                .is_some()
            {
                self.doc.end_gesture();
            }
            self.guide_anchor = None;
            match self.drag.take() {
                Some(Drag::Marquee { from, to, base }) => {
                    let boxed = egui::Rect::from_two_pos(local_pos(from, rect), local_pos(to, rect));
                    // Control points in the box (the lap's, else one road's) are selected together.
                    let inside = |pts: &[LayoutPoint]| -> Vec<usize> {
                        pts.iter().enumerate().filter(|(_, p)| self.camera.project([p.x, p.y, p.z], size).is_some_and(|(px, _)| boxed.contains(egui::pos2(px[0], px[1])))).map(|(i, _)| i).collect()
                    };
                    let lap = inside(&self.doc.layout.points);
                    let road = (0..self.doc.layout.roads.len()).map(|r| (r, inside(&self.doc.layout.roads[r].points))).find(|(_, pts)| !pts.is_empty());
                    let mut ids = base;
                    ids.extend(self.effects_in_box(boxed, size));
                    let items = ids.len();
                    self.doc.select_effects(ids);
                    // The points go with the items: the group's arrows and ring move them.
                    let group = if !lap.is_empty() { Some(shapes::Group::new(RoadId::Lap, lap)) } else { road.map(|(r, pts)| shapes::Group::new(RoadId::Free(r), pts)) };
                    if let Some(group) = group {
                        self.status = format!("{} points and {items} items selected: drag a point or the arrows to move the points, Shapes & turns (M) to turn, scale or level them", group.points.len());
                        self.group = Some(group);
                    }
                }
                Some(Drag::Orbit | Drag::Pan | Drag::DraftHeight { .. }) | None => {}
                Some(Drag::OnPlane { point: PointRef::Main(_) | PointRef::Road(..), .. }) if self.join.is_some() => {
                    // Still inside the drag's gesture: one undo step.
                    if let Some((a, b)) = self.join.take() {
                        match self.doc.join(a, b) {
                            Ok(kept) => self.status = format!("joined: now part of the {}", roads_ui::road_name(kept)),
                            Err(error) => self.fail(error),
                        }
                    }
                    self.doc.end_gesture();
                    self.last_edit = Instant::now();
                }
                Some(Drag::ItemEnd { .. }) => {
                    self.where_items_are(|tab| tab.doc.end_gesture());
                    // (The raced lap was replaced under the drag.)
                    if self.doc.in_gesture() {
                        self.doc.end_gesture();
                    }
                }
                Some(_) => self.doc.end_gesture(),
            }
            self.join = None;
        }
    }
    /// Clicks, double-clicks and right-clicks: select, place, menus.
    pub(super) fn view_clicks(&mut self, ui: &mut egui::Ui, response: &egui::Response, f: &ViewFrame, on_box: Option<usize>) {
        let ViewFrame { rect, size, ref points, .. } = *f;
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        if self.road_draw.is_some() && response.double_clicked() {
            self.finish_road();
        } else if self.draw.is_none()
            && self.placing.is_none()
            && response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && !matches!(self.hover, Some(Hover::Point(_) | Hover::Handle(_) | Hover::Effect(_) | Hover::Object(_) | Hover::ItemEnd(..)))
        {
            let result = self.add_point_at(local(pos), size, ui.input(|i| i.modifiers.command));
            self.edited(result);
        }
        let lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).unwrap_or(0.0);
        let road_at = |tab: &Self, pos: egui::Pos2| tab.samples().and_then(|track| road_under(&tab.camera, size, local(pos), &track.1)).map(|r| r.distance);
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            // Without the arrows: they lie over the selected object or point, whose menu is wanted.
            self.hover = self.hover_at(None, points, local(pos), size);
            // A branch's road is usually picked as the branch item: it has
            // the road's menu (its stretch's, inside a marked stretch).
            let on_route = match (self.hover, self.road_spot(local(pos), size)) {
                (None | Some(Hover::Effect(EffectRef::Branch(_))), Some(RoadAt::Route(k, at))) => Some((k, at.distance)),
                _ => None,
            };
            // Inside the marked area: the area's menu, whatever lies there.
            let spot = self.road_spot(local(pos), size);
            let in_area = self.areas.iter().find(|area| match spot {
                Some(RoadAt::Lap(at)) => area.holds(None, at),
                Some(RoadAt::Route(k, at)) => area.holds(Some(k), at),
                None => false,
            });
            self.timeline.menu = match self.hover {
                _ if in_area.is_some() => Some(timeline_ui::MenuTarget::Area),
                _ if on_route.is_some() => on_route.map(|(k, at)| match self.route_stretch() {
                    Some((branch, from, to)) if branch == k && (from..=to).contains(&at) => timeline_ui::MenuTarget::RouteRange(k, from, to),
                    _ => timeline_ui::MenuTarget::Route(k, at),
                }),
                Some(Hover::Effect(effect)) => {
                    if !self.doc.is_selected(effect) {
                        self.doc.select_effect(Some(effect));
                    }
                    Some(timeline_ui::MenuTarget::Item(effect))
                }
                // (On a cut lap the item is the strip's, and has its menu there.)
                Some(Hover::ItemEnd(id, _)) => (!self.doc.layout.open).then_some(timeline_ui::MenuTarget::Item(id)),
                Some(Hover::Point(point)) => {
                    self.doc.select(point);
                    Some(match point {
                        PointRef::Main(i) => timeline_ui::MenuTarget::Point(i),
                        PointRef::Road(r, i) => timeline_ui::MenuTarget::RoadPoint(r, i),
                        PointRef::Route(k, i) => timeline_ui::MenuTarget::RoutePoint(k, i),
                    })
                }
                Some(Hover::Object(id)) => {
                    if !self.objects.contains(&id) {
                        self.select_objects(vec![id]);
                    }
                    Some(timeline_ui::MenuTarget::Object(id))
                }
                _ if self.plain_spot(local(pos), size).is_some() => self.plain_spot(local(pos), size).map(|spot| timeline_ui::MenuTarget::Plain(spot.road, spot.span, spot.distance)),
                _ => road_at(self, pos).map(|d| match self.timeline.range {
                    Some((from, to)) if (from..=to).contains(&d) => timeline_ui::MenuTarget::Range(from, to),
                    _ => timeline_ui::MenuTarget::Road(d),
                }),
            };
        }
        if response.secondary_clicked()
            && let Some(k) = on_box
        {
            self.timeline.menu = Some(timeline_ui::MenuTarget::View(k));
        }
        response.context_menu(|ui| self.timeline_menu(ui, lap));
        // A double-click's second click already acted above.
        // While drawing, a double-click's second click places nothing (the
        // editor's double-click habit would stack two identical points).
        if self.view3d.sim.as_ref().is_some_and(|s| s.edit_ai_line)
            && response.clicked()
            && !response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let m = local(pos);
            let samples = self.samples();
            let road_samples = samples.as_deref().map_or(&[][..], |t| &t.1);
            if let Some(idx) = crate::simulate::hit_ai_point(
                &self.camera,
                size,
                road_samples,
                &self.doc.layout.ai_line.points,
                m,
            ) {
                if let Some(sim) = &mut self.view3d.sim {
                    sim.selected_ai_point = Some(idx);
                }
            } else if let Some(RoadAt::Lap(spot)) = self.road_spot(m, size) {
                let lane = self.view3d.sim.as_ref().and_then(|s| s.edit_lane);
                let mut ai_line = self.doc.layout.ai_line.clone();
                ai_line.points.push(gx_track::ai_line::AiLinePoint {
                    at: spot.distance,
                    lateral: spot.lateral.clamp(-1.0, 1.0),
                    lane,
                    radius: 160.0,
                });
                let idx = ai_line.points.len() - 1;
                let result = self.doc.set_ai_line(ai_line);
                self.edited(result);
                if let Some(sim) = &mut self.view3d.sim {
                    sim.selected_ai_point = Some(idx);
                }
            } else if let Some(sim) = &mut self.view3d.sim {
                sim.selected_ai_point = None;
            }
            return;
        }
        if self.road_draw.is_some() {
            if response.clicked()
                && !response.double_clicked()
                && let Some(pos) = response.interact_pointer_pos()
            {
                self.road_draw_click(local(pos), size);
            }
        } else if self.draw.is_some() && response.clicked() && !response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                self.draw_click(local(pos), size);
            }
        } else if let (true, Some(k)) = (response.clicked(), on_box) {
            self.go_to_view(k);
        } else if self.eyedropper && response.clicked() && !response.double_clicked() {
            if let Some(Hover::Object(id)) = self.hover {
                self.eyedropper_pick_object(id);
            } else if let Some(pos) = response.interact_pointer_pos()
                && let Some(spot) = self.road_spot(local(pos), size)
            {
                match spot {
                    RoadAt::Lap(at) => self.eyedropper_pick_road(None, at.distance, at.lateral),
                    RoadAt::Route(k, at) => self.eyedropper_pick_road(Some(k), at.distance, at.lateral),
                }
            } else {
                self.eyedropper = false;
                self.status = "Eyedropper cancelled".into();
            }
        } else if self.placing.is_some() && response.clicked() && !response.double_clicked() {
            match response.interact_pointer_pos().and_then(|pos| self.road_spot(local(pos), size)) {
                Some(at) => self.place_in_hand(at),
                None => self.status = "It goes on the road: click there (Esc stops)".into(),
            }
        } else if self.stamp.is_some() && response.clicked() && !response.double_clicked() {
            if let Some((Some(mut at), _)) = self.drop_target(ui.ctx()) {
                let mut road_yaw = None;
                if let Some(pos) = response.interact_pointer_pos()
                    && let Some(RoadAt::Lap(spot)) = self.road_spot(local(pos), size)
                    && let Some(sec) = self.samples().and_then(|t| t.0.cross_section(spot.distance))
                    && self.stamp.as_ref().is_some_and(|s| s.align_road) {
                        at[1] = sec.centre[1];
                        road_yaw = Some(sec.forward[0].atan2(sec.forward[2]).to_degrees());
                    }
                self.stamp_at(at, road_yaw);
            }
        } else if self.paint_brush.is_some() && response.clicked() && !response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos()
                && let Some(spot) = self.road_spot(local(pos), size)
            {
                match spot {
                    RoadAt::Lap(at) => self.paint_brush_at(None, at.distance, at.lateral),
                    RoadAt::Route(k, at) => self.paint_brush_at(Some(k), at.distance, at.lateral),
                }
            }
        } else if response.clicked() && !response.double_clicked() {
            let m = ui.input(|i| i.modifiers);
            if !matches!(self.hover, Some(Hover::Object(_))) {
                self.objects.clear();
            }
            // Another thing is meant than what is selected on a cut lap's strip.
            if !matches!(self.hover, Some(Hover::ItemEnd(..))) {
                self.on_raced_lap(|tab| tab.doc.select_effect(None));
            }
            // A click on a free road's body selects the road whole.
            let free_road = response.interact_pointer_pos().and_then(|pos| self.plain_spot(local(pos), size)).and_then(|spot| match spot.road {
                RoadId::Free(r) => Some(r),
                RoadId::Lap => None,
            });
            let route_spot = response.interact_pointer_pos().and_then(|pos| match self.road_spot(local(pos), size) {
                Some(RoadAt::Route(k, at)) => Some((k, at.distance)),
                _ => None,
            });
            if !matches!(self.hover, Some(Hover::Handle(_))) {
                self.whole_road = None;
                if !(m.shift || m.command) {
                    self.group = None;
                }
            }
            match self.hover {
                // Shift+click a point: it, the selected one and every point between.
                Some(Hover::Point(PointRef::Main(point))) if m.shift => self.select_range_to(RoadId::Lap, point),
                Some(Hover::Point(PointRef::Road(r, i))) if m.shift => self.select_range_to(RoadId::Free(r), i),
                // Ctrl+click a point: in or out of the points selected together.
                Some(Hover::Point(PointRef::Main(point))) if m.command => {
                    self.toggle_in_group(RoadId::Lap, point);
                    self.doc.select_point(Some(point));
                }
                Some(Hover::Point(PointRef::Road(r, i))) if m.command => {
                    self.toggle_in_group(RoadId::Free(r), i);
                    self.doc.select_road_point(r, i);
                }
                // An end of something selected: it stays selected, and says where it runs.
                Some(Hover::ItemEnd(id, _)) => self.where_items_are(|tab| tab.status = tab.item_words(id)),
                // An end of a branch road's gap: that road's cursor goes there.
                Some(Hover::RouteGapEnd(k, i, far)) => {
                    if let Some(gap) = self.doc.layout.branches.get(k).and_then(|b| b.gaps.get(i)).copied() {
                        self.click_route_road(k, if far { gap.to } else { gap.from }, false);
                        self.status = format!("gap on branch B{} {:.0} – {:.0} from the fork: drag an end along the road (onto the other end: the gap closes)", k + 1, gap.from, gap.to);
                    }
                }
                // A gap's end: the cursor goes there (the Gaps group has its numbers).
                Some(Hover::GapEnd(k, far)) => {
                    if let Some(gap) = self.doc.layout.gaps.get(k).copied() {
                        self.doc.select_point(None);
                        self.doc.select_effect(None);
                        self.timeline.range = None;
                        self.timeline.cursor = Some(if far { gap.to } else { gap.from });
                        self.status = format!("gap {:.0} – {:.0}: drag an end along the road (onto the other end: the gap closes) · Alt+drag raises or lowers it", gap.from, gap.to);
                    }
                }
                None if free_road.is_some() && !m.command && !m.shift => {
                    if let Some(r) = free_road {
                        self.select_whole_road(r);
                    }
                }
                Some(Hover::Object(id)) if m.command => {
                    if let Some(at) = self.objects.iter().position(|&o| o == id) {
                        self.objects.remove(at);
                    } else {
                        let mut ids = self.objects.clone();
                        ids.push(id);
                        self.select_objects(ids);
                    }
                }
                Some(Hover::Object(id)) => self.select_objects(vec![id]),
                Some(Hover::Point(point)) => {
                    self.doc.select(point);
                    match point {
                        PointRef::Route(k, _) => self.reveal_in_timeline(EffectRef::Branch(k)),
                        // A newly selected point becomes the orbit centre.
                        _ => self.free_camera = false,
                    }
                }
                // A branch is picked by its road: the cursor goes where it was clicked.
                Some(Hover::Effect(EffectRef::Branch(k))) if !m.command && matches!(route_spot, Some((on, _)) if on == k) => {
                    if let Some((_, at)) = route_spot {
                        self.click_route_road(k, at, m.shift);
                    }
                }
                Some(Hover::Effect(effect)) if ui.input(|i| i.modifiers.command) => {
                    self.doc.toggle_effect(effect);
                    self.reveal_in_timeline(effect);
                }
                Some(Hover::Effect(effect)) => {
                    self.doc.select_effect(Some(effect));
                    self.reveal_in_timeline(effect);
                }
                Some(Hover::Handle(_)) => {}
                None => match response.interact_pointer_pos().and_then(|pos| self.road_spot(local(pos), size)) {
                    // Click route B's road: its branch, and the cursor there.
                    Some(RoadAt::Route(k, at)) => {
                        self.click_route_road(k, at.distance, m.shift);
                        self.cursor_across = Some((Some(k), at.lateral));
                        self.areas.clear();
                        // Texture mode: the section under the click is picked.
                        if self.mode == commands::Mode::Texture {
                            self.designer.piece = if m.shift { None } else { self.piece_at(Some(k), at.distance, at.lateral) };
                        }
                    }
                    // Ctrl+click the road: select everything covering that spot.
                    Some(RoadAt::Lap(at)) if m.command => {
                        let under = self.doc.items_at(at.distance);
                        self.doc.extend_selection(under);
                    }
                    // Click the road: the cursor; Shift+click: a stretch from it.
                    Some(RoadAt::Lap(at)) => {
                        if !m.shift {
                            self.doc.select_point(None);
                            self.doc.select_effect(None);
                        }
                        // The timeline follows the cursor's road.
                        self.show_route(None);
                        self.cursor_or_range(at.distance, m.shift);
                        self.cursor_across = Some((None, at.lateral));
                        self.areas.clear();
                        if self.mode == commands::Mode::Texture {
                            self.designer.piece = if m.shift { None } else { self.piece_at(None, at.distance, at.lateral) };
                        }
                    }
                    None => self.select_nothing(),
                },
            }
        }
        let can_delete = !ui.ctx().wants_keyboard_input()
            && self.draw.is_none()
            && self.road_draw.is_none()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete));
        if !can_delete {
            // Delete is Backspace while drawing (see `draw_keys`), or handled elsewhere.
        } else if let Some(sel) = self
            .view3d
            .sim
            .as_ref()
            .filter(|s| s.edit_ai_line)
            .and_then(|s| s.selected_ai_point)
            && sel < self.doc.layout.ai_line.points.len()
        {
            let mut ai_line = self.doc.layout.ai_line.clone();
            ai_line.points.remove(sel);
            if let Some(sim) = &mut self.view3d.sim {
                sim.selected_ai_point = None;
            }
            let result = self.doc.set_ai_line(ai_line);
            self.edited(result);
        } else if self.group.as_ref().is_some_and(|g| g.points.len() >= 2) {
            let result = self.delete_group();
            self.doc.remove_selected();
            self.edited(result);
        } else if let (true, Some(piece)) = (can_delete, self.picked_section()) {
            // Texture mode: the picked section of road.
            let result = self.delete_piece(piece);
            self.edited(result);
        } else if let (true, Some(r)) = (can_delete, self.whole_road) {
            self.whole_road = None;
            let result = self.doc.remove_road(r);
            self.edited(result);
        } else if let (true, Some((r, i))) = (can_delete && self.objects.is_empty(), self.doc.road_point()) {
            let result = self.doc.delete_road_point(r, i);
            self.edited(result);
        } else if can_delete && !self.objects.is_empty() {
            let result = self.doc.remove_objects(&self.objects);
            self.objects.clear();
            self.edited(result);
        } else if can_delete {
            match (self.doc.selection(), self.doc.route_point()) {
                (Some(index), _) => {
                    let result = self.doc.delete(index);
                    self.edited(result);
                }
                // A picked route point goes alone (its branch stays).
                (None, Some((k, i))) if self.doc.layout.branches[k].points.len() > 1 && self.doc.selected().len() == 1 => {
                    let result = self.doc.delete_route_point(k, i);
                    self.edited(result);
                }
                (None, _) => self.doc.remove_selected(),
            }
        }

    }
    /// Draw the view: the road and items, outlines, guides, points, gizmo.
    pub(super) fn view_paint(&mut self, ui: &mut egui::Ui, response: &egui::Response, f: &ViewFrame, painter: &egui::Painter) {
        let ViewFrame { rect, size, ref points, lap_open, start, ref gizmo, .. } = *f;
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        let lap = self.lap_length();
        // Draw: road preview with the live effects, effect outlines, control
        // polyline, points, gizmo. Hovered and selected things are brighter.
        let mut scene = self.preview.scene.clone().unwrap_or_default();
        // The course's own road is drawn: the plain one only while it bends.
        let own_road = self.doc.layout.is_course_road() && self.course.is_as_built();
        if own_road {
            scene.tris.retain(|t| t.color != crate::course_ui::ROAD);
        }
        // So is what is left of it beside normal points.
        if self.course.shows() {
            scene.tris.retain(|t| t.color != crate::scene::OWN_ROAD);
        }
        // And the plain road under an imported look, and the painted pads,
        // where the game's own art is drawn.
        let art = if self.view3d.show_textures == Some(false) && !self.road_is_textured() { Default::default() } else { self.road_art.shown() };
        if art.looks {
            scene.tris.retain(|t| t.color != crate::scene::LOOK_ROAD);
        }
        // A texture being dragged in: light up the surface it would cover.
        let mut highlight_key = 0u64;
        if matches!(self.asset_drag, Some(LibraryDrag { item: Dragged::Texture(_), .. }))
            && let Some(Some(surface)) = self.texture_target(ui.ctx())
        {
            let (from, to) = match surface {
                Surface::Road => (crate::scene::ROAD, [255, 240, 120, 255]),
                Surface::Barrier => (crate::scene::BARRIER, [255, 150, 230, 255]),
            };
            // Over the road with areas or a stretch marked: only they light
            // up, since only they would be painted.
            let targets = if surface == Surface::Road { self.paint_targets() } else { Vec::new() };
            if targets.is_empty() {
                for tri in scene.tris.iter_mut().filter(|t| t.color == from || (surface == Surface::Road && [crate::scene::GROUND, crate::scene::LOOK_ROAD].contains(&t.color))) {
                    tri.color = to;
                }
                highlight_key = if surface == Surface::Road { 0x51 } else { 0xB4 };
            } else {
                scene.lines.extend(self.target_lines(&targets));
                self.status = format!("release: this texture on the {} marked area(s) only", targets.len());
            }
        }
        scene.tris.extend(self.object_tris());
        // A model being dragged in from the library, or armed as Stamp Brush, where it would land.
        let mut ghost_key = 0u64;
        if let Some(LibraryDrag { item: Dragged::Model(asset), replace: false }) = self.asset_drag.clone()
            && let Some((Some(at), _)) = self.drop_target(ui.ctx())
            && let Some(mesh) = self.library.as_mut().and_then(|l| l.mesh(&asset))
        {
            scene.tris.extend(placed_tris(&mesh, at, 0.0, 1.0, Some([255, 255, 255])));
            ghost_key = 0xD00D ^ (at[0].round() as i64 as u64).wrapping_mul(31) ^ (at[2].round() as i64 as u64).wrapping_mul(1_000_003) ^ (at[1].round() as i64 as u64);
        } else if let Some(stamp) = self.stamp.clone()
            && let Some((Some(mut at), _)) = self.drop_target(ui.ctx())
            && let Some(mesh) = self.library.as_mut().and_then(|l| l.mesh(&stamp.asset))
        {
            let mut yaw = stamp.yaw;
            if stamp.align_road
                && let Some(pos) = response.hover_pos()
                && let Some(RoadAt::Lap(spot)) = self.road_spot(local(pos), size)
                && let Some(sec) = self.samples().and_then(|t| t.0.cross_section(spot.distance))
            {
                at[1] = sec.centre[1];
                yaw += sec.forward[0].atan2(sec.forward[2]).to_degrees();
            }
            scene.tris.extend(placed_tris(&mesh, at, yaw, stamp.scale, Some([110, 210, 255])));
            ghost_key = 0x57A9
                ^ (at[0].round() as i64 as u64).wrapping_mul(31)
                ^ (at[2].round() as i64 as u64).wrapping_mul(1_000_003)
                ^ (yaw.round() as i64 as u64).wrapping_mul(97)
                ^ ((stamp.scale * 100.0).round() as u64).wrapping_mul(131);
        }
        let (selected, hovered_effect) = (
            self.doc.selected().to_vec(),
            if let Some(Hover::Effect(e)) = self.hover { Some(e) } else { self.view3d.timeline_hover },
        );
        // Items breaking a rule (the timeline's red items) are outlined red.
        let broken: Vec<(EffectRef, String)> = (lap > 0.0)
            .then(|| timeline::build_with(&self.doc.layout, lap, &self.route_lengths()))
            .map(|t| t.paths.iter().flat_map(|p| &p.lanes).flat_map(|l| &l.items).filter_map(|i| Some((i.id, i.error.clone()?))).collect())
            .unwrap_or_default();
        if let Some(Hover::Effect(id)) = self.hover
            && let Some((_, error)) = broken.iter().find(|(b, _)| *b == id)
        {
            response.clone().on_hover_text_at_pointer(format!("⚠ {error}"));
        }
        let mut outlines = Vec::new();
        for (effect, tris) in self.effect_groups() {
            if !art.has(*effect) {
                scene.tris.extend_from_slice(tris);
            }
            let color = if selected.contains(effect) {
                [255, 255, 255, 255]
            } else if Some(*effect) == hovered_effect {
                [255, 255, 255, 140]
            } else if broken.iter().any(|(id, _)| id == effect) {
                [255, 70, 70, 255]
            } else {
                continue;
            };
            outlines.extend(outline(tris).into_iter().map(|(a, b)| Line { a, b, color }));
        }
        // Tubes and rail stretches have no pad to outline: their road edges are.
        if let Some(track) = self.samples() {
            for id in crate::items::all(&self.doc.layout).into_iter().filter(|id| matches!(id, EffectRef::Section(_) | EffectRef::Rail(_) | EffectRef::Profile(_))) {
                let color = if selected.contains(&id) {
                    [255, 255, 255, 255]
                } else if Some(id) == hovered_effect {
                    [255, 255, 255, 140]
                } else if broken.iter().any(|(b, _)| *b == id) {
                    [255, 70, 70, 255]
                } else {
                    continue;
                };
                if let Some(c) = crate::items::clip(&self.doc.layout, id) {
                    outlines.extend(view3d::span_outline(&track.1, c.span().0, c.span().1, color));
                }
            }
            for (k, line) in self.route_lines(&track.1) {
                let id = EffectRef::Branch(k);
                let color = if selected.contains(&id) {
                    [255, 150, 60, 255]
                } else if Some(id) == hovered_effect {
                    [255, 200, 140, 255]
                } else if broken.iter().any(|(b, _)| *b == id) {
                    [255, 70, 70, 255]
                } else if self.doc.layout.branches[k].hidden {
                    [120, 120, 120, 160]
                } else {
                    [255, 150, 60, 150]
                };
                outlines.extend(line.windows(2).map(|w| Line { a: w[0], b: w[1], color }));
            }
            // Route B's edges, as the generator lays them.
            for route in live_routes(&self.preview.routes, &self.doc.layout) {
                let (k, samples) = (route.k, &route.samples);
                let id = EffectRef::Branch(k);
                let color = if selected.contains(&id) {
                    [255, 150, 60, 255]
                } else if Some(id) == hovered_effect {
                    [255, 200, 140, 255]
                } else if broken.iter().any(|(b, _)| *b == id) {
                    [255, 70, 70, 255]
                } else {
                    [255, 150, 60, 110]
                };
                for side in 0..2 {
                    outlines.extend(samples.windows(2).filter(|w| w[0].rim.len() == 2 && w[1].rim.len() == 2).map(|w| Line { a: w[0].rim[side], b: w[1].rim[side], color }));
                }
            }
            if self.view3d.show_nodes {
                outlines.extend(view3d::ticks_across(&track.1, &self.preview.markers.nodes, [150, 150, 170, 200]));
            }
        }
        // The branch being drawn: fork → points → pointer.
        if let (Some(draw), Some(track)) = (&self.draw, self.samples()) {
            let color = [120, 220, 255, 255];
            let mut line: Vec<V3> = draw.fork.and_then(|d| view3d::road_frame(&track.1, d)).map(|f| vec![f.0]).unwrap_or_default();
            line.extend(draw.points.iter().map(|p| [p.x, p.y, p.z]));
            if let Some(pos) = response.hover_pos()
                && let Some(&last) = line.last()
                && let Some(hit) = self.plane_hit(size, local(pos), last)
            {
                line.push(hit);
            }
            outlines.extend(line.windows(2).map(|w| Line { a: w[0], b: w[1], color }));
        }
        let n = points.len();
        for i in 0..if lap_open { n.saturating_sub(1) } else { n } {
            scene.lines.push(Line { a: points[i], b: points[(i + 1) % n], color: [255, 255, 255, 120] });
        }
        for (r, road) in self.doc.layout.roads.iter().enumerate() {
            let n = road.points.len();
            let at = |i: usize| [road.points[i].x, road.points[i].y, road.points[i].z];
            let color = if self.whole_road == Some(r) { [255, 210, 60, 255] } else { [150, 200, 255, 120] };
            for i in 0..if road.closed { n } else { n.saturating_sub(1) } {
                scene.lines.push(Line { a: at(i), b: at((i + 1) % n), color });
            }
        }
        scene.lines.extend(outlines);
        // A road selected whole: where it would join the lap (green), and
        // below, the lap points it would replace (red rings).
        let splice = self.whole_road.and_then(|r| Some((r, self.splice_of(r).ok()?)));
        if let Some((r, plan)) = &splice {
            let road = &self.doc.layout.roads[*r].points;
            let (first, last) = if plan.reversed { (road[road.len() - 1], road[0]) } else { (road[0], road[road.len() - 1]) };
            let green = [120, 255, 160, 255];
            scene.lines.push(Line { a: plan.entry, b: [first.x, first.y, first.z], color: green });
            scene.lines.push(Line { a: [last.x, last.y, last.z], b: plan.exit, color: green });
            // The lap it would replace, in red.
            if let Some(track) = self.samples() {
                scene.lines.extend(view3d::span_outline(&track.1, plan.from, plan.to, [255, 80, 80, 255]));
            }
        }
        // The marked stretch, and the timeline's cursor across the road:
        // the lap's, and those of the route B the timeline shows.
        let mut marks = |samples: &[RoadSample], range: Option<(f32, f32)>, cursor: Option<f32>| {
            if let Some((from, to)) = range {
                scene.lines.extend(view3d::span_outline(samples, from, to, [80, 200, 255, 255]));
            }
            if let Some(cursor) = cursor
                && let Some(sample) = samples.iter().min_by(|a, b| (a.distance - cursor).abs().total_cmp(&(b.distance - cursor).abs()))
            {
                let edge = |side: f32| {
                    let r = sample.half_width * 1.15 * side;
                    [sample.centre[0] + sample.right[0] * r, sample.centre[1] + sample.right[1] * r + 1.0, sample.centre[2] + sample.right[2] * r]
                };
                scene.lines.push(Line { a: edge(-1.0), b: edge(1.0), color: [255, 160, 40, 255] });
            }
        };
        if let Some(track) = self.samples() {
            marks(&track.1, self.timeline.range, self.timeline.cursor);
        }
        if let Some(k) = self.timeline.route
            && let Some(route) = live_routes(&self.preview.routes, &self.doc.layout).find(|route| route.k == k)
        {
            let fork = route.span.0;
            let (cursor, range) = (self.timeline.route_cursor, self.timeline.route_range);
            marks(&route.samples, range.map(|(from, to)| (from - fork, to - fork)), cursor.map(|c| c - fork));
        }
        // How the road is drawn is marked in Texture mode only.
        if self.mode == commands::Mode::Texture && !self.studio_open {
            scene.lines.extend(self.paint_lines());
            scene.lines.extend(self.look_lines());
            scene.lines.extend(self.design_lines());
            scene.lines.extend(self.piece_lines());
        }
        scene.lines.extend(self.area_lines());
        scene.lines.extend(self.cursor_across_lines());
        // The Shapes window's piece, as the road would run with it.
        let ghost = self.shapes_ghost(self.shapes_preview);
        scene.lines.extend(ghost);
        let guides = self.guides;
        // The grid goes under everything: the road covers it.
        self.paint_grid(painter, rect, guides);
        if self.gl.failed() {
            PainterRenderer.draw(painter, rect, &self.camera, &scene);
        } else {
            // The scene's triangles change with the preview and the layout only.
            let key = u64::from(own_road) ^ art.key() ^ self.doc.revision().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.preview.scenes ^ self.mesh_revision.wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
                ^ objects_key(&self.objects)
                ^ self.moving_tris_key().wrapping_mul(0x1656_67B1_9E37_79F9)
                ^ ghost_key
                ^ highlight_key.wrapping_mul(0x9E37_79B9);
            self.gl.set(key, &scene.tris);
            // What is behind the sky's models, and the distance fog.
            let atmo_gl = if self.view3d.show_skybox {
                let black = self.sky_is_black_behind();
                self.live_atmosphere().map(|mut atmo| {
                    if black {
                        (atmo.sky_zenith, atmo.sky_horizon, atmo.sky_ground) = ([0.0; 3], [0.0; 3], [0.0; 3]);
                    }
                    atmo
                })
            } else {
                None
            };
            painter.add(self.gl.callback_with_atmosphere(rect, &self.camera, atmo_gl));
            if self.view3d.show_skybox {
                self.paint_sky(painter, rect);
            }
            let fog = self.live_atmosphere();
            let seconds = self.view3d.texture_clock;
            self.course.paint(painter, rect, &self.camera, fog, seconds);
            // Real textures on placed 3D objects (retail models & .glb scenery) in all modes;
            // Texture mode shows the road through them, so there it goes over them.
            let through = self.mode == commands::Mode::Texture;
            if through {
                self.textured_objects(painter, rect);
            }
            // Textured road preview: see `road_is_textured`.
            if self.road_is_textured() {
                self.textured_road(painter, rect);
            }
            if !through {
                self.textured_objects(painter, rect);
            }
            // Last: much of it is seen through, as in the game.
            if art != Default::default() {
                let fog = self.live_atmosphere();
                self.road_art.paint(painter, rect, &self.camera, fog, seconds, if through { super::designer::HIDDEN_ROAD } else { 0.0 });
            }
            self.tick_textures(painter.ctx());
            PainterRenderer::draw_lines(painter, rect, &self.camera, &scene);
        }
        let sim_samples = self.view3d.sim.is_some().then(|| self.samples()).flatten();
        let sim_action = if let Some(sim) = &mut self.view3d.sim {
            let road_samples = sim_samples.as_deref().map_or(&[][..], |t| &t.1);
            let lap_len = road_samples.last().map_or(1000.0, |s| s.distance);
            crate::simulate::paint_sim(
                painter,
                rect,
                &self.camera,
                sim,
                road_samples,
                &self.doc.layout.ai_line.points,
            );
            crate::simulate::paint_sim_hud(
                ui.ctx(),
                rect,
                sim,
                &self.doc.layout.ai_line,
                lap_len,
            )
        } else {
            crate::simulate::SimHudAction::None
        };
        match sim_action {
            crate::simulate::SimHudAction::None => {}
            crate::simulate::SimHudAction::Restart => self.restart_sim(),
            crate::simulate::SimHudAction::SwitchPack(pack) => self.switch_sim_pack(pack),
            crate::simulate::SimHudAction::Stop => self.toggle_sim(),
            crate::simulate::SimHudAction::SetAiLine(next) => {
                let result = self.doc.set_ai_line(next);
                self.edited(result);
            }
        }
        self.pointer = ui.ctx().pointer_latest_pos().filter(|p| rect.contains(*p)).map(local);
        self.pointer_lap = response.hover_pos().and_then(|pos| match self.road_spot(local(pos), size) {
            Some(RoadAt::Lap(at)) => Some(at.distance),
            _ => None,
        });
        // The mode's colour as a thin line round the view (View options; off by default).
        if view3d::mode_border(ui.ctx()) {
            painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.5_f32, self.mode.colour().gamma_multiply(0.7)), egui::StrokeKind::Inside);
        }
        self.paint_markers(painter, rect, guides);
        self.paint_stems(painter, rect, guides);
        self.paint_compass(painter, rect, guides);
        self.paint_coords(painter, rect, response.hover_pos(), guides);
        self.paint_quick_popups(ui.ctx());
        if self.view3d.sim.is_none() {
            self.draw_active_brush_hud(ui.painter(), rect);
        }
        // Where the pointer is on the road (the coordinates guide says more).
        if self.drag.is_none()
            && !guides.coords
            && let Some(pos) = response.hover_pos()
            && let Some(at) = self.road_spot(local(pos), size)
        {
            let text = match at {
                RoadAt::Lap(p) => format!("lap {:.0} · across {}", p.distance, crate::kit::across(p.lateral)),
                RoadAt::Route(k, p) => format!("branch B{} {:.0} · across {}", k + 1, p.distance, crate::kit::across(p.lateral)),
            };
            painter.text(
                pos + egui::vec2(14.0, 14.0),
                egui::Align2::LEFT_TOP,
                text,
                crate::theme::small(painter.ctx()),
                egui::Color32::from_gray(210),
            );
        }
        if self.studio_open {
            self.studio_paint(ui, painter, rect, size);
            return;
        }
        if let Some(Drag::Marquee { from, to, .. }) = &self.drag {
            let r = egui::Rect::from_two_pos(*from, *to);
            painter.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(120, 170, 255, 30));
            painter.rect_stroke(r, 0.0, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 170, 255)), egui::StrokeKind::Inside);
        }
        let at = |p: [f32; 2]| rect.min + egui::vec2(p[0], p[1]);
        let highlight = egui::Color32::from_rgb(255, 210, 60);
        let gap_anchors = crate::layout_doc::gap_anchors(&self.doc.layout);
        let gap_nodes: Vec<usize> = (0..self.doc.layout.gaps.len()).flat_map(|k| self.doc.gap_nodes(k)).collect();
        for (i, p) in points.iter().enumerate() {
            if let Some((px, _)) = self.camera.project(*p, size) {
                let selected = self.doc.selection() == Some(i) || self.group.as_ref().is_some_and(|g| g.road == RoadId::Lap && g.points.contains(&i));
                let color = if i == start { egui::Color32::from_rgb(90, 230, 120) } else { egui::Color32::WHITE };
                if let Some(&(k, _, _)) = gap_anchors.iter().find(|a| a.2 == i) {
                    // A road end at a gap: black in an orange ring (green: releasing closes the gap).
                    let ring = if self.gap_closing == Some(k) { egui::Color32::from_rgb(120, 255, 160) } else { egui::Color32::from_rgb(255, 150, 60) };
                    let lit = selected || self.hover == Some(Hover::Point(PointRef::Main(i)));
                    painter.circle_filled(at(px), if lit { 6.5 } else { 5.0 }, if lit { egui::Color32::WHITE } else { egui::Color32::from_rgb(40, 28, 16) });
                    painter.circle_stroke(at(px), if lit { 9.0 } else { 7.5 }, egui::Stroke::new(2.0_f32, ring));
                    if selected {
                        painter.circle_stroke(at(px), 12.0, egui::Stroke::new(1.5_f32, highlight));
                    }
                    continue;
                }
                if gap_nodes.contains(&i) {
                    // A node in a gap: no road at it, it shapes the way across.
                    let lit = selected || self.hover == Some(Hover::Point(PointRef::Main(i)));
                    painter.circle_stroke(at(px), if lit { 6.5 } else { 5.0 }, egui::Stroke::new(1.5_f32, if lit { egui::Color32::WHITE } else { egui::Color32::from_gray(150) }));
                    if selected {
                        painter.circle_stroke(at(px), 10.0, egui::Stroke::new(2.0_f32, highlight));
                    }
                    continue;
                }
                painter.circle_filled(at(px), if selected { 7.0 } else { 4.5 }, color);
                if selected {
                    painter.circle_stroke(at(px), 10.0, egui::Stroke::new(2.0_f32, highlight));
                } else if self.hover == Some(Hover::Point(PointRef::Main(i))) {
                    painter.circle_stroke(at(px), 8.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE));
                }
            }
        }
        if let Some((_, plan)) = &splice {
            for spot in [plan.entry, plan.exit] {
                if let Some((px, _)) = self.camera.project(spot, size) {
                    painter.circle_stroke(at(px), 9.0, egui::Stroke::new(2.5_f32, egui::Color32::from_rgb(120, 255, 160)));
                }
            }
        }
        let picked_route = self.doc.route_point();
        for (k, i, p) in self.route_points() {
            if let Some((px, _)) = self.camera.project(p, size) {
                let selected = picked_route == Some((k, i));
                let hidden = self.doc.layout.branches[k].hidden;
                let color = if hidden { egui::Color32::from_gray(140) } else { egui::Color32::from_rgb(255, 150, 60) };
                painter.circle_filled(at(px), if selected { 7.0 } else { 4.5 }, color);
                if selected {
                    painter.circle_stroke(at(px), 10.0, egui::Stroke::new(2.0_f32, highlight));
                } else if self.hover == Some(Hover::Point(PointRef::Route(k, i))) {
                    painter.circle_stroke(at(px), 8.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE));
                }
            }
        }
        if let Some(draw) = &self.draw {
            for p in &draw.points {
                if let Some((px, _)) = self.camera.project([p.x, p.y, p.z], size) {
                    painter.circle_filled(at(px), 5.0, egui::Color32::from_rgb(120, 220, 255));
                }
            }
            self.draw_box(painter, rect, draw.step());
        }
        self.paint_bookmarks(painter, rect);
        // A gap end that is not a control point: its own ringed node.
        for (k, far, p) in self.loose_gap_ends() {
            if let Some((px, _)) = self.camera.project(p, size) {
                let lit = self.hover == Some(Hover::GapEnd(k, far)) || matches!(self.drag, Some(Drag::GapEnd { k: dk, far: dfar }) if (dk, dfar) == (k, far));
                // Green while releasing would close the gap.
                let orange = if self.gap_closing == Some(k) { egui::Color32::from_rgb(120, 255, 160) } else { egui::Color32::from_rgb(255, 150, 60) };
                let centre = rect.min + egui::vec2(px[0], px[1]);
                painter.circle_filled(centre, if lit { 6.5 } else { 5.0 }, if lit { egui::Color32::WHITE } else { egui::Color32::from_rgb(40, 28, 16) });
                painter.circle_stroke(centre, if lit { 9.0 } else { 7.5 }, egui::Stroke::new(2.0_f32, orange));
            }
        }
        // The ends of what is selected: a bar across the road, a knob at each edge.
        for (id, grip, edges) in self.item_ends() {
            let lit = self.hover == Some(Hover::ItemEnd(id, grip)) || matches!(&self.drag, Some(Drag::ItemEnd { id: did, grip: dgrip, .. }) if (*did, *dgrip) == (id, grip));
            let blue = egui::Color32::from_rgb(110, 200, 255);
            let ends = edges.map(|p| self.camera.project(p, size).map(|(px, _)| rect.min + egui::vec2(px[0], px[1])));
            if let [Some(a), Some(b)] = ends {
                painter.line_segment([a, b], egui::Stroke::new(if lit { 3.0_f32 } else { 2.0 }, blue));
            }
            for centre in ends.into_iter().flatten() {
                let r = if lit { 6.5 } else { 5.0 };
                painter.rect(egui::Rect::from_center_size(centre, egui::Vec2::splat(r * 2.0)), 2.0, if lit { egui::Color32::WHITE } else { egui::Color32::from_rgb(14, 30, 44) }, egui::Stroke::new(2.0_f32, blue), egui::StrokeKind::Middle);
            }
        }
        // The ends of a branch road's gaps: the same ringed black nodes.
        for (k, i, far, p) in self.route_gap_ends() {
            if let Some((px, _)) = self.camera.project(p, size) {
                let lit = self.hover == Some(Hover::RouteGapEnd(k, i, far)) || matches!(self.drag, Some(Drag::RouteGapEnd { k: dk, i: di, far: dfar }) if (dk, di, dfar) == (k, i, far));
                let orange = if self.route_gap_closing == Some((k, i)) { egui::Color32::from_rgb(120, 255, 160) } else { egui::Color32::from_rgb(255, 150, 60) };
                let centre = rect.min + egui::vec2(px[0], px[1]);
                painter.circle_filled(centre, if lit { 6.5 } else { 5.0 }, if lit { egui::Color32::WHITE } else { egui::Color32::from_rgb(40, 28, 16) });
                painter.circle_stroke(centre, if lit { 9.0 } else { 7.5 }, egui::Stroke::new(2.0_f32, orange));
            }
        }
        let hovered_road_point = if let Some(Hover::Point(PointRef::Road(r, i))) = self.hover { Some((r, i)) } else { None };
        self.paint_roads(painter, rect, size, hovered_road_point, response.hover_pos().map(local));
        // Visible drop-shadow stems for selected objects down to the nearest road surface / ground.
        if !self.objects.is_empty() {
            let road_samples = self.samples().map(|t| t.1.clone());
            let stem_col = egui::Color32::from_rgba_unmultiplied(110, 225, 255, 200);
            for &id in &self.objects {
                for [a, b] in self.course.outline(&self.doc.layout, id) {
                    if let (Some((a, _)), Some((b, _))) = (self.camera.project(a, size), self.camera.project(b, size)) {
                        painter.line_segment([at(a), at(b)], egui::Stroke::new(1.5_f32, stem_col));
                    }
                }
                if let Some((_, pos, _, _, hidden)) = object_asset(&self.doc.layout, id)
                    && !hidden
                {
                    let (base, height) = if let Some(ref rs) = road_samples
                        && let Some(rc) = crate::object_xform::world_to_road(pos, 0.0, rs)
                    {
                        (rc.surface_pos, rc.h)
                    } else {
                        ([pos[0], 0.0, pos[2]], pos[1])
                    };
                    if let (Some((a, _)), Some((b, _))) =
                        (self.camera.project(pos, size), self.camera.project(base, size))
                    {
                        let (pa, pb) = (at(a), at(b));
                        painter.line_segment([pa, pb], egui::Stroke::new(1.5_f32, stem_col));
                        painter.circle_stroke(pb, 6.0, egui::Stroke::new(1.5_f32, stem_col));
                        painter.circle_filled(pb, 2.5, stem_col);
                        if height.abs() > 1.0 {
                            let mid = egui::pos2((pa.x + pb.x) * 0.5 + 8.0, (pa.y + pb.y) * 0.5);
                            painter.text(
                                mid,
                                egui::Align2::LEFT_CENTER,
                                format!("H {:+.0}u", height),
                                crate::theme::small(painter.ctx()),
                                stem_col,
                            );
                        }
                    }
                }
            }
        }
        if let Some(g) = &gizmo {
            let active = match (&self.drag, self.hover) {
                (Some(Drag::Axis { drag, .. }), _) => Some(Handle::Axis(drag.axis())),
                (Some(Drag::Bank { .. }), _) => Some(Handle::Bank),
                (Some(Drag::WholeRoad { how: WholeDrag::Axis(drag), .. }), _) => Some(Handle::Axis(drag.axis())),
                (Some(Drag::WholeRoad { how: WholeDrag::Turn(_), .. }), _) => Some(Handle::Bank),
                (Some(Drag::Group { how: WholeDrag::Axis(drag), .. }), _) => Some(Handle::Axis(drag.axis())),
                (Some(Drag::Group { how: WholeDrag::Turn(_), .. }), _) => Some(Handle::Bank),
                (Some(Drag::ObjectGizmo { handle, .. }), _) => Some(*handle),
                (None, Some(Hover::Handle(handle))) => Some(handle),
                _ => None,
            };
            let lit = |c: egui::Color32, on: bool| if on { c.lerp_to_gamma(egui::Color32::WHITE, 0.45) } else { c };
            let colors = [egui::Color32::RED, egui::Color32::GREEN, egui::Color32::from_rgb(80, 140, 255)];
            // Plane translation squares (XY, XZ, YZ) and uniform Scale diamond on object gizmo.
            if g.object_handles {
                for (a, b, col) in [
                    (0, 2, egui::Color32::from_rgba_unmultiplied(80, 220, 120, 95)),
                    (0, 1, egui::Color32::from_rgba_unmultiplied(100, 160, 255, 95)),
                    (1, 2, egui::Color32::from_rgba_unmultiplied(255, 110, 110, 95)),
                ] {
                    let on = active == Some(Handle::Plane(a, b));
                    let pts: Vec<egui::Pos2> = g
                        .plane_quad(a, b)
                        .into_iter()
                        .filter_map(|p| self.camera.project(p, size))
                        .map(|(px, _)| at(px))
                        .collect();
                    if pts.len() == 4 {
                        let fill = if on { col.lerp_to_gamma(egui::Color32::WHITE, 0.5) } else { col };
                        painter.add(egui::Shape::convex_polygon(
                            pts,
                            fill,
                            egui::Stroke::new(if on { 2.0_f32 } else { 1.0_f32 }, lit(fill, on)),
                        ));
                    }
                }
                if let Some((sp, _)) = self.camera.project(g.scale_handle_pos(), size) {
                    let on = active == Some(Handle::Scale);
                    let c = at(sp);
                    let r = if on { 7.5_f32 } else { 5.5_f32 };
                    let diamond = vec![
                        egui::pos2(c.x, c.y - r),
                        egui::pos2(c.x + r, c.y),
                        egui::pos2(c.x, c.y + r),
                        egui::pos2(c.x - r, c.y),
                    ];
                    let col = lit(egui::Color32::from_rgb(235, 120, 255), on);
                    painter.add(egui::Shape::convex_polygon(
                        diamond,
                        col,
                        egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                    ));
                }
            }
            if let Some((o, _)) = self.camera.project(g.origin, size) {
                for (axis, color) in colors.iter().enumerate() {
                    let on = active == Some(Handle::Axis(axis));
                    if let Some((e, _)) = self.camera.project(g.axis_end(axis), size) {
                        let width = if on { 5.0_f32 } else { 3.0 };
                        painter.arrow(at(o), at(e) - at(o), egui::Stroke::new(width, lit(*color, on)));
                    }
                }
            }
            let ring: Vec<egui::Pos2> =
                g.ring_points(48).into_iter().filter_map(|p| self.camera.project(p, size)).map(|(px, _)| at(px)).collect();
            if ring.len() > 2 {
                let on = active == Some(Handle::Bank);
                let mut closed = ring.clone();
                closed.push(ring[0]);
                let width = if on { 4.0_f32 } else { 2.0 };
                painter.add(egui::Shape::line(closed, egui::Stroke::new(width, lit(highlight, on))));
            }
            // Vertical pitch rotation ring on object gizmos (cyan).
            if g.object_handles {
                let pring: Vec<egui::Pos2> = g
                    .pitch_ring_points(48)
                    .into_iter()
                    .filter_map(|p| self.camera.project(p, size))
                    .map(|(px, _)| at(px))
                    .collect();
                if pring.len() > 2 {
                    let on = active == Some(Handle::Pitch);
                    let mut closed = pring.clone();
                    closed.push(pring[0]);
                    let width = if on { 4.0_f32 } else { 2.0 };
                    let pitch_col = egui::Color32::from_rgb(80, 220, 255);
                    painter.add(egui::Shape::line(closed, egui::Stroke::new(width, lit(pitch_col, on))));
                }
            }
        }
    }
}
