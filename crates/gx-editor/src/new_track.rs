//! The start page's three ways to begin a track: blank, a circle or oval
//! (or another ready-made track), and a whole in-game course.

use crate::jobs;
use gx_track::atmosphere::venue_for_slot;
use gx_track::courses::{CUPS, course_name, cup_courses};
use gx_track::layout::{Layout, LayoutPoint, SplineKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// What the start page shows more of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Loop,
    Course,
}

/// Least and most a loop measures, in world units.
pub const LOOP_SIZE: std::ops::RangeInclusive<f32> = 600.0..=8000.0;

pub struct NewTrack {
    pub open: Option<Kind>,
    /// Across and along the start straight.
    pub size: [f32; 2],
    pub round: bool,
    pub width: f32,
    pub cup: Option<usize>,
    outlines: HashMap<u8, Vec<[f32; 2]>>,
    reading: Option<Receiver<Vec<(u8, Vec<[f32; 2]>)>>>,
    read_from: PathBuf,
}

impl Default for NewTrack {
    fn default() -> Self {
        Self { open: None, size: [1600.0, 2600.0], round: false, width: 100.0, cup: Some(0), outlines: HashMap::new(), reading: None, read_from: PathBuf::new() }
    }
}

/// A level lap `across` wide and `along` long, starting at the origin
/// towards −z on its left side, as the grid needs it.
pub fn loop_layout(across: f32, along: f32, width: f32) -> Layout {
    let points = (0..12).map(|k| {
        let (sin, cos) = (k as f32 / 12.0 * std::f32::consts::TAU).sin_cos();
        // (The start is at 0 to the bit.)
        let at = |v: f32| if v.abs() < 1e-3 { 0.0 } else { v };
        LayoutPoint { x: at(across / 2.0 * (1.0 - cos)), y: 600.0, z: at(-along / 2.0 * sin), bank: 0.0, width: None, pitch: None, turn: None }
    });
    Layout { spline: SplineKind::Cubic, ..Layout::bare(points.collect(), width) }
}

/// The courses of `cup`, or with none the ones no cup has: the story's.
pub fn courses(cup: Option<usize>) -> Vec<u8> {
    match cup {
        Some(cup) => cup_courses(CUPS[cup]).into_iter().map(|c| c.0).collect(),
        None => gx_track::RETAIL_COURSE_SLOTS.iter().copied().filter(|&c| course_name(c).is_none()).collect(),
    }
}

/// "Twist Road", or what a course without a name is called.
pub fn title(course: u8) -> String {
    course_name(course).map_or_else(|| format!("Course {course}"), |c| c.1.to_owned())
}

pub fn about(course: u8) -> String {
    let venue = venue_for_slot(course).label();
    if course_name(course).is_some() { format!("{venue} · course {course}") } else { format!("{venue} · story") }
}

/// `name`, or "`name` 2" and so on when `folder` has it already.
pub fn free_name(folder: Option<&Path>, name: &str) -> String {
    let taken = |name: &str| folder.is_some_and(|f| f.join(name).exists());
    std::iter::once(name.to_owned()).chain((2..1000).map(|n| format!("{name} {n}"))).find(|n| !taken(n)).unwrap_or_default()
}

impl NewTrack {
    pub fn layout(&self) -> Layout {
        let along = if self.round { self.size[0] } else { self.size[1] };
        loop_layout(self.size[0], along, self.width)
    }

    /// The map of `course`; the first call has them all read from `iso`.
    pub fn outline(&mut self, ctx: &eframe::egui::Context, iso: &Path, course: u8) -> &[[f32; 2]] {
        if self.read_from != iso && iso.is_file() {
            self.read_from = iso.to_owned();
            self.outlines.clear();
            let (iso, ctx) = (iso.to_owned(), ctx.clone());
            self.reading = Some(jobs::start(move || {
                let read = |stage: u8| Some((stage, crate::start_page::closed(gx_project::course::outline_of(&iso, stage).ok()?)));
                let all = gx_track::RETAIL_COURSE_SLOTS.iter().filter_map(|&stage| read(stage)).collect();
                ctx.request_repaint();
                all
            }));
        }
        if let Some(ended) = jobs::poll(&mut self.reading) {
            self.outlines.extend(ended.answer().unwrap_or_default());
        }
        self.outlines.get(&course).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circles_and_ovals_of_every_size_build_and_take_the_grid() {
        for (across, along) in [(600.0, 600.0), (600.0, 8000.0), (8000.0, 600.0), (1600.0, 2600.0), (8000.0, 8000.0)] {
            let layout = loop_layout(across, along, 100.0);
            assert!(layout.check_grid_start().is_ok(), "{across} x {along}");
            let track = layout.track().unwrap_or_else(|e| panic!("{across} x {along}: {e}"));
            let round = std::f32::consts::PI * (across + along) / 2.0;
            assert!((0.95..1.4).contains(&(track.lap_length() / round)), "{across} x {along}: {}", track.lap_length());
        }
    }

    #[test]
    fn a_new_track_is_offered_a_name_nothing_has() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_name(Some(dir.path()), "Twist Road"), "Twist Road");
        std::fs::create_dir(dir.path().join("Twist Road")).unwrap();
        std::fs::create_dir(dir.path().join("Twist Road 2")).unwrap();
        assert_eq!(free_name(Some(dir.path()), "Twist Road"), "Twist Road 3");
        assert_eq!(free_name(None, "New track"), "New track");
    }

    #[test]
    fn every_course_is_offered_once() {
        let mut all: Vec<u8> = (0..CUPS.len()).map(Some).chain([None]).flat_map(courses).collect();
        all.sort_unstable();
        assert_eq!(all, gx_track::RETAIL_COURSE_SLOTS);
        assert_eq!((title(1).as_str(), about(1).as_str()), ("Twist Road", "Mute City · course 1"));
        assert!(about(38).ends_with("story"));
    }
}
