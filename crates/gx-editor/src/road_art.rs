//! The road's real art in the 3D view: imported road looks, boost boards,
//! recover lanes and surface patches as a build draws them
//! (`gx_project::road_art`), made on a thread for every new preview.

use crate::branch_edit::{RouteSamples, live_routes};
use crate::game_view::{GameView, Prepared, prepare};
use crate::jobs;
use crate::layout_doc::EffectRef;
use eframe::egui;
use gx_project::road_art::{ArtLibrary, Dressed, RoadArt};
use gx_track::generate::{Effects, RoadSample, SurfaceSampler};
use gx_track::layout::{Layout, RoadLook};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

/// The kinds of thing whose real art is in the view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub looks: bool,
    boards: bool,
    lanes: bool,
    patches: bool,
}

impl Shown {
    /// Tells one from another.
    pub fn key(&self) -> u64 {
        [self.looks, self.boards, self.lanes, self.patches].iter().fold(0, |key, on| key << 1 | u64::from(*on)) << 40
    }

    /// Whether `effect` is drawn as it is in the game.
    pub fn has(&self, effect: EffectRef) -> bool {
        match effect {
            EffectRef::Dash(_) | EffectRef::RouteDash(..) => self.boards,
            EffectRef::Recover(_) | EffectRef::RouteRecover(..) => self.lanes,
            EffectRef::Surface(_) | EffectRef::RouteSurface(..) => self.patches,
            _ => false,
        }
    }
}

struct Made {
    meshes: Prepared,
    shown: Shown,
    problem: Option<String>,
}

#[derive(Default)]
pub struct RoadArtView {
    view: GameView,
    /// The art read so far, and the ISO it is from.
    library: Option<(PathBuf, Arc<Mutex<ArtLibrary>>)>,
    job: Option<Receiver<Made>>,
    /// The preview and the edit last asked for.
    asked: Option<(u64, u64)>,
    shown: Shown,
    problem: Option<String>,
}

/// `effects` without what is hidden.
fn seen(effects: &Effects) -> Effects {
    let mut effects = effects.clone();
    effects.dash.retain(|d| !d.hidden);
    effects.recover.retain(|r| !r.hidden);
    effects.surfaces.retain(|p| !p.hidden);
    effects
}

impl RoadArtView {
    pub fn shown(&self) -> Shown {
        if self.view.failed() { Shown::default() } else { self.shown }
    }

    /// Whether any of its textures moves.
    pub fn moves(&self) -> bool {
        self.shown() != Shown::default() && self.view.moves()
    }

    /// Why some of it is missing, once.
    pub fn take_problem(&mut self) -> Option<String> {
        self.problem.take()
    }

    /// Have the art of `layout` made again when `key` (its preview, its edit)
    /// is new. One at a time: a drag gets the newest when the last is done.
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, ctx: &egui::Context, key: (u64, u64), layout: &Layout, track: Option<&Arc<(SurfaceSampler, Vec<RoadSample>)>>, routes: &Arc<RouteSamples>, scene: Option<&crate::scene::Scene>, slot: u8, iso: &Path) {
        if let Some(ended) = jobs::poll(&mut self.job) {
            let made = ended.answer().unwrap_or_else(|| Made { meshes: prepare(&[]), shown: Shown::default(), problem: Some("the road's art could not be made".into()) });
            self.view.set(0, made.meshes);
            (self.shown, self.problem) = (made.shown, made.problem);
        }
        if self.job.is_some() || self.asked == Some(key) {
            return;
        }
        self.asked = Some(key);
        // (A course's own road is drawn with the course, its pads too.)
        let track = track.filter(|_| !layout.open && !layout.is_course_road() && iso.is_file());
        let looks: Vec<RoadLook> = layout.looks.iter().filter(|l| !l.hidden).cloned().collect();
        let effects = seen(&layout.effects);
        let branches: Vec<(usize, Effects)> = live_routes(routes, layout).map(|r| (r.k, seen(&layout.branches[r.k].effects))).filter(|(_, e)| !e.is_empty()).collect();
        let Some(track) = track.filter(|_| !looks.is_empty() || !effects.is_empty() || !branches.is_empty()) else {
            if self.shown != Shown::default() {
                self.view.set(0, prepare(&[]));
                self.shown = Shown::default();
            }
            return;
        };
        if self.library.as_ref().is_none_or(|(from, _)| from != iso) {
            self.library = Some((iso.to_owned(), Arc::new(Mutex::new(ArtLibrary::new(iso.to_owned())))));
        }
        // (Lanes are laid over the road as it is drawn.)
        let plain: Vec<_> = scene.into_iter().flat_map(|s| &s.tris).filter(|t| t.color == crate::scene::ROAD).map(|t| t.v).collect();
        let unlit = gx_track::CourseSlot::new(u16::from(slot)).is_ok_and(gx_project::road_unlit);
        let library = self.library.as_ref().expect("made above").1.clone();
        let (track, routes, ctx) = (track.clone(), routes.clone(), ctx.clone());
        self.job = Some(jobs::start(move || {
            let mut roads = vec![Dressed { sampler: &track.0, looks: &looks, effects: &effects }];
            for (k, effects) in &branches {
                if let Some(sampler) = routes.iter().find(|r| r.k == *k).and_then(|r| r.sampler.as_ref()) {
                    roads.push(Dressed { sampler, looks: &[], effects });
                }
            }
            let art = library.lock().unwrap_or_else(|e| e.into_inner()).dress(&roads, plain.into_iter(), unlit);
            ctx.request_repaint();
            made(art)
        }));
    }

    /// Drawn over the scene; `hidden` is how much of what is behind it shows through.
    pub fn paint(&self, painter: &egui::Painter, rect: egui::Rect, camera: &crate::camera::Camera, fog: Option<crate::gl_view::AtmosphereGl>, seconds: f64, hidden: f32) {
        if self.shown() != Shown::default() {
            painter.add(self.view.callback(rect, camera, fog, seconds, hidden));
        }
    }
}

fn made(art: RoadArt) -> Made {
    Made { meshes: prepare(&art.meshes), shown: Shown { looks: art.looks, boards: art.boards, lanes: art.lanes, patches: art.patches }, problem: art.problem }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_has_its_art_loses_its_flat_paint() {
        let none = Shown::default();
        let boards = Shown { boards: true, ..none };
        assert!(!none.has(EffectRef::Dash(0)), "no disc, no art: the painted pad stays");
        assert!(boards.has(EffectRef::Dash(0)) && boards.has(EffectRef::RouteDash(1, 0)) && !boards.has(EffectRef::Recover(0)));
        assert_ne!(none.key(), boards.key());
    }

    /// How long a track of the owner's takes (`GX_ART_TRACK`, a layout file).
    #[test]
    #[ignore = "measures"]
    fn time_a_track() {
        let (Some(iso), Some(path)) = (std::env::var_os("GX_RETAIL_ISO"), std::env::var_os("GX_ART_TRACK")) else { return };
        let layout: Layout = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let sampler = layout.track().unwrap().surface_sampler();
        let mut library = ArtLibrary::new(iso.into());
        for _ in 0..4 {
            let begun = std::time::Instant::now();
            let art = library.dress(&[Dressed { sampler: &sampler, looks: &layout.looks, effects: &layout.effects }], std::iter::empty(), true);
            let laid = begun.elapsed();
            let count: usize = art.meshes.iter().map(|m| m.triangles.len()).sum();
            let made = made(art);
            println!("{count} triangles laid in {laid:?}, {:?} in all, {:?}, {:?}", begun.elapsed(), made.shown, made.problem);
        }
    }
}
