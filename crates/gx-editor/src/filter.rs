//! The Outliner: everything in the track by kind, in groups the owner
//! orders, locks in place and pins open. With a stretch of road marked it
//! shows only what lies on that stretch, and the groups that have
//! something there open by themselves.

use crate::kit::Choices as _;
use super::{Rows, TrackTab};
use crate::layout_doc::EffectRef;
use eframe::egui;

/// One group of the Outliner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    Course,
    Points,
    Roads,
    Tubes,
    Rails,
    Branches,
    Profiles,
    Boosts,
    Recover,
    Surfaces,
    Gaps,
    Surroundings,
    History,
}

impl Group {
    /// The order a track starts with.
    pub const ALL: [Group; 13] =
        [Group::Course, Group::Points, Group::Roads, Group::Tubes, Group::Rails, Group::Branches, Group::Profiles, Group::Boosts, Group::Recover, Group::Surfaces, Group::Gaps, Group::Surroundings, Group::History];

    pub fn name(self) -> &'static str {
        match self {
            Group::Course => "Course",
            Group::Points => "Points",
            Group::Roads => "Roads",
            Group::Tubes => "Tubes",
            Group::Rails => "Rails",
            Group::Branches => "Branches",
            Group::Profiles => "Road profiles",
            Group::Boosts => "Boost pads",
            Group::Recover => "Recover strips",
            Group::Surfaces => "Surfaces",
            Group::Gaps => "Gaps",
            Group::Surroundings => "Surroundings",
            Group::History => "History",
        }
    }

    fn named(name: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|group| group.name() == name)
    }

    /// Whether the group lists items that lie along the road.
    pub fn lists_items(self) -> bool {
        !matches!(self, Group::Course | Group::Points | Group::Roads | Group::Gaps | Group::Surroundings | Group::History)
    }

    /// Whether item `id` is listed in this group (a branch's own pads and
    /// shapes are listed with their branch).
    pub fn holds(self, id: &EffectRef) -> bool {
        use EffectRef as E;
        match self {
            Group::Tubes => matches!(id, E::Section(_)),
            Group::Rails => matches!(id, E::Rail(_)),
            Group::Profiles => matches!(id, E::Profile(_)),
            Group::Boosts => matches!(id, E::Dash(_)),
            Group::Recover => matches!(id, E::Recover(_)),
            Group::Surfaces => matches!(id, E::Surface(_)),
            Group::Branches => matches!(id, E::Branch(_)) || id.branch().is_some(),
            Group::Course | Group::Points | Group::Roads | Group::Gaps | Group::Surroundings | Group::History => false,
        }
    }
}

/// Quick kind filter chip for the unified Track Outliner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum OutlinerKind {
    #[default]
    All,
    Pads,
    Surfaces,
    Geometry,
    Branches,
    Course,
}

impl OutlinerKind {
    fn matches(self, g: Group) -> bool {
        match self {
            OutlinerKind::All => true,
            OutlinerKind::Pads => matches!(g, Group::Boosts | Group::Recover),
            OutlinerKind::Surfaces => matches!(g, Group::Surfaces | Group::Gaps),
            OutlinerKind::Geometry => matches!(g, Group::Points | Group::Roads | Group::Tubes | Group::Rails | Group::Profiles),
            OutlinerKind::Branches => matches!(g, Group::Branches),
            OutlinerKind::Course => matches!(g, Group::Course | Group::Surroundings | Group::History),
        }
    }
}

/// How the Track Outliner is arranged. Order and locks
/// are kept in the project's `editor.json`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FilterState {
    pub order: Vec<Group>,
    /// Groups locked in place: they are not dragged and keep their position
    /// while the others are.
    pub placed: Vec<Group>,
    /// Groups pinned open: they stay open whatever is selected.
    pub pinned: Vec<Group>,
    /// Groups open now (besides the pinned ones).
    pub open: Vec<Group>,
    /// The group being dragged by its handle.
    pub dragged: Option<Group>,
    /// `open` has been given its starting value.
    pub started: bool,
    /// Quick kind filter chip.
    pub kind: OutlinerKind,
    /// Hide groups that currently have 0 items.
    pub hide_empty: bool,
}

