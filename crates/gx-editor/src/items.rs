//! Layout items by reference: what the timeline's selection tools do to any
//! section, pad, patch or rail stretch (span, hide, move, copy, split,
//! remove) without a match per tool.

use crate::layout_doc::EffectRef;
use crate::pick::MIN_RECOVER;
use gx_track::generate::{Branch, DashPlate, Effects, ProfileSection, RailSection, RecoverStrip, ShapeSection, SurfacePatch};
use gx_track::layout::Layout;

/// The kinds of item, in timeline lane order (route B's pads before the
/// branches, so a removal takes the pads first).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ItemKind {
    Section,
    Dash,
    Recover,
    Surface,
    Rail,
    Profile,
    RouteDash,
    RouteRecover,
    RouteSurface,
    RouteRail,
    RouteProfile,
    RouteSection,
    Branch,
}

impl ItemKind {
    pub const ALL: [ItemKind; 13] = [
        ItemKind::Section,
        ItemKind::Dash,
        ItemKind::Recover,
        ItemKind::Surface,
        ItemKind::Rail,
        ItemKind::Profile,
        ItemKind::RouteDash,
        ItemKind::RouteRecover,
        ItemKind::RouteSurface,
        ItemKind::RouteRail,
        ItemKind::RouteProfile,
        ItemKind::RouteSection,
        ItemKind::Branch,
    ];
}

impl EffectRef {
    pub fn kind(self) -> ItemKind {
        match self {
            EffectRef::Section(_) => ItemKind::Section,
            EffectRef::Dash(_) => ItemKind::Dash,
            EffectRef::Recover(_) => ItemKind::Recover,
            EffectRef::Surface(_) => ItemKind::Surface,
            EffectRef::Rail(_) => ItemKind::Rail,
            EffectRef::Profile(_) => ItemKind::Profile,
            EffectRef::Branch(_) => ItemKind::Branch,
            EffectRef::RouteDash(..) => ItemKind::RouteDash,
            EffectRef::RouteRecover(..) => ItemKind::RouteRecover,
            EffectRef::RouteSurface(..) => ItemKind::RouteSurface,
            EffectRef::RouteRail(..) => ItemKind::RouteRail,
            EffectRef::RouteProfile(..) => ItemKind::RouteProfile,
            EffectRef::RouteSection(..) => ItemKind::RouteSection,
        }
    }

    /// Index in its list (a route B pad's: in its branch's list).
    pub fn index(self) -> usize {
        match self {
            EffectRef::Section(k) | EffectRef::Dash(k) | EffectRef::Recover(k) | EffectRef::Surface(k) | EffectRef::Rail(k) | EffectRef::Profile(k) | EffectRef::Branch(k) => k,
            EffectRef::RouteDash(_, i) | EffectRef::RouteRecover(_, i) | EffectRef::RouteSurface(_, i) | EffectRef::RouteRail(_, i) | EffectRef::RouteProfile(_, i) | EffectRef::RouteSection(_, i) => i,
        }
    }

    /// The branch whose route B holds this pad (`None` for lap items).
    pub fn branch(self) -> Option<usize> {
        match self {
            EffectRef::RouteDash(k, _) | EffectRef::RouteRecover(k, _) | EffectRef::RouteSurface(k, _) | EffectRef::RouteRail(k, _) | EffectRef::RouteProfile(k, _) | EffectRef::RouteSection(k, _) => Some(k),
            _ => None,
        }
    }

    /// This lap pad's counterpart on branch `k`'s route B (other kinds
    /// unchanged).
    pub fn on_route(self, k: usize) -> EffectRef {
        self.at(Some(k), self.index())
    }

