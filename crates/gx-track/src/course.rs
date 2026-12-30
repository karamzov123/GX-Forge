//! A track that begins as an in-game course.
//!
//! The layout names the course and keeps what was changed, nothing of the
//! game's own data. While [`CourseStart::road`] is set, the layout's `points`
//! are the control points of a [`Lens`](crate::refit::Lens) over the course's
//! road: unmoved, they leave it exactly as it is on the disc. Converting the
//! road to normal points clears it, and the surroundings stay the course's.

use crate::layout::{Layout, SplineKind};
use crate::refit::{self, Lens, RefitError};
use gx_formats::coli_layout::TrackGraph;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The in-game course a track was made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseStart {
    /// Its number (`COLI_COURSE##`).
    pub stage: u8,
    /// Set while the road is still the course's own, bent by the points.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road: Option<CourseRoad>,
    /// Once the road has normal points: what they were at first. Road that
    /// is still so is built as the course's own (see [`crate::keep`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub converted: Option<Box<crate::keep::Converted>>,
    /// What was changed about the course's own objects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<ObjectChange>,
    /// The course's objects, once they were read from the disc. Never saved.
    #[serde(skip)]
    pub known: KnownObjects,
}

/// The objects of a course that can be changed, as the bent road has them.
/// Only a help for editing: two layouts that differ in it alone are equal.
#[derive(Clone, Default)]
pub struct KnownObjects(pub Arc<Vec<CourseObject>>);

impl PartialEq for KnownObjects {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for KnownObjects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} known", self.0.len())
    }
}

/// One of the course's own objects as it is without changes.
#[derive(Debug, Clone, PartialEq)]
pub struct CourseObject {
    pub index: u16,
    pub name: String,
    pub position: [f32; 3],
    /// Degrees about x, y and z.
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    /// The point of the model it is held by: the middle of its foot, as with
    /// placed models. (Many are made in their place in the world, far from
    /// their own origin.)
    pub pivot: [f32; 3],
    /// It moves by itself.
    pub moves: bool,
}

/// Where one of the course's objects is, changes included: `position` is
/// where its pivot is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoursePlace {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub hidden: bool,
}

/// How far the pivot is from the place of an object turned and sized so.
fn arm(pivot: [f32; 3], rotation: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    let r = crate::curve::rotation_zyx(rotation.map(f64::from));
    r.map(|row| (0..3).map(|k| row[k] * f64::from(scale[k] * pivot[k])).sum::<f64>() as f32)
}

/// What a lens has besides its points, one entry for each point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseRoad {
    /// Lap distance on the course's own road, rising from 0.
    pub anchors: Vec<f32>,
    pub widths: Vec<f32>,
}

/// One of the course's own objects, changed. What is `None` stays as it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectChange {
    /// Its place in the course's object list, and its first model's name (a
    /// change whose name does not match is not applied).
    pub index: u16,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<[f32; 3]>,
    /// Degrees about x, y and z.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<[f32; 3]>,
}

impl CourseRoad {
    /// Whether there is one anchor and one sound width for each of `points`.
    pub fn fits(&self, points: usize) -> bool {
        self.anchors.len() == points
            && self.widths.len() == points
            && self.anchors.first() == Some(&0.0)
            && self.anchors.iter().all(|a| a.is_finite())
            && self.anchors.windows(2).all(|w| w[1] > w[0])
            && self.widths.iter().all(|w| w.is_finite() && *w > 0.0 && *w <= 1000.0)
    }
}

impl Layout {
    /// Course `stage` as it is on the disc, `graph` being its track graph.
    pub fn from_course(stage: u8, graph: &TrackGraph) -> Result<Layout, RefitError> {
        let Lens { anchors, points, widths } = refit::fit(graph, refit::DEFAULT_SPACING)?;
        let width = widths.iter().sum::<f32>() / widths.len().max(1) as f32;
        let mut layout = Layout::bare(points, width);
        layout.spline = SplineKind::CatmullRom;
        layout.course = Some(CourseStart { stage, road: Some(CourseRoad { anchors, widths }), converted: None, objects: Vec::new(), known: Default::default() });
        Ok(layout)
    }