impl Default for FilterState {
    fn default() -> Self {
        Self {
            order: Group::ALL.to_vec(),
            placed: Vec::new(),
            pinned: Vec::new(),
            open: Vec::new(),
            dragged: None,
            started: false,
            kind: OutlinerKind::All,
            hide_empty: true,
        }
    }
}

impl FilterState {
    pub fn is_open(&self, group: Group) -> bool {
        self.pinned.contains(&group) || self.open.contains(&group)
    }

    /// Open exactly the groups that list one of `items` (pinned ones stay
    /// open anyway).
    pub fn open_for(&mut self, items: &[EffectRef]) {
        self.open = Group::ALL.into_iter().filter(|group| items.iter().any(|id| group.holds(id))).collect();
        self.started = true;
    }

    /// What is kept in `editor.json`.
    pub fn to_json(&self) -> serde_json::Value {
        let names = |groups: &[Group]| groups.iter().map(|group| group.name()).collect::<Vec<_>>();
        serde_json::json!({ "order": names(&self.order), "locked_in_place": names(&self.placed), "kept_open": names(&self.pinned) })
    }

    /// Read back [`Self::to_json`]; anything missing or unknown falls back
    /// to the default (every group is always listed once).
    pub fn from_json(json: &serde_json::Value) -> FilterState {
        let groups = |key: &str| -> Vec<Group> {
            let mut found: Vec<Group> = Vec::new();
            for group in json[key].as_array().into_iter().flatten().filter_map(|name| Group::named(name.as_str()?)) {
                if !found.contains(&group) {
                    found.push(group);
                }
            }
            found
        };
        let mut order = groups("order");
        order.extend(Group::ALL.into_iter().filter(|group| !order.contains(group)).collect::<Vec<_>>());
        FilterState { order, placed: groups("locked_in_place"), pinned: groups("kept_open"), ..Default::default() }
    }
}

/// `order` with `moved` put before `before` (at the end when `None`).
/// Groups in `placed` keep their positions; the others take the remaining
/// places in their new order.
pub(super) fn reordered(order: &[Group], placed: &[Group], moved: Group, before: Option<Group>) -> Vec<Group> {
    if placed.contains(&moved) {
        return order.to_vec();
    }
    let free = |group: &Group| !placed.contains(group) && *group != moved;
    // The first free group at or after `before` is where it lands.
    let target = before.and_then(|before| order.iter().skip_while(|group| **group != before).find(|group| free(group)).copied());
    let mut loose: Vec<Group> = order.iter().copied().filter(free).collect();
    let at = target.and_then(|target| loose.iter().position(|group| *group == target)).unwrap_or(loose.len());
    loose.insert(at, moved);
    let mut loose = loose.into_iter();
    order.iter().map(|group| if placed.contains(group) { *group } else { loose.next().unwrap_or(*group) }).collect()
}

fn toggle(list: &mut Vec<Group>, group: Group) {
    match list.iter().position(|g| *g == group) {
        Some(at) => {
            list.remove(at);
        }
        None => list.push(group),
    }
}

impl TrackTab {
    /// The items on the marked stretch of road (none without a stretch).
    pub(super) fn stretch_items(&self) -> Vec<EffectRef> {
        // On a branch's road: the branch, and its own items that lie there.
        if let Some((k, from, to)) = self.route_stretch() {
            let mut items = vec![EffectRef::Branch(k)];
            items.extend(self.route_items_on(k, from, to));
            return items;
        }
        let Some((from, to)) = self.timeline.range else { return Vec::new() };
        let Some(lap) = self.samples().and_then(|track| track.1.last().map(|sample| sample.distance)) else { return Vec::new() };
        crate::timeline::items_in(&crate::timeline::build_with(&self.doc.layout, lap, &self.route_lengths()), 0..=usize::MAX, (from, to))
    }

