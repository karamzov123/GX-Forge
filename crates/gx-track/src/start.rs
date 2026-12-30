//! Another place for the start line: the whole track is turned and moved so
//! that the start is where the game puts the grid (x = z = 0, heading −z).

use crate::curve::{euler_zyx, mul, rotation_zyx};
use crate::goal::{Goal, LEAST};
use crate::layout::{Layout, LayoutPoint, point_distances, split_looks};
use crate::stage_studio::ObjectBehavior;

/// A turn about the vertical through the new start, which goes to x = z = 0.
struct Move {
    from: [f32; 2],
    degrees: f64,
}

impl Move {
    fn turn(&self, x: f32, z: f32) -> (f32, f32) {
        let (sin, cos) = self.degrees.to_radians().sin_cos();
        let (x, z) = (f64::from(x), f64::from(z));
        ((cos * x + sin * z) as f32, (-sin * x + cos * z) as f32)
    }

    fn place(&self, p: &mut [f32; 3]) {
        (p[0], p[2]) = self.turn(p[0] - self.from[0], p[2] - self.from[1]);
    }

    fn along(&self, v: &mut [f32; 3]) {
        (v[0], v[2]) = self.turn(v[0], v[2]);
    }

    /// Angles of `Rz·Ry·Rx` (degrees), turned.
    fn angles(&self, a: &mut [f32; 3]) {
        if a[0] == 0.0 && a[2] == 0.0 {
            a[1] = (f64::from(a[1]) + self.degrees + 180.0).rem_euclid(360.0) as f32 - 180.0;
        } else {
            *a = euler_zyx(mul(rotation_zyx([0.0, self.degrees, 0.0]), rotation_zyx(a.map(f64::from)))).map(|v| v as f32);
        }
    }

    fn object(&self, position: &mut [f32; 3], turned: [&mut f32; 3], behavior: &mut ObjectBehavior) {
        self.place(position);
        let mut a = [*turned[0], *turned[1], *turned[2]];
        self.angles(&mut a);
        for (to, a) in turned.into_iter().zip(a) {
            *to = a;
        }
        behavior.animation.keyframes.iter_mut().for_each(|k| self.along(&mut k.offset));
    }
}

/// The stretches of a list, those over `cut` in two; a part under 5 units is
/// left out.
fn split_at<T: Clone>(list: &mut Vec<T>, cut: f32, span: impl Fn(&mut T) -> (&mut f32, &mut f32)) {
    let mut out = Vec::with_capacity(list.len() + 1);
    for mut item in list.drain(..) {
        let (from, to) = span(&mut item);
        let (from, to) = (*from, *to);
        if !(from < cut && cut < to) {
            out.push(item);
            continue;
        }
        let mut second = item.clone();
        *span(&mut item).1 = cut;
        *span(&mut second).0 = cut;
        if cut - from >= 5.0 {
            out.push(item);
        }
        if to - cut >= 5.0 {
            out.push(second);
        }
    }
    *list = out;
}

impl Layout {
    /// Make point `node` of the lap road the start line. Road, items and all
    /// that stands by the road stay together; the notes say what did not.
    pub fn start_at(&mut self, node: usize) -> Result<Vec<String>, String> {
        if self.course.is_some() {
            return Err("this track stands in an in-game course, whose surroundings cannot be turned: its start line stays. Move the goal instead, or import the course's road into a track of your own".into());
        }
        if node >= self.points.len() {
            return Err("there is no such point on the lap".into());
        }
        if node == self.start {
            return Err("the start line is already here".into());
        }
        let path = self.path_of(crate::roads::RoadId::Lap, 2.0).ok_or("the road cannot be measured here")?;
        let here = path.point_distances[node];
        let near = |d: f32| path.samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).map(|s| s.position);
        let (behind, ahead) = if self.open { ((here - 4.0).max(0.0), (here + 4.0).min(path.length)) } else { ((here - 4.0).rem_euclid(path.length), (here + 4.0).rem_euclid(path.length)) };
        let (Some(a), Some(b)) = (near(behind), near(ahead)) else { return Err("the road cannot be measured here".into()) };
        let level = (b[0] - a[0]).hypot(b[2] - a[2]);
        let steep = (b[1] - a[1]).abs();
        if level < 1.0 || steep > level {
            return Err("the road is too steep here for the machines to line up".into());
        }
        let mut out = self.clone();
        let mut notes = Vec::new();
        // Heading (x, z) must become (0, −1).
        let by = Move { from: [self.points[node].x, self.points[node].z], degrees: f64::from(b[0] - a[0]).atan2(f64::from(-(b[2] - a[2]))).to_degrees() };