    /// Whether the lap road is still an in-game course's own.
    pub fn is_course_road(&self) -> bool {
        self.course.as_ref().is_some_and(|course| course.road.is_some())
    }

    /// The points as a lens over the course's own road.
    pub fn course_lens(&self) -> Option<Lens> {
        let road = self.course.as_ref()?.road.as_ref()?;
        Some(Lens { anchors: road.anchors.clone(), points: self.points.clone(), widths: road.widths.clone() })
    }

    /// The course's object at `slot` of the known ones, and where it is now.
    pub fn course_object(&self, slot: usize) -> Option<(&CourseObject, CoursePlace)> {
        let course = self.course.as_ref()?;
        let object = course.known.0.get(slot)?;
        let change = course.objects.iter().find(|c| c.index == object.index && c.name == object.name);
        let rotation = change.and_then(|c| c.rotation).unwrap_or(object.rotation);
        let scale = change.and_then(|c| c.scale).unwrap_or(object.scale);
        let (at, arm) = (change.and_then(|c| c.position).unwrap_or(object.position), arm(object.pivot, rotation, scale));
        Some((object, CoursePlace { position: std::array::from_fn(|k| at[k] + arm[k]), rotation, scale, hidden: change.is_some_and(|c| c.hidden) }))
    }

    /// Put the course's object at `slot` where `change` says. What is as the
    /// course has it is not kept as a change. False: there is no such object.
    pub fn change_course_object(&mut self, slot: usize, change: impl FnOnce(&mut CoursePlace)) -> bool {
        let Some((object, before)) = self.course_object(slot).map(|(object, place)| (object.clone(), place)) else { return false };
        let mut to = before;
        change(&mut to);
        let Some(course) = &mut self.course else { return false };
        if to == before {
            return true;
        }
        let differs = |a: [f32; 3], b: [f32; 3], by: f32| a.iter().zip(&b).any(|(a, b)| (a - b).abs() > by);
        let arm = arm(object.pivot, to.rotation, to.scale);
        let at: [f32; 3] = std::array::from_fn(|k| to.position[k] - arm[k]);
        let kept = ObjectChange {
            index: object.index,
            name: object.name,
            hidden: to.hidden,
            position: differs(at, object.position, 0.01).then_some(at),
            rotation: differs(to.rotation, object.rotation, 0.01).then_some(to.rotation),
            scale: differs(to.scale, object.scale, 1e-4).then_some(to.scale),
        };
        course.objects.retain(|c| c.index != kept.index);
        if kept.hidden || kept.position.is_some() || kept.rotation.is_some() || kept.scale.is_some() {
            let at = course.objects.partition_point(|c| c.index < kept.index);
            course.objects.insert(at, kept);
        }
        true
    }

    /// Whether the course's object at `slot` was changed.
    pub fn course_object_changed(&self, slot: usize) -> bool {
        self.course.as_ref().is_some_and(|c| c.known.0.get(slot).is_some_and(|o| c.objects.iter().any(|change| change.index == o.index)))
    }

    /// Have the course's objects at `slots` as the course has them.
    pub fn put_back_course_objects(&mut self, slots: &[usize]) {
        if let Some(course) = &mut self.course {
            let back: Vec<u16> = slots.iter().filter_map(|&k| course.known.0.get(k)).map(|o| o.index).collect();
            course.objects.retain(|c| !back.contains(&c.index));
        }
    }

