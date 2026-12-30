//! A cut lap seen as the lap it is raced as, and edits of that lap's items
//! put back on the roads that own them.
//!
//! [`Layout::drivable`] chains an open lap road and the free roads into one
//! closed lap. [`Lens::new`] keeps that lap together with where each road
//! went in it; the editor's timeline edits the lap's pads, tubes, rails,
//! profiles and branches as on any closed lap, and [`Lens::write_back`]
//! moves every item to its own road again (the lap road's by distance from
//! the start line, a free road's from its first point).

use crate::layout::{Layout, RoadItems, carry};

/// A free road's place in the raced lap.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Chained {
    /// Index in the layout's `roads`.
    pub road: usize,
    /// Raced from its last point to its first.
    pub reversed: bool,
    pub with_items: bool,
    /// Its points' distances from its first point.
    pub own: Vec<f64>,
    /// The same points' distances in the raced lap.
    pub raced: Vec<f64>,
}

/// What [`Layout::drivable`] did with the roads.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Trace {
    /// The raced lap's length.
    pub lap: f64,
    /// The lap road's extent about the start line (`low <= 0 <= high`).
    pub low: f32,
    pub high: f32,
    pub roads: Vec<Chained>,
    /// Lap-road items left out because they lie beyond its ends.
    pub dropped: usize,
}

/// A cut lap as its raced lap; see the module text.
#[derive(Debug, Clone, PartialEq)]
pub struct Lens {
    /// The raced lap (closed), without the jump plates a build adds.
    pub lap: Layout,
    trace: Trace,
}

/// How near a road's end still counts as on it.
const NEAR: f64 = 0.05;

impl Lens {
    /// The lens of an open `layout`. Refused (with the reason) when the
    /// raced lap would not hold every item: then nothing could be put back.
    pub fn new(layout: &Layout) -> Result<Lens, String> {
        if !layout.open {
            return Err("the lap is closed".into());
        }
        let mut plain = layout.clone();
        plain.jump_at_ends = false;
        let (lap, _, trace) = plain.drivable_traced().map_err(|error| error.to_string())?;
        if trace.dropped > 0 {
            return Err(format!("{} item(s) lie beyond the lap road's ends: move the ends back over them, or close the road", trace.dropped));
        }
        if trace.roads.iter().any(|road| road.reversed && road.with_items) {
            return Err("a road with items is raced back to front: join it the other way round".into());
        }
        Ok(Lens { lap, trace })
    }

    /// The roads a raced distance lies on, each with the distance on it
    /// (`None` is the lap road). Two where road ends touch.
    fn places(&self, x: f32) -> Vec<(Option<usize>, f32)> {
        let (x, trace) = (f64::from(x), &self.trace);
        let mut out = Vec::new();
        if x >= -NEAR && x <= f64::from(trace.high) + NEAR {
            out.push((None, x as f32));
        }
        if trace.low < 0.0 && x >= trace.lap + f64::from(trace.low) - NEAR {
            out.push((None, (x - trace.lap) as f32));
        }
        for road in trace.roads.iter().filter(|road| !road.reversed) {
            if let (Some(&first), Some(&last)) = (road.raced.first(), road.raced.last())
                && x >= first - NEAR
                && x <= last + NEAR
            {
                out.push((Some(road.road), carry(x, &road.raced, &road.own) as f32));
            }
        }
        out
    }

    /// The one road both ends of a raced stretch lie on, and the stretch on it.
    fn place(&self, from: f32, to: f32) -> Result<(Option<usize>, f32, f32), String> {
        let (a, b) = (self.places(from), self.places(to));
        for &(road, on_a) in &a {
            if let Some(&(_, on_b)) = b.iter().find(|(other, _)| *other == road) {
                return Ok((road, on_a, on_b));
            }
        }
        let backwards = |x: f32| self.trace.roads.iter().any(|road| road.reversed && road.raced.first().is_some_and(|&f| f64::from(x) >= f) && road.raced.last().is_some_and(|&l| f64::from(x) <= l));
        Err(if backwards(from) || backwards(to) {
            "that road is raced back to front: join it the other way round to put items on it".to_string()
        } else if a.is_empty() || b.is_empty() {
            "there is no road there: it is a gap between two road ends".to_string()
        } else {
            "an item cannot lie across a road end".to_string()
        })
    }

