//! Render a generated track's in-race minimap (Rung 3m): the centreline
//! seen through the destination course's minimap camera
//! (`gx_formats::minimap`), drawn like retail maps as a fat band.

use crate::curve::TrackFrame as _;
use crate::generate::GeneratedTrack;
use gx_formats::minimap::{MinimapCamera, PIXELS_PER_NDC};

pub const SIZE: usize = 128;
/// Retail band: full value to this many pixels from the centreline, fading
/// to zero over [`EDGE`] more (COURSE01 texture 38: ~17 px core, 2 px fade).
const CORE: f32 = 8.0;
const EDGE: f32 = 2.0;
/// Thinnest band drawn (a road far from the map's camera stays a visible line).
const MIN_CORE: f32 = 1.0;
/// Road value in the grey map (COURSE01 texture 38 uses 187).
const GREY: f32 = 187.0;

/// The two map textures: grey intensity (I4 source) and RGBA colour (CMPR
/// source), both `SIZE` x `SIZE`.
pub struct MinimapImages {
    pub grey: Vec<u8>,
    pub rgba: Vec<u8>,
    /// Extent of the projected centreline in view units (min x, min y, max x, max y).
    pub extent: [f32; 4],
}

fn pixel(camera: &MinimapCamera, point: [f32; 3]) -> Option<[f32; 2]> {
    camera
        .project(point)
        .map(|[x, y]| [SIZE as f32 / 2.0 + PIXELS_PER_NDC * x, SIZE as f32 / 2.0 - PIXELS_PER_NDC * y])
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt()
}

/// World positions along `track`'s centreline, every ~8 units.
pub fn centreline(track: &GeneratedTrack) -> Vec<[f32; 3]> {
    let lap = track.lap_length();
    let steps = ((lap / 8.0) as usize).max(16);
    let distances: Vec<f32> = (0..=steps).map(|i| lap * i as f32 / steps as f32).collect();
    track.centre_positions(&distances)
}

/// Whether `camera`'s map shows the whole `centreline` at a readable
/// size: inside the view, and at least a quarter of it across. (The cameras
/// of slots 24, 40, 41 and 42 are far away: a small track is a dot there.)
pub fn frames(centreline: &[[f32; 3]], camera: &MinimapCamera) -> bool {
    let e = extent(centreline, camera);
    e.iter().all(|v| v.abs() <= 1.0) && (e[2] - e[0]).max(e[3] - e[1]) >= 0.5
}

/// `camera` where its map shows the whole `centreline` readably
/// ([`frames`]); else one that looks the same way and does.
pub fn camera_for(centreline: &[[f32; 3]], camera: &MinimapCamera) -> MinimapCamera {
    /// Of the map; the rest is for the width of the band.
    const FILLS: f32 = 0.82;
    if frames(centreline, camera) { *camera } else { camera.fitted(centreline, FILLS) }
}

fn pixel_extent(points: &[[f32; 2]]) -> [f32; 4] {
    let mut extent = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in points {
        let [x, y] = [(p[0] - SIZE as f32 / 2.0) / PIXELS_PER_NDC, (SIZE as f32 / 2.0 - p[1]) / PIXELS_PER_NDC];
        extent = [extent[0].min(x), extent[1].min(y), extent[2].max(x), extent[3].max(y)];
    }
    extent
}

/// Extent of `centreline` (from [`centreline`]) through `camera` in view
/// units (min x, min y, max x, max y); the map shows −1..1.
pub fn extent(centreline: &[[f32; 3]], camera: &MinimapCamera) -> [f32; 4] {
    let pixels: Vec<_> = centreline.iter().filter_map(|&p| pixel(camera, p)).collect();
    pixel_extent(&pixels)
}