    /// What `group` lists: with a stretch marked, only what lies on it. (Of
    /// a branch, the branch itself: hidden, what is on its road goes with it.)
    pub(super) fn items_of(&self, group: Group) -> Vec<EffectRef> {
        let marked = self.timeline.range.is_some() || self.route_stretch().is_some();
        let all = if marked { self.stretch_items() } else { crate::items::all(&self.doc.layout) };
        all.into_iter().filter(|id| group.holds(id) && (group != Group::Branches || matches!(id, EffectRef::Branch(_)))).collect()
    }

    /// Branch `k`'s own items that lie on `from`..`to` of its road (from the fork).
    pub(super) fn route_items_on(&self, k: usize, from: f32, to: f32) -> Vec<EffectRef> {
        {
            let Some(branch) = self.doc.layout.branches.get(k) else { return Vec::new() };
            let on = |a: f32, b: f32| a <= to && b >= from;
            let mut items = Vec::new();
            items.extend(branch.effects.dash.iter().enumerate().filter(|(_, p)| on(p.at, p.at)).map(|(i, _)| EffectRef::RouteDash(k, i)));
            items.extend(branch.effects.recover.iter().enumerate().filter(|(_, s)| on(s.from, s.to)).map(|(i, _)| EffectRef::RouteRecover(k, i)));
            items.extend(branch.effects.surfaces.iter().enumerate().filter(|(_, s)| on(s.from, s.to)).map(|(i, _)| EffectRef::RouteSurface(k, i)));
            items.extend(branch.rails.iter().enumerate().filter(|(_, s)| on(s.from, s.to)).map(|(i, _)| EffectRef::RouteRail(k, i)));
            items.extend(branch.profiles.iter().enumerate().filter(|(_, s)| on(s.from, s.to)).map(|(i, _)| EffectRef::RouteProfile(k, i)));
            items.extend(branch.sections.iter().enumerate().filter(|(_, s)| on(s.from, s.to)).map(|(i, _)| EffectRef::RouteSection(k, i)));
            items
        }
    }

    /// How many things `group` lists, for its title.
    fn group_count(&self, group: Group) -> Option<usize> {
        let l = &self.doc.layout;
        Some(match group {
            Group::Course => return None,
            Group::Points => l.points.len(),
            Group::Roads => l.roads.len() + 1,
            Group::Tubes => l.sections.len(),
            Group::Rails => l.rails.len(),
            Group::Branches => l.branches.len(),
            Group::Profiles => l.profiles.len(),
            Group::Boosts => l.effects.dash.len(),
            Group::Recover => l.effects.recover.len(),
            Group::Surfaces => l.effects.surfaces.len(),
            Group::Gaps => l.gaps.len(),
            Group::Surroundings => l.course.as_ref().map_or(0, |c| c.known.0.len()),
            Group::History => self.doc.history().len(),
        })
    }

    fn group_body(&mut self, ui: &mut egui::Ui, group: Group) {
        match group {
            Group::Course => self.course_panel(ui),
            Group::Points => match self.doc.road_point() {
                Some((r, i)) => self.road_point_panel(ui, r, i),
                None => self.point_panel(ui),
            },
            Group::Roads => self.roads_panel(ui),
            Group::Tubes => self.sections_panel(ui),
            Group::Rails => self.rails_panel(ui),
            Group::Branches => self.branches_panel(ui),
            Group::Profiles => self.profiles_panel(ui),
            Group::Boosts => self.dash_panel(ui),
            Group::Recover => self.recover_panel(ui),
            Group::Surfaces => self.surfaces_panel(ui),
            Group::Gaps => self.gaps_panel(ui),
            Group::Surroundings => self.surroundings_panel(ui),
            Group::History => self.history_panel(ui),
        }
    }