    /// `source` (the layout this lens was made from) with the items of
    /// `edited` (this lens's lap after an edit) on the roads they lie on.
    /// Only items may differ between `edited` and the lens's lap.
    pub fn write_back(&self, source: &Layout, edited: &Layout) -> Result<Layout, String> {
        let mut rest = edited.clone();
        rest.effects = self.lap.effects.clone();
        rest.sections = self.lap.sections.clone();
        rest.rails = self.lap.rails.clone();
        rest.profiles = self.lap.profiles.clone();
        rest.branches = self.lap.branches.clone();
        if rest != self.lap {
            return Err("on a cut lap the timeline edits pads, tubes, rails, profiles and branches; the roads themselves are edited in the 3D view".into());
        }
        let mut out = source.clone();
        let mut lap = RoadItems::default();
        let mut roads: Vec<(usize, RoadItems)> = self.trace.roads.iter().filter(|road| !road.reversed).map(|road| (road.road, RoadItems::default())).collect();
        out.branches.clear();
        // Each item to its road's list, its distances measured on that road.
        macro_rules! put {
            ($list:expr, $($field:ident).+) => {
                for item in &$list {
                    let mut item = item.clone();
                    let (road, from, to) = self.place(item.from, item.to)?;
                    (item.from, item.to) = (from, to);
                    let items = match road {
                        None => &mut lap,
                        Some(r) => &mut roads.iter_mut().find(|(index, _)| *index == r).ok_or("no such road")?.1,
                    };
                    items.$($field).+.push(item);
                }
            };
        }
        for dash in &edited.effects.dash {
            let mut dash = dash.clone();
            let (road, at, _) = self.place(dash.at, dash.at)?;
            dash.at = at;
            match road {
                None => lap.effects.dash.push(dash),
                Some(r) => roads.iter_mut().find(|(index, _)| *index == r).ok_or("no such road")?.1.effects.dash.push(dash),
            }
        }
        put!(edited.effects.recover, effects.recover);
        put!(edited.effects.surfaces, effects.surfaces);
        put!(edited.sections, sections);
        put!(edited.rails, rails);
        put!(edited.profiles, profiles);
        for branch in &edited.branches {
            let mut branch = branch.clone();
            let (road, from, to) = self.place(branch.from, branch.to)?;
            if road.is_some() {
                return Err("a branch forks from the lap road only".into());
            }
            (branch.from, branch.to) = (from, to);
            out.branches.push(branch);
        }
        (out.effects, out.sections, out.rails, out.profiles) = (lap.effects, lap.sections, lap.rails, lap.profiles);
        for (r, items) in roads {
            // (Looks are not edited on the timeline: each road keeps its own.)
            let road = out.roads.get_mut(r).ok_or("no such road")?;
            let looks = std::mem::take(&mut road.items.looks);
            road.items = RoadItems { looks, ..items };
        }
        Ok(out)
    }