/// Render `track` through `camera`.
pub fn render(track: &GeneratedTrack, camera: &MinimapCamera) -> MinimapImages {
    let start = track.surface_frame(0.0, 0.0).map(|f| f.position);
    let ahead = track.surface_frame(40.0_f32.min(track.lap_length()), 0.0).map(|f| f.position);
    // Gaps (road narrowed to a sliver; see `generate::GapSection`) are not
    // on the map: the line is drawn in runs between them.
    let line = centreline(track);
    let last = line.len().saturating_sub(1).max(1) as f32;
    let mut runs: Vec<Vec<[f32; 3]>> = vec![Vec::new()];
    for (i, &point) in line.iter().enumerate() {
        let time = crate::generate::LOOP_TIME * i as f32 / last;
        if track.chain.width(time) >= crate::generate::UNDRAWN_WIDTH {
            runs.last_mut().expect("one run").push(point);
        } else if runs.last().is_some_and(|run| !run.is_empty()) {
            runs.push(Vec::new());
        }
    }
    // The band is the road's own width as the map's camera sees it (as
    // retail's maps are renders of the road), never thinner than a line.
    let core = start
        .and_then(|at| {
            let here = pixel(camera, at)?;
            let reach = [[100.0, 0.0, 0.0], [0.0, 0.0, 100.0]]
                .iter()
                .filter_map(|d| pixel(camera, [at[0] + d[0], at[1] + d[1], at[2] + d[2]]))
                .map(|p| (p[0] - here[0]).hypot(p[1] - here[1]))
                .fold(0.0f32, f32::max);
            Some(track.chain.width(0.0) / 2.0 * reach / 100.0)
        })
        .map_or(CORE, |half| half.clamp(MIN_CORE, CORE));
    render_band(&runs, start.zip(ahead), camera, core)
}

/// Render a lap centreline (world positions in lap order) through
/// `camera`, with the yellow start arrow from `start.0` towards `start.1`.
pub fn render_centreline(centreline: &[[f32; 3]], start: Option<([f32; 3], [f32; 3])>, camera: &MinimapCamera) -> MinimapImages {
    render_runs(&[centreline.to_vec()], start, camera)
}

/// The same for a road drawn as separate `runs` of centreline (no line
/// from the end of one to the start of the next).
pub fn render_runs(runs: &[Vec<[f32; 3]>], start: Option<([f32; 3], [f32; 3])>, camera: &MinimapCamera) -> MinimapImages {
    render_band(runs, start, camera, CORE)
}

/// The same with the band `core` pixels to each side of the line.
pub fn render_band(runs: &[Vec<[f32; 3]>], start: Option<([f32; 3], [f32; 3])>, camera: &MinimapCamera, core: f32) -> MinimapImages {
    let runs: Vec<Vec<[f32; 2]>> = runs.iter().map(|run| run.iter().filter_map(|&p| pixel(camera, p)).collect()).collect();
    let all: Vec<[f32; 2]> = runs.iter().flatten().copied().collect();
    let extent = pixel_extent(&all);
    let mut grey = vec![0u8; SIZE * SIZE];
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let d = runs.iter().flat_map(|run| run.windows(2)).map(|w| segment_distance(p, w[0], w[1])).fold(f32::MAX, f32::min);
            let cover = ((core + EDGE - d) / EDGE).clamp(0.0, 1.0);
            grey[y * SIZE + x] = (GREY * cover).round() as u8;
            let v = (255.0 * cover).round() as u8;
            rgba[(y * SIZE + x) * 4..(y * SIZE + x) * 4 + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    // Yellow start arrow along the direction of travel.
    if let Some((Some(start), Some(ahead))) = start.map(|(a, b)| (pixel(camera, a), pixel(camera, b))) {
        let (dx, dy) = (ahead[0] - start[0], ahead[1] - start[1]);
        let n = (dx * dx + dy * dy).sqrt().max(1e-3);
        let (fx, fy) = (dx / n, dy / n);
        let (tip, left, right) = (
            [start[0] + 7.0 * fx, start[1] + 7.0 * fy],
            [start[0] - 4.0 * fx - 5.0 * fy, start[1] - 4.0 * fy + 5.0 * fx],
            [start[0] - 4.0 * fx + 5.0 * fy, start[1] - 4.0 * fy - 5.0 * fx],
        );
        let side = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                let s = [side(tip, left, p), side(left, right, p), side(right, tip, p)];
                if s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0) {
                    rgba[(y * SIZE + x) * 4..(y * SIZE + x) * 4 + 4].copy_from_slice(&[255, 255, 0, 255]);
                    grey[y * SIZE + x] = GREY as u8;
                }
            }
        }
    }
    MinimapImages { grey, rgba, extent }
}


/// Pixels this close to the centreline move with it when a retail map
/// follows a reshape: the retail band (outline and start mark) lies inside.
pub const FOLLOW_RADIUS: f32 = 10.0;

type Pixel = [f32; 2];

