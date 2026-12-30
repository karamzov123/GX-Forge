//! The lap strip: every tube section and pad along lap distance, by path
//! and lane ([`build_with`]), and arranged in the strip's rows ([`strip`]).
//! Pure model, mapping, hit-testing and drag maths; `track_tab` draws it.

use crate::layout_doc::EffectRef;
use crate::pick::MIN_RECOVER;
use gx_track::generate::{Branch, DashPlate, BRANCH_EASE, MIN_BRANCH, MIN_SECTION, ProfileSection, RailSection, Rails, RecoverStrip, Shape, ShapeSection, Side, SurfacePatch};
use gx_track::layout::Layout;

/// Everything along one lap, by path.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub lap: f32,
    pub paths: Vec<PathRow>,
}

/// One path through the lap (the main lap today; a branch later) and the
/// lap distances it spans.
#[derive(Clone, Debug, PartialEq)]
pub struct PathRow {
    pub name: String,
    pub span: (f32, f32),
    pub lanes: Vec<Lane>,
}

/// One layer of a path: a row of items.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    pub name: &'static str,
    pub kind: LaneKind,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LaneKind {
    Shape,
    Boost,
    Recover,
    Surface,
    Rails,
    Profiles,
    Branches,
    /// Boost pads on the branches' route B (drawn from each branch's fork).
    RouteBoost,
    RouteRecover,
    RouteSurface,
    RouteRails,
    RouteProfiles,
    RouteShape,
}

impl LaneKind {
    /// The lap lane a route B lane mirrors (itself for lap lanes).
    pub fn pad(self) -> LaneKind {
        match self {
            LaneKind::RouteBoost => LaneKind::Boost,
            LaneKind::RouteRecover => LaneKind::Recover,
            LaneKind::RouteSurface => LaneKind::Surface,
            LaneKind::RouteRails => LaneKind::Rails,
            LaneKind::RouteProfiles => LaneKind::Profiles,
            LaneKind::RouteShape => LaneKind::Shape,
            other => other,
        }
    }

    pub fn on_route(self) -> bool {
        self.pad() != self
    }
}

/// One section or pad: its lap span, a section's outer ramp span, what to
/// show, and why it breaks a rule, if it does.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: EffectRef,
    pub from: f32,
    pub to: f32,
    pub ramps: Option<(f32, f32)>,
    pub label: String,
    pub tooltip: String,
    pub error: Option<String>,
    pub handles: Handles,
    /// Kept in the layout but left off the track: drawn grey, never
    /// flagged, and not counted against other items.
    pub hidden: bool,
}

impl Item {
    /// What it takes of the road, ramps included.
    pub fn reach(&self) -> (f32, f32) {
        self.ramps.unwrap_or((self.from, self.to))
    }
}

/// What an item's grips do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handles {
    MoveOnly,
    Resize,
    ResizeWithRamps,
}

/// The part of an item under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Body,
    Start,
    End,
    RampStart,
    RampEnd,
}

/// A dragged item's new value, for `LayoutDoc::set_*_live`.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Dash(usize, DashPlate),
    Recover(usize, RecoverStrip),
    Section(usize, ShapeSection),
    Surface(usize, SurfacePatch),
    Rail(usize, RailSection),
    Profile(usize, ProfileSection),
    Branch(usize, Branch),
    /// Any item by reference (route B's pads, in their own distances).
    Item(EffectRef, crate::items::Clip),
}

/// A tube's lap span including its ramps (two stages of `transition` each end).
fn tube_span(s: &ShapeSection) -> (f32, f32) {
    (s.from - 2.0 * s.ramp(), s.to + 2.0 * s.ramp())
}

fn overlaps(a: (f32, f32), b: (f32, f32)) -> bool {
    a.0 < b.1 && a.1 > b.0
}

/// The timeline of `layout` over a lap `lap` long (route B lengths unknown).
pub fn build(layout: &Layout, lap: f32) -> Timeline {
    build_with(layout, lap, &[])
}