        let (distances, lap) = point_distances(&self.points, !self.open, self.spline).ok_or("the road cannot be measured here")?;
        let cut = (distances[node] - distances[self.start]) as f32;
        if self.open {
            out.start = node;
            for d in out.lap_distances_mut() {
                *d -= cut;
            }
            for (from, to) in out.gaps.iter_mut().map(|g| (&mut g.from, &mut g.to)).chain(out.paint.iter_mut().map(|p| (&mut p.from, &mut p.to))) {
                *from -= cut;
                *to -= cut;
            }
        } else {
            let lap = lap as f32;
            let over = |from: f32, to: f32| from < cut && cut < to;
            for (there, what) in [
                (self.sections.iter().any(|s| over(s.from, s.to)), "a tube or pipe"),
                (self.profiles.iter().any(|p| over(p.from, p.to)), "a raised road"),
                (self.branches.iter().any(|b| over(b.from, b.to)), "a fork"),
                (self.gaps.iter().any(|g| over(g.from, g.to)), "a gap"),
            ] {
                if there {
                    return Err(format!("{what} is here: the start line needs plain road. Choose another place, or remove it first"));
                }
            }
            split_at(&mut out.effects.recover, cut, |r| (&mut r.from, &mut r.to));
            split_at(&mut out.effects.surfaces, cut, |r| (&mut r.from, &mut r.to));
            split_at(&mut out.rails, cut, |r| (&mut r.from, &mut r.to));
            split_at(&mut out.design_uses, cut, |r| (&mut r.from, &mut r.to));
            split_at(&mut out.paint, cut, |r| (&mut r.from, &mut r.to));
            split_looks(&mut out.looks, cut);
            split_at(&mut out.studio.wall_frames, cut / lap, |w| (&mut w.start_frac, &mut w.end_frac));
            // Measured from the new start; a stretch goes as one.
            let shift = |from: f32| if from >= cut - 0.01 { -cut } else { lap - cut };
            let whole = |from: &mut f32, to: &mut f32| {
                let by = shift((*from + *to) / 2.0);
                *from = (*from + by).max(0.0);
                *to = (*to + by).min(lap);
            };
            out.effects.recover.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.effects.surfaces.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.rails.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.design_uses.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.paint.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.gaps.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.sections.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.profiles.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.branches.iter_mut().for_each(|r| whole(&mut r.from, &mut r.to));
            out.effects.dash.iter_mut().for_each(|d| d.at = (d.at + shift(d.at)).max(0.0));
            for look in &mut out.looks {
                let (from, to) = look.span();
                look.at = (look.at + shift((from + to) / 2.0)).max(0.0);
            }
            for wall in &mut out.studio.wall_frames {
                let by = shift((wall.start_frac + wall.end_frac) / 2.0 * lap) / lap;
                wall.start_frac = (wall.start_frac + by).clamp(0.0, 1.0);
                wall.end_frac = (wall.end_frac + by).clamp(0.0, 1.0);
            }
            for point in &mut out.ai_line.points {
                point.at = (point.at - cut).rem_euclid(lap);
            }
            out.ai_line.points.sort_by(|a, b| a.at.total_cmp(&b.at));
            // (Under 0.01 either way: it is the line itself.)
            if let Some(Goal::Line { at }) = &mut out.goal {
                *at = (*at - cut).rem_euclid(lap);
            }
            out.points.rotate_left(node);
            out.start = 0;
        }
        match &out.goal {
            Some(Goal::Line { at }) if *at < LEAST || (!self.open && *at > lap as f32 - 20.0) => {
                out.goal = None;
                notes.push("The goal was too near the new start: the race ends at the start line again.".into());
            }
            Some(Goal::Passes { .. }) => {
                out.goal = None;
                notes.push("The goals beside the old start line were taken away: they must lie beside the start.".into());
            }
            _ => {}
        }