/// The nearest point of `line` to `p`: (segment, fraction, distance).
fn nearest(line: &[Pixel], p: Pixel) -> Option<(usize, f32, f32)> {
    let mut best: Option<(usize, f32, f32)> = None;
    for (i, w) in line.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let d = ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt();
        if best.is_none_or(|(_, _, bd)| d < bd) {
            best = Some((i, t, d));
        }
    }
    best
}

/// Point and unit direction of segment `i` of `line` at fraction `t`.
fn along(line: &[Pixel], i: usize, t: f32) -> (Pixel, Pixel) {
    let (a, b) = (line[i], line[i + 1]);
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let n = (dx * dx + dy * dy).sqrt();
    let dir = if n > 1e-6 { [dx / n, dy / n] } else { [1.0, 0.0] };
    ([a[0] + t * dx, a[1] + t * dy], dir)
}

/// Bilinear sample of a `SIZE`×`SIZE` image with `channels` bytes per
/// pixel at `q` (pixel centres at +0.5), clamped to the edge.
fn sample(image: &[u8], channels: usize, q: Pixel, out: &mut [u8]) {
    let (fx, fy) = ((q[0] - 0.5).clamp(0.0, (SIZE - 1) as f32), (q[1] - 0.5).clamp(0.0, (SIZE - 1) as f32));
    let (x0, y0) = (fx.floor() as usize, fy.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(SIZE - 1), (y0 + 1).min(SIZE - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    for (c, value) in out.iter_mut().enumerate() {
        let at = |x: usize, y: usize| f32::from(image[(y * SIZE + x) * channels + c]);
        let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
        let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
        *value = (top * (1.0 - ty) + bottom * ty).round() as u8;
    }
}

/// Share of `centreline` that `camera` projects onto a road pixel (grey
/// above 60 within one pixel) of the retail map `grey`: whether the camera
/// read from main.rel is the one the map was drawn with.
pub fn coverage(centreline: &[[f32; 3]], camera: &MinimapCamera, grey: &[u8]) -> f64 {
    if grey.len() != SIZE * SIZE || centreline.is_empty() {
        return 0.0;
    }
    let hits = centreline
        .iter()
        .filter(|&&p| {
            pixel(camera, p).is_some_and(|[x, y]| {
                let (px, py) = (x.floor() as i64, y.floor() as i64);
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dx| {
                        let (u, v) = (px + dx, py + dy);
                        (0..SIZE as i64).contains(&u) && (0..SIZE as i64).contains(&v) && grey[v as usize * SIZE + u as usize] > 60
                    })
                })
            })
        })
        .count();
    hits as f64 / centreline.len() as f64
}

/// Move a retail map with its reshaped road. `before` and `after` are the
/// retail and reshaped centrelines sampled at the same lap fractions;
/// `grey` (1 byte per pixel) and `rgba` are the retail `SIZE`×`SIZE`
/// images. Each pixel within [`FOLLOW_RADIUS`] of the reshaped centreline
/// takes the retail pixel at the same place relative to the retail
/// centreline (along it and across it); pixels the old band leaves take
/// the background (pixel 0, 0); the rest stay. `None` when nothing moves.
pub fn follow(before: &[[f32; 3]], after: &[[f32; 3]], camera: &MinimapCamera, grey: &[u8], rgba: &[u8]) -> Option<MinimapImages> {
    if before.len() != after.len() || grey.len() != SIZE * SIZE || rgba.len() != SIZE * SIZE * 4 {
        return None;
    }
    let (old, new): (Vec<Pixel>, Vec<Pixel>) = before
        .iter()
        .zip(after)
        .filter_map(|(&b, &a)| Some((pixel(camera, b)?, pixel(camera, a)?)))
        .unzip();
    if old.len() < 2 || old.iter().zip(&new).all(|(o, n)| (o[0] - n[0]).abs() < 1e-3 && (o[1] - n[1]).abs() < 1e-3) {
        return None;
    }
    let (mut g, mut c) = (grey.to_vec(), rgba.to_vec());
    let (background_grey, background_rgba) = (grey[0], [rgba[0], rgba[1], rgba[2], rgba[3]]);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = [x as f32 + 0.5, y as f32 + 0.5];
            let k = y * SIZE + x;
            match nearest(&new, p) {
                Some((i, t, d)) if d <= FOLLOW_RADIUS => {
                    let ((e, te), (r, tr)) = (along(&new, i, t), along(&old, i, t));
                    let (dx, dy) = (p[0] - e[0], p[1] - e[1]);
                    let (a, b) = (dx * te[0] + dy * te[1], -dx * te[1] + dy * te[0]);
                    let q = [r[0] + a * tr[0] - b * tr[1], r[1] + a * tr[1] + b * tr[0]];
                    sample(grey, 1, q, &mut g[k..k + 1]);
                    sample(rgba, 4, q, &mut c[4 * k..4 * k + 4]);
                }
                _ if nearest(&old, p).is_some_and(|(_, _, d)| d <= FOLLOW_RADIUS) => {
                    g[k] = background_grey;
                    c[4 * k..4 * k + 4].copy_from_slice(&background_rgba);
                }
                _ => {}
            }
        }
    }
    let extent = pixel_extent(&new);
    Some(MinimapImages { grey: g, rgba: c, extent })
}

