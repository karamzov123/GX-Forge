//! An area of road: a rectangle on the road surface, some way along and
//! only part of the way across (Ctrl+drag on the road in the 3D view).
//! It is drawn on the road, and its right-click menu fills it — pads and
//! surfaces exactly its size — or selects what lies in it.

use super::TrackTab;
use crate::branch_edit::live_routes;
use crate::items::Clip;
use crate::layout_doc::EffectRef;
use crate::pick::RoadPosition;
use crate::scene::Line;
use eframe::egui;
use gx_track::generate::{DashPlate, RailSection, Rails, RecoverStrip, RoadSample, Side, SurfacePatch};

/// The smallest area kept: shorter or narrower drags mark nothing.
const LEAST_LONG: f32 = 4.0;
const LEAST_ACROSS: f32 = 0.04;
/// A boost pad's usual size: a filled area is covered edge to edge with
/// pads about this big.
const PAD: f32 = 20.0;
/// The most boost pads one fill adds (a bigger area gets bigger pads).
const MOST_PADS: usize = 256;

/// A rectangle of road: `from`..`to` along the lap road (or along branch
/// `route`'s road from its fork), `left`..`right` across it (−1 the left
/// edge … +1 the right edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Area {
    pub route: Option<usize>,
    pub from: f32,
    pub to: f32,
    pub left: f32,
    pub right: f32,
}

impl Area {
    /// The rectangle between two road positions on the same road; `None`
    /// when it is too small to be meant.
    pub fn between(route: Option<usize>, a: RoadPosition, b: RoadPosition) -> Option<Area> {
        let area = Area {
            route,
            from: a.distance.min(b.distance),
            to: a.distance.max(b.distance),
            left: a.lateral.min(b.lateral).clamp(-1.0, 1.0),
            right: a.lateral.max(b.lateral).clamp(-1.0, 1.0),
        };
        (area.to - area.from >= LEAST_LONG && area.right - area.left >= LEAST_ACROSS).then_some(area)
    }

    pub fn holds(&self, route: Option<usize>, at: RoadPosition) -> bool {
        self.route == route && (self.from..=self.to).contains(&at.distance) && (self.left..=self.right).contains(&at.lateral)
    }

    /// Its middle across the road, as a pad's `lateral`.
    fn lateral(&self) -> f32 {
        (self.left + self.right) / 2.0
    }

    /// Whether an item `from`..`to` along and `left`..`right` across lies in it.
    fn meets(&self, from: f32, to: f32, left: f32, right: f32) -> bool {
        from <= self.to && to >= self.from && left <= self.right && right >= self.left
    }
}