/// [`build`] with the lengths of the branches' route B (`(branch, length)`,
/// from the preview) to flag pads past its end. Branches add a "B" path:
/// their route B pads, each drawn at its branch's fork plus its distance
/// along route B (which is longer than the stretch of lap it replaces).
pub fn build_with(layout: &Layout, lap: f32, routes: &[(usize, f32)]) -> Timeline {
    // Only visible items count against each other.
    let tubes: Vec<(usize, (f32, f32))> = layout.sections.iter().enumerate().filter(|(_, s)| !s.hidden).map(|(k, s)| (k, tube_span(s))).collect();
    let shape = layout.sections.iter().enumerate().map(|(k, s)| {
        let (kind, r) = (s.shape.name().to_lowercase(), s.shape.radius().unwrap_or(0.0));
        let span = tube_span(s);
        let error = if s.hidden {
            None
        } else if s.to - s.from < MIN_SECTION - 0.01 {
            Some(format!("shorter than {MIN_SECTION}"))
        } else if span.0 <= 0.0 {
            Some("its entry ramp crosses the start line".into())
        } else if span.1 >= lap {
            Some("runs past the end of the lap".into())
        } else if tubes.iter().any(|&(j, t)| j != k && overlaps(span, t)) {
            Some("overlaps another section (ramps included)".into())
        } else {
            None
        };
        Item {
            id: EffectRef::Section(k),
            from: s.from,
            to: s.to,
            ramps: (s.ramp() > 0.0).then_some(span),
            label: format!("{kind} r{r:.0}"),
            tooltip: format!(
                "{kind} r{r:.0} · {:.0} – {:.0} · ramps {:.0} — drag to move, edges to resize, outer edges set the ramps",
                s.from, s.to, s.ramp()
            ),
            error,
            handles: Handles::ResizeWithRamps,
            hidden: s.hidden,
        }
    });
    let boost = layout.effects.dash.iter().enumerate().map(|(k, d)| {
        let (from, to) = (d.at - d.length / 2.0, d.at + d.length / 2.0);
        Item {
            id: EffectRef::Dash(k),
            from,
            to,
            ramps: None,
            label: String::new(),
            tooltip: format!("boost #{k} · at {:.0}, across {} — drag to move", d.at, crate::kit::across(d.lateral)),
            error: None,
            handles: Handles::MoveOnly,
            hidden: d.hidden,
        }
    });
    let recover = layout.effects.recover.iter().enumerate().map(|(k, r)| Item {
        id: EffectRef::Recover(k),
        from: r.from,
        to: r.to,
        ramps: None,
        label: match (r.lateral, r.side) {
            (Some(across), _) => format!("across {across:+.1}"),
            (None, Side::Both) => "both".into(),
            (None, Side::Left) => "L".into(),
            (None, Side::Right) => "R".into(),
        },
        tooltip: format!(
            "recover #{k} · {:.0} – {:.0} · {} — drag to move, edges to resize",
            r.from,
            r.to,
            r.lateral.map_or(format!("{:?}", r.side), |across| format!("across {}", crate::kit::across(across)))
        ),
        error: None,
        handles: Handles::Resize,
        hidden: r.hidden,
    });
    let surfaces = layout.effects.surfaces.iter().enumerate().map(|(k, p)| {
        let name = crate::layout_doc::surface_name(p.layer).unwrap_or("layer");
        Item {
            id: EffectRef::Surface(k),
            from: p.from,
            to: p.to,
            ramps: None,
            label: name.into(),
            tooltip: format!(
                "{name} #{k} · {:.0} – {:.0} · across {}, {:.0} wide — drag to move, edges to resize",
                p.from, p.to, crate::kit::across(p.lateral), p.width
            ),
            error: (!p.hidden && crate::layout_doc::surface_name(p.layer).is_none()).then(|| format!("layer {} is not a surface the editor places", p.layer)),
            handles: Handles::Resize,
            hidden: p.hidden,
        }
    });
    let rails = layout.rails.iter().enumerate().map(|(k, r)| {
        let label = rails_label(r.rails);
        let error = if r.hidden {
            None
        } else if r.to - r.from < MIN_SECTION - 0.01 {
            Some(format!("shorter than {MIN_SECTION}"))
        } else if r.from <= 0.0 {
            Some("must start after the start line".into())
        } else if r.to >= lap {
            Some("runs to the end of the lap (the last node keeps both rails)".into())
        } else if tubes.iter().any(|&(_, t)| overlaps((r.from, r.to), t)) {
            Some("on a tube section or its ramps: rails change only on road".into())
        } else if layout.rails.iter().enumerate().any(|(j, o)| j != k && !o.hidden && overlaps((r.from, r.to), (o.from, o.to))) {
            Some("overlaps another rail stretch".into())
        } else {
            None
        };
        Item {
            id: EffectRef::Rail(k),
            from: r.from,
            to: r.to,
            ramps: None,
            label: label.into(),
            tooltip: format!("{label} #{k} · {:.0} – {:.0} — drag to move, edges to resize", r.from, r.to),
            error,
            handles: Handles::Resize,
            hidden: r.hidden,
        }
    });
    let profiles = layout.profiles.iter().enumerate().map(|(k, p)| {
        let name = p.kind.name();
        let error = if p.hidden {
            None
        } else if p.to - p.from < MIN_SECTION - 0.01 {
            Some(format!("shorter than {MIN_SECTION}"))
        } else if p.from <= 0.0 {
            Some("must start after the start line".into())
        } else if p.to >= lap {
            Some("must end before the lap does (the line stays flat road)".into())
        } else if p.height.abs() > gx_track::generate::MAX_PROFILE_HEIGHT {
            Some(format!("taller than {}", gx_track::generate::MAX_PROFILE_HEIGHT))
        } else if tubes.iter().any(|&(_, t)| overlaps((p.from, p.to), t)) {
            Some("on a tube section or its ramps: profiles are road only".into())
        } else if layout.profiles.iter().enumerate().any(|(j, o)| j != k && !o.hidden && overlaps((p.from, p.to), (o.from, o.to))) {
            Some("overlaps another profile".into())
        } else {
            None
        };
        Item {
            id: EffectRef::Profile(k),
            from: p.from,
            to: p.to,
            ramps: None,
            label: format!("{name} {:.0}", p.height),
            tooltip: format!("{name} #{k} · {:.0} high · {:.0} – {:.0} — drag to move, edges to resize", p.height, p.from, p.to),
            error,
            handles: Handles::Resize,
            hidden: p.hidden,
        }
    });
    let ground = layout.ground_branches();
    let branches = layout.branches.iter().enumerate().map(|(k, b)| {
        let error = if b.hidden {
            None
        } else if b.to - b.from < MIN_BRANCH - 0.01 {
            Some(format!("shorter than {MIN_BRANCH}"))
        } else if b.from <= 0.0 {
            Some("must start after the start line".into())
        } else if b.to >= lap {
            Some("must end before the lap does (the last node stays plain road)".into())
        } else if b.points.is_empty() {
            Some("route B needs a point".into())
        } else if b.width.is_some_and(|w| !(10.0..=1000.0).contains(&w)) {
            Some("width must be 10 to 1000".into())
        } else if [(b.from, b.from + BRANCH_EASE), (b.to - BRANCH_EASE, b.to)].into_iter().any(|end| {
            // (Wholly inside one cylinder section is a fork on the
            // cylinder; closed tubes cannot fork.)
            let cylinder = layout.sections.iter().any(|s| !s.hidden && matches!(s.shape, Shape::Cylinder { .. }) && s.from <= b.from && b.to <= s.to);
            tubes.iter().any(|&(_, t)| overlaps(end, t)) && !cylinder || layout.profiles.iter().any(|p| !p.hidden && overlaps(end, (p.from, p.to)))
        }) {
            Some("a pipe, tunnel, tube end or ramp, or a profile lies where it leaves the road or comes back: the road must be flat there (or one cylinder section all along)".into())
        } else if ground.contains(&k) && !b.sections.iter().all(|s| s.hidden) {
            Some("a tube on solid ground, which cannot be one: take the tube off, or the switch (the fourth road at one place is ground in any case)".into())
        } else {
            None
        };
        Item {
            id: EffectRef::Branch(k),
            from: b.from,
            to: b.to,
            ramps: None,
            label: format!("B{}{}", k + 1, if ground.contains(&k) { " · ground" } else { "" }),
            tooltip: format!("branch B{} · {:.0} – {:.0} · {} points{} — drag to move, edges to resize", k + 1, b.from, b.to, b.points.len(), match (b.ground, ground.contains(&k)) { (true, _) => " · solid ground, no rails", (_, true) => " · solid ground, no rails (the fourth road here)", _ => "" }),
            error,
            handles: Handles::Resize,
            hidden: b.hidden,
        }
    });
    let sorted = |mut items: Vec<Item>| {
        items.sort_by(|a, b| a.from.total_cmp(&b.from));
        items
    };
    // Route B pads: the lap lanes' items rebuilt per branch, moved to the
    // fork and re-addressed.
    let mut route_lanes: [Vec<Item>; 6] = Default::default();
    for (k, b) in layout.branches.iter().enumerate() {
        let length = routes.iter().find(|r| r.0 == k).map(|r| r.1);
        // The same rules as the lap's lanes, over route B's own length
        // (rail stretches may start at the fork: the roads overlap there
        // and keep their rails anyway).
        let own = Layout { effects: b.effects.clone(), sections: b.sections.clone(), rails: b.rails.clone(), profiles: b.profiles.clone(), branches: Vec::new(), ..layout.clone() };
        let t = build(&own, length.map_or(f32::MAX, |l| l + 1.0));
        // (The Shape lane, the lap's first, is route B's last.)
        let lanes = &t.paths[0].lanes;
        for (slot, lane) in route_lanes.iter_mut().zip(lanes[1..6].iter().chain(&lanes[..1])) {
            for item in &lane.items {
                let id = match item.id {
                    EffectRef::Dash(i) => EffectRef::RouteDash(k, i),
                    EffectRef::Recover(i) => EffectRef::RouteRecover(k, i),
                    EffectRef::Surface(i) => EffectRef::RouteSurface(k, i),
                    EffectRef::Rail(i) => EffectRef::RouteRail(k, i),
                    EffectRef::Profile(i) => EffectRef::RouteProfile(k, i),
                    EffectRef::Section(i) => EffectRef::RouteSection(k, i),
                    other => other,
                };
                let error = if item.hidden || b.hidden {
                    None
                } else if item.from < 0.0 {
                    Some("starts before the fork".to_string())
                } else if let Some(length) = length.filter(|l| item.to > *l) {
                    Some(format!("runs past route B's end ({length:.0} from the fork)"))
                } else {
                    item.error.clone().filter(|e| !e.contains("start line"))
                };
                slot.push(Item {
                    id,
                    from: b.from + item.from,
                    to: b.from + item.to,
                    ramps: item.ramps.map(|(r0, r1)| (b.from + r0, b.from + r1)),
                    tooltip: format!("branch B{} · {} (distances from the fork)", k + 1, item.tooltip),
                    error,
                    hidden: item.hidden || b.hidden,
                    ..item.clone()
                });
            }
        }
    }
    let [route_boost, route_recover, route_surfaces, route_rails, route_profiles, route_shape] = route_lanes;
    let mut route_paths = Vec::new();
    if !layout.branches.is_empty() {
        let from = layout.branches.iter().map(|b| b.from).fold(f32::INFINITY, f32::min);
        route_paths.push(PathRow {
            name: "B".into(),
            span: (from, lap),
            lanes: vec![
                Lane { name: "Boost", kind: LaneKind::RouteBoost, items: sorted(route_boost) },
                Lane { name: "Recover", kind: LaneKind::RouteRecover, items: sorted(route_recover) },
                Lane { name: "Surfaces", kind: LaneKind::RouteSurface, items: sorted(route_surfaces) },
                Lane { name: "Rails", kind: LaneKind::RouteRails, items: sorted(route_rails) },
                Lane { name: "Profiles", kind: LaneKind::RouteProfiles, items: sorted(route_profiles) },
                Lane { name: "Shape", kind: LaneKind::RouteShape, items: sorted(route_shape) },
            ],
        });
    }
    let mut timeline = Timeline {
        lap,
        paths: vec![PathRow {
            name: "Main lap".into(),
            span: (0.0, lap),
            lanes: [
                Lane { name: "Shape", kind: LaneKind::Shape, items: sorted(shape.collect()) },
                Lane { name: "Boost", kind: LaneKind::Boost, items: sorted(boost.collect()) },
                Lane { name: "Recover", kind: LaneKind::Recover, items: sorted(recover.collect()) },
                Lane { name: "Surfaces", kind: LaneKind::Surface, items: sorted(surfaces.collect()) },
                Lane { name: "Rails", kind: LaneKind::Rails, items: sorted(rails.collect()) },
                Lane { name: "Profiles", kind: LaneKind::Profiles, items: sorted(profiles.collect()) },
            ]
            .into_iter()
            .chain(side_by_side(sorted(branches.collect())).into_iter().enumerate().map(|(row, items)| Lane {
                name: if row == 0 { "Branches" } else { "  beside" },
                kind: LaneKind::Branches,
                items,
            }))
            .collect(),
        }],
    };
    timeline.paths.extend(route_paths);
    timeline
}

