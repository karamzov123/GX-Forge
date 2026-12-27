//! Ready-made pieces of road: turns, hairpins, S-bends, hills and helixes
//! laid from a point along a heading, and whole starter laps (an oval, a
//! rounded rectangle, a figure eight with a bridge, a rounded triangle).
//!
//! Everything here is plain geometry on [`LayoutPoint`]s: the editor lays
//! the points into a road and the generator does the rest.
//!
//! Headings are yaw angles in degrees: 0 heads toward −z (the start line's
//! heading), 90 toward +x. A positive turn turns right, and a positive bank
//! puts the right edge down (the inside of a right turn).

use crate::layout::LayoutPoint;

/// Arcs get a control point at least every this many degrees (a cubic
/// through 30° steps stays within a fraction of a unit of the circle at
/// the radii tracks use).
const ARC_STEP: f32 = 30.0;
/// Straight stretches get a control point at least this often.
const STRAIGHT_STEP: f32 = 400.0;

/// Where a piece of road starts: a position and a heading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub at: [f32; 3],
    /// Degrees, 0 = toward −z, 90 = toward +x.
    pub heading: f32,
}

impl Pose {
    /// The unit direction of `heading` on the ground.
    pub fn forward(&self) -> [f32; 2] {
        let h = self.heading.to_radians();
        [h.sin(), -h.cos()]
    }

    /// The unit direction to the right of the heading.
    pub fn right(&self) -> [f32; 2] {
        let [x, z] = self.forward();
        [-z, x]
    }

    /// The pose `along` units ahead and `across` units to the right, `up`
    /// higher, heading `turn` degrees further right.
    fn moved(&self, along: f32, across: f32, up: f32, turn: f32) -> Pose {
        let (f, r) = (self.forward(), self.right());
        Pose {
            at: [self.at[0] + f[0] * along + r[0] * across, self.at[1] + up, self.at[2] + f[1] * along + r[1] * across],
            heading: self.heading + turn,
        }
    }
}

/// The heading of a direction on the ground (x, z), in degrees.
pub fn heading_of(direction: [f32; 2]) -> f32 {
    direction[0].atan2(-direction[1]).to_degrees()
}

/// One ready-made piece of road.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Maneuver {
    /// Straight ahead.
    Straight { length: f32 },
    /// A circular turn: `angle` degrees (positive right), on `radius`,
    /// banked `bank` degrees into the turn in its middle.
    Turn { angle: f32, radius: f32, bank: f32 },
    /// Sideways by `offset` (positive right) over `length`, leaving with
    /// the same heading.
    SBend { offset: f32, length: f32 },
    /// Out by `offset` and back to the same line over `length`.
    Chicane { offset: f32, length: f32 },
    /// Up `height` (negative: a dip) and back down over `length`.
    Hill { length: f32, height: f32 },
    /// A steady climb (negative: a descent) of `rise` over `length`.
    Ramp { length: f32, rise: f32 },
    /// `turns` full circles (positive right) on `radius`, climbing `rise`
    /// per circle, banked `bank` degrees into the turn.
    Helix { turns: f32, radius: f32, rise: f32, bank: f32 },
}

impl Maneuver {
    /// Every kind with sensible starting sizes for a road `width` wide.
    pub fn presets(width: f32) -> Vec<(&'static str, Maneuver)> {
        let w = width.max(20.0);
        vec![
            ("Straight", Maneuver::Straight { length: 800.0 }),
            ("Turn R 90°", Maneuver::Turn { angle: 90.0, radius: 6.0 * w, bank: 0.0 }),
            ("Turn L 90°", Maneuver::Turn { angle: -90.0, radius: 6.0 * w, bank: 0.0 }),
            ("Sweep R 45°", Maneuver::Turn { angle: 45.0, radius: 12.0 * w, bank: 10.0 }),
            ("Sweep L 45°", Maneuver::Turn { angle: -45.0, radius: 12.0 * w, bank: -10.0 }),
            ("Hairpin R", Maneuver::Turn { angle: 180.0, radius: 2.5 * w, bank: 0.0 }),
            ("Hairpin L", Maneuver::Turn { angle: -180.0, radius: 2.5 * w, bank: 0.0 }),
            ("S-bend", Maneuver::SBend { offset: 4.0 * w, length: 1200.0 }),
            ("Chicane", Maneuver::Chicane { offset: 1.5 * w, length: 900.0 }),
            ("Hill", Maneuver::Hill { length: 1200.0, height: 150.0 }),
            ("Dip", Maneuver::Hill { length: 1200.0, height: -150.0 }),
            ("Ramp up", Maneuver::Ramp { length: 1000.0, rise: 200.0 }),
            ("Ramp down", Maneuver::Ramp { length: 1000.0, rise: -200.0 }),
            ("Helix R", Maneuver::Helix { turns: 1.0, radius: 6.0 * w, rise: 250.0, bank: 15.0 }),
            ("Helix L", Maneuver::Helix { turns: -1.0, radius: 6.0 * w, rise: 250.0, bank: -15.0 }),
        ]
    }

