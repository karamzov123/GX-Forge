//! Roads that follow their points closely (`Layout::fine`).
//!
//! A plain layout's bank runs evenly from point to point, measured from
//! level: where a road stands upright "level" turns over, and so does the
//! road. Here a point's bank only says how the road lies at that point. From
//! there it is carried along the curve without rolling, and the roll that is
//! left at the next point is spread over the way, the short way round.

use crate::curve::Keyframe;
use crate::layout::LayoutPoint;

type V = [f64; 3];

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: V) -> Option<V> {
    let length = dot(v, v).sqrt();
    (length > 1e-9 && length.is_finite()).then(|| v.map(|x| x / length))
}

/// `v` made square to the unit vector `t`.
fn square(v: V, t: V) -> V {
    let along = dot(v, t);
    unit(std::array::from_fn(|k| v[k] - along * t[k])).unwrap_or_else(|| level(t))
}

/// The level right of a heading (+x for one straight up or down).
fn level(t: V) -> V {
    unit([-t[2], 0.0, t[0]]).unwrap_or([1.0, 0.0, 0.0])
}

/// `right` turned about the heading `t`, the right edge down by `degrees`.
fn rolled(right: V, t: V, degrees: f64) -> V {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let up = cross(right, t);
    std::array::from_fn(|k| right[k] * cos - up[k] * sin)
}

/// How far `right` is rolled from `from` about `t` (degrees, within a half turn).
fn roll_from(from: V, right: V, t: V) -> f64 {
    (-dot(right, cross(from, t))).atan2(dot(right, from)).to_degrees()
}

/// The bank of a road that heads for `heading` and whose cross-section lies
/// along `right`, which may stand askew.
pub(crate) fn bank_along(heading: V, right: V) -> f64 {
    let t = unit(heading).unwrap_or([0.0, 0.0, -1.0]);
    roll_from(level(t), square(right, t), t)
}

/// Which way is right all along a road.
pub(crate) struct Roll {
    step: f64,
    rights: Vec<V>,
    /// How far the road has turned to the right since its start (degrees),
    /// about its own up, whichever way that is.
    swung: Vec<f64>,
}

/// Distance between the places [`Roll`] knows, and the most of them.
const STEP: f64 = 1.5;
const MOST: usize = 60_000;

impl Roll {
    /// Of the road through `points` at `distances`; `at` is its position (and
    /// bank) and their change at a distance along it.
    pub(crate) fn new(at: impl Fn(f64) -> ([f64; 4], [f64; 4]), points: &[LayoutPoint], distances: &[f64], length: f64, closed: bool) -> Roll {
        let count = ((length / STEP).ceil() as usize).clamp(4, MOST);
        let step = length / count as f64;
        let heading = |s: f64| {
            let slope = at(if closed { s.rem_euclid(length) } else { s.clamp(0.0, length) }).1;
            unit([slope[0], slope[1], slope[2]]).unwrap_or([0.0, 0.0, -1.0])
        };
        let n = points.len();
        let own = |i: usize| -> (V, V) {
            let t = heading(distances[i]);
            (t, rolled(level(t), t, f64::from(points[i].bank)))
        };
        let mut rights = vec![[1.0, 0.0, 0.0]; count + 1];
        let spans = if closed { n } else { n - 1 };
        let ends: Vec<f64> = (0..=spans).map(|i| if i == n { length } else { distances[i] }).collect();
        // Carried along each span without rolling; what is left at its end.
        let mut carried: Vec<Vec<(usize, V, V)>> = Vec::with_capacity(spans);
        let mut left = Vec::with_capacity(spans);
        for i in 0..spans {
            let (mut t, mut right) = own(i);
            let first = (ends[i] / step - 1e-9).ceil().max(0.0) as usize;
            let last = ((ends[i + 1] / step + 1e-9).floor() as usize).min(count);
            let mut on = Vec::new();
            for k in first..=last {
                let next = heading(k as f64 * step);
                right = square(right, next);
                t = next;
                on.push((k, right, t));
            }
            let (end, want) = own((i + 1) % n);
            let _ = t;
            left.push(roll_from(square(right, end), want, end));
            carried.push(on);
        }
        // The roll left over, as a curve through the points.
        let rate = |i: usize| left[i] / (ends[i + 1] - ends[i]).max(1e-6);
        let slope = |i: usize| -> f64 {
            let (before, after) = if closed { ((i + spans - 1) % spans, i % spans) } else { (i.saturating_sub(1), i.min(spans - 1)) };
            let (a, b) = (rate(before), rate(after));
            if a * b > 0.0 { 2.0 * a * b / (a + b) } else { 0.0 }
        };
        for (i, on) in carried.iter().enumerate() {
            let h = (ends[i + 1] - ends[i]).max(1e-6);
            let (m0, m1) = (slope(i), slope(i + 1));
            for &(k, right, t) in on {
                let f = ((k as f64 * step - ends[i]) / h).clamp(0.0, 1.0);
                let (f2, f3) = (f * f, f * f * f);
                let roll = (f3 - 2.0 * f2 + f) * h * m0 + (3.0 * f2 - 2.0 * f3) * left[i] + (f3 - f2) * h * m1;
                rights[k] = rolled(right, t, roll);
            }
        }
        let mut swung = vec![0.0; count + 1];
        for k in 1..=count {
            swung[k] = swung[k - 1] + swing(heading((k - 1) as f64 * step), rights[k - 1], heading(k as f64 * step));
        }
        Roll { step, rights, swung }
    }