/// The level of each of `spans` (in order) when none may lie over another
/// on its level: the lowest one with room.
fn levels(spans: impl Iterator<Item = (f32, f32)>) -> Vec<usize> {
    let mut ends: Vec<f32> = Vec::new();
    spans
        .map(|(from, to)| {
            let level = ends.iter().position(|&end| end <= from).unwrap_or(ends.len());
            if level == ends.len() {
                ends.push(to);
            } else {
                ends[level] = to;
            }
            level
        })
        .collect()
}

/// `items` (in order) in as many rows as it takes for none to lie over
/// another: always one row at least.
fn side_by_side(items: Vec<Item>) -> Vec<Vec<Item>> {
    let mut rows: Vec<Vec<Item>> = vec![Vec::new()];
    let at = levels(items.iter().map(|i| (i.from, i.to)));
    for (item, level) in items.into_iter().zip(at) {
        if level == rows.len() {
            rows.push(Vec::new());
        }
        rows[level].push(item);
    }
    rows
}

/// How a branch's own road lies on the strip: route B is longer than the
/// stretch of lap it replaces, and is drawn to fit between fork and merge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadScale {
    pub fork: f32,
    /// Lap units on the strip for each unit along route B.
    pub ratio: f32,
}

impl RoadScale {
    /// Branch `k`'s scale, its route B `length` long (unknown: the lap's scale).
    pub fn of(layout: &Layout, k: usize, length: Option<f32>) -> Option<RoadScale> {
        let b = layout.branches.get(k)?;
        let ratio = length.filter(|l| *l > 1.0).map_or(1.0, |l| (b.to - b.from) / l);
        Some(RoadScale { fork: b.from, ratio: if ratio > 0.0 && ratio.is_finite() { ratio } else { 1.0 } })
    }

    /// Where on the lap's ruler `d` (the fork plus the distance along route
    /// B) is drawn.
    pub fn on_lap(self, d: f32) -> f32 {
        self.fork + (d - self.fork) * self.ratio
    }

    /// The lap's `axis` for this road: the same pixels, in the fork plus
    /// the distance along route B.
    pub fn axis(self, axis: &Axis) -> Axis {
        let own = |d: f32| self.fork + (d - self.fork) / self.ratio;
        Axis { lap: f32::MAX, view: (own(axis.view.0), own(axis.view.1)), ..*axis }
    }
}

/// One thing in a row of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub item: Item,
    pub kind: LaneKind,
    /// Things lying over each other are stacked: 0 is the top.
    pub level: usize,
}

/// One row of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct StripRow {
    /// Levels its things take (at least one).
    pub levels: usize,
    /// Drawn in this order. A branch comes before what is on its road and
    /// is as tall as the row.
    pub items: Vec<Placed>,
}

/// The strip's rows for `full` ([`build_with`]): the lap's pads, the lap's
/// road (tubes, rails, profiles), then the branches, side by side ones in a
/// row each, with what is on their roads.
pub fn strip(full: &Timeline) -> Vec<StripRow> {
    let stacked = |mut items: Vec<Placed>| {
        items.sort_by(|a, b| a.item.reach().0.total_cmp(&b.item.reach().0));
        let at = levels(items.iter().map(|p| p.item.reach()));
        for (placed, &level) in items.iter_mut().zip(&at) {
            placed.level = level;
        }
        (at.into_iter().max().map_or(1, |top| top + 1), items)
    };
    let of = |path: usize, wanted: &dyn Fn(LaneKind, &Item) -> bool| -> Vec<Placed> {
        let lanes = full.paths.get(path).map_or(&[][..], |p| &p.lanes);
        lanes.iter().flat_map(|l| l.items.iter().filter(|i| wanted(l.kind, i)).map(|i| Placed { item: i.clone(), kind: l.kind, level: 0 })).collect()
    };
    let pads = |kind: LaneKind| matches!(kind, LaneKind::Boost | LaneKind::Recover | LaneKind::Surface);
    let mut rows: Vec<StripRow> = [of(0, &|kind, _| pads(kind)), of(0, &|kind, _| !pads(kind) && kind != LaneKind::Branches)]
        .into_iter()
        .map(&stacked)
        .map(|(levels, items)| StripRow { levels, items })
        .collect();
    for lane in full.paths.first().map_or(&[][..], |p| &p.lanes).iter().filter(|l| l.kind == LaneKind::Branches && !l.items.is_empty()) {
        let mut row = StripRow { levels: 1, items: Vec::new() };
        for branch in &lane.items {
            row.items.push(Placed { item: branch.clone(), kind: lane.kind, level: 0 });
            if let EffectRef::Branch(k) = branch.id {
                let (levels, items) = stacked(of(1, &|_, i| i.id.branch() == Some(k)));
                row.levels = row.levels.max(levels);
                row.items.extend(items);
            }
        }
        rows.push(row);
    }
    rows
}

/// The lap's own view of `full` ([`build_with`]): route A, without the
/// branches' route B pads.
pub fn lap_view(full: &Timeline) -> Timeline {
    Timeline { lap: full.lap, paths: full.paths.iter().take(1).cloned().collect() }
}

/// Where an item of `kind` may be added on a branch's road, as
/// distances along route B: all of it for pads; for rail and profile
/// stretches the part where the two roads are `apart`.
pub fn route_zone(kind: LaneKind, length: f32, apart: Option<(f32, f32)>) -> (f32, f32) {
    match kind {
        LaneKind::RouteRails | LaneKind::RouteProfiles | LaneKind::RouteShape => apart.unwrap_or((0.0, 0.0)),
        _ => (0.0, length),
    }
}

/// How a rail stretch reads in the timeline.
pub fn rails_label(rails: Rails) -> &'static str {
    match rails {
        Rails::None => "no rails",
        Rails::Left => "left only",
        Rails::Right => "right only",
        Rails::Both => "both rails",
    }
}

/// (path, lane) pairs, top to bottom.
pub fn rows(t: &Timeline) -> impl Iterator<Item = (usize, usize)> + '_ {
    t.paths.iter().enumerate().flat_map(|(p, path)| (0..path.lanes.len()).map(move |l| (p, l)))
}

/// The visible part `view` of a lap `lap` long, across `width` pixels
/// from `x0` (zoomed in when `view` is shorter than the lap).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub lap: f32,
    pub view: (f32, f32),
    pub x0: f32,
    pub width: f32,
}

/// Shortest lap span the timeline zooms in to.
pub const MIN_VIEW: f32 = 100.0;

/// `view` kept inside `0..lap` and at least `MIN_VIEW` long (the whole lap
/// when the lap is shorter).
pub fn clamp_view(view: (f32, f32), lap: f32) -> (f32, f32) {
    let lap = lap.max(0.0);
    let span = (view.1 - view.0).clamp(MIN_VIEW.min(lap), lap);
    if !span.is_finite() || !view.0.is_finite() {
        return (0.0, lap);
    }
    let start = view.0.clamp(0.0, lap - span);
    (start, start + span)
}

/// `view` zoomed by `factor` (< 1 zooms in) keeping lap distance `at`
/// under the same pixel.
pub fn zoom_about(view: (f32, f32), lap: f32, at: f32, factor: f32) -> (f32, f32) {
    let span = view.1 - view.0;
    if span <= 0.0 || !factor.is_finite() || factor <= 0.0 {
        return clamp_view(view, lap);
    }
    let t = ((at - view.0) / span).clamp(0.0, 1.0);
    let next = (span * factor).clamp(MIN_VIEW.min(lap), lap);
    clamp_view((at - t * next, at - t * next + next), lap)
}

/// `view` scrolled by `delta` lap units.
pub fn pan(view: (f32, f32), lap: f32, delta: f32) -> (f32, f32) {
    clamp_view((view.0 + delta, view.1 + delta), lap)
}

/// A view framing `extent` with a margin on both sides.
pub fn frame(extent: (f32, f32), lap: f32) -> (f32, f32) {
    let margin = ((extent.1 - extent.0) * 0.15).max(MIN_VIEW / 2.0);
    clamp_view((extent.0 - margin, extent.1 + margin), lap)
}

/// `d` rounded to the nearest multiple of `step`.
pub fn snap(d: f32, step: f32) -> f32 {
    if step > 0.0 && step.is_finite() { (d / step).round() * step } else { d }
}

/// Narrowest an item is drawn and grabbed, in pixels.
pub const MIN_ITEM_PX: f32 = 8.0;
/// Half-width of an edge or ramp grip, in pixels.
pub const GRIP_PX: f32 = 5.0;