    /// The same kind of item at index `i` of branch `home`'s route B (pads
    /// only) or of the lap's lists.
    fn at(self, home: Option<usize>, i: usize) -> EffectRef {
        match (self.kind(), home) {
            (ItemKind::Section | ItemKind::RouteSection, None) => EffectRef::Section(i),
            (ItemKind::Section | ItemKind::RouteSection, Some(k)) => EffectRef::RouteSection(k, i),
            (ItemKind::Rail | ItemKind::RouteRail, None) => EffectRef::Rail(i),
            (ItemKind::Rail | ItemKind::RouteRail, Some(k)) => EffectRef::RouteRail(k, i),
            (ItemKind::Profile | ItemKind::RouteProfile, None) => EffectRef::Profile(i),
            (ItemKind::Profile | ItemKind::RouteProfile, Some(k)) => EffectRef::RouteProfile(k, i),
            (ItemKind::Branch, _) => EffectRef::Branch(i),
            (ItemKind::Dash | ItemKind::RouteDash, None) => EffectRef::Dash(i),
            (ItemKind::Recover | ItemKind::RouteRecover, None) => EffectRef::Recover(i),
            (ItemKind::Surface | ItemKind::RouteSurface, None) => EffectRef::Surface(i),
            (ItemKind::Dash | ItemKind::RouteDash, Some(k)) => EffectRef::RouteDash(k, i),
            (ItemKind::Recover | ItemKind::RouteRecover, Some(k)) => EffectRef::RouteRecover(k, i),
            (ItemKind::Surface | ItemKind::RouteSurface, Some(k)) => EffectRef::RouteSurface(k, i),
        }
    }
}

/// The pads of the lap (`home` = `None`) or of a branch's route B.
fn effects(layout: &Layout, home: Option<usize>) -> Option<&Effects> {
    match home {
        None => Some(&layout.effects),
        Some(k) => layout.branches.get(k).map(|b| &b.effects),
    }
}

fn effects_mut(layout: &mut Layout, home: Option<usize>) -> Option<&mut Effects> {
    match home {
        None => Some(&mut layout.effects),
        Some(k) => layout.branches.get_mut(k).map(|b| &mut b.effects),
    }
}

/// Where `id`'s distances start along the lap: a route B pad's are measured
/// from its branch's fork (so the timeline draws it at fork + distance);
/// everything else from the start line.
pub fn offset(layout: &Layout, id: EffectRef) -> f32 {
    id.branch().and_then(|k| layout.branches.get(k)).map_or(0.0, |b| b.from)
}

/// A copy of one item (the clipboard, duplicates, split halves).
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Section(ShapeSection),
    Dash(DashPlate),
    Recover(RecoverStrip),
    Surface(SurfacePatch),
    Rail(RailSection),
    Profile(ProfileSection),
    Branch(Box<Branch>),
}