    /// The right of the road at `s`, where it heads for `t`.
    pub(crate) fn right(&self, s: f64, t: V) -> V {
        let at = (s / self.step).clamp(0.0, (self.rights.len() - 1) as f64);
        let i = (at as usize).min(self.rights.len() - 2);
        let f = at - i as f64;
        square(std::array::from_fn(|k| self.rights[i][k] * (1.0 - f) + self.rights[i + 1][k] * f), t)
    }

    /// How far the road has turned to its right from its start to `s`.
    fn swung(&self, s: f64) -> f64 {
        let at = (s / self.step).clamp(0.0, (self.swung.len() - 1) as f64);
        let i = (at as usize).min(self.swung.len() - 2);
        self.swung[i] + (self.swung[i + 1] - self.swung[i]) * (at - i as f64)
    }

    /// The bank of the road at `s`, where it heads for `t`: from level.
    pub(crate) fn bank(&self, s: f64, t: V) -> f64 {
        roll_from(level(t), self.right(s, t), t)
    }
}

/// How far the curve through the keys may be from the road (units, degrees),
/// and the least distance between two keys.
const NEAR: f64 = 0.25;
const NEAR_ANGLE: f64 = 0.6;
const LEAST: f64 = 1.5;
/// Most keys of one lap.
const MOST_KEYS: usize = 2400;

/// The hidden road across a gap is down after one part in this many.
const DOWN: f64 = 4.0;

/// The hidden road's place `f` of the way from the edge `a` to the landing
/// `b` below it: straight down, `dip` farther than the landing, and up again.
fn hidden(a: &(V, V, V), b: &(V, V, V), dip: f64, f: f64) -> V {
    let ease = |f: f64| f * f * (3.0 - 2.0 * f);
    let (up, way): (V, V) = (cross(a.2, a.1), std::array::from_fn(|k| b.0[k] - a.0[k]));
    let rise = dot(way, up);
    let down = (rise - dip) * ease((f * DOWN).min(1.0)) + dip * ease(((f - 0.5) * 2.0).max(0.0));
    std::array::from_fn(|k| a.0[k] + (way[k] - rise * up[k]) * f + down * up[k])
}