        let point = |p: &mut LayoutPoint| {
            let mut at = [p.x, p.y, p.z];
            by.place(&mut at);
            [p.x, p.y, p.z] = at;
        };
        out.points.iter_mut().for_each(point);
        out.roads.iter_mut().flat_map(|r| &mut r.points).for_each(point);
        for p in out.branches.iter_mut().flat_map(|b| &mut b.points) {
            let mut at = [p.x, p.y, p.z];
            by.place(&mut at);
            [p.x, p.y, p.z] = at;
        }
        out.ai_line.laid.iter_mut().for_each(|p| by.place(&mut p.place));
        // (Exactly there: the grid is not found otherwise.)
        (out.points[out.start].x, out.points[out.start].z) = (0.0, 0.0);
        for s in &mut out.scenery {
            by.object(&mut s.position, [&mut s.pitch, &mut s.yaw, &mut s.roll], &mut s.behavior);
        }
        for s in &mut out.retail_scenery {
            by.object(&mut s.position, [&mut s.pitch, &mut s.yaw, &mut s.roll], &mut s.behavior);
        }
        let studio = &mut out.studio;
        for (position, angles) in (studio.volumes.iter_mut().map(|v| (&mut v.position, &mut v.angles_deg)))
            .chain(studio.spawns.iter_mut().map(|s| (&mut s.position, &mut s.angles_deg)))
            .chain(studio.gates.iter_mut().map(|g| (&mut g.position, &mut g.angles_deg)))
        {
            by.place(position);
            by.angles(angles);
        }
        for cell in &mut studio.moving_cells {
            by.place(&mut cell.position);
            by.along(&mut cell.amplitude);
        }
        out.roads.iter_mut().filter_map(|road| road.motion.as_mut()).for_each(|motion| by.along(&mut motion.travel));
        studio.spotlights.iter_mut().for_each(|s| by.place(&mut s.position));
        studio.sun_flares.iter_mut().for_each(|s| by.place(&mut s.position));
        out.check().map_err(|e| e.to_string())?;
        out.check_grid_start().map_err(|e| e.to_string())?;
        *self = out;
        Ok(notes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{RailSection, Rails, RecoverStrip, Side};

    fn ring() -> Layout {
        let points = (0..12)
            .map(|k| {
                let a = k as f32 / 12.0 * std::f32::consts::TAU;
                LayoutPoint { x: 1000.0 - 1000.0 * a.cos(), y: 40.0 * a.sin(), z: -1000.0 * a.sin(), bank: 0.0, width: None, pitch: None, turn: None }
            })
            .collect();
        Layout::bare(points, 90.0)
    }

    fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
    }

    #[test]
    fn another_start_keeps_everything_where_it_is_on_the_road() {
        let mut layout = ring();
        layout.effects.recover.push(RecoverStrip { from: 1400.0, to: 1900.0, side: Side::default(), width: None, lateral: None, hidden: false });
        layout.rails.push(RailSection { from: 4000.0, to: 4300.0, rails: Rails::default(), hidden: false });
        layout.goal = Some(Goal::Line { at: 5000.0 });
        let track = layout.track().unwrap();
        let old = track.centre_positions(&[1400.0, 1900.0, 4000.0, 5000.0, 200.0]);
        let mut made = layout.clone();
        assert!(made.start_at(3).unwrap().is_empty());
        let (_, length) = point_distances(&layout.points, true, layout.spline).unwrap();
        let cut = point_distances(&layout.points, true, layout.spline).unwrap().0[3] as f32;
        assert!((1400.0..1900.0).contains(&cut), "{cut}");
        made.check_grid_start().unwrap();
        assert_eq!(made.effects.recover.len(), 2, "cut at the line");
        assert!((made.effects.recover[0].to - length as f32).abs() < 1.0 && made.effects.recover[1].from == 0.0);
        assert!((made.rails[0].from - (4000.0 - cut)).abs() < 0.1);
        assert_eq!(made.goal, Some(Goal::Line { at: 5000.0 - cut }));
        // Distances between places are what they were.
        let new = made.track().unwrap().centre_positions(&[1400.0 + length as f32 - cut, 1900.0 - cut, 4000.0 - cut, 5000.0 - cut, 200.0 + length as f32 - cut]);
        for i in 0..5 {
            for j in 0..i {
                assert!((gap(old[i], old[j]) - gap(new[i], new[j])).abs() < 2.0, "{i} {j}");
            }
        }
        // And back again.
        made.start_at(9).unwrap();
        for (a, b) in made.points.iter().zip(&layout.points) {
            assert!(gap([a.x, a.y, a.z], [b.x, b.y, b.z]) < 1.5, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_turned_object_faces_the_road_as_before() {
        let by = Move { from: [10.0, 20.0], degrees: 73.0 };
        for angles in [[0.0f32, 30.0, 0.0], [12.0, 30.0, -25.0]] {
            let mut turned = angles;
            by.angles(&mut turned);
            let v = [0.3, 0.4, -0.8];
            let mut want = crate::curve::apply(rotation_zyx(angles.map(f64::from)), v).map(|v| v as f32);
            by.along(&mut want);
            let got = crate::curve::apply(rotation_zyx(turned.map(f64::from)), v);
            assert!((0..3).all(|i| (got[i] as f32 - want[i]).abs() < 1e-4), "{got:?} {want:?}");
        }
    }

    #[test]
    fn the_start_is_refused_where_it_cannot_be() {
        let mut layout = ring();
        assert!(layout.start_at(0).is_err() && layout.start_at(40).is_err());
        layout.goal = Some(Goal::Passes { at: vec![] });
        assert_eq!(layout.clone().start_at(2).unwrap().len(), 1, "goals beside the old start");
        layout.course = Some(crate::course::CourseStart { stage: 7, road: None, converted: None, objects: Vec::new(), known: Default::default() });
        assert!(layout.start_at(2).unwrap_err().contains("surroundings"));
    }
}