    /// What it is, in a few words with its sizes.
    pub fn describe(&self) -> String {
        let side = |v: f32| if v < 0.0 { "left" } else { "right" };
        match *self {
            Maneuver::Straight { length } => format!("straight, {length:.0} long"),
            Maneuver::Turn { angle, radius, bank } => {
                let banked = if bank != 0.0 { format!(", banked {:.0}°", bank.abs()) } else { String::new() };
                format!("{:.0}° turn {}, radius {radius:.0}{banked}", angle.abs(), side(angle))
            }
            Maneuver::SBend { offset, length } => format!("S-bend {:.0} to the {} over {length:.0}", offset.abs(), side(offset)),
            Maneuver::Chicane { offset, length } => format!("chicane {:.0} to the {} and back over {length:.0}", offset.abs(), side(offset)),
            Maneuver::Hill { length, height } if height < 0.0 => format!("dip {:.0} deep over {length:.0}", -height),
            Maneuver::Hill { length, height } => format!("hill {height:.0} high over {length:.0}"),
            Maneuver::Ramp { length, rise } => format!("ramp {} {:.0} over {length:.0}", if rise < 0.0 { "down" } else { "up" }, rise.abs()),
            Maneuver::Helix { turns, radius, rise, .. } => format!("helix of {:.2} turns {}, radius {radius:.0}, {rise:+.0} a turn", turns.abs(), side(turns)),
        }
    }

    /// Whether its sizes can be laid (positive lengths and radii, finite
    /// numbers). The reason when not.
    pub fn check(&self) -> Result<(), String> {
        let finite = |values: &[f32]| values.iter().all(|v| v.is_finite());
        let positive = |v: f32, what: &str| if v >= 1.0 { Ok(()) } else { Err(format!("the {what} must be at least 1")) };
        match *self {
            Maneuver::Straight { length } => positive(length, "length"),
            Maneuver::Turn { angle, radius, bank } => {
                if !finite(&[angle, bank]) || angle.abs() < 1.0 || angle.abs() > 360.0 {
                    return Err("a turn turns between 1° and 360°".into());
                }
                positive(radius, "radius")
            }
            Maneuver::SBend { offset, length } | Maneuver::Chicane { offset, length } => {
                if !finite(&[offset]) {
                    return Err("the offset must be a number".into());
                }
                positive(length, "length")
            }
            Maneuver::Hill { length, height } => {
                if !finite(&[height]) {
                    return Err("the height must be a number".into());
                }
                positive(length, "length")
            }
            Maneuver::Ramp { length, rise } => {
                if !finite(&[rise]) {
                    return Err("the rise must be a number".into());
                }
                positive(length, "length")
            }
            Maneuver::Helix { turns, radius, rise, bank } => {
                if !finite(&[turns, rise, bank]) || turns.abs() < 0.1 || turns.abs() > 8.0 {
                    return Err("a helix has between 0.1 and 8 turns".into());
                }
                positive(radius, "radius")
            }
        }
    }