    /// The lap road's own gaps: each with its span; a new one at the cursor.
    fn gaps_panel(&mut self, ui: &mut egui::Ui) {
        let lap = self.lap_length();
        if self.doc.layout.open {
            ui.weak("The lap road is open: there is a gap wherever a road ends.");
            return;
        }
        let mut done: Option<Result<(), String>> = None;
        for k in 0..self.doc.layout.gaps.len() {
            let gap = self.doc.layout.gaps[k];
            let (mut from, mut to) = (gap.from, gap.to);
            ui.horizontal(|ui| {
                let a = crate::fields::resettable(ui, &mut from, |v| egui::DragValue::new(v).speed(5.0).prefix("from ")).changed();
                let b = crate::fields::resettable(ui, &mut to, |v| egui::DragValue::new(v).speed(5.0).prefix("to ")).changed();
                ui.weak(format!("{:.0} long", gap.to - gap.from));
                if a || b {
                    done = Some(self.doc.set_gap(k, from, to, lap));
                }
                if ui.small_button("🗑").on_hover_text("Close this gap: the road is back").clicked() {
                    done = Some(self.doc.remove_gap(k));
                }
            });
        }
        let mut plates = self.doc.layout.jump_at_ends;
        if ui.check(&mut plates, "Jump plate before each gap").on_hover_text("Raced on 2026-10-06: a plate carries a machine across 250 units; a level gap without one does not").changed() {
            done = Some(self.doc.set_jump_at_ends(plates));
        }
        let at = self.timeline.range.or(self.timeline.cursor.map(|cursor| (cursor, cursor + 250.0)));
        let add = ui.add_enabled(at.is_some(), egui::Button::new("+ Gap")).on_hover_text("Over the marked stretch, or 250 units from the cursor").on_disabled_hover_text("Click the road first: the cursor says where");
        if add.clicked()
            && let Some((from, to)) = at
        {
            done = Some(self.open_gap(from, to));
        }
        if let Some(done) = done {
            self.edited(done);
        }
    }