impl Axis {
    /// The whole lap across `width` pixels.
    #[cfg(test)]
    pub fn full(lap: f32, x0: f32, width: f32) -> Axis {
        Axis { lap, view: (0.0, lap), x0, width }
    }

    fn span(&self) -> f32 {
        self.view.1 - self.view.0
    }

    /// Screen x of lap distance `d` (clamped to the lap; off-view distances
    /// fall outside the strip and are clipped when drawn).
    pub fn x(&self, d: f32) -> f32 {
        if self.lap <= 0.0 || self.span() <= 0.0 {
            return self.x0;
        }
        self.x0 + (d.clamp(0.0, self.lap) - self.view.0) / self.span() * self.width
    }

    pub fn distance(&self, x: f32) -> f32 {
        if self.lap <= 0.0 || self.width <= 0.0 || self.span() <= 0.0 {
            return 0.0;
        }
        (self.view.0 + (x - self.x0) / self.width * self.span()).clamp(0.0, self.lap)
    }

    /// Lap units per pixel.
    pub fn per_px(&self) -> f32 {
        if self.width > 0.0 { self.span() / self.width } else { f32::INFINITY }
    }

    /// The finest round tick step whose labels stay at least 60 px apart.
    pub fn tick_step(&self) -> f32 {
        let per_px = self.per_px();
        [10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0, 2500.0, 5000.0, 10000.0].into_iter().find(|s| s / per_px >= 60.0).unwrap_or(10000.0)
    }

    /// The snapping grid: a quarter of the tick step.
    pub fn grid(&self) -> f32 {
        self.tick_step() / 4.0
    }
}

/// The lap distance that `grip` of `id` follows: a dash plate's centre, an
/// item's start, or the edge being dragged.
fn grip_anchor(layout: &Layout, id: EffectRef, grip: Grip) -> Option<f32> {
    // A route B item is drawn from its fork: it snaps where it is drawn.
    let c = crate::items::clip(layout, id)?;
    let offset = crate::items::offset(layout, id);
    let (from, to) = (c.span().0 + offset, c.span().1 + offset);
    Some(match (grip, &c) {
        (Grip::End, _) => to,
        (Grip::Body, crate::items::Clip::Dash(d)) => d.at + offset,
        (Grip::RampStart | Grip::RampEnd, _) => return None,
        _ => from,
    })
}

/// The pointer distance `now` adjusted so the dragged part of `id` lands on
/// a multiple of `step` (unchanged for ramps or without a grid).
pub fn snapped(layout: &Layout, id: EffectRef, grip: Grip, grab: f32, now: f32, step: Option<f32>) -> f32 {
    match (step, grip_anchor(layout, id, grip)) {
        (Some(step), Some(anchor)) => grab + snap(anchor + now - grab, step) - anchor,
        _ => now,
    }
}

/// Flattened row index of every (path, lane).
pub fn row_of(t: &Timeline, id: EffectRef) -> Option<usize> {
    rows(t).position(|(p, l)| t.paths[p].lanes[l].items.iter().any(|i| i.id == id))
}

/// Items in rows `rows` overlapping lap span `span`, top to bottom.
pub fn items_in(t: &Timeline, rows_range: std::ops::RangeInclusive<usize>, span: (f32, f32)) -> Vec<EffectRef> {
    let (a, b) = (span.0.min(span.1), span.0.max(span.1));
    rows(t)
        .enumerate()
        .filter(|(row, _)| rows_range.contains(row))
        .flat_map(|(_, (p, l))| t.paths[p].lanes[l].items.iter())
        .filter(|i| i.from <= b && i.to >= a)
        .map(|i| i.id)
        .collect()
}

/// Shift+click: everything between `anchor` and `clicked`, across the rows
/// between them and the lap span both cover.
pub fn range(t: &Timeline, anchor: EffectRef, clicked: EffectRef) -> Vec<EffectRef> {
    let find = |id: EffectRef| {
        let row = row_of(t, id)?;
        let item = t.paths.iter().flat_map(|p| &p.lanes).flat_map(|l| &l.items).find(|i| i.id == id)?;
        Some((row, item.from, item.to))
    };
    let (Some(a), Some(b)) = (find(anchor), find(clicked)) else { return vec![clicked] };
    items_in(t, a.0.min(b.0)..=a.0.max(b.0), (a.1.min(b.1), a.2.max(b.2)))
}

/// The screen span an item is drawn over: at least `MIN_ITEM_PX` wide.
pub fn item_px(axis: &Axis, item: &Item) -> (f32, f32) {
    let (a, b) = (axis.x(item.from), axis.x(item.to));
    let (mid, half) = ((a + b) / 2.0, ((b - a) / 2.0).max(MIN_ITEM_PX / 2.0));
    (mid - half, mid + half)
}

/// The grip of `item` at screen `x`, if any.
pub fn hit(axis: &Axis, item: &Item, x: f32) -> Option<Grip> {
    let (a, b) = item_px(axis, item);
    if let Some((r0, r1)) = item.ramps.filter(|_| item.handles == Handles::ResizeWithRamps) {
        let (r0, r1) = (axis.x(r0), axis.x(r1));
        if (x - r0).abs() <= GRIP_PX && x < a - GRIP_PX {
            return Some(Grip::RampStart);
        }
        if (x - r1).abs() <= GRIP_PX && x > b + GRIP_PX {
            return Some(Grip::RampEnd);
        }
    }
    if x < a || x > b {
        return None;
    }
    // Edge grips never take more than a quarter of the body.
    let grip = GRIP_PX.min((b - a) / 4.0);
    match item.handles {
        Handles::MoveOnly => Some(Grip::Body),
        _ if x - a <= grip => Some(Grip::Start),
        _ if b - x <= grip => Some(Grip::End),
        _ => Some(Grip::Body),
    }
}