    /// The control points of this piece laid from `from` (not included),
    /// and the pose it ends in. The last point is the end.
    pub fn lay(&self, from: Pose) -> Result<(Vec<LayoutPoint>, Pose), String> {
        self.check()?;
        let point = |p: Pose, bank: f32| LayoutPoint { x: p.at[0], y: p.at[1], z: p.at[2], bank };
        let mut out = Vec::new();
        let end = match *self {
            Maneuver::Straight { length } => {
                let n = (length / STRAIGHT_STEP).ceil().max(1.0) as usize;
                for k in 1..=n {
                    out.push(point(from.moved(length * k as f32 / n as f32, 0.0, 0.0, 0.0), 0.0));
                }
                from.moved(length, 0.0, 0.0, 0.0)
            }
            Maneuver::Turn { angle, radius, bank } => arc(from, angle, radius, 0.0, bank, &mut out),
            Maneuver::Helix { turns, radius, rise, bank } => arc(from, turns * 360.0, radius, rise * turns.abs(), bank, &mut out),
            Maneuver::SBend { offset, length } => {
                // Across follows (1 − cos πt)/2: level at both ends.
                let n = ((length / 300.0).ceil() as usize).clamp(4, 12);
                for k in 1..=n {
                    let t = k as f32 / n as f32;
                    out.push(point(from.moved(length * t, offset * (1.0 - (std::f32::consts::PI * t).cos()) / 2.0, 0.0, 0.0), 0.0));
                }
                from.moved(length, offset, 0.0, 0.0)
            }
            Maneuver::Chicane { offset, length } => {
                let n = ((length / 200.0).ceil() as usize).clamp(6, 12);
                for k in 1..=n {
                    let t = k as f32 / n as f32;
                    let across = offset * (std::f32::consts::PI * t).sin().powi(2);
                    out.push(point(from.moved(length * t, across, 0.0, 0.0), 0.0));
                }
                from.moved(length, 0.0, 0.0, 0.0)
            }
            Maneuver::Hill { length, height } => {
                let n = ((length / 250.0).ceil() as usize).clamp(4, 12);
                for k in 1..=n {
                    let t = k as f32 / n as f32;
                    let up = height * (1.0 - (2.0 * std::f32::consts::PI * t).cos()) / 2.0;
                    out.push(point(from.moved(length * t, 0.0, up, 0.0), 0.0));
                }
                from.moved(length, 0.0, 0.0, 0.0)
            }
            Maneuver::Ramp { length, rise } => {
                // Eased: flat where it meets the road at both ends.
                let n = ((length / 250.0).ceil() as usize).clamp(4, 12);
                for k in 1..=n {
                    let t = k as f32 / n as f32;
                    let up = rise * (1.0 - (std::f32::consts::PI * t).cos()) / 2.0;
                    out.push(point(from.moved(length * t, 0.0, up, 0.0), 0.0));
                }
                from.moved(length, 0.0, rise, 0.0)
            }
        };
        Ok((out, end))
    }
}

/// Points along a circular arc of `angle` degrees (positive right) on
/// `radius` from `from`, climbing `rise` in all, banked `bank` in its
/// middle (eased in and out), pushed to `out`. Returns the end pose.
fn arc(from: Pose, angle: f32, radius: f32, rise: f32, bank: f32, out: &mut Vec<LayoutPoint>) -> Pose {
    let n = ((angle.abs() / ARC_STEP).ceil() as usize).max(2);
    let side = angle.signum();
    let pose_at = |t: f32| {
        let a = (angle * t).to_radians();
        // On a circle about the centre `radius` to the turn's side.
        let along = radius * a.abs().sin();
        let across = side * radius * (1.0 - a.cos());
        from.moved(along, across, rise * t, angle * t)
    };
    for k in 1..=n {
        let t = k as f32 / n as f32;
        // Bank eases in over the first point and out over the last.
        let lean = if k == n { 0.0 } else { bank };
        let p = pose_at(t);
        out.push(LayoutPoint { x: p.at[0], y: p.at[1], z: p.at[2], bank: lean });
    }
    pose_at(1.0)
}

/// Lay `pieces` one after another from `from`: all their points, and
/// where the last one ends.
pub fn lay_all(pieces: &[Maneuver], from: Pose) -> Result<(Vec<LayoutPoint>, Pose), String> {
    let mut points = Vec::new();
    let mut at = from;
    for piece in pieces {
        let (more, end) = piece.lay(at)?;
        points.extend(more);
        at = end;
    }
    Ok((points, at))
}

/// A whole starter lap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Oval,
    RoundedRectangle,
    FigureEight,
    Triangle,
}

impl Template {
    pub const ALL: [Template; 4] = [Template::Oval, Template::RoundedRectangle, Template::FigureEight, Template::Triangle];