/// How far that road must dip to be `length` long, as the curve is: what
/// lies after the jump keeps its distance. `None`: the landing is not below,
/// or so far on that the curve is no longer than the way there.
fn dip(a: &(V, V, V), b: &(V, V, V), length: f64) -> Option<f64> {
    let (up, way): (V, V) = (cross(a.2, a.1), std::array::from_fn(|k| b.0[k] - a.0[k]));
    let long = |dip: f64| -> f64 {
        let at: Vec<V> = (0..=256).map(|k| hidden(a, b, dip, f64::from(k) / 256.0)).collect();
        at.windows(2).map(|w| { let d: V = std::array::from_fn(|k| w[1][k] - w[0][k]); dot(d, d).sqrt() }).sum()
    };
    if dot(way, up) > -5.0 || long(0.0) > length {
        return None;
    }
    let (mut low, mut high) = (0.0, length);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if long(middle) < length { low = middle } else { high = middle }
    }
    Some(low)
}

fn tangent(slope: [f64; 4]) -> V {
    [slope[0], slope[1], slope[2]]
}

/// From each point to the next: how far up the road looks at both, where one
/// of them says. (One between two that say goes along with them.)
fn pitches(points: &[LayoutPoint], distances: &[f64], heading: impl Fn(f64) -> V) -> Vec<Option<(f64, f64)>> {
    let n = points.len();
    let said = |i: usize| points[i % n].pitch.map(f64::from).filter(|p| p.is_finite() && p.abs() < 90.0);
    let own = |i: usize| heading(distances[i % n])[1].clamp(-1.0, 1.0).asin().to_degrees();
    let at: Vec<(bool, f64)> = (0..n)
        .map(|i| match (said(i), said(i + n - 1), said(i + 1)) {
            (Some(p), ..) => (true, p),
            (None, Some(a), Some(b)) if ((a + b) / 2.0 - own(i)).abs() < 45.0 => (true, (a + b) / 2.0),
            _ => (false, own(i)),
        })
        .collect();
    (0..n).map(|i| (at[i], at[(i + 1) % n])).map(|(a, b)| (a.0 || b.0).then_some((a.1, b.1))).collect()
}

/// How far a road that heads for `t` turns to its `right` to head for `next`.
pub(crate) fn swing(t: V, right: V, next: V) -> f64 {
    dot(next, right).atan2(dot(next, t)).to_degrees()
}

/// `t` turned `degrees` to the right about the up of a road whose right is
/// `right`, and that right with it.
fn turned(t: V, right: V, degrees: f64) -> (V, V) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (std::array::from_fn(|k| t[k] * cos + right[k] * sin), std::array::from_fn(|k| right[k] * cos - t[k] * sin))
}

/// How far `faces` is turned to the right from the way `heading`, about `up`.
pub(crate) fn turn_of(heading: V, faces: V, up: V) -> f64 {
    let along = square(heading, up);
    dot(faces, cross(along, up)).atan2(dot(faces, along)).to_degrees()
}

/// `(faces, right)` turned back by `degrees` about their own up.
pub(crate) fn unturned(faces: V, right: V, degrees: f64) -> (V, V) {
    turned(faces, right, -degrees)
}

/// From each point to the next: how far the cross-section has turned since
/// the start of the road at both, where one of them says how it stands to the
/// road. (The road itself may turn at once between two: this does evenly.)
fn turns(points: &[LayoutPoint], distances: &[f64], length: f64, roll: &Roll) -> Vec<Option<(f64, f64)>> {
    let n = points.len();
    let round = roll.swung(length);
    let swung = |i: usize| roll.swung(distances[i % n]) + round * (i / n) as f64;
    let said = |i: usize| points[i % n].turn.map(f64::from).filter(|t| t.is_finite() && t.abs() < 90.0).map(|t| swung(i) + t);
    // (One between two that say goes along with them.)
    let at = |i: usize| match (said(i + n), said(i + n - 1), said(i + n + 1)) {
        (Some(own), ..) => (true, own - round),
        (None, Some(a), Some(b)) if ((a + b) / 2.0 - swung(i + n)).abs() < 60.0 => (true, (a + b) / 2.0 - round),
        _ => (false, swung(i)),
    };
    (0..n).map(|i| (at(i), at(i + 1))).map(|(a, b)| (a.0 || b.0).then_some((a.1, b.1))).collect()
}