impl Clip {
    /// What the editor calls this kind of item.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Clip::Section(_) => "Tube section",
            Clip::Dash(_) => "Boost pad",
            Clip::Recover(_) => "Recover strip",
            Clip::Surface(p) => match crate::layout_doc::surface_name(p.layer) {
                Some("jump") => "Jump plate",
                Some("ice") => "Ice",
                Some("dirt") => "Dirt",
                Some("damage") => "Damage zone",
                _ => "Surface",
            },
            Clip::Rail(_) => "Rail stretch",
            Clip::Profile(_) => "Road profile",
            Clip::Branch(_) => "Branch",
        }
    }

    /// Lap span (a dash plate's is its length about `at`).
    pub fn span(&self) -> (f32, f32) {
        match self {
            Clip::Section(s) => (s.from, s.to),
            Clip::Dash(d) => (d.at - d.length / 2.0, d.at + d.length / 2.0),
            Clip::Recover(r) => (r.from, r.to),
            Clip::Surface(p) => (p.from, p.to),
            Clip::Rail(r) => (r.from, r.to),
            Clip::Profile(p) => (p.from, p.to),
            Clip::Branch(b) => (b.from, b.to),
        }
    }

    /// This item moved `delta` along the lap.
    pub fn shifted(&self, delta: f32) -> Clip {
        let mut clip = self.clone();
        match &mut clip {
            Clip::Section(s) => (s.from, s.to) = (s.from + delta, s.to + delta),
            Clip::Dash(d) => d.at += delta,
            Clip::Recover(r) => (r.from, r.to) = (r.from + delta, r.to + delta),
            Clip::Surface(p) => (p.from, p.to) = (p.from + delta, p.to + delta),
            Clip::Rail(r) => (r.from, r.to) = (r.from + delta, r.to + delta),
            Clip::Profile(p) => (p.from, p.to) = (p.from + delta, p.to + delta),
            // Route B's points are world positions: only the lap span moves.
            Clip::Branch(b) => (b.from, b.to) = (b.from + delta, b.to + delta),
        }
        clip
    }

    /// The two halves of this item cut at `at`, when it is a strip or patch
    /// and both halves keep the minimum length. Tube sections (a cut would
    /// add ramps), dash plates and rail stretches (adjacent stretches are
    /// refused by the generator) do not split.
    pub fn split(&self, at: f32) -> Option<(Clip, Clip)> {
        let (from, to) = self.span();
        if !(at - from >= MIN_RECOVER && to - at >= MIN_RECOVER) {
            return None;
        }
        match self {
            Clip::Recover(r) => Some((Clip::Recover(RecoverStrip { to: at, ..r.clone() }), Clip::Recover(RecoverStrip { from: at, ..r.clone() }))),
            Clip::Surface(p) => Some((Clip::Surface(SurfacePatch { to: at, ..p.clone() }), Clip::Surface(SurfacePatch { from: at, ..p.clone() }))),
            _ => None,
        }
    }

    pub fn hidden(&self) -> bool {
        match self {
            Clip::Section(s) => s.hidden,
            Clip::Dash(d) => d.hidden,
            Clip::Recover(r) => r.hidden,
            Clip::Surface(p) => p.hidden,
            Clip::Rail(r) => r.hidden,
            Clip::Profile(p) => p.hidden,
            Clip::Branch(b) => b.hidden,
        }
    }

    pub fn with_hidden(&self, hidden: bool) -> Clip {
        let mut clip = self.clone();
        match &mut clip {
            Clip::Section(s) => s.hidden = hidden,
            Clip::Dash(d) => d.hidden = hidden,
            Clip::Recover(r) => r.hidden = hidden,
            Clip::Surface(p) => p.hidden = hidden,
            Clip::Rail(r) => r.hidden = hidden,
            Clip::Profile(p) => p.hidden = hidden,
            Clip::Branch(b) => b.hidden = hidden,
        }
        clip
    }

    /// Whether every value is finite and the span not inverted.
    pub fn is_sane(&self) -> bool {
        let (from, to) = self.span();
        from.is_finite() && to.is_finite() && to > from
    }
}

/// Item `id` (a route B pad in its own distances: from the fork).
pub fn clip(layout: &Layout, id: EffectRef) -> Option<Clip> {
    let k = id.index();
    Some(match id.kind() {
        ItemKind::Section => Clip::Section(layout.sections.get(k)?.clone()),
        ItemKind::Dash | ItemKind::RouteDash => Clip::Dash(effects(layout, id.branch())?.dash.get(k)?.clone()),
        ItemKind::Recover | ItemKind::RouteRecover => Clip::Recover(effects(layout, id.branch())?.recover.get(k)?.clone()),
        ItemKind::Surface | ItemKind::RouteSurface => Clip::Surface(effects(layout, id.branch())?.surfaces.get(k)?.clone()),
        ItemKind::Rail => Clip::Rail(*layout.rails.get(k)?),
        ItemKind::RouteRail => Clip::Rail(*layout.branches.get(id.branch()?)?.rails.get(k)?),
        ItemKind::Profile => Clip::Profile(*layout.profiles.get(k)?),
        ItemKind::RouteProfile => Clip::Profile(*layout.branches.get(id.branch()?)?.profiles.get(k)?),
        ItemKind::RouteSection => Clip::Section(layout.branches.get(id.branch()?)?.sections.get(k)?.clone()),
        ItemKind::Branch => Clip::Branch(Box::new(layout.branches.get(k)?.clone())),
    })
}