/// Item `id` of `layout` (the layout when the drag started) with `grip`
/// dragged from lap distance `grab` to `now`, clamped to the lap. For a
/// route B pad, `lap` is route B's length (its distances run from the fork).
pub fn dragged(layout: &Layout, id: EffectRef, grip: Grip, grab: f32, now: f32, lap: f32) -> Option<Edit> {
    let delta = now - grab;
    let shift = |from: f32, to: f32| {
        let d = delta.clamp(-from, (lap - to).max(-from));
        (from + d, to + d)
    };
    match id {
        EffectRef::Dash(k) => {
            let d = layout.effects.dash.get(k)?;
            let half = (d.length / 2.0).min(lap / 2.0);
            Some(Edit::Dash(k, DashPlate { at: (d.at + delta).clamp(half, lap - half), ..d.clone() }))
        }
        EffectRef::Recover(k) => {
            let r = layout.effects.recover.get(k)?;
            let (from, to) = match grip {
                Grip::Start => ((r.from + delta).clamp(0.0, (r.to - MIN_RECOVER).max(0.0)), r.to),
                Grip::End => (r.from, (r.to + delta).clamp(r.from + MIN_RECOVER, lap.max(r.from + MIN_RECOVER))),
                _ => shift(r.from, r.to),
            };
            Some(Edit::Recover(k, RecoverStrip { from, to, ..r.clone() }))
        }
        EffectRef::Surface(k) => {
            let p = layout.effects.surfaces.get(k)?;
            let (from, to) = match grip {
                Grip::Start => ((p.from + delta).clamp(0.0, (p.to - MIN_RECOVER).max(0.0)), p.to),
                Grip::End => (p.from, (p.to + delta).clamp(p.from + MIN_RECOVER, lap.max(p.from + MIN_RECOVER))),
                _ => shift(p.from, p.to),
            };
            Some(Edit::Surface(k, SurfacePatch { from, to, ..p.clone() }))
        }
        EffectRef::Rail(k) => {
            let r = *layout.rails.get(k)?;
            let (from, to) = match grip {
                Grip::Start => ((r.from + delta).clamp(0.0, (r.to - MIN_SECTION).max(0.0)), r.to),
                Grip::End => (r.from, (r.to + delta).clamp(r.from + MIN_SECTION, lap.max(r.from + MIN_SECTION))),
                _ => shift(r.from, r.to),
            };
            Some(Edit::Rail(k, RailSection { from, to, ..r }))
        }
        EffectRef::Profile(k) => {
            let p = *layout.profiles.get(k)?;
            let (from, to) = match grip {
                Grip::Start => ((p.from + delta).clamp(0.0, (p.to - MIN_SECTION).max(0.0)), p.to),
                Grip::End => (p.from, (p.to + delta).clamp(p.from + MIN_SECTION, lap.max(p.from + MIN_SECTION))),
                _ => shift(p.from, p.to),
            };
            Some(Edit::Profile(k, ProfileSection { from, to, ..p }))
        }
        EffectRef::RouteDash(k, i) => {
            let own = Layout { effects: layout.branches.get(k)?.effects.clone(), ..layout.clone() };
            match dragged(&own, EffectRef::Dash(i), grip, grab, now, lap)? {
                Edit::Dash(_, plate) => Some(Edit::Item(id, crate::items::Clip::Dash(plate))),
                _ => None,
            }
        }
        EffectRef::RouteRecover(k, i) => {
            let own = Layout { effects: layout.branches.get(k)?.effects.clone(), ..layout.clone() };
            match dragged(&own, EffectRef::Recover(i), grip, grab, now, lap)? {
                Edit::Recover(_, strip) => Some(Edit::Item(id, crate::items::Clip::Recover(strip))),
                _ => None,
            }
        }
        EffectRef::RouteSurface(k, i) => {
            let own = Layout { effects: layout.branches.get(k)?.effects.clone(), ..layout.clone() };
            match dragged(&own, EffectRef::Surface(i), grip, grab, now, lap)? {
                Edit::Surface(_, patch) => Some(Edit::Item(id, crate::items::Clip::Surface(patch))),
                _ => None,
            }
        }
        EffectRef::RouteSection(k, i) => {
            let own = Layout { sections: layout.branches.get(k)?.sections.clone(), ..layout.clone() };
            match dragged(&own, EffectRef::Section(i), grip, grab, now, lap)? {
                Edit::Section(_, section) => Some(Edit::Item(id, crate::items::Clip::Section(section))),
                _ => None,
            }
        }
        EffectRef::RouteProfile(k, i) => {
            let own = Layout { profiles: layout.branches.get(k)?.profiles.clone(), ..layout.clone() };
            match dragged(&own, EffectRef::Profile(i), grip, grab, now, lap)? {
                Edit::Profile(_, profile) => Some(Edit::Item(id, crate::items::Clip::Profile(profile))),
                _ => None,
            }
        }
        EffectRef::RouteRail(k, i) => {
            let own = Layout { rails: layout.branches.get(k)?.rails.clone(), ..layout.clone() };
            match dragged(&own, EffectRef::Rail(i), grip, grab, now, lap)? {
                Edit::Rail(_, stretch) => Some(Edit::Item(id, crate::items::Clip::Rail(stretch))),
                _ => None,
            }
        }
        EffectRef::Branch(k) => {
            let b = layout.branches.get(k)?;
            let (from, to) = match grip {
                Grip::Start => ((b.from + delta).clamp(0.0, (b.to - MIN_BRANCH).max(0.0)), b.to),
                Grip::End => (b.from, (b.to + delta).clamp(b.from + MIN_BRANCH, lap.max(b.from + MIN_BRANCH))),
                _ => shift(b.from, b.to),
            };
            Some(Edit::Branch(k, Branch { from, to, ..b.clone() }))
        }
        EffectRef::Section(k) => {
            let s = layout.sections.get(k)?;
            let mut next = s.clone();
            match grip {
                Grip::Body => (next.from, next.to) = shift(s.from, s.to),
                Grip::Start => next.from = (s.from + delta).clamp(0.0, (s.to - MIN_SECTION).max(0.0)),
                Grip::End => next.to = (s.to + delta).clamp(s.from + MIN_SECTION, lap.max(s.from + MIN_SECTION)),
                Grip::RampStart => next.transition = (s.transition - delta / 2.0).max(0.0),
                Grip::RampEnd => next.transition = (s.transition + delta / 2.0).max(0.0),
            }
            Some(Edit::Section(k, next))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_track::generate::{DashPlate, RecoverStrip, Shape, ShapeSection, Side};

    fn layout() -> Layout {
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        l.sections = vec![ShapeSection { from: 1500.0, to: 3200.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() }];
        l
    }

    #[test]
    fn branches_add_route_b_lanes_drawn_from_each_fork() {
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        assert_eq!(build(&layout(), 5700.0).paths.len(), 1, "no branches, no route B lanes");
        let fork = l.branches[1].from;
        l.branches[1].effects.dash.push(DashPlate { at: 300.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        l.branches[1].effects.recover.push(RecoverStrip { from: 400.0, to: 600.0, side: Side::Both, width: None, lateral: None, hidden: false });
        let t = build_with(&l, 5700.0, &[(1, 1500.0)]);
        assert_eq!(t.paths.len(), 2);
        let kinds: Vec<LaneKind> = t.paths[1].lanes.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [LaneKind::RouteBoost, LaneKind::RouteRecover, LaneKind::RouteSurface, LaneKind::RouteRails, LaneKind::RouteProfiles, LaneKind::RouteShape]);
        assert!(kinds.iter().all(|k| k.on_route()) && LaneKind::RouteBoost.pad() == LaneKind::Boost && !LaneKind::Boost.on_route());
        let boost = &t.paths[1].lanes[0].items[0];
        assert_eq!((boost.id, boost.from, boost.to, &boost.error), (EffectRef::RouteDash(1, 0), fork + 290.0, fork + 310.0, &None));
        let strip = &t.paths[1].lanes[1].items[0];
        assert_eq!((strip.id, strip.from, strip.to, strip.handles), (EffectRef::RouteRecover(1, 0), fork + 400.0, fork + 600.0, Handles::Resize));
        assert_eq!(row_of(&t, strip.id), Some(8), "seven lap lanes, then B boost, B recover");
        // A pad past route B's end is flagged once the length is known.
        let short = build_with(&l, 5700.0, &[(1, 500.0)]);
        assert!(short.paths[1].lanes[1].items[0].error.as_ref().is_some_and(|e| e.contains("past route B's end")));
        assert_eq!(short.paths[1].lanes[0].items[0].error, None);
        // A hidden branch's pads are drawn hidden and not flagged.
        let mut hidden = l.clone();
        hidden.branches[1].hidden = true;
        let item = &build_with(&hidden, 5700.0, &[(1, 500.0)]).paths[1].lanes[1].items[0];
        assert!(item.hidden && item.error.is_none());

        // Drags move by the pointer's travel, in route B's own distances,
        // inside route B (its length is passed as the lap).
        let moved = dragged(&l, EffectRef::RouteDash(1, 0), Grip::Body, fork + 300.0, fork + 350.0, 1500.0);
        assert!(matches!(&moved, Some(Edit::Item(EffectRef::RouteDash(1, 0), crate::items::Clip::Dash(d))) if d.at == 350.0), "{moved:?}");
        let far = dragged(&l, EffectRef::RouteRecover(1, 0), Grip::Body, 0.0, 9000.0, 1500.0);
        assert!(matches!(&far, Some(Edit::Item(_, crate::items::Clip::Recover(r))) if (r.from, r.to) == (1300.0, 1500.0)), "{far:?}");
        let end = dragged(&l, EffectRef::RouteRecover(1, 0), Grip::End, 0.0, -9000.0, 1500.0);
        assert!(matches!(&end, Some(Edit::Item(_, crate::items::Clip::Recover(r))) if (r.from, r.to) == (400.0, 400.0 + MIN_RECOVER)), "{end:?}");
        // Snapping follows where the item is drawn (fork + distance).
        let now = snapped(&l, EffectRef::RouteDash(1, 0), Grip::Body, fork + 300.0, fork + 338.0, Some(25.0));
        assert_eq!((now / 25.0).fract(), 0.0, "the plate centre lands on the lap ruler's grid");
        assert!((now - fork - 338.0).abs() <= 12.5);

        assert_eq!((lap_view(&t).paths.len(), lap_view(&t).lap), (1, 5700.0));
        // Pads go anywhere on route B; rail and profile stretches where the roads are apart.
        assert_eq!(route_zone(LaneKind::RouteBoost, 1500.0, Some((200.0, 1300.0))), (0.0, 1500.0));
        assert_eq!(route_zone(LaneKind::RouteRails, 1500.0, Some((200.0, 1300.0))), (200.0, 1300.0));
        assert_eq!(route_zone(LaneKind::RouteProfiles, 1500.0, None), (0.0, 0.0));
    }

    #[test]
    fn the_strip_has_pads_the_road_and_a_row_for_branches_side_by_side() {
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        l.branches.truncate(1);
        l.effects = Default::default();
        assert_eq!(strip(&build(&Layout { branches: Vec::new(), ..l.clone() }, 5700.0)).len(), 2, "two rows, and no more, without branches");
        // Three pads abreast are stacked, each on its own level; the next one is at the top again.
        for at in [1000.0, 1000.0, 1010.0, 1100.0] {
            l.effects.dash.push(DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        }
        l.sections = vec![ShapeSection { from: 3000.0, to: 3200.0, shape: Shape::Pipe { radius: 60.0 }, transition: 100.0, hidden: false, sizes: Vec::new() }];
        // On the pipe's ramp, though not on the pipe.
        l.rails.push(RailSection { from: 2850.0, to: 2950.0, rails: Rails::None, hidden: false });
        let b = l.branches[0].clone();
        l.branches[0].effects.dash.push(DashPlate { at: 500.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        // A second branch over the same stretch, and one after them.
        l.branches.push(Branch { ..b.clone() });
        l.branches.push(Branch { from: b.to + 100.0, to: b.to + 700.0, ..b.clone() });
        let rows = strip(&build_with(&l, 5700.0, &[(0, 1000.0)]));
        let of = |row: usize| rows[row].items.iter().map(|p| (p.item.id, p.level)).collect::<Vec<_>>();
        assert_eq!(rows.len(), 4);
        assert_eq!((of(0), rows[0].levels), (vec![(EffectRef::Dash(0), 0), (EffectRef::Dash(1), 1), (EffectRef::Dash(2), 2), (EffectRef::Dash(3), 0)], 3));
        assert_eq!((of(1), rows[1].levels), (vec![(EffectRef::Section(0), 0), (EffectRef::Rail(0), 1)], 2));
        assert_eq!(of(2), [(EffectRef::Branch(0), 0), (EffectRef::RouteDash(0, 0), 0), (EffectRef::Branch(2), 0)], "a branch, then what is on it");
        assert_eq!((of(3), rows[3].levels), (vec![(EffectRef::Branch(1), 0)], 1));
    }

    #[test]
    fn a_branchs_road_is_drawn_from_fork_to_merge() {
        let l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        let (from, to) = (l.branches[0].from, l.branches[0].to);
        let length = (to - from) * 1.6;
        let scale = RoadScale::of(&l, 0, Some(length)).unwrap();
        assert!((scale.on_lap(from + length) - to).abs() < 0.01 && scale.on_lap(from) == from);
        // The same pixels as the lap's ruler, also zoomed in; and back.
        for view in [(0.0, 5700.0), (from + 50.0, from + 300.0)] {
            let lap = Axis { lap: 5700.0, view, x0: 20.0, width: 900.0 };
            let own = scale.axis(&lap);
            for along in [0.0, length / 3.0, length] {
                assert!((own.x(from + along) - lap.x(scale.on_lap(from + along))).abs() < 0.05);
                assert!((own.distance(own.x(from + along)) - from - along).abs() < 0.5);
            }
        }
        // Not measured yet, or nonsense: the lap's own scale. No such branch: none.
        assert_eq!(RoadScale::of(&l, 0, None).unwrap().ratio, 1.0);
        assert_eq!(RoadScale::of(&l, 0, Some(0.0)).unwrap().ratio, 1.0);
        assert!(RoadScale::of(&l, 99, Some(900.0)).is_none());
    }

    #[test]
    fn the_main_lap_has_shape_boost_and_recover_lanes_in_lap_order() {
        let t = build(&layout(), 5700.0);
        assert_eq!(t.paths.len(), 1);
        let path = &t.paths[0];
        assert_eq!((path.name.as_str(), path.span), ("Main lap", (0.0, 5700.0)));
        let kinds: Vec<LaneKind> = path.lanes.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [LaneKind::Shape, LaneKind::Boost, LaneKind::Recover, LaneKind::Surface, LaneKind::Rails, LaneKind::Profiles, LaneKind::Branches]);
        let pipe = &path.lanes[0].items[0];
        assert_eq!((pipe.from, pipe.to, pipe.ramps), (1500.0, 3200.0, Some((1200.0, 3500.0))));
        assert_eq!(pipe.label, "pipe r60");
        assert!(pipe.tooltip.contains("1500") && pipe.tooltip.contains("ramps 150"), "{}", pipe.tooltip);
        let boost = &path.lanes[1].items;
        assert!(boost.windows(2).all(|w| w[0].from <= w[1].from), "items sorted along the lap");
        assert_eq!(path.lanes[2].items[0].label, "both");
    }

    #[test]
    fn surfaces_get_their_own_lane_and_drag_like_strips() {
        use gx_formats::coli_layout::SURFACE_SLIP;
        use gx_track::generate::SurfacePatch;
        let mut l = layout();
        l.effects.surfaces.push(SurfacePatch { layer: SURFACE_SLIP, from: 700.0, to: 820.0, lateral: 0.0, width: 20.0, hidden: false });
        let t = build(&l, 5700.0);
        let lane = &t.paths[0].lanes[3];
        assert_eq!((lane.name, lane.kind), ("Surfaces", LaneKind::Surface));
        assert_eq!(lane.items[0].label, "ice");
        assert!(lane.items[0].tooltip.contains("ice") && lane.items[0].tooltip.contains("700"), "{}", lane.items[0].tooltip);
        let id = EffectRef::Surface(0);
        let end = dragged(&l, id, Grip::End, 820.0, 900.0, 5700.0);
        assert!(matches!(end, Some(Edit::Surface(0, SurfacePatch { from: 700.0, to: 900.0, .. }))), "{end:?}");
        let moved = dragged(&l, id, Grip::Body, 750.0, 650.0, 5700.0);
        assert!(matches!(moved, Some(Edit::Surface(0, SurfacePatch { from: 600.0, to: 720.0, .. }))), "{moved:?}");
    }

    #[test]
    fn rail_stretches_get_their_own_lane_flagged_and_dragged() {
        use gx_track::generate::{RailSection, Rails};
        let mut l = layout();
        l.rails = vec![
            RailSection { from: 600.0, to: 900.0, rails: Rails::None, hidden: false },
            RailSection { from: 4000.0, to: 4300.0, rails: Rails::Left, hidden: false },
        ];
        let t = build(&l, 5700.0);
        let lane = &t.paths[0].lanes[4];
        assert_eq!((lane.name, lane.kind), ("Rails", LaneKind::Rails));
        assert_eq!(lane.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["no rails", "left only"]);
        assert!(lane.items[0].tooltip.contains("600") && lane.items[0].tooltip.contains("no rails"), "{}", lane.items[0].tooltip);
        assert!(lane.items.iter().all(|i| i.error.is_none() && i.handles == Handles::Resize));
        // Rails change only on road: a stretch in a tube or its ramps is flagged,
        // as are overlapping, short, and line-crossing stretches.
        for (bad, why) in [
            (RailSection { from: 1300.0, to: 1600.0, rails: Rails::None, hidden: false }, "tube"),
            (RailSection { from: 800.0, to: 1100.0, rails: Rails::Right, hidden: false }, "overlaps"),
            (RailSection { from: 4400.0, to: 4440.0, rails: Rails::Right, hidden: false }, "shorter"),
            (RailSection { from: 0.0, to: 300.0, rails: Rails::Right, hidden: false }, "line"),
            (RailSection { from: 5500.0, to: 5700.0, rails: Rails::Right, hidden: false }, "end of the lap"),
        ] {
            let mut m = l.clone();
            m.rails.push(bad);
            m.rails.sort_by(|a, b| a.from.total_cmp(&b.from));
            let t = build(&m, 5700.0);
            let item = t.paths[0].lanes[4].items.iter().find(|i| (i.from, i.to) == (bad.from, bad.to)).unwrap();
            assert!(item.error.as_deref().is_some_and(|e| e.contains(why)), "{bad:?}: {:?}", item.error);
        }
        let id = EffectRef::Rail(0);
        let end = dragged(&l, id, Grip::End, 900.0, 1000.0, 5700.0);
        assert!(matches!(end, Some(Edit::Rail(0, RailSection { from: 600.0, to: 1000.0, rails: Rails::None, .. }))), "{end:?}");
        let short = dragged(&l, id, Grip::Start, 600.0, 2000.0, 5700.0);
        assert!(matches!(short, Some(Edit::Rail(0, RailSection { from: 850.0, to: 900.0, .. }))), "at least {MIN_SECTION} long: {short:?}");
        let moved = dragged(&l, id, Grip::Body, 700.0, 500.0, 5700.0);
        assert!(matches!(moved, Some(Edit::Rail(0, RailSection { from: 400.0, to: 700.0, .. }))), "{moved:?}");
    }

    #[test]
    fn profiles_get_their_own_lane_flagged_and_dragged() {
        use gx_track::generate::{ProfileKind, ProfileSection};
        let p = |from: f32, to: f32, kind| ProfileSection { from, to, kind, height: 20.0, blend: 100.0, hidden: false };
        let mut l = layout();
        l.profiles = vec![p(600.0, 1200.0, ProfileKind::Valley)];
        let t = build(&l, 5700.0);
        let lane = &t.paths[0].lanes[5];
        assert_eq!((lane.name, lane.kind), ("Profiles", LaneKind::Profiles));
        assert_eq!(lane.items[0].label, "valley 20");
        assert!(lane.items[0].error.is_none() && lane.items[0].handles == Handles::Resize);
        for (bad, why) in [
            (p(1300.0, 1600.0, ProfileKind::Bowl), "tube"),
            (p(700.0, 1000.0, ProfileKind::Bowl), "overlaps"),
            (p(4400.0, 4440.0, ProfileKind::Bowl), "shorter"),
            (p(0.0, 300.0, ProfileKind::Bowl), "start line"),
            (p(5500.0, 5700.0, ProfileKind::Bowl), "before the lap"),
            (ProfileSection { height: 251.0, ..p(4000.0, 4400.0, ProfileKind::Hump) }, "taller"),
        ] {
            let mut m = l.clone();
            m.profiles.push(bad);
            let t = build(&m, 5700.0);
            let item = t.paths[0].lanes[5].items.iter().find(|i| (i.from, i.to) == (bad.from, bad.to)).unwrap();
            assert!(item.error.as_deref().is_some_and(|e| e.contains(why)), "{bad:?}: {:?}", item.error);
        }
        let end = dragged(&l, EffectRef::Profile(0), Grip::End, 1200.0, 1300.0, 5700.0);
        assert!(matches!(end, Some(Edit::Profile(0, ProfileSection { from: 600.0, to: 1300.0, kind: ProfileKind::Valley, .. }))), "{end:?}");
        let moved = dragged(&l, EffectRef::Profile(0), Grip::Body, 700.0, 800.0, 5700.0);
        assert!(matches!(moved, Some(Edit::Profile(0, ProfileSection { from: 700.0, to: 1300.0, .. }))), "{moved:?}");
    }

    #[test]
    fn branches_get_their_own_lane_flagged_and_dragged() {
        use gx_track::generate::{Branch, RoutePoint};
        let branch = |from: f32, to: f32| Branch { from, to, points: vec![RoutePoint { x: 0.0, y: 0.0, z: 0.0, bank: 0.0, width: None }], width: None, hidden: false, ground: false, style: Default::default(), effects: Default::default(), rails: Vec::new(), profiles: Vec::new(), sections: Vec::new(), gaps: Vec::new(), paint: Vec::new() };
        let mut l = layout();
        l.branches = vec![branch(600.0, 1200.0)];
        let t = build(&l, 5700.0);
        let lane = &t.paths[0].lanes[6];
        assert_eq!((lane.name, lane.kind), ("Branches", LaneKind::Branches));
        assert_eq!(lane.items[0].label, "B1");
        assert!(lane.items[0].error.is_none() && lane.items[0].handles == Handles::Resize);
        let flagged = |mut m: Layout, bad: Branch| {
            m.branches.push(bad.clone());
            let k = m.branches.len() - 1;
            let t = build(&m, 5700.0);
            t.paths[0].lanes[6..].iter().flat_map(|l| &l.items).find(|i| i.id == EffectRef::Branch(k)).unwrap().error.clone()
        };
        for (bad, why) in [
            (branch(4000.0, 4200.0), "shorter"),
            (branch(0.0, 500.0), "start line"),
            (branch(5300.0, 5700.0), "before the lap"),
            (branch(1300.0, 1900.0), "tube"), // the pipe's ramps reach 1200..3500
            (Branch { points: vec![], ..branch(4000.0, 4600.0) }, "a point"),
            (Branch { width: Some(2.0), ..branch(4000.0, 4600.0) }, "width"),
        ] {
            let error = flagged(l.clone(), bad.clone());
            assert!(error.as_deref().is_some_and(|e| e.contains(why)), "{bad:?}: {error:?}");
        }
        assert_eq!(flagged(l.clone(), branch(4000.0, 4600.0)), None, "clear road is fine");
        let mut shared = l.clone();
        shared.rails.push(RailSection { from: 4100.0, to: 4200.0, rails: Rails::None, hidden: false });
        shared.profiles.push(ProfileSection { from: 4700.0, to: 4800.0, kind: gx_track::generate::ProfileKind::Bowl, height: 10.0, blend: 20.0, hidden: false });
        assert_eq!(flagged(shared.clone(), branch(4000.0, 4600.0)), None, "the lap road keeps its rail stretches beside a branch");
        assert_eq!(flagged(shared.clone(), branch(4400.0, 5100.0)), None, "and a profile where the two are apart");
        assert!(flagged(shared, branch(4650.0, 5100.0)).is_some_and(|e| e.contains("profile")), "not where they part");
        // Any number of them, side by side too; a fourth road at one place
        // is ground, and says so.
        let mut many = l.clone();
        many.branches = (0..7).map(|k| branch(300.0 + 700.0 * k as f32, 700.0 + 700.0 * k as f32)).chain((0..3).map(|_| branch(4000.0, 4600.0))).collect();
        many.sections.clear();
        let t = build(&many, 5700.0);
        let lanes = &t.paths[0].lanes[6..];
        assert!(lanes.len() > 2, "a row for each road at one place");
        assert!(lanes.iter().all(|l| l.kind == LaneKind::Branches && l.items.windows(2).all(|w| w[0].to <= w[1].from)), "no branch lies over another");
        let items: Vec<&Item> = lanes.iter().flat_map(|l| &l.items).collect();
        assert!(items.iter().all(|i| i.error.is_none()), "{:?}", items.iter().map(|i| &i.error).collect::<Vec<_>>());
        assert_eq!(items.iter().filter(|i| i.tooltip.contains("solid ground")).count(), 2);
        // Drags keep the length at least the generator's minimum.
        let end = dragged(&l, EffectRef::Branch(0), Grip::End, 1200.0, 1300.0, 5700.0);
        assert!(matches!(&end, Some(Edit::Branch(0, b)) if (b.from, b.to) == (600.0, 1300.0) && b.points.len() == 1), "{end:?}");
        let short = dragged(&l, EffectRef::Branch(0), Grip::End, 1200.0, 700.0, 5700.0);
        assert!(matches!(&short, Some(Edit::Branch(0, b)) if b.to == 900.0), "{short:?}");
        let moved = dragged(&l, EffectRef::Branch(0), Grip::Body, 700.0, 800.0, 5700.0);
        assert!(matches!(&moved, Some(Edit::Branch(0, b)) if (b.from, b.to) == (700.0, 1300.0)), "{moved:?}");
    }

    #[test]
    fn a_lane_placed_across_the_road_says_where() {
        let mut l = layout();
        l.effects.recover[0].lateral = Some(0.0);
        let t = build(&l, 5700.0);
        let item = &t.paths[0].lanes[2].items[0];
        assert_eq!(item.label, "across +0.0");
        assert!(item.tooltip.contains("across +0.00"), "{}", item.tooltip);
    }

    #[test]
    fn items_breaking_a_rule_carry_the_reason() {
        let mut l = layout();
        l.effects.dash.push(DashPlate { at: 1300.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }); // in the entry ramp
        l.sections.push(ShapeSection { from: 3400.0, to: 3450.0, shape: Shape::Cylinder { radius: 60.0 }, transition: 0.0, hidden: false, sizes: Vec::new() });
        let t = build(&l, 5700.0);
        let lanes = &t.paths[0].lanes;
        let dash = lanes[1].items.iter().find(|i| i.from < 1310.0 && i.to > 1290.0).unwrap();
        assert_eq!(dash.error, None, "pads may sit on tube walls and ramps");
        let second = &lanes[0].items[1];
        let reason = second.error.as_deref().unwrap();
        assert!(reason.contains("overlaps") || reason.contains("shorter"), "{reason}");
        assert!(lanes[0].items[0].error.as_deref().is_some_and(|e| e.contains("overlaps")), "both overlapping sections are flagged");
        // Past the lap end: flagged, not panicking.
        l.sections[0].to = 9000.0;
        let t = build(&l, 5700.0);
        assert!(t.paths[0].lanes[0].items[0].error.is_some());
        // A clean layout flags nothing.
        assert!(build(&layout(), 5700.0).paths[0].lanes.iter().flat_map(|l| &l.items).all(|i| i.error.is_none()));
    }

    #[test]
    fn axis_maps_both_ways_and_ticks_stay_readable() {
        let axis = Axis::full(5700.0, 100.0, 1140.0);
        assert_eq!(axis.x(0.0), 100.0);
        assert!((axis.distance(axis.x(2345.0)) - 2345.0).abs() < 1e-3);
        assert_eq!(axis.distance(-50.0), 0.0, "clamped to the lap");
        let step = axis.tick_step();
        assert!(axis.x(step) - axis.x(0.0) >= 60.0 && [100.0, 250.0, 500.0, 1000.0].contains(&step), "{step}");
        let empty = Axis::full(0.0, 0.0, 500.0);
        assert!(empty.x(10.0).is_finite() && empty.distance(10.0) == 0.0);
    }

    #[test]
    fn hits_find_bodies_edges_ramps_and_keep_small_items_grabbable() {
        let axis = Axis::full(5700.0, 0.0, 1140.0); // 5 units per px
        let t = build(&layout(), 5700.0);
        let pipe = &t.paths[0].lanes[0].items[0];
        assert_eq!(hit(&axis, pipe, axis.x(2300.0)), Some(Grip::Body));
        assert_eq!(hit(&axis, pipe, axis.x(1500.0) + 1.0), Some(Grip::Start));
        assert_eq!(hit(&axis, pipe, axis.x(3200.0) - 1.0), Some(Grip::End));
        assert_eq!(hit(&axis, pipe, axis.x(1200.0) + 1.0), Some(Grip::RampStart));
        assert_eq!(hit(&axis, pipe, axis.x(3500.0) - 1.0), Some(Grip::RampEnd));
        assert_eq!(hit(&axis, pipe, axis.x(4000.0)), None);
        let plate = &t.paths[0].lanes[1].items[0]; // 20 long = 4 px
        let centre = axis.x((plate.from + plate.to) / 2.0);
        assert_eq!(hit(&axis, plate, centre + 3.5), Some(Grip::Body), "8 px minimum");
        assert_eq!(hit(&axis, plate, centre + 6.0), None);
    }

    #[test]
    fn drags_move_resize_and_clamp() {
        let l = layout();
        let s = EffectRef::Section(0);
        let moved = dragged(&l, s, Grip::Body, 2000.0, 2100.0, 5700.0);
        assert!(matches!(moved, Some(Edit::Section(0, ShapeSection { from: 1600.0, to: 3300.0, .. }))), "{moved:?}");
        let ramp = dragged(&l, s, Grip::RampStart, 1200.0, 1100.0, 5700.0);
        assert!(matches!(ramp, Some(Edit::Section(0, ShapeSection { transition: 200.0, .. }))), "{ramp:?}");
        let shrink = dragged(&l, s, Grip::End, 3200.0, 1000.0, 5700.0);
        assert!(matches!(shrink, Some(Edit::Section(0, ShapeSection { to, .. })) if to > 1500.0), "{shrink:?}");
        let far = dragged(&l, s, Grip::Body, 2000.0, 99_999.0, 5700.0);
        assert!(matches!(far, Some(Edit::Section(0, ShapeSection { to: 5700.0, .. }))), "clamped to the lap: {far:?}");
        let d = dragged(&l, EffectRef::Dash(0), Grip::Body, 250.0, 400.0, 5700.0);
        assert!(matches!(d, Some(Edit::Dash(0, DashPlate { at: 400.0, .. }))), "{d:?}");
        let r = dragged(&l, EffectRef::Recover(0), Grip::Start, 5000.0, 5100.0, 5700.0);
        assert!(matches!(r, Some(Edit::Recover(0, RecoverStrip { from: 5100.0, to: 5600.0, side: Side::Both, .. }))), "{r:?}");
        assert_eq!(dragged(&l, EffectRef::Dash(99), Grip::Body, 0.0, 1.0, 5700.0), None);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer_and_stays_in_the_lap() {
        let full = (0.0, 5700.0);
        let z = zoom_about(full, 5700.0, 1000.0, 0.5);
        assert!((z.1 - z.0 - 2850.0).abs() < 1e-3);
        let (before, after) = (Axis { lap: 5700.0, view: full, x0: 0.0, width: 1140.0 }, Axis { lap: 5700.0, view: z, x0: 0.0, width: 1140.0 });
        assert!((before.x(1000.0) - after.x(1000.0)).abs() < 1e-2, "1000 stays under the pointer");
        assert_eq!(zoom_about(full, 5700.0, 1000.0, 4.0), full, "never wider than the lap");
        let tight = zoom_about(full, 5700.0, 1000.0, 1e-6);
        assert!((tight.1 - tight.0 - MIN_VIEW).abs() < 1e-3, "never narrower than {MIN_VIEW}");
        assert_eq!(pan((0.0, 1000.0), 5700.0, -500.0), (0.0, 1000.0));
        assert_eq!(pan((0.0, 1000.0), 5700.0, 99_999.0), (4700.0, 5700.0));
        assert_eq!(clamp_view((f32::NAN, 3.0), 5700.0), full);
        let framed = frame((2000.0, 3000.0), 5700.0);
        assert!(framed.0 < 2000.0 && framed.1 > 3000.0);
        // Zoomed in, the ticks get finer and off-view items fall outside the strip.
        let axis = Axis { lap: 5700.0, view: (1000.0, 1200.0), x0: 0.0, width: 1000.0 };
        assert!(axis.tick_step() <= 50.0, "{}", axis.tick_step());
        assert!(axis.x(3000.0) > 1000.0 && axis.x(500.0) < 0.0);
        assert!((axis.distance(500.0) - 1100.0).abs() < 1e-3);
    }

    #[test]
    fn drags_snap_the_dragged_part_to_the_grid() {
        let l = layout();
        // Section 0 starts at 1500: grabbed at 2000 and moved by 37 – from 1537 – snaps to 1525.
        let now = snapped(&l, EffectRef::Section(0), Grip::Body, 2000.0, 2037.0, Some(25.0));
        assert_eq!(now, 2025.0);
        let end = snapped(&l, EffectRef::Section(0), Grip::End, 3200.0, 3211.0, Some(25.0));
        assert_eq!(end, 3200.0);
        assert_eq!(snapped(&l, EffectRef::Section(0), Grip::RampStart, 1200.0, 1211.0, Some(25.0)), 1211.0, "ramps are free");
        assert_eq!(snapped(&l, EffectRef::Section(0), Grip::Body, 2000.0, 2037.0, None), 2037.0);
        assert_eq!(snap(1234.0, 100.0), 1200.0);
    }

    #[test]
    fn shift_click_selects_the_block_between_two_items() {
        let mut l = layout();
        l.effects.surfaces.push(SurfacePatch { layer: gx_formats::coli_layout::SURFACE_SLIP, from: 2500.0, to: 2700.0, lateral: 0.0, width: 20.0, hidden: false });
        let t = build(&l, 5700.0);
        let pipe = EffectRef::Section(0); // row 0, 1500..3200
        let ice = EffectRef::Surface(0); // row 3, 2500..2700
        let block = range(&t, pipe, ice);
        assert!(block.contains(&pipe) && block.contains(&ice));
        for id in &block {
            let item = t.paths[0].lanes.iter().flat_map(|l| &l.items).find(|i| i.id == *id).unwrap();
            assert!(item.to >= 1500.0 && item.from <= 3200.0, "{id:?} is inside the block");
        }
        assert!(!block.iter().any(|id| matches!(id, EffectRef::Rail(_))), "rows below the block are left out");
        assert_eq!(items_in(&t, 0..=0, (0.0, 100.0)), Vec::<EffectRef>::new());
        assert_eq!(items_in(&t, 0..=4, (3100.0, 1600.0)).first(), Some(&pipe), "spans may be given backwards");
    }

    #[test]
    fn hidden_items_are_marked_never_flagged_and_ignored_by_others() {
        let mut l = layout();
        l.sections.push(ShapeSection { from: 2000.0, to: 2100.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: true, sizes: Vec::new() });
        let t = build(&l, 5700.0);
        let shape = &t.paths[0].lanes[0].items;
        assert!(shape.iter().all(|i| i.error.is_none()), "the hidden overlap flags neither section");
        assert_eq!(shape.iter().filter(|i| i.hidden).count(), 1);
    }

    #[test]
    fn a_second_path_is_laid_out_on_the_same_axis() {
        // The model is not tied to one path: a branch row reuses lanes and hits.
        let mut t = build(&layout(), 5700.0);
        let mut branch = t.paths[0].clone();
        branch.name = "Branch A".into();
        branch.span = (2000.0, 4000.0);
        t.paths.push(branch);
        let axis = Axis::full(t.lap, 0.0, 1140.0);
        let rows: Vec<(usize, usize)> = rows(&t).collect();
        assert_eq!(rows.len(), 14, "two paths x seven lanes");
        assert_eq!(rows[7], (1, 0));
        assert_eq!(hit(&axis, &t.paths[1].lanes[0].items[0], axis.x(2300.0)), Some(Grip::Body));
    }
}