#[cfg(test)]
mod follow_tests {
    use super::*;

    fn camera() -> MinimapCamera {
        MinimapCamera { fov_degrees: 30.0, eye: [0.0, 2000.0, 0.01], target: [0.0, 0.0, 0.0] }
    }

    /// A 60-pixel horizontal band (grey 200, red) along world x at z = 0.
    fn band() -> (Vec<[f32; 3]>, Vec<u8>, Vec<u8>) {
        let line: Vec<[f32; 3]> = (0..=60).map(|i| [-300.0 + 10.0 * i as f32, 0.0, 0.0]).collect();
        let cam = camera();
        let px: Vec<Pixel> = line.iter().filter_map(|&p| pixel(&cam, p)).collect();
        let (mut grey, mut rgba) = (vec![0u8; SIZE * SIZE], vec![0u8; SIZE * SIZE * 4]);
        for y in 0..SIZE {
            for x in 0..SIZE {
                if nearest(&px, [x as f32 + 0.5, y as f32 + 0.5]).is_some_and(|(_, _, d)| d <= 3.0) {
                    grey[y * SIZE + x] = 200;
                    rgba[(y * SIZE + x) * 4..(y * SIZE + x) * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
                }
            }
        }
        (line, grey, rgba)
    }

    #[test]
    fn an_unmoved_road_keeps_the_map_and_a_moved_road_carries_its_band() {
        let (line, grey, rgba) = band();
        assert!(follow(&line, &line, &camera(), &grey, &rgba).is_none());
        // Move the right half of the road 60 units towards +z (down the map).
        let moved: Vec<[f32; 3]> = line.iter().map(|&[x, y, z]| [x, y, if x > 0.0 { z + 60.0 } else { z }]).collect();
        let cam = camera();
        let images = follow(&line, &moved, &cam, &grey, &rgba).unwrap();
        let at = |image: &[u8], p: [f32; 3]| {
            let [x, y] = pixel(&cam, p).unwrap();
            image[y as usize * SIZE + x as usize]
        };
        assert_eq!(at(&images.grey, [200.0, 0.0, 60.0]), 200, "the band moved with the road");
        assert_eq!(at(&images.grey, [200.0, 0.0, 0.0]), 0, "and left the old place");
        assert_eq!(at(&images.grey, [-200.0, 0.0, 0.0]), 200, "the unmoved half stays");
        let [x, y] = pixel(&cam, [200.0, 0.0, 60.0]).unwrap();
        assert_eq!(&images.rgba[(y as usize * SIZE + x as usize) * 4..][..4], &[255, 0, 0, 255]);
        // Pixels away from both roads are untouched.
        assert_eq!(images.grey[5 * SIZE + 5], grey[5 * SIZE + 5]);
    }
}

#[cfg(test)]
mod centreline_tests {
    #[test]
    fn centreline_matches_per_distance_surface_frames_and_is_fast() {
        let layout: crate::layout::Layout =
            serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let track = layout.track().unwrap();
        let started = std::time::Instant::now();
        let fast = super::centreline(&track);
        let elapsed = started.elapsed();
        let lap = track.lap_length();
        let steps = ((lap / 8.0) as usize).max(16);
        let reference: Vec<[f32; 3]> = (0..=steps)
            .filter_map(|i| track.surface_frame(lap * i as f32 / steps as f32, 0.0))
            .map(|frame| frame.position)
            .collect();
        assert_eq!(fast, reference);
        // The old per-distance version took ~1.8 s; 500 ms leaves headroom for a busy test run.
        assert!(elapsed < std::time::Duration::from_millis(500), "{elapsed:?}");
    }
}