/// Every item of `kind`, in list order (route B pads: branch by branch).
pub fn of_kind(layout: &Layout, kind: ItemKind) -> Vec<EffectRef> {
    let route = |pick: fn(&Effects) -> usize, make: fn(usize, usize) -> EffectRef| -> Vec<EffectRef> {
        layout.branches.iter().enumerate().flat_map(|(k, b)| (0..pick(&b.effects)).map(move |i| make(k, i))).collect()
    };
    match kind {
        ItemKind::Section => (0..layout.sections.len()).map(EffectRef::Section).collect(),
        ItemKind::Dash => (0..layout.effects.dash.len()).map(EffectRef::Dash).collect(),
        ItemKind::Recover => (0..layout.effects.recover.len()).map(EffectRef::Recover).collect(),
        ItemKind::Surface => (0..layout.effects.surfaces.len()).map(EffectRef::Surface).collect(),
        ItemKind::Rail => (0..layout.rails.len()).map(EffectRef::Rail).collect(),
        ItemKind::Profile => (0..layout.profiles.len()).map(EffectRef::Profile).collect(),
        ItemKind::Branch => (0..layout.branches.len()).map(EffectRef::Branch).collect(),
        ItemKind::RouteDash => route(|e| e.dash.len(), EffectRef::RouteDash),
        ItemKind::RouteRecover => route(|e| e.recover.len(), EffectRef::RouteRecover),
        ItemKind::RouteSurface => route(|e| e.surfaces.len(), EffectRef::RouteSurface),
        ItemKind::RouteRail => layout.branches.iter().enumerate().flat_map(|(k, b)| (0..b.rails.len()).map(move |i| EffectRef::RouteRail(k, i))).collect(),
        ItemKind::RouteProfile => layout.branches.iter().enumerate().flat_map(|(k, b)| (0..b.profiles.len()).map(move |i| EffectRef::RouteProfile(k, i))).collect(),
        ItemKind::RouteSection => layout.branches.iter().enumerate().flat_map(|(k, b)| (0..b.sections.len()).map(move |i| EffectRef::RouteSection(k, i))).collect(),
    }
}

pub fn count(layout: &Layout, kind: ItemKind) -> usize {
    of_kind(layout, kind).len()
}

pub fn exists(layout: &Layout, id: EffectRef) -> bool {
    clip(layout, id).is_some()
}

/// Every item of `layout`, in lane order.
pub fn all(layout: &Layout) -> Vec<EffectRef> {
    ItemKind::ALL.into_iter().flat_map(|kind| of_kind(layout, kind)).collect()
}

/// Replace item `id` with `clip` (of the same kind; otherwise nothing).
pub fn replace(layout: &mut Layout, id: EffectRef, clip: Clip) {
    let k = id.index();
    match (clip, id.kind()) {
        (Clip::Section(s), ItemKind::Section) => {
            if let Some(slot) = layout.sections.get_mut(k) {
                *slot = s;
            }
        }
        (Clip::Section(s), ItemKind::RouteSection) => {
            if let Some(slot) = id.branch().and_then(|b| layout.branches.get_mut(b)).and_then(|b| b.sections.get_mut(k)) {
                *slot = s;
            }
        }
        (Clip::Dash(d), ItemKind::Dash | ItemKind::RouteDash) => {
            if let Some(slot) = effects_mut(layout, id.branch()).and_then(|e| e.dash.get_mut(k)) {
                *slot = d;
            }
        }
        (Clip::Recover(r), ItemKind::Recover | ItemKind::RouteRecover) => {
            if let Some(slot) = effects_mut(layout, id.branch()).and_then(|e| e.recover.get_mut(k)) {
                *slot = r;
            }
        }
        (Clip::Surface(p), ItemKind::Surface | ItemKind::RouteSurface) => {
            if let Some(slot) = effects_mut(layout, id.branch()).and_then(|e| e.surfaces.get_mut(k)) {
                *slot = p;
            }
        }
        (Clip::Rail(r), ItemKind::Rail) => {
            if let Some(slot) = layout.rails.get_mut(k) {
                *slot = r;
            }
        }
        (Clip::Rail(r), ItemKind::RouteRail) => {
            if let Some(slot) = id.branch().and_then(|b| layout.branches.get_mut(b)).and_then(|b| b.rails.get_mut(k)) {
                *slot = r;
            }
        }
        (Clip::Profile(p), ItemKind::Profile) => {
            if let Some(slot) = layout.profiles.get_mut(k) {
                *slot = p;
            }
        }
        (Clip::Profile(p), ItemKind::RouteProfile) => {
            if let Some(slot) = id.branch().and_then(|b| layout.branches.get_mut(b)).and_then(|b| b.profiles.get_mut(k)) {
                *slot = p;
            }
        }
        (Clip::Branch(b), ItemKind::Branch) => {
            if let Some(slot) = layout.branches.get_mut(k) {
                *slot = *b;
            }
        }
        _ => {}
    }
}