fn wrap(degrees: f64) -> f64 {
    (degrees + 180.0).rem_euclid(360.0) - 180.0
}

/// Curve keys of a closed road in the chain path → roll: the path's channels
/// (turn about x and y, place) and the roll's.
///
/// Across `gaps` (from, to) the curve may drop straight down, but machines
/// fall the way the road says is down: there it lies as it does at the edge,
/// and comes to lie as it does at the landing. One that is below the road is
/// out of the race, so it goes down before them.
pub(crate) fn keys(at: impl Fn(f64) -> ([f64; 4], [f64; 4]), roll: &Roll, points: &[LayoutPoint], gaps: &[(f64, f64)], distances: &[f64], length: f64, time: f64) -> ([Vec<Keyframe>; 9], Vec<Keyframe>) {
    let pitches = pitches(points, distances, |s| unit(tangent(at(s).1)).unwrap_or([0.0, 0.0, -1.0]));
    let turns = turns(points, distances, length, roll);
    // Where the road is at `s`, and which way it looks and is right there.
    let lies = |s: f64| -> (V, V, V) {
        let (p, slope) = at(s);
        let along = unit(tangent(slope)).unwrap_or([0.0, 0.0, -1.0]);
        let i = distances.partition_point(|d| *d <= s).max(1) - 1;
        let mut t = along;
        let level = along[0].hypot(along[2]);
        let end = distances.get(i + 1).copied().unwrap_or(length);
        let part = ((s - distances[i]) / (end - distances[i]).max(1e-6)).clamp(0.0, 1.0);
        if let (Some((a, b)), true) = (pitches[i], level > 0.2) {
            let up = (a + (b - a) * part).to_radians();
            t = [along[0] / level * up.cos(), up.sin(), along[2] / level * up.cos()];
        }
        let mut right = square(roll.right(s, along), t);
        if let Some((a, b)) = turns[i] {
            (t, right) = turned(t, right, a + (b - a) * part - roll.swung(s));
        }
        ([p[0], p[1], p[2]], t, right)
    };
    // (Not where the two face away from each other: there is no middle.)
    let over: Vec<(f64, f64, (V, V, V), (V, V, V), Option<f64>)> = gaps
        .iter()
        .map(|&(from, to)| (from, to, lies(from), lies(to)))
        .filter(|(from, to, a, b)| from < to && dot(a.1, b.1) > 0.0 && dot(a.2, b.2) > 0.0)
        .map(|(from, to, a, b)| (from, to, a, b, dip(&a, &b, to - from)))
        .collect();
    // Turn about x and y, roll about z, place.
    let raw = |s: f64| -> [f64; 6] {
        let around = s.rem_euclid(length);
        let (mut p, mut t, mut right) = lies(around);
        if let Some((from, to, a, b, dip)) = over.iter().find(|g| (g.0..g.1).contains(&around)) {
            let f = (around - from) / (to - from);
            let ease = |f: f64| f * f * (3.0 - 2.0 * f);
            // (Machines fall as it leans: soon as the landing does.)
            let part = ease(if dip.is_some() { (f * DOWN).min(1.0) } else { f });
            let between = |a: V, b: V| -> V { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * part) };
            t = unit(between(a.1, b.1)).unwrap_or(t);
            right = square(between(a.2, b.2), t);
            if let Some(dip) = dip {
                p = hidden(a, b, *dip, f);
            }
        }
        let (yaw, pitch) = ((-t[0]).atan2(-t[2]).to_degrees(), t[1].clamp(-1.0, 1.0).asin().to_degrees());
        [pitch, yaw, -roll_from(level(t), right, t), p[0], p[1], p[2]]
    };
    // Of the two ways to say a turn, and their whole turns, the one nearest `to`.
    let nearest = |v: [f64; 6], to: [f64; 6]| -> [f64; 6] {
        let say = |v: [f64; 6]| -> [f64; 6] { std::array::from_fn(|k| if k < 3 { to[k] + wrap(v[k] - to[k]) } else { v[k] }) };
        let far = |v: &[f64; 6]| (0..3).map(|k| (v[k] - to[k]).abs()).sum::<f64>();
        let (a, b) = (say(v), say([180.0 - v[0], v[1] + 180.0, v[2] + 180.0, v[3], v[4], v[5]]));
        if far(&a) <= far(&b) { a } else { b }
    };
    // Dense, so that the way each angle goes is known.
    let count = ((length / 2.0).ceil() as usize).clamp(8, MOST);
    let every = length / count as f64;
    let mut dense: Vec<[f64; 6]> = Vec::with_capacity(count + 1);
    for i in 0..=count {
        let v = raw(i as f64 * every);
        dense.push(dense.last().map_or(v, |last| nearest(v, *last)));
    }
    let value = |s: f64| nearest(raw(s), dense[((s / every).round() as usize).min(count)]);
    let rate = |s: f64| -> [f64; 6] {
        let h = 0.4;
        let (a, b) = (value((s - h).max(0.0)), value((s + h).min(length)));
        // (The ends are one place of the loop.)
        let (from, to) = (if s < h { nearest(raw(s - h), a) } else { a }, if s > length - h { nearest(raw(s + h), b) } else { b });
        std::array::from_fn(|k| (to[k] - from[k]) / (2.0 * h))
    };
    let mut knots: Vec<f64> = Vec::new();
    for (i, &d) in distances.iter().enumerate() {
        let next = distances.get(i + 1).copied().unwrap_or(length);
        let parts = ((next - d) / 90.0).ceil().max(1.0) as usize;
        knots.extend((0..parts).map(|k| d + (next - d) * k as f64 / parts as f64));
    }
    knots.push(length);
    knots.extend(over.iter().flat_map(|g| [g.0, g.0 + (g.1 - g.0) / DOWN, (g.0 + g.1) / 2.0, g.1]));
    knots.sort_by(f64::total_cmp);
    knots.dedup_by(|b, a| *b - *a < 1e-3);
    let sample = |s: f64| (s, value(s), rate(s));
    let mut done: Vec<(f64, [f64; 6], [f64; 6])> = vec![sample(knots[0])];
    let mut open: Vec<(f64, [f64; 6], [f64; 6])> = knots[1..].iter().rev().map(|&s| sample(s)).collect();
    while let (Some(a), Some(b)) = (done.last().copied(), open.last().copied()) {
        let h = b.0 - a.0;
        let off = |f: f64| -> bool {
            let (f2, f3) = (f * f, f * f * f);
            let want = value(a.0 + h * f);
            let is = |k: usize| (2.0 * f3 - 3.0 * f2 + 1.0) * a.1[k] + (f3 - 2.0 * f2 + f) * h * a.2[k] + (3.0 * f2 - 2.0 * f3) * b.1[k] + (f3 - f2) * h * b.2[k];
            (0..6).any(|k| (is(k) - want[k]).abs() > if k < 3 { NEAR_ANGLE } else { NEAR })
        };
        if h > 2.0 * LEAST && done.len() + open.len() < MOST_KEYS && [0.25, 0.5, 0.75].into_iter().any(off) {
            open.push(sample(a.0 + h / 2.0));
        } else {
            done.push(b);
            open.pop();
        }
    }
    let per = time / length;
    let mut channels: [Vec<Keyframe>; 9] = Default::default();
    let mut roll_keys = Vec::with_capacity(done.len());
    let last = done.len() - 1;
    for (i, (s, v, r)) in done.iter().enumerate() {
        let key = |k: usize| {
            let tangent = (r[k] / per) as f32;
            Keyframe { interpolation: 2, time: if i == last { time as f32 } else { (s * per) as f32 }, value: v[k] as f32, tangent_in: tangent, tangent_out: tangent }
        };
        channels[3].push(key(0));
        channels[4].push(key(1));
        for axis in 0..3 {
            channels[6 + axis].push(key(3 + axis));
        }
        roll_keys.push(key(2));
    }
    (channels, roll_keys)
}