    /// This lens after `edited` was written back: the same roads, the
    /// edited lap.
    pub fn with_lap(&self, edited: Layout) -> Lens {
        Lens { lap: edited, trace: self.trace.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{DashPlate, RecoverStrip};
    use crate::layout::{LayoutPoint, Road};

    fn point(x: f32, z: f32) -> LayoutPoint {
        LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }
    }

    /// An open lap road along +x from the start line, and a free road
    /// coming back along z = 600.
    fn cut() -> Layout {
        let mut layout: Layout = serde_json::from_str(r#"{"points": []}"#).unwrap();
        layout.points = vec![point(-600.0, 0.0), point(0.0, 0.0), point(600.0, 0.0), point(1200.0, 0.0), point(1800.0, 0.0)];
        layout.open = true;
        layout.start = 1;
        layout.roads = vec![Road { points: vec![point(1800.0, 600.0), point(1200.0, 600.0), point(600.0, 600.0), point(0.0, 600.0)], ..Default::default() }];
        layout
    }

    fn dash(at: f32) -> DashPlate {
        serde_json::from_value(serde_json::json!({ "at": at })).unwrap()
    }

    fn strip(from: f32, to: f32) -> RecoverStrip {
        serde_json::from_value(serde_json::json!({ "from": from, "to": to, "side": "left" })).unwrap()
    }

    #[test]
    fn items_go_through_the_raced_lap_and_back_to_their_own_roads() {
        let mut layout = cut();
        layout.effects.dash = vec![dash(300.0), dash(-200.0)];
        layout.effects.recover = vec![strip(-100.0, 150.0)];
        layout.roads[0].items.effects.dash = vec![dash(900.0)];
        let lens = Lens::new(&layout).unwrap();
        assert!(!lens.lap.open && lens.lap.roads.is_empty());
        assert_eq!(lens.lap.effects.dash.len(), 3, "the lap road's two and the free road's one");
        // Unedited, everything comes back where it was.
        let back = lens.write_back(&layout, &lens.lap).unwrap();
        let near = |a: f32, b: f32| (a - b).abs() < 0.5;
        assert!(near(back.effects.dash[0].at, 300.0) && near(back.effects.dash[1].at, -200.0), "{:?}", back.effects.dash);
        assert!(near(back.effects.recover[0].from, -100.0) && near(back.effects.recover[0].to, 150.0), "{:?}", back.effects.recover);
        assert!(near(back.roads[0].items.effects.dash[0].at, 900.0), "{:?}", back.roads[0].items);
        assert_eq!((back.points.clone(), back.open, back.roads[0].points.clone()), (layout.points.clone(), true, layout.roads[0].points.clone()));

        // A pad dragged from the lap road onto the free road changes owner.
        let on_road = lens.lap.effects.dash[2].at;
        let mut edited = lens.lap.clone();
        edited.effects.dash[0].at = on_road - 400.0;
        let moved = lens.write_back(&layout, &edited).unwrap();
        assert_eq!((moved.effects.dash.len(), moved.roads[0].items.effects.dash.len()), (1, 2));
        assert!((moved.roads[0].items.effects.dash[0].at - 500.0).abs() < 10.0, "{:?}", moved.roads[0].items.effects.dash);

        // Into the gap between the roads, or across a road end: refused.
        let gap = &lens.lap.gaps[0];
        let mut lost = lens.lap.clone();
        lost.effects.dash[0].at = (gap.from + gap.to) / 2.0;
        assert!(lens.write_back(&layout, &lost).unwrap_err().contains("no road there"));
        let mut across = lens.lap.clone();
        across.effects.recover[0] = strip(gap.from - 100.0, gap.to + 100.0);
        assert!(lens.write_back(&layout, &across).unwrap_err().contains("across a road end"));
        // The roads themselves are not edited through the lens.
        let mut bent = lens.lap.clone();
        bent.points[2].z = 50.0;
        assert!(lens.write_back(&layout, &bent).unwrap_err().contains("3D view"));
    }

    #[test]
    fn a_lap_that_would_lose_items_has_no_lens() {
        assert!(Lens::new(&{
            let mut closed = cut();
            closed.open = false;
            closed
        })
        .is_err());
        let mut beyond = cut();
        beyond.effects.dash = vec![dash(5000.0)];
        assert!(Lens::new(&beyond).unwrap_err().contains("beyond"));
        let mut backwards = cut();
        backwards.roads[0].points.reverse();
        backwards.roads[0].items.effects.dash = vec![dash(100.0)];
        assert!(Lens::new(&backwards).unwrap_err().contains("back to front"));
        backwards.roads[0].items = RoadItems::default();
        let lens = Lens::new(&backwards).unwrap();
        let mut edited = lens.lap.clone();
        let gap = &lens.lap.gaps[0];
        edited.effects.dash.push(dash(gap.to + 300.0));
        assert!(lens.write_back(&backwards, &edited).unwrap_err().contains("back to front"));
    }
}