/// Append `clip`; its new reference. A pad or rail stretch goes to branch
/// `home`'s route B when given (and that branch exists), else to the lap;
/// other kinds are always the lap's.
pub fn insert(layout: &mut Layout, home: Option<usize>, clip: Clip) -> EffectRef {
    let home = home.filter(|&k| k < layout.branches.len());
    match clip {
        Clip::Section(s) => match home {
            Some(k) => {
                layout.branches[k].sections.push(s);
                EffectRef::RouteSection(k, layout.branches[k].sections.len() - 1)
            }
            None => {
                layout.sections.push(s);
                EffectRef::Section(layout.sections.len() - 1)
            }
        },
        Clip::Dash(d) => {
            let list = &mut effects_mut(layout, home).expect("home checked").dash;
            list.push(d);
            EffectRef::Dash(0).at(home, list.len() - 1)
        }
        Clip::Recover(r) => {
            let list = &mut effects_mut(layout, home).expect("home checked").recover;
            list.push(r);
            EffectRef::Recover(0).at(home, list.len() - 1)
        }
        Clip::Surface(p) => {
            let list = &mut effects_mut(layout, home).expect("home checked").surfaces;
            list.push(p);
            EffectRef::Surface(0).at(home, list.len() - 1)
        }
        Clip::Rail(r) => match home {
            Some(k) => {
                layout.branches[k].rails.push(r);
                EffectRef::RouteRail(k, layout.branches[k].rails.len() - 1)
            }
            None => {
                layout.rails.push(r);
                EffectRef::Rail(layout.rails.len() - 1)
            }
        },
        Clip::Profile(p) => match home {
            Some(k) => {
                layout.branches[k].profiles.push(p);
                EffectRef::RouteProfile(k, layout.branches[k].profiles.len() - 1)
            }
            None => {
                layout.profiles.push(p);
                EffectRef::Profile(layout.profiles.len() - 1)
            }
        },
        Clip::Branch(b) => {
            layout.branches.push(*b);
            EffectRef::Branch(layout.branches.len() - 1)
        }
    }
}

/// Remove every item in `ids` (unknown ones are ignored).
pub fn remove(layout: &mut Layout, ids: &[EffectRef]) {
    let mut ids: Vec<EffectRef> = ids.iter().copied().filter(|&id| exists(layout, id)).collect();
    ids.sort_by_key(|id| (id.kind(), id.branch(), std::cmp::Reverse(id.index())));
    ids.dedup();
    for id in ids {
        let k = id.index();
        match id.kind() {
            ItemKind::Section => drop(layout.sections.remove(k)),
            ItemKind::Dash | ItemKind::RouteDash => drop(effects_mut(layout, id.branch()).map(|e| e.dash.remove(k))),
            ItemKind::Recover | ItemKind::RouteRecover => drop(effects_mut(layout, id.branch()).map(|e| e.recover.remove(k))),
            ItemKind::Surface | ItemKind::RouteSurface => drop(effects_mut(layout, id.branch()).map(|e| e.surfaces.remove(k))),
            ItemKind::Rail => drop(layout.rails.remove(k)),
            ItemKind::RouteRail => drop(id.branch().and_then(|b| layout.branches.get_mut(b)).map(|b| b.rails.remove(k))),
            ItemKind::Profile => drop(layout.profiles.remove(k)),
            ItemKind::RouteSection => drop(id.branch().and_then(|b| layout.branches.get_mut(b)).map(|b| b.sections.remove(k))),
            ItemKind::RouteProfile => drop(id.branch().and_then(|b| layout.branches.get_mut(b)).map(|b| b.profiles.remove(k))),
            ItemKind::Branch => drop(layout.branches.remove(k)),
        }
    }
}