    pub fn name(self) -> &'static str {
        match self {
            Template::Oval => "Oval",
            Template::RoundedRectangle => "Rounded rectangle",
            Template::FigureEight => "Figure eight (with a bridge)",
            Template::Triangle => "Rounded triangle",
        }
    }

    /// The lap's control points at height `y` for a road `width` wide,
    /// about `size` units across: point 0 is the start line at x = z = 0
    /// heading toward −z, and the lap runs clockwise seen from above
    /// (right turns).
    pub fn points(self, size: f32, width: f32, y: f32) -> Vec<LayoutPoint> {
        let size = size.max(20.0 * width.max(20.0));
        let r = (size / 6.0).max(4.0 * width);
        let start = Pose { at: [0.0, y, 0.0], heading: 0.0 };
        let turn = |angle: f32| Maneuver::Turn { angle, radius: r, bank: 0.0 };
        let straight = |length: f32| Maneuver::Straight { length };
        let pieces: Vec<Maneuver> = match self {
            Template::Oval => vec![straight(size / 2.0), turn(180.0), straight(size), turn(180.0), straight(size / 2.0)],
            Template::RoundedRectangle => {
                let (long, short) = (size - 2.0 * r, (size * 0.6 - 2.0 * r).max(width * 2.0));
                vec![straight(long / 2.0), turn(90.0), straight(short), turn(90.0), straight(long), turn(90.0), straight(short), turn(90.0), straight(long / 2.0)]
            }
            Template::FigureEight => {
                // Out r, a right loop of 270°, back across the start line
                // over a bridge, a left loop of 270°, and in r: it closes
                // exactly, and the crossing straight humps over the start.
                let clearance = (width * 1.2).max(90.0);
                vec![straight(r), turn(270.0), Maneuver::Hill { length: 2.0 * r, height: clearance }, turn(-270.0), straight(r)]
            }
            Template::Triangle => {
                let side = size - 2.0 * r * 3.0_f32.sqrt();
                vec![straight(side / 2.0), turn(120.0), straight(side), turn(120.0), straight(side), turn(120.0), straight(side / 2.0)]
            }
        };
        let (mut points, _) = lay_all(&pieces, start).expect("templates are valid pieces");
        // The last point lands on the start line: the lap closes there.
        points.pop();
        points.insert(0, LayoutPoint { x: 0.0, y, z: 0.0, bank: 0.0 });
        points
    }
}

/// The pose of control point `i` of a road: its position and the heading
/// from its neighbours (a loop wraps; an end looks along its one
/// neighbour).
pub fn pose_of(points: &[LayoutPoint], closed: bool, i: usize) -> Option<Pose> {
    let n = points.len();
    let p = points.get(i)?;
    if n < 2 {
        return None;
    }
    let (before, after) = if closed { ((i + n - 1) % n, (i + 1) % n) } else { (i.saturating_sub(1), (i + 1).min(n - 1)) };
    let d = [points[after].x - points[before].x, points[after].z - points[before].z];
    if d[0].hypot(d[1]) < 1e-6 {
        return None;
    }
    Some(Pose { at: [p.x, p.y, p.z], heading: heading_of(d) })
}

/// Turn `q` about `pivot` by `degrees` (the way a heading turns: positive
/// right, seen from above) and move it by `shift`.
pub fn turned(q: LayoutPoint, pivot: [f32; 3], degrees: f32, shift: [f32; 3]) -> LayoutPoint {
    let (s, c) = degrees.to_radians().sin_cos();
    let (x, z) = (q.x - pivot[0], q.z - pivot[2]);
    LayoutPoint { x: pivot[0] + x * c - z * s + shift[0], y: q.y + shift[1], z: pivot[2] + x * s + z * c + shift[2], bank: q.bank }
}

impl crate::layout::Layout {
    /// The points and whether they loop of `road`.
    fn road_points(&self, road: crate::roads::RoadId) -> Result<(&Vec<LayoutPoint>, bool), String> {
        match road {
            crate::roads::RoadId::Lap => Ok((&self.points, !self.open)),
            crate::roads::RoadId::Free(r) => self.roads.get(r).map(|road| (&road.points, road.closed)).ok_or_else(|| "no such road".to_string()),
        }
    }

    /// The pose of point `i` of `road` (see [`pose_of`]).
    pub fn pose_on(&self, road: crate::roads::RoadId, i: usize) -> Option<Pose> {
        let (points, closed) = self.road_points(road).ok()?;
        pose_of(points, closed, i)
    }