    /// Inline stretch summary bar (used both in the Outliner and inline in the Inspector
    /// whenever a stretch of road is marked) with one-click Select / Delete bulk actions.
    pub(super) fn stretch_summary_banner(&mut self, ui: &mut egui::Ui) -> Option<Vec<EffectRef>> {
        let on_route = self.route_stretch();
        if on_route.is_none() && self.timeline.range.is_none() {
            return None;
        }
        let inside = self.stretch_items();
        let title = match (on_route, self.timeline.range) {
            (Some((k, from, to)), _) => format!("On branch B{}, {from:.0} – {to:.0}", k + 1),
            (None, Some((from, to))) => format!("On the stretch {from:.0} – {to:.0}"),
            (None, None) => return None,
        };
        let count = inside.len().saturating_sub(usize::from(on_route.is_some()));
        let selectable: Vec<EffectRef> = inside
            .iter()
            .copied()
            .filter(|id| !(on_route.is_some() && matches!(id, EffectRef::Branch(_))))
            .collect();
        let pal = crate::theme::palette(ui.ctx());
        egui::Frame::NONE
            .fill(pal.panel)
            .stroke(egui::Stroke::new(1.0_f32, pal.border))
            .corner_radius(egui::CornerRadius::same(pal.radius))
            .inner_margin(egui::Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(title);
                    ui.weak(format!("· {count} item(s)"));
                    if !selectable.is_empty() {
                        if ui.small_button("Select all").on_hover_text("Select all items on this marked stretch").clicked() {
                            self.doc.select_effects(selectable.clone());
                        }
                        if ui.small_button("Delete all").on_hover_text("Delete all items on this marked stretch (one undo step)").clicked() {
                            self.doc.remove_items(&selectable);
                            self.last_edit = std::time::Instant::now();
                        }
                    }
                    if ui.small_button("Clear stretch").on_hover_text("Clear the marked stretch").clicked() {
                        match on_route {
                            Some(_) => self.timeline.route_range = None,
                            None => self.timeline.range = None,
                        }
                    }
                });
            });
        Some(inside)
    }

    /// The unified Track Outliner.
    pub(super) fn filter_tab(&mut self, ui: &mut egui::Ui) {
        if !self.filter.started {
            // As a track opens: the lists that have something, and the points.
            self.filter.open = Group::ALL.into_iter().filter(|&g| g == Group::Points || !matches!(g, Group::Course | Group::Surroundings | Group::History | Group::Roads) && self.group_count(g).unwrap_or(0) > 0).collect();
            self.filter.started = true;
        }
        // Quick kind filter chips + hide-empty toggle.
        ui.horizontal_wrapped(|ui| {
            for (kind, label) in [
                (OutlinerKind::All, "All"),
                (OutlinerKind::Pads, "Pads"),
                (OutlinerKind::Surfaces, "Surfaces"),
                (OutlinerKind::Geometry, "Road"),
                (OutlinerKind::Branches, "Branches"),
                (OutlinerKind::Course, "Course"),
            ] {
                if ui.selectable_label(self.filter.kind == kind, egui::RichText::new(label).small()).clicked() {
                    self.filter.kind = kind;
                }
            }
            ui.check(&mut self.filter.hide_empty, egui::RichText::new("Non-empty").small())
                .on_hover_text("Hide groups with 0 items");
        });
        ui.add_space(4.0);
        // With a stretch marked, show the bulk-action Stretch Summary banner.
        let inside = self.stretch_summary_banner(ui);
        if inside.is_some() {
            ui.add_space(4.0);
        }
        let lit = ui.visuals().strong_text_color();
        let dim = ui.visuals().weak_text_color().gamma_multiply(0.6);
        let mut headers: Vec<(Group, egui::Rect)> = Vec::new();
        for group in self.filter.order.clone() {
            if !self.filter.kind.matches(group) {
                continue;
            }
            let total_count = self.group_count(group);
            // (Branches counts branches, not their own items.)
            let shown = inside.as_ref().map(|inside| inside.iter().filter(|id| group.holds(id) && (group != Group::Branches || matches!(id, EffectRef::Branch(_)))).count());
            if self.filter.hide_empty && !self.filter.pinned.contains(&group) {
                let effective = shown.or(total_count);
                if effective == Some(0) {
                    continue;
                }
            }
            let title = match (total_count, shown) {
                (None, _) => group.name().to_string(),
                (Some(all), Some(shown)) if group.lists_items() => format!("{} · {shown} of {all}", group.name()),
                (Some(all), _) => format!("{} · {all}", group.name()),
            };
            let (pinned, placed, open) = (self.filter.pinned.contains(&group), self.filter.placed.contains(&group), self.filter.is_open(group));
            let row = ui.horizontal(|ui| {
                // Keep open: left of the arrow, on an open group only.
                if open {
                    let pin = egui::Button::new(egui::RichText::new(if pinned { "🔒" } else { "🔓" }).small().color(if pinned { lit } else { dim })).frame(false);
                    if ui.add(pin).on_hover_text(if pinned { "Kept open whatever is selected (click: let it open and close by itself)" } else { "Keep this group open whatever is selected" }).clicked() {
                        toggle(&mut self.filter.pinned, group);
                    }
                }
                // The name: click opens or closes; drag moves the group (not while locked in place).
                let name = egui::RichText::new(format!("{} {title}", if open { "⏷" } else { "⏵" })).strong();
                let head = ui.add(egui::Label::new(name).selectable(false).sense(if placed { egui::Sense::click() } else { egui::Sense::click_and_drag() }));
                let head = if placed { head } else { head.on_hover_cursor(egui::CursorIcon::ResizeVertical) };
                if head.clicked() && !pinned {
                    toggle(&mut self.filter.open, group);
                }
                if group.lists_items() {
                    let ids = self.items_of(group);
                    head.clone().on_hover_text("Right-click: hide, show or select all of them");
                    head.context_menu(|ui| {
                        if ui.add_enabled(!ids.is_empty(), egui::Button::new("Hide all")).on_hover_text("They are kept but left off the track and out of the build").clicked() {
                            self.doc.set_hidden(&ids, true);
                        }
                        if ui.add_enabled(!ids.is_empty(), egui::Button::new("Show all")).clicked() {
                            self.doc.set_hidden(&ids, false);
                        }
                        if ui.add_enabled(!ids.is_empty(), egui::Button::new("Select all")).clicked() {
                            self.doc.select_effects(ids);
                        }
                    });
                }
                if head.drag_started() {
                    self.filter.dragged = Some(group);
                }
                // Lock in place: at the right.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let lock = egui::Button::new(egui::RichText::new(if placed { "🔒" } else { "🔓" }).small().color(if placed { lit } else { dim })).frame(false);
                    if ui.add(lock).on_hover_text(if placed { "Locked in place: other groups move round it (click: unlock)" } else { "Lock this group's place in the list" }).clicked() {
                        toggle(&mut self.filter.placed, group);
                    }
                });
            });
            headers.push((group, row.response.rect));
            if open {
                ui.indent(("filter_group", group.name()), |ui| {
                    self.rows = match &inside {
                        Some(inside) => Rows::Only(inside.clone()),
                        None => Rows::All,
                    };
                    self.group_body(ui, group);
                    self.rows = Rows::All;
                });
            }
        }
        // A group being dragged: a line where it would land; released, it moves.
        let Some(moved) = self.filter.dragged else { return };
        let Some(pointer) = ui.ctx().pointer_latest_pos() else { return };
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        let before = headers.iter().find(|(group, rect)| *group != moved && pointer.y < rect.center().y).map(|(group, _)| *group);
        let order = reordered(&self.filter.order, &self.filter.placed, moved, before);
        let line_y = match before.and_then(|before| headers.iter().find(|(group, _)| *group == before)) {
            Some((_, rect)) => rect.top() - 1.0,
            None => headers.last().map_or(pointer.y, |(_, rect)| rect.bottom() + 1.0),
        };
        if order != self.filter.order {
            let (left, right) = headers.first().map_or((0.0, 0.0), |(_, rect)| (rect.left(), rect.right().max(rect.left() + 200.0)));
            ui.painter().hline(left..=right, line_y, egui::Stroke::new(2.0_f32, lit));
        }
        if ui.input(|i| i.pointer.any_released()) || !ui.input(|i| i.pointer.any_down()) {
            self.filter.order = order;
            self.filter.dragged = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Group::*;

    #[test]
    fn groups_move_round_the_ones_locked_in_place() {
        let order = [Course, Points, Roads, Tubes, Rails];
        // Roads above Course.
        assert_eq!(reordered(&order, &[], Roads, Some(Course)), [Roads, Course, Points, Tubes, Rails]);
        // To the end.
        assert_eq!(reordered(&order, &[], Course, None), [Points, Roads, Tubes, Rails, Course]);
        // Points is locked second: Rails goes to the top, Points stays second.
        assert_eq!(reordered(&order, &[Points], Rails, Some(Course)), [Rails, Points, Course, Roads, Tubes]);
        // Dropped on a locked group: it lands before the next free one.
        assert_eq!(reordered(&order, &[Points], Rails, Some(Points)), [Course, Points, Rails, Roads, Tubes]);
        // A locked group does not move.
        assert_eq!(reordered(&order, &[Roads], Roads, Some(Course)), order);
    }

    #[test]
    fn the_arrangement_survives_the_project_file_and_bad_data() {
        let mut state = FilterState::default();
        state.order = reordered(&state.order, &[], Roads, Some(Course));
        state.placed = vec![Roads];
        state.pinned = vec![Boosts, Rails];
        let back = FilterState::from_json(&state.to_json());
        assert_eq!((&back.order, &back.placed, &back.pinned), (&state.order, &state.placed, &state.pinned));
        // Unknown and repeated names are dropped; missing groups are added at the end.
        let odd = FilterState::from_json(&serde_json::json!({ "order": ["Roads", "Nonsense", "Roads", "Course"], "kept_open": 7 }));
        assert_eq!(odd.order.len(), Group::ALL.len());
        assert_eq!((odd.order[0], odd.order[1], odd.pinned.len()), (Roads, Course, 0));
        // A stretch with a boost pad and a rail change opens those two groups only.
        let mut state = FilterState { pinned: vec![History], ..Default::default() };
        state.open_for(&[EffectRef::Dash(1), EffectRef::Rail(0)]);
        assert_eq!(state.open, [Rails, Boosts]);
        assert!(state.is_open(History) && state.is_open(Boosts) && !state.is_open(Tubes));
    }
}