/// Where `id` is after removing `removed`, if it survives (a route B pad
/// goes with its branch, and follows it when earlier branches go).
pub fn after_removal(id: EffectRef, removed: &[EffectRef]) -> Option<EffectRef> {
    if removed.contains(&id) || id.branch().is_some_and(|k| removed.contains(&EffectRef::Branch(k))) {
        return None;
    }
    let before = removed.iter().filter(|r| r.kind() == id.kind() && r.branch() == id.branch() && r.index() < id.index()).count();
    let home = id.branch().map(|k| k - removed.iter().filter(|r| matches!(r, EffectRef::Branch(j) if *j < k)).count());
    Some(id.at(home, id.index() - before))
}

/// The lap span `ids` cover in the timeline (route B pads from their fork).
pub fn extent_on_lap(layout: &Layout, ids: &[EffectRef]) -> Option<(f32, f32)> {
    ids.iter()
        .filter_map(|&id| clip(layout, id).map(|c| (c.span(), offset(layout, id))))
        .map(|((from, to), o)| (from + o, to + o))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// The span covered by `ids` together, each in its own distances.
pub fn extent(layout: &Layout, ids: &[EffectRef]) -> Option<(f32, f32)> {
    ids.iter().filter_map(|&id| clip(layout, id)).map(|c| c.span()).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// `ids` of `start` moved together by `delta`, clamped so all stay inside
/// `0..lap`.
pub fn moved(start: &Layout, ids: &[EffectRef], delta: f32, lap: f32) -> Layout {
    let mut next = start.clone();
    let Some((from, to)) = extent(start, ids) else { return next };
    let delta = delta.clamp(-from.max(0.0), (lap - to).max(0.0));
    for &id in ids {
        if let Some(c) = clip(start, id) {
            replace(&mut next, id, c.shifted(delta));
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_track::generate::{Rails, Shape, Side};

    fn layout() -> Layout {
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        l.sections = vec![ShapeSection { from: 1500.0, to: 3200.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() }];
        l.rails = vec![RailSection { from: 4000.0, to: 4300.0, rails: Rails::None, hidden: false }];
        l
    }

    #[test]
    fn every_item_has_a_span_and_round_trips_through_a_clip() {
        let l = layout();
        let ids = all(&l);
        assert_eq!(ids.first(), Some(&EffectRef::Section(0)));
        assert_eq!(ids.last(), Some(&EffectRef::Rail(0)));
        for id in ids {
            let c = clip(&l, id).unwrap();
            let mut m = l.clone();
            replace(&mut m, id, c.shifted(10.0).shifted(-10.0));
            assert_eq!(m, l, "{id:?}");
            assert!(c.is_sane());
        }
        assert_eq!(clip(&l, EffectRef::Dash(99)), None);
    }

    #[test]
    fn removing_many_keeps_the_rest_and_says_where_they_went() {
        let mut l = layout();
        for at in [2000.0, 2500.0] {
            l.effects.dash.push(DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        }
        let dashes = l.effects.dash.len();
        remove(&mut l, &[EffectRef::Dash(0), EffectRef::Dash(2), EffectRef::Rail(0), EffectRef::Dash(0)]);
        assert_eq!(l.effects.dash.len(), dashes - 2);
        assert!(l.rails.is_empty());
        let removed = [EffectRef::Dash(0), EffectRef::Dash(2)];
        assert_eq!(after_removal(EffectRef::Dash(1), &removed), Some(EffectRef::Dash(0)));
        assert_eq!(after_removal(EffectRef::Dash(3), &removed), Some(EffectRef::Dash(1)));
        assert_eq!(after_removal(EffectRef::Dash(2), &removed), None);
        assert_eq!(after_removal(EffectRef::Recover(0), &removed), Some(EffectRef::Recover(0)));
    }

    #[test]
    fn route_b_pads_are_items_of_their_branch() {
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        assert!(l.branches.len() >= 2);
        let plate = |at: f32| DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false };
        let a = insert(&mut l, Some(1), Clip::Dash(plate(100.0)));
        let b = insert(&mut l, Some(1), Clip::Dash(plate(300.0)));
        let strip = insert(&mut l, Some(0), Clip::Recover(RecoverStrip { from: 50.0, to: 250.0, side: Side::Both, width: None, lateral: None, hidden: false }));
        assert_eq!((a, b, strip), (EffectRef::RouteDash(1, 0), EffectRef::RouteDash(1, 1), EffectRef::RouteRecover(0, 0)));
        assert_eq!(l.branches[1].effects.dash.len(), 2);
        // A pad for a branch that is not there lands on the lap; so do other kinds.
        assert_eq!(insert(&mut l.clone(), Some(9), Clip::Dash(plate(1.0))).branch(), None);
        assert!(all(&l).contains(&b) && exists(&l, b) && !exists(&l, EffectRef::RouteDash(1, 2)) && !exists(&l, EffectRef::RouteDash(7, 0)));
        // Distances are from the fork: the timeline adds the branch's start.
        assert_eq!(clip(&l, b).unwrap().span(), (290.0, 310.0));
        assert_eq!(offset(&l, b), l.branches[1].from);
        assert_eq!(offset(&l, EffectRef::Dash(0)), 0.0);
        assert_eq!(extent_on_lap(&l, &[b]), Some((l.branches[1].from + 290.0, l.branches[1].from + 310.0)));
        // Replace, split and hide act on the branch's own list.
        replace(&mut l, a, Clip::Dash(plate(120.0)));
        assert_eq!(l.branches[1].effects.dash[0].at, 120.0);
        let (first, second) = clip(&l, strip).unwrap().split(150.0).unwrap();
        replace(&mut l, strip, first);
        assert_eq!(insert(&mut l, strip.branch(), second), EffectRef::RouteRecover(0, 1));
        // Removal: pads go with their branch and follow it when an earlier one goes.
        assert_eq!(after_removal(b, &[a]), Some(EffectRef::RouteDash(1, 0)));
        assert_eq!(after_removal(b, &[EffectRef::Branch(0)]), Some(EffectRef::RouteDash(0, 1)));
        assert_eq!(after_removal(b, &[EffectRef::Branch(1)]), None);
        assert_eq!(after_removal(EffectRef::Dash(1), &[a]), Some(EffectRef::Dash(1)), "lap pads are another list");
        remove(&mut l, &[a, EffectRef::Branch(0), EffectRef::RouteRecover(0, 0)]);
        assert_eq!(l.branches.len(), 1);
        assert_eq!(l.branches[0].effects.dash, vec![plate(300.0)]);
    }

    #[test]
    fn group_moves_keep_every_item_in_the_lap() {
        let l = layout();
        let ids = [EffectRef::Section(0), EffectRef::Rail(0)];
        let m = moved(&l, &ids, 100.0, 5700.0);
        assert_eq!((m.sections[0].from, m.rails[0].to), (1600.0, 4400.0));
        let far = moved(&l, &ids, 99_999.0, 5700.0);
        assert_eq!(far.rails[0].to, 5700.0, "clamped at the lap end");
        assert_eq!(far.sections[0].from - l.sections[0].from, 1400.0, "all move by the same amount");
        let back = moved(&l, &ids, -99_999.0, 5700.0);
        assert_eq!(back.sections[0].from, 0.0);
    }

    #[test]
    fn strips_and_patches_split_other_kinds_do_not() {
        let strip = Clip::Recover(RecoverStrip { from: 100.0, to: 500.0, side: Side::Both, width: None, lateral: None, hidden: false });
        let (a, b) = strip.split(300.0).unwrap();
        assert_eq!((a.span(), b.span()), ((100.0, 300.0), (300.0, 500.0)));
        assert!(strip.split(100.0 + MIN_RECOVER / 2.0).is_none(), "halves keep the minimum");
        let l = layout();
        assert!(clip(&l, EffectRef::Section(0)).unwrap().split(2000.0).is_none());
        assert!(clip(&l, EffectRef::Rail(0)).unwrap().split(4150.0).is_none());
        assert!(strip.with_hidden(true).hidden());
    }
}