    /// Lay `piece` into `road` from its point `after`, along that point's
    /// heading: its points go in after it. With `carry`, the points after
    /// them are moved and turned as one so the road goes on from the
    /// piece's end as it went on from that point (a loop's start line
    /// stays: the stretch back to it takes up the difference). Items keep
    /// their places on the road (an item where the piece goes in is
    /// stretched over it). Returns how many points went in.
    pub fn lay_piece(&mut self, road: crate::roads::RoadId, after: usize, piece: &Maneuver, carry: bool) -> Result<usize, String> {
        let from = self.pose_on(road, after).ok_or("that point has no heading (its neighbours are on top of it)")?;
        let (new, end) = piece.lay(from)?;
        self.insert_points(road, after, &new, carry.then_some((from, end)))
    }

    /// Lay `piece` into `road` between its points `a` and `b` (`b` after
    /// `a` along the road; on the lap road `b` may be the start line, the
    /// lap's last stretch). The points between them go; the piece starts
    /// at `a` along its heading. With `keep_shape` the piece keeps its
    /// sizes and `b` and the rest of the road move and turn as one to its
    /// end; without, the piece is bent (gently: none at `a`, all of it at
    /// the end) so it ends on `b` and nothing else moves. Items keep their
    /// places; the ones between `a` and `b` are spread over the piece.
    /// Returns how many points the piece put in.
    pub fn lay_piece_between(&mut self, road: crate::roads::RoadId, a: usize, b: usize, piece: &Maneuver, keep_shape: bool) -> Result<usize, String> {
        let (points, closed) = self.road_points(road)?;
        let n = points.len();
        if a >= n || b >= n || a == b {
            return Err("pick two different points of the road".into());
        }
        let resume = if b > a {
            b
        } else if closed && b == 0 {
            n
        } else if closed {
            return Err("the stretch between them runs over the road's first point: pick them the other way round, or split it in two".into());
        } else {
            return Err("the second point comes before the first along the road".into());
        };
        let from = self.pose_on(road, a).ok_or("the first point has no heading (its neighbours are on top of it)")?;
        let (mut new, end) = piece.lay(from)?;
        new.pop();
        let target = points[b];
        if keep_shape && (resume == n || (road == crate::roads::RoadId::Lap && b == self.start)) {
            return Err("the second point is the start line, which stays at x = z = 0: let the piece bend onto it instead".into());
        }
        let moved = if keep_shape {
            let at_b = self.pose_on(road, b).ok_or("the second point has no heading")?;
            Some((at_b, end))
        } else {
            // Bend the piece onto `b`: the miss, eased in along its length.
            let miss = [target.x - end.at[0], target.y - end.at[1], target.z - end.at[2]];
            let mut along = Vec::with_capacity(new.len() + 1);
            let mut last = from.at;
            let mut total = 0.0;
            for p in new.iter().map(|p| [p.x, p.y, p.z]).chain(std::iter::once(end.at)) {
                total += ((p[0] - last[0]).powi(2) + (p[1] - last[1]).powi(2) + (p[2] - last[2]).powi(2)).sqrt();
                along.push(total);
                last = p;
            }
            for (p, d) in new.iter_mut().zip(&along) {
                let t = if total > 0.0 { d / total } else { 1.0 };
                let w = t * t * (3.0 - 2.0 * t);
                (p.x, p.y, p.z) = (p.x + miss[0] * w, p.y + miss[1] * w, p.z + miss[2] * w);
            }
            None
        };
        self.splice_points(road, a, resume, &new, moved)
    }

    /// Insert `new` after point `after` of `road`. With `carry` = (the
    /// pose at `after`, the pose to continue from), the points after the
    /// inserted ones move rigidly from the first pose to the second.
    pub fn insert_points(&mut self, road: crate::roads::RoadId, after: usize, new: &[LayoutPoint], carry: Option<(Pose, Pose)>) -> Result<usize, String> {
        if new.is_empty() {
            return Ok(0);
        }
        self.splice_points(road, after, after + 1, new, carry)
    }