impl TrackTab {
    /// The samples of the road an area lies on.
    fn area_samples(&self, route: Option<usize>) -> Option<Vec<RoadSample>> {
        match route {
            None => self.samples().map(|track| track.1.clone()),
            Some(k) => live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k).map(|r| r.samples.clone()),
        }
    }

    /// The road's half width at the middle of `area`.
    pub(super) fn area_half_width(&self, area: &Area) -> Option<f32> {
        let samples = self.area_samples(area.route)?;
        let middle = (area.from + area.to) / 2.0;
        samples.iter().min_by(|a, b| (a.distance - middle).abs().total_cmp(&(b.distance - middle).abs())).map(|s| s.half_width)
    }

    /// The marked areas' outlines on the road.
    pub(super) fn area_lines(&self) -> Vec<Line> {
        self.areas.iter().flat_map(|area| self.one_area_lines(area)).collect()
    }

    /// Where a texture dropped on the road goes instead of the whole road:
    /// the marked areas (on the lap road or a branch's), else the marked
    /// stretch of either (its whole width). Empty: the whole road.
    pub(super) fn paint_targets(&self) -> Vec<Area> {
        if !self.areas.is_empty() {
            return self.areas.clone();
        }
        if let Some((k, from, to)) = self.route_stretch() {
            return vec![Area { route: Some(k), from, to, left: -1.0, right: 1.0 }];
        }
        match self.timeline.range {
            Some((from, to)) if self.timeline.route.is_none() => vec![Area { route: None, from, to, left: -1.0, right: 1.0 }],
            _ => Vec::new(),
        }
    }

    /// The outlines of `areas`, bright: where a dragged texture would land.
    pub(super) fn target_lines(&self, areas: &[Area]) -> Vec<Line> {
        areas.iter().flat_map(|area| self.hatched(area, [255, 240, 120])).collect()
    }

    /// The retail road looks on `road`, and how far along it from its
    /// first point their distances are counted from (the start line on
    /// the lap road).
    fn road_looks(&self, road: gx_track::roads::RoadId) -> (&[gx_track::layout::RoadLook], f32) {
        use gx_track::roads::RoadId;
        let layout = &self.doc.layout;
        match road {
            RoadId::Lap => {
                let origin = if layout.open { gx_track::layout::point_distances(&layout.points, false, layout.spline).and_then(|(d, _)| d.get(layout.start).copied()).unwrap_or(0.0) as f32 } else { 0.0 };
                (&layout.looks, origin)
            }
            RoadId::Free(i) => (layout.roads.get(i).map_or(&[], |r| r.items.looks.as_slice()), 0.0),
        }
    }

    /// The look drawn at `along` (from `road`'s first point; on a closed
    /// lap, from the start line).
    pub(super) fn look_at(&self, road: gx_track::roads::RoadId, along: f32) -> Option<usize> {
        let (looks, origin) = self.road_looks(road);
        looks.iter().position(|look| !look.hidden && (look.span().0..=look.span().1).contains(&(along - origin)))
    }

    /// "Remove the look" for the spot `along` of `road`, when one is drawn there.
    pub(super) fn look_menu(&mut self, ui: &mut egui::Ui, road: gx_track::roads::RoadId, along: f32, result: &mut Option<Result<(), String>>) {
        let Some(index) = self.look_at(road, along) else { return };
        let look = self.road_looks(road).0[index].clone();
        let name = crate::asset_browser::stage_label(look.stage);
        ui.separator();
        ui.weak(format!("Drawn as {name}'s road ({:.0} – {:.0} of its lap{})", look.source_from, look.source_to, if look.reversed { ", back to front" } else { "" }));
        if ui.button("Remove this look").on_hover_text("The road stays as it is and is drawn plain again here; its course's trim, walls and lines go").clicked() {
            *result = Some(self.doc.remove_look(road, index));
        }
    }

    /// Every shown retail road look, outlined along its road's edges
    /// (its models are drawn in the game).
    pub(super) fn look_lines(&self) -> Vec<Line> {
        use gx_track::roads::RoadId;
        const COLOUR: [u8; 3] = [255, 170, 60];
        let mut lines = Vec::new();
        if !self.doc.layout.open {
            for look in self.doc.layout.looks.iter().filter(|l| !l.hidden) {
                lines.extend(self.outline(&Area { route: None, from: look.span().0, to: look.span().1, left: -1.0, right: 1.0 }, COLOUR));
            }
        }
        for plain in self.preview.plain.iter().filter(|p| !p.hidden) {
            if plain.road == RoadId::Lap && !self.doc.layout.open {
                continue;
            }
            let (looks, origin) = self.road_looks(plain.road);
            for look in looks.iter().filter(|l| !l.hidden) {
                let (from, to) = (look.span().0 + origin, look.span().1 + origin);
                let edge = |s: &gx_track::layout::PathSample, side: f32| -> [f32; 3] { std::array::from_fn(|k| s.position[k] + s.right[k] * s.width / 2.0 * side + s.up[k] * 1.2) };
                let inside: Vec<&gx_track::layout::PathSample> = plain.path.samples.iter().filter(|s| (from..=to).contains(&s.distance)).collect();
                let color = [COLOUR[0], COLOUR[1], COLOUR[2], 255];
                for pair in inside.windows(2) {
                    for side in [-1.0, 1.0] {
                        lines.push(Line { a: edge(pair[0], side), b: edge(pair[1], side), color });
                    }
                }
                for end in [inside.first(), inside.last()].into_iter().flatten() {
                    lines.push(Line { a: edge(end, -1.0), b: edge(end, 1.0), color });
                }
            }
        }
        lines
    }

    /// The painted areas of `route`'s road (`None`: the lap's).
    fn paint_on(&self, route: Option<usize>) -> &[gx_track::layout::Paint] {
        match route {
            None => &self.doc.layout.paint,
            Some(k) => self.doc.layout.branches.get(k).map_or(&[], |b| b.paint.as_slice()),
        }
    }

    /// The painted areas of the lap road and of the shown branches' roads,
    /// outlined.
    pub(super) fn paint_lines(&self) -> Vec<Line> {
        let shown = self.doc.layout.branches.iter().enumerate().filter(|(_, b)| !b.hidden).map(|(k, _)| Some(k));
        std::iter::once(None)
            .chain(shown)
            .flat_map(|route| self.paint_on(route).iter().filter(|p| !p.hidden).map(move |p| Area { route, from: p.from, to: p.to, left: p.left, right: p.right }))
            .flat_map(|area| self.outline(&area, [70, 220, 200]))
            .collect()
    }

    /// The painted areas that overlap `area`: its road and their places in
    /// that road's list ([`crate::layout_doc::LayoutDoc::remove_paint`]).
    pub(super) fn paint_in(&self, area: &Area) -> Vec<(Option<usize>, usize)> {
        self.paint_on(area.route).iter().enumerate().filter(|(_, p)| area.meets(p.from, p.to, p.left, p.right)).map(|(i, _)| (area.route, i)).collect()
    }

    fn one_area_lines(&self, area: &Area) -> Vec<Line> {
        self.outline(area, [255, 90, 200])
    }

    /// The border of `area` only: what is painted there stays in sight.
    pub(super) fn outline(&self, area: &Area, rgb: [u8; 3]) -> Vec<Line> {
        self.area_border(area, rgb, false)
    }

    /// The border of `area` with a few lines across: it reads as a filled patch.
    fn hatched(&self, area: &Area, rgb: [u8; 3]) -> Vec<Line> {
        self.area_border(area, rgb, true)
    }

    fn area_border(&self, area: &Area, rgb: [u8; 3], hatch: bool) -> Vec<Line> {
        let Some(samples) = self.area_samples(area.route) else { return Vec::new() };
        let color = [rgb[0], rgb[1], rgb[2], 255];
        let at = |s: &RoadSample, lateral: f32| {
            let r = s.half_width * lateral;
            [s.centre[0] + s.right[0] * r, s.centre[1] + s.right[1] * r + 1.2, s.centre[2] + s.right[2] * r]
        };
        let inside: Vec<&RoadSample> = samples.iter().filter(|s| (area.from..=area.to).contains(&s.distance)).collect();
        let mut lines = Vec::new();
        for pair in inside.windows(2) {
            for lateral in [area.left, area.right] {
                lines.push(Line { a: at(pair[0], lateral), b: at(pair[1], lateral), color });
            }
        }
        let every = (inside.len() / 12).max(1);
        for (n, s) in inside.iter().enumerate() {
            if n == 0 || n + 1 == inside.len() || (hatch && n % every == 0) {
                let faint = if n == 0 || n + 1 == inside.len() { color } else { [rgb[0], rgb[1], rgb[2], 110] };
                lines.push(Line { a: at(s, area.left), b: at(s, area.right), color: faint });
            }
        }
        lines
    }

    /// The cursor's place across its road: a short mark along the road there.
    pub(super) fn cursor_across_lines(&self) -> Vec<Line> {
        let Some((route, lateral)) = self.cursor_across else { return Vec::new() };
        let cursor = match route {
            None if self.timeline.route.is_none() => self.timeline.cursor,
            Some(k) if self.timeline.route == Some(k) => self.route_cursor().map(|(_, fork, _, at)| at - fork),
            _ => None,
        };
        let (Some(cursor), Some(samples)) = (cursor, self.area_samples(route)) else { return Vec::new() };
        let Some(n) = (0..samples.len()).min_by(|&a, &b| (samples[a].distance - cursor).abs().total_cmp(&(samples[b].distance - cursor).abs())) else { return Vec::new() };
        let at = |s: &RoadSample| {
            let r = s.half_width * lateral;
            [s.centre[0] + s.right[0] * r, s.centre[1] + s.right[1] * r + 1.4, s.centre[2] + s.right[2] * r]
        };
        let (a, b) = (n.saturating_sub(1), (n + 1).min(samples.len() - 1));
        vec![Line { a: at(&samples[a]), b: at(&samples[b]), color: [255, 255, 255, 255] }]
    }

    /// A boost pad or surface patch just added at the cursor goes where
    /// across the road the cursor was put (the selected item, on that road).
    pub(super) fn put_across_at_cursor(&mut self) {
        let Some((route, lateral)) = self.cursor_across else { return };
        let Some(id) = self.doc.effect() else { return };
        if id.branch() != route {
            return;
        }
        let moved = match crate::items::clip(&self.doc.layout, id) {
            Some(Clip::Dash(pad)) => Clip::Dash(DashPlate { lateral, ..pad }),
            Some(Clip::Surface(patch)) => Clip::Surface(SurfacePatch { lateral, ..patch }),
            _ => return,
        };
        let _ = self.doc.set_item(id, moved);
        self.doc.select_effect(Some(id));
    }

    /// What lies in `area`: the pads and surface patches of its road that
    /// overlap it along and across.
    pub(super) fn area_items(&self, area: &Area) -> Vec<EffectRef> {
        let Some(half) = self.area_half_width(area) else { return Vec::new() };
        let half = half.max(1.0);
        let effects = match area.route {
            None => &self.doc.layout.effects,
            Some(k) => match self.doc.layout.branches.get(k) {
                Some(branch) => &branch.effects,
                None => return Vec::new(),
            },
        };
        let id = |lap: fn(usize) -> EffectRef, route: fn(usize, usize) -> EffectRef, i: usize| area.route.map_or(lap(i), |k| route(k, i));
        let mut items = Vec::new();
        for (i, pad) in effects.dash.iter().enumerate() {
            let w = pad.width / 2.0 / half;
            if area.meets(pad.at - pad.length / 2.0, pad.at + pad.length / 2.0, pad.lateral - w, pad.lateral + w) {
                items.push(id(EffectRef::Dash, EffectRef::RouteDash, i));
            }
        }
        for (i, strip) in effects.recover.iter().enumerate() {
            let lanes = gx_track::generate::recover_lanes(strip, half);
            if lanes.iter().any(|&(l, r)| area.meets(strip.from, strip.to, l / half, r / half)) {
                items.push(id(EffectRef::Recover, EffectRef::RouteRecover, i));
            }
        }
        for (i, patch) in effects.surfaces.iter().enumerate() {
            let w = patch.width / 2.0 / half;
            if area.meets(patch.from, patch.to, patch.lateral - w, patch.lateral + w) {
                items.push(id(EffectRef::Surface, EffectRef::RouteSurface, i));
            }
        }
        items
    }

    /// Add each area's clips to its road, all as one undo step; they end up selected.
    fn fill_areas(&mut self, clips: Vec<(Option<usize>, Clip)>) -> Result<(), String> {
        let n = clips.len();
        self.doc.begin_gesture();
        let mut added = Vec::new();
        let mut failed = None;
        for (route, clip) in clips {
            let result = match route {
                None => self.doc.add_clip(clip),
                Some(k) => self.doc.add_route_clip(k, clip),
            };
            match result {
                Ok(id) => added.push(id),
                Err(reason) => failed = Some(reason),
            }
        }
        self.doc.end_gesture();
        self.doc.select_effects(added);
        match failed {
            Some(reason) => Err(reason),
            None => {
                self.status = format!("{n} item(s) fill the marked area(s)");
                Ok(())
            }
        }
    }

    /// Boost pads covering `area` edge to edge: rows and columns of pads
    /// about [`PAD`] big, each stretched so together they fill it exactly.
    pub(super) fn area_pads(area: &Area, half: f32) -> Vec<Clip> {
        let (long, wide) = (area.to - area.from, (area.right - area.left) * half);
        let mut rows = ((long / PAD).round() as usize).max(1);
        let mut columns = ((wide / PAD).round() as usize).max(1);
        while rows * columns > MOST_PADS {
            if rows >= columns { rows -= 1 } else { columns -= 1 }
        }
        let (length, width) = (long / rows as f32, (wide / columns as f32).max(1.0));
        let mut pads = Vec::new();
        for row in 0..rows {
            let at = area.from + long * (row as f32 + 0.5) / rows as f32;
            for column in 0..columns {
                let lateral = area.left + (area.right - area.left) * (column as f32 + 0.5) / columns as f32;
                pads.push(Clip::Dash(DashPlate { at, lateral, length, width, hidden: false }));
            }
        }
        pads
    }

    /// The marked areas' right-click menu: what it does, it does to each.
    pub(super) fn area_menu(&mut self, ui: &mut egui::Ui, result: &mut Option<Result<(), String>>) {
        // Each area with its road's half width there.
        let areas: Vec<(Area, f32)> = self.areas.iter().filter_map(|area| Some((*area, self.area_half_width(area)?))).collect();
        let Some(&(first, half)) = areas.first() else { return };
        let title = if areas.len() == 1 {
            let road = first.route.map_or("Road".to_string(), |k| format!("Branch {k}'s road"));
            format!("{road} · area {:.0} – {:.0} · {:.0} long, {:.0} wide", first.from, first.to, first.to - first.from, (first.right - first.left) * half)
        } else {
            format!("{} areas of road", areas.len())
        };
        super::timeline_ui::menu_title(ui, title);
        let each = |make: &dyn Fn(&Area, f32) -> Vec<Clip>| -> Vec<(Option<usize>, Clip)> { areas.iter().flat_map(|(area, half)| make(area, *half).into_iter().map(|clip| (area.route, clip))).collect() };
        ui.menu_button("Fill with", |ui| {
            let pads = each(&|area, half| Self::area_pads(area, half));
            if ui.button(format!("Boost pads ({})", pads.len())).on_hover_text("The whole area covered edge to edge with boost pads. In the game every pad boosts; only as many show a board as the course has boards").clicked() {
                *result = Some(self.fill_areas(pads));
            }
            if ui.button("Recover strip").on_hover_text("One lane exactly each area's size").clicked() {
                *result = Some(self.fill_areas(each(&|a, half| vec![Clip::Recover(RecoverStrip { from: a.from, to: a.to, side: Side::Both, width: Some((a.right - a.left) * half), lateral: Some(a.lateral()), hidden: false })])));
            }
            for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                if ui.button(format!("{}{}", name[..1].to_uppercase(), &name[1..])).clicked() {
                    *result = Some(self.fill_areas(each(&|a, half| vec![Clip::Surface(SurfacePatch { layer, from: a.from, to: a.to, lateral: a.lateral(), width: (a.right - a.left) * half, hidden: false })])));
                }
            }
        })
        .response
        .on_hover_text("What is added is exactly each area's size and place across the road");
        // Areas against an edge of the road: that edge's rail.
        let edge = |a: &Area| if a.left <= -0.95 { Some(Rails::Right) } else if a.right >= 0.95 { Some(Rails::Left) } else { None };
        let railed: Vec<(Option<usize>, Clip)> = areas.iter().filter_map(|(a, _)| Some((a.route, Clip::Rail(RailSection { from: a.from.max(1.0), to: a.to, rails: edge(a)?, hidden: false })))).collect();
        if !railed.is_empty() && ui.button("No rail along the edge it touches").on_hover_text("An area against an edge of the road: that edge's rail comes off over its stretch").clicked() {
            *result = Some(self.fill_areas(railed));
        }
        let mut inside: Vec<EffectRef> = Vec::new();
        for (area, _) in &areas {
            for id in self.area_items(area) {
                if !inside.contains(&id) {
                    inside.push(id);
                }
            }
        }
        if ui.add_enabled(!inside.is_empty(), egui::Button::new(format!("Select what lies in it ({})", inside.len()))).clicked() {
            self.doc.select_effects(inside.clone());
            *result = Some(Ok(()));
        }
        if ui.add_enabled(!inside.is_empty(), egui::Button::new(format!("Delete what lies in it ({})", inside.len()))).clicked() {
            self.doc.remove_items(&inside);
            *result = Some(Ok(()));
        }
        // Looks: a texture from the Assets tab dropped on the road paints the marked areas.
        let mut painted: Vec<(Option<usize>, usize)> = Vec::new();
        for (area, _) in &areas {
            for i in self.paint_in(area) {
                if !painted.contains(&i) {
                    painted.push(i);
                }
            }
        }
        ui.add_enabled(false, egui::Button::new("Texture: drag one here from the Assets tab")).on_disabled_hover_text("Drop a texture (a PNG, or one from a retail stage) on the road while areas are marked: only they are drawn with it");
        if ui.add_enabled(!painted.is_empty(), egui::Button::new(format!("Remove the texture painted here ({})", painted.len()))).clicked() {
            *result = Some(self.doc.remove_paint(&painted));
        }
        if areas.len() == 1 && ui.button("Widen to the whole road (a stretch)").on_hover_text("The same span along the road as a marked stretch: tubes, rails, profiles and gaps go on stretches").clicked() {
            match first.route {
                None => {
                    self.show_route(None);
                    self.timeline.cursor = Some(first.from);
                    self.timeline.range = Some((first.from, first.to));
                }
                Some(k) => {
                    self.click_route_road(k, first.from, false);
                    self.click_route_road(k, first.to, true);
                }
            }
            self.areas.clear();
            *result = Some(Ok(()));
        }
        if ui.button(if areas.len() == 1 { "Clear the area" } else { "Clear the areas" }).clicked() {
            self.areas.clear();
            *result = Some(Ok(()));
        }
    }
}