    /// What the layout has that only a road of normal points can be built with.
    pub fn needs_normal_points(&self) -> Vec<&'static str> {
        let effects = &self.effects;
        [
            (!(effects.dash.is_empty() && effects.recover.is_empty() && effects.surfaces.is_empty()), "boost pads, recover strips and surfaces"),
            (!self.sections.is_empty(), "tubes"),
            (!self.rails.is_empty(), "barriers of your own"),
            (!self.profiles.is_empty(), "road shapes"),
            (!self.branches.is_empty(), "branches"),
            (!self.gaps.is_empty(), "gaps"),
            (!self.roads.is_empty(), "further roads"),
            (self.road_texture.is_some() || self.barrier_texture.is_some() || !self.paint.is_empty(), "road textures"),
            (!self.looks.is_empty() || !self.design_uses.is_empty(), "road looks and designs"),
            (!self.studio.moving_cells.is_empty(), "moving platforms"),
            (!self.scenery.is_empty() || self.atmosphere.custom_backdrop.is_some(), "models of your own (.glb)"),
        ]
        .into_iter()
        .filter_map(|(there, what)| there.then_some(what))
        .collect()
    }

    /// Take `lens` as the points of the course's road.
    pub fn set_course_lens(&mut self, lens: Lens) {
        if let Some(road) = self.course.as_mut().and_then(|course| course.road.as_mut()) {
            (road.anchors, road.widths) = (lens.anchors, lens.widths);
            self.points = lens.points;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::LayoutPoint;

    fn course() -> Layout {
        let points: Vec<LayoutPoint> = [(0.0, 0.0), (0.0, -500.0), (500.0, -500.0), (500.0, 0.0)].map(|(x, z)| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec();
        let mut layout = Layout::bare(points, 80.0);
        layout.course = Some(CourseStart { stage: 5, road: Some(CourseRoad { anchors: vec![0.0, 500.0, 1000.0, 1500.0], widths: vec![80.0; 4] }), converted: None, objects: Vec::new(), known: Default::default() });
        layout
    }

    #[test]
    fn a_layout_without_a_course_is_written_as_before() {
        let text = serde_json::to_string(&Layout::bare(course().points, 80.0)).unwrap();
        assert!(!text.contains("course"), "{text}");
    }

    #[test]
    fn a_course_layout_reads_back_the_same() {
        let mut layout = course();
        layout.course.as_mut().unwrap().objects.push(ObjectChange { index: 3, name: "TOWER".into(), hidden: true, position: Some([1.0, 2.0, 3.0]), rotation: None, scale: None });
        let text = serde_json::to_string(&layout).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), layout);
    }

    #[test]
    fn a_course_road_is_checked_as_one() {
        let layout = course();
        assert!(layout.check().is_ok());
        assert!(layout.track().is_err(), "no road is generated in its place");
        let (issues, track) = layout.validate(None);
        assert!(track.is_none() && issues.iter().all(|i| i.severity != crate::layout::Severity::Error), "{issues:?}");
        let mut short = layout.clone();
        short.points.pop();
        assert!(short.check().is_err(), "an anchor without a point");
        let mut converted = layout;
        converted.course.as_mut().unwrap().road = None;
        assert!(converted.track().is_ok(), "normal points build a normal road");
    }

    #[test]
    fn an_object_is_changed_about_its_middle_and_put_back() {
        let mut layout = course();
        let object = CourseObject { index: 7, name: "TOWER".into(), position: [0.0; 3], rotation: [0.0; 3], scale: [1.0; 3], pivot: [100.0, 0.0, 0.0], moves: false };
        layout.course.as_mut().unwrap().known = KnownObjects(Arc::new(vec![object]));
        let untouched = layout.clone();
        assert_eq!(layout.course_object(0).unwrap().1.position, [100.0, 0.0, 0.0]);
        // Turned half round where it stands, not round the world's middle.
        assert!(layout.change_course_object(0, |place| place.rotation[1] = 180.0));
        let place = layout.course_object(0).unwrap().1;
        assert!((place.position[0] - 100.0).abs() < 0.01, "{place:?}");
        assert!((layout.course.as_ref().unwrap().objects[0].position.unwrap()[0] - 200.0).abs() < 0.01);
        let read: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(read, layout, "what is known of the course is not written");
        assert!(read.course.unwrap().known.0.is_empty());
        layout.change_course_object(0, |place| place.rotation[1] = 0.0);
        assert_eq!(layout, untouched, "back in its place it is no change");
        layout.change_course_object(0, |place| place.hidden = true);
        assert!(layout.course_object_changed(0));
        layout.put_back_course_objects(&[0]);
        assert_eq!(layout, untouched);
        assert!(!layout.change_course_object(1, |_| {}));
    }
}