    /// Keep points `..=a` and `resume..` of `road`, put `new` between them
    /// (the points `a+1..resume` go), and with `moved` = (from, to) move
    /// the points `resume..` rigidly from pose `from` to pose `to`. Items
    /// keep their places on the kept points.
    fn splice_points(&mut self, road: crate::roads::RoadId, a: usize, resume: usize, new: &[LayoutPoint], moved: Option<(Pose, Pose)>) -> Result<usize, String> {
        use crate::layout::{MAX_COORDINATE, MAX_POINTS, point_distances};
        use crate::roads::RoadId;
        let (points, closed) = self.road_points(road)?;
        let n = points.len();
        if a >= n || resume <= a || resume > n {
            return Err(format!("no point {a}"));
        }
        let removed = resume - a - 1;
        if n - removed + new.len() > MAX_POINTS {
            return Err(format!("a road holds at most {MAX_POINTS} points"));
        }
        if road == RoadId::Lap {
            let start = self.start;
            if (a + 1..resume).contains(&start) {
                return Err("the start line is between them: pick points on one side of it".into());
            }
            if moved.is_some() && start >= resume {
                return Err("the start line would have to move: it stays at x = z = 0".into());
            }
        }
        let spline = self.spline;
        let old_points = points.clone();
        let mut tail: Vec<LayoutPoint> = old_points[resume..].to_vec();
        if let Some((from, to)) = moved {
            for q in &mut tail {
                *q = turned(*q, from.at, to.heading - from.heading, [to.at[0] - from.at[0], to.at[1] - from.at[1], to.at[2] - from.at[2]]);
            }
        }
        let mut next = old_points[..=a].to_vec();
        next.extend_from_slice(new);
        next.extend(tail);
        if next.iter().any(|p| [p.x, p.y, p.z].iter().any(|v| !v.is_finite() || v.abs() > MAX_COORDINATE)) {
            return Err(format!("the road would leave the ±{MAX_COORDINATE} limit"));
        }
        // Each kept point's distance before and after, for the items.
        let (old_d, old_len) = point_distances(&old_points, closed, spline).ok_or("the road has too few points")?;
        let (new_d, new_len) = point_distances(&next, closed, spline).ok_or("the road would have too few points")?;
        let m = new.len();
        let index = |k: usize| if k <= a { k } else { k - resume + a + 1 + m };
        let kept: Vec<usize> = (0..=a).chain(resume..n).collect();
        let mut from: Vec<f64> = kept.iter().map(|&k| old_d[k]).collect();
        let mut to: Vec<f64> = kept.iter().map(|&k| new_d[index(k)]).collect();
        if closed {
            from.push(old_len);
            to.push(new_len);
        }
        let mut out = self.clone();
        match road {
            RoadId::Lap => {
                let origin_old = old_d[self.start];
                let origin_new = new_d[index(self.start)];
                let map = |d: f32| -> f32 {
                    let raw = f64::from(d) + origin_old;
                    let raw = if closed { raw.rem_euclid(old_len) } else { raw };
                    let carried = crate::layout::carry(raw, &from, &to) - origin_new;
                    (if closed { carried.rem_euclid(new_len) } else { carried }) as f32
                };
                for d in out.lap_distances_mut() {
                    *d = map(*d);
                }
                for gap in &mut out.gaps {
                    (gap.from, gap.to) = (map(gap.from), map(gap.to));
                }
                for paint in &mut out.paint {
                    (paint.from, paint.to) = (map(paint.from), map(paint.to));
                }
                out.start = index(self.start);
                out.points = next;
            }
            RoadId::Free(r) => {
                let map = |d: f32| crate::layout::carry(f64::from(d), &from, &to) as f32;
                out.roads[r].items.remap(map);
                out.roads[r].points = next;
            }
        }
        out.check().map_err(|e| e.to_string())?;
        *self = out;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Pose {
        Pose { at: [0.0, 600.0, 0.0], heading: 0.0 }
    }

    fn close(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
    }


    fn lap() -> crate::layout::Layout {
        serde_json::from_value(serde_json::json!({ "points": Template::Oval.points(6000.0, 96.0, 600.0), "effects": { "dash": [ { "at": 2500.0 } ] } })).unwrap()
    }

    #[test]
    fn a_piece_laid_into_the_lap_carries_the_rest_and_keeps_items_in_place() {
        let mut layout = lap();
        let (before, len_before) = crate::layout::point_distances(&layout.points, true, layout.spline).unwrap();
        let n = layout.points.len();
        let after = 2;
        let pose = layout.pose_on(crate::roads::RoadId::Lap, after).unwrap();
        let at_dash = layout.effects.dash[0].at;
        let added = layout.lay_piece(crate::roads::RoadId::Lap, after, &Maneuver::Straight { length: 800.0 }, true).unwrap();
        assert_eq!(layout.points.len(), n + added);
        assert_eq!((layout.points[0].x, layout.points[0].z), (0.0, 0.0), "the start line stays");
        // The point after the piece is the old next point, moved 800 ahead.
        let moved = layout.points[after + added + 1];
        let f = pose.forward();
        let old = Template::Oval.points(6000.0, 96.0, 600.0)[after + 1];
        assert!((moved.x - (old.x + f[0] * 800.0)).abs() < 1e-2 && (moved.z - (old.z + f[1] * 800.0)).abs() < 1e-2, "{moved:?} {old:?}");
        let (_, len_after) = crate::layout::point_distances(&layout.points, true, layout.spline).unwrap();
        assert!(len_after > len_before + 500.0, "{len_before} → {len_after}");
        assert!(layout.effects.dash[0].at > at_dash + 500.0, "a pad past the piece moves on with the road");
        assert!(before[after] < f64::from(at_dash));
    }

    #[test]
    fn without_carry_the_piece_goes_in_and_the_rest_stays() {
        let mut layout = lap();
        let old = layout.points.clone();
        let added = layout.lay_piece(crate::roads::RoadId::Lap, 1, &Maneuver::Turn { angle: 30.0, radius: 600.0, bank: 0.0 }, false).unwrap();
        assert_eq!(&layout.points[1 + added + 1..], &old[2..]);
        assert!(layout.lay_piece(crate::roads::RoadId::Lap, 99, &Maneuver::Straight { length: 100.0 }, false).is_err());
    }

    #[test]
    fn a_piece_between_two_points_bends_onto_the_second_or_moves_it() {
        let base = lap();
        let (a, b) = (1, 4);
        let target = base.points[b];
        let n = base.points.len();
        // Bent onto b: the points between go, b and everything after stay.
        let mut bent = base.clone();
        let piece = Maneuver::SBend { offset: 200.0, length: 1500.0 };
        let m = bent.lay_piece_between(crate::roads::RoadId::Lap, a, b, &piece, false).unwrap();
        assert_eq!(bent.points.len(), n - (b - a - 1) + m);
        assert_eq!(bent.points[a + 1 + m], target, "the second point stays where it was");
        assert_eq!(&bent.points[a + 1 + m..], &base.points[b..]);
        assert_eq!(&bent.points[..=a], &base.points[..=a]);
        // Kept shape: b goes to the piece's end, the rest moves with it.
        let mut kept = base.clone();
        let m = kept.lay_piece_between(crate::roads::RoadId::Lap, a, b, &piece, true).unwrap();
        let from = base.pose_on(crate::roads::RoadId::Lap, a).unwrap();
        let (_, end) = piece.lay(from).unwrap();
        let moved_b = kept.points[a + 1 + m];
        assert!((moved_b.x - end.at[0]).abs() < 1e-2 && (moved_b.z - end.at[2]).abs() < 1e-2, "{moved_b:?} {:?}", end.at);
        assert_eq!((kept.points[0].x, kept.points[0].z), (0.0, 0.0));
        // The start line between them, or b before a on a road with ends, is refused.
        let last = n - 1;
        assert!(base.clone().lay_piece_between(crate::roads::RoadId::Lap, last - 1, 1, &piece, false).is_err());
        // To the start line itself (the lap's last stretch) is fine when bending.
        let mut closing = base.clone();
        closing.lay_piece_between(crate::roads::RoadId::Lap, last - 1, 0, &Maneuver::Straight { length: 300.0 }, false).unwrap();
        assert_eq!(closing.points[0], base.points[0]);
        assert!(base.clone().lay_piece_between(crate::roads::RoadId::Lap, last - 1, 0, &piece, true).is_err(), "it would move the start line");
    }

    #[test]
    fn headings_point_where_they_say() {
        let p = start();
        assert!((p.forward()[1] + 1.0).abs() < 1e-6, "0° heads toward −z");
        assert!((p.right()[0] - 1.0).abs() < 1e-6, "right of −z is +x");
        assert!((heading_of([1.0, 0.0]) - 90.0).abs() < 1e-4);
        assert!(heading_of([0.0, -1.0]).abs() < 1e-4);
    }

    #[test]
    fn a_right_turn_ends_on_its_circle_heading_right() {
        let (points, end) = Maneuver::Turn { angle: 90.0, radius: 500.0, bank: 12.0 }.lay(start()).unwrap();
        assert!(close(end.at, [500.0, 600.0, -500.0], 1e-2), "{:?}", end.at);
        assert!((end.heading - 90.0).abs() < 1e-4);
        assert!(close([points.last().unwrap().x, 600.0, points.last().unwrap().z], end.at, 1e-2));
        // Every point is on the circle about (500, −, 0).
        for p in &points {
            let r = ((p.x - 500.0).powi(2) + p.z.powi(2)).sqrt();
            assert!((r - 500.0).abs() < 1e-2, "{p:?}");
        }
        assert!(points[..points.len() - 1].iter().all(|p| p.bank == 12.0) && points.last().unwrap().bank == 0.0);
        assert!(points.len() >= 3, "at most 30° a step");
    }

    #[test]
    fn a_left_hairpin_comes_back_beside_where_it_started() {
        let (_, end) = Maneuver::Turn { angle: -180.0, radius: 200.0, bank: 0.0 }.lay(start()).unwrap();
        assert!(close(end.at, [-400.0, 600.0, 0.0], 1e-2), "{:?}", end.at);
        assert!((end.heading + 180.0).abs() < 1e-4);
    }

    #[test]
    fn s_bends_and_chicanes_keep_the_heading() {
        let (points, end) = Maneuver::SBend { offset: 300.0, length: 1200.0 }.lay(start()).unwrap();
        assert!(close(end.at, [300.0, 600.0, -1200.0], 1e-2) && end.heading == 0.0);
        assert!(close([points.last().unwrap().x, 600.0, points.last().unwrap().z], end.at, 1e-2));
        let (points, end) = Maneuver::Chicane { offset: -150.0, length: 900.0 }.lay(start()).unwrap();
        assert!(close(end.at, [0.0, 600.0, -900.0], 1e-2));
        assert!(points.iter().any(|p| p.x < -140.0), "it goes out to the left");
    }

    #[test]
    fn hills_rise_and_come_back_and_ramps_climb() {
        let (points, end) = Maneuver::Hill { length: 1000.0, height: 120.0 }.lay(start()).unwrap();
        assert_eq!(end.at[1], 600.0);
        assert!(points.iter().any(|p| (p.y - 720.0).abs() < 1e-2), "the top is in the middle");
        let (_, end) = Maneuver::Ramp { length: 1000.0, rise: -200.0 }.lay(start()).unwrap();
        assert!((end.at[1] - 400.0).abs() < 1e-3);
    }

    #[test]
    fn a_helix_climbs_a_turn_and_comes_round_to_where_it_began() {
        let (points, end) = Maneuver::Helix { turns: 1.0, radius: 400.0, rise: 250.0, bank: 15.0 }.lay(start()).unwrap();
        assert!(close(end.at, [0.0, 850.0, 0.0], 1e-1), "{:?}", end.at);
        assert_eq!(points.len(), 12);
        assert!(points.windows(2).all(|w| w[1].y > w[0].y));
    }

    #[test]
    fn bad_sizes_are_refused_with_a_reason() {
        assert!(Maneuver::Turn { angle: 0.0, radius: 100.0, bank: 0.0 }.lay(start()).is_err());
        assert!(Maneuver::Straight { length: 0.0 }.lay(start()).is_err());
        assert!(Maneuver::Helix { turns: 1.0, radius: f32::NAN, rise: 0.0, bank: 0.0 }.check().is_err());
        for (_, preset) in Maneuver::presets(96.0) {
            preset.check().unwrap();
            assert!(!preset.describe().is_empty());
        }
    }

    #[test]
    fn templates_are_laps_that_start_on_the_grid_and_close() {
        for template in Template::ALL {
            let points = template.points(6000.0, 96.0, 600.0);
            let layout: crate::layout::Layout = serde_json::from_value(serde_json::json!({ "points": points })).unwrap();
            layout.check_grid_start().unwrap_or_else(|e| panic!("{}: {e}", template.name()));
            let last = points.last().unwrap();
            let gap = (last.x.powi(2) + last.z.powi(2)).sqrt();
            assert!(gap > 50.0 && gap < 1200.0, "{}: the last point leads back to the start ({gap})", template.name());
            for w in points.windows(2) {
                let d = ((w[0].x - w[1].x).powi(2) + (w[0].z - w[1].z).powi(2) + (w[0].y - w[1].y).powi(2)).sqrt();
                assert!(d > 1.0, "{}: neighbours apart", template.name());
            }
            layout.track().unwrap_or_else(|e| panic!("{}: {e}", template.name()));
        }
    }
}
