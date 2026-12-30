//! Building a track that is still an in-game course (`gx_track::course`):
//! the course's own files, changed only where the layout changes them.

use crate::workspace::{apply_fog, apply_stage_studio_to_coli};
use crate::{BuildReport, CustomAssets, OpaqueAsset, ProjectError, ProjectFolder, TrackVisuals, scenery};
use gx_formats::coli::flags::OBJECT_HIDDEN;
use gx_formats::coli_layout::SurfacePolygon;
use gx_formats::{coli_layout, gcmf, gma, lz, stage_tpl};
use gx_track::CourseSlot;
use gx_track::atmosphere::{Venue, VenueAtmosphere, bg_archive_for_slot, venue_for_slot};
use gx_track::course::ObjectChange;
use gx_track::layout::Layout;
use gx_track::generate::GeneratedTrack;
use gx_track::keep::{Plan, Spliced};
use gx_track::look::RoadSpace;
use gx_track::refit::LapMap;
use std::collections::HashSet;
use std::path::Path;

fn refuse(why: impl std::fmt::Display) -> ProjectError {
    ProjectError::Verification(why.to_string())
}

/// The road of course `stage` from above, [x, z].
pub fn outline_of(iso: &Path, stage: u8) -> Result<Vec<[f32; 2]>, ProjectError> {
    let packed = gx_formats::disc::Disc::open(iso)?.read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes())?;
    let graph = coli_layout::read_track_graph(&lz::decompress(&packed)?)?;
    let map = LapMap::new(&graph).map_err(refuse)?;
    Ok((0..160).filter_map(|k| map.frame(map.length() * f64::from(k) / 160.0)).map(|f| [f.origin[0] as f32, f.origin[2] as f32]).collect())
}

/// Whether a track made from course `stage` has another sky than its own.
pub fn picks_a_sky(atmosphere: &VenueAtmosphere, stage: u8) -> bool {
    atmosphere.has_own_layers() || (atmosphere.venue != Venue::SlotDefault && atmosphere.venue != venue_for_slot(stage))
}

/// Course `stage` of `iso` as a layout.
pub fn layout_of(iso: &Path, stage: u8) -> Result<Layout, ProjectError> {
    let packed = gx_formats::disc::Disc::open(iso)?.read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes())?;
    let graph = coli_layout::read_track_graph(&lz::decompress(&packed)?)?;
    Layout::from_course(stage, &graph).map_err(refuse)
}

/// Whether `name` is a model of course `stage`'s road or of what lies on it
/// or runs along it, which normal points draw anew.
pub fn is_road_model(name: &str, stage: u8) -> bool {
    name.contains("ROAD") || (name.starts_with(&format!("C{stage:02}_")) && ["RAIL", "RECOVER", "POWER", "SLIP"].iter().any(|part| name.contains(part)))
}

/// The road, barriers, pit lanes and pads of a track of normal points are
/// drawn through these models of course 1: each with an object, and one that
/// lends its material only.
const ROAD_MODELS: [&str; 4] = ["C01_ROAD01", "C01_GUARDRAIL01", "C01_ROAD02", "C01_ROAD07"];
const ROAD_MATERIAL: &str = "C01_POWER_UP";

/// What a model of course 1 is called in a course that keeps its own road.
pub(crate) fn carrier(name: &str) -> String {
    name.replacen("C01_", "GXF_", 1)
}

/// Surface layers that a layout's pads are; the rest of a course's surfaces
/// (walls and what only it has) are not in the layout.
const PAD_LAYERS: [usize; 6] = [coli_layout::SURFACE_RECOVER, coli_layout::SURFACE_DASH, coli_layout::SURFACE_JUMP, coli_layout::SURFACE_SLIP, coli_layout::SURFACE_DIRT, coli_layout::SURFACE_DAMAGE];

/// Every surface of a course's layout file, one polygon for each layer it
/// is on.
pub fn surfaces_of(coli: &[u8]) -> Result<Vec<SurfacePolygon>, ProjectError> {
    let polygons = coli_layout::static_polygons(coli)?.1;
    Ok(polygons.iter().flat_map(|p| p.layers.iter().map(|layer| SurfacePolygon { layer: layer.0, vertices: p.vertices.clone() })).collect())
}

/// `layout`, whose road is the course's own as `folder` has it, with normal
/// points instead, and what of the course that leaves out.
pub fn convert(layout: &Layout, folder: &ProjectFolder) -> Result<(Layout, Vec<String>), ProjectError> {
    let lens = layout.course_lens().ok_or_else(|| refuse("the road has normal points already"))?;
    let mut bent = folder.clone();
    bent.apply_lens(&lens, gx_track::edit::EditOptions { allow_stale: true })?;
    let coli = bent.coli.bytes();
    gx_track::convert::convert(layout, &coli_layout::read_track_graph(coli)?, &surfaces_of(coli)?, crate::max_generated_nodes(folder.target_slot)).map_err(refuse)
}

/// The road of course `stage` of `iso` with normal points, and what of the
/// course that leaves out.
pub fn road_of(iso: &Path, stage: u8) -> Result<(Layout, Vec<String>), ProjectError> {
    let coli = lz::decompress(&gx_formats::disc::Disc::open(iso)?.read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes())?)?;
    let graph = coli_layout::read_track_graph(&coli)?;
    let layout = Layout::from_course(stage, &graph).map_err(refuse)?;
    // As many nodes as it needs: the limit of the slot it comes from is not
    // that of the track it goes into.
    let (mut road, left) = gx_track::convert::convert(&layout, &graph, &surfaces_of(&coli)?, None).map_err(refuse)?;
    // (Some story chapters have no line.)
    if let Ok(line) = gx_formats::disc::Disc::open(iso)?.read_raw(format!("enemy_line/line{stage:02}.bin").as_bytes()) {
        road.ai_line.laid = laid_line(&graph, &line, &road).map_err(refuse)?;
    }
    Ok((road, left))
}

/// How far before and after a second road the course's line is left out: it
/// leads each racer to a lane of the course's own fork.
const FORK: f32 = 200.0;

/// The line of a course's racers, laid along its road: where `road`, made
/// from it, is the same road.
fn laid_line(graph: &gx_formats::coli_layout::TrackGraph, line: &[u8], road: &Layout) -> Result<Vec<gx_track::ai_line::LaidPoint>, gx_track::refit::RefitError> {
    use gx_track::ai_line::{AI_LINE_BYTES, AI_LINE_LANES, AI_LINE_SAMPLES, LaidPoint, NO_POINT};
    if line.len() != AI_LINE_BYTES {
        return Ok(Vec::new());
    }
    let frames = gx_track::convert::driven_frames(graph, 2.0)?;
    let step = f64::from(graph.track_length) / AI_LINE_SAMPLES as f64;
    let Ok(track) = road.track() else { return Ok(Vec::new()) };
    let sampler = track.surface_sampler();
    let own: Vec<_> = (0..=(sampler.length() / 4.0) as usize).filter_map(|k| Some((k as f32 * 4.0, sampler.cross_section(k as f32 * 4.0)?))).collect();
    let forks: Vec<(f32, f32)> = road.branches.iter().map(|b| (b.from - FORK, b.to + FORK)).collect();
    let same = |frame: &gx_track::warp::Frame| {
        let place = frame.origin.map(|v| v as f32);
        own.iter().any(|(at, section)| {
            apart(section.centre, place) < 6.0
                && (section.half_width * 2.0 - frame.width as f32).abs() < 0.2 * frame.width as f32
                && !forks.iter().any(|(from, to)| (*from..*to).contains(at))
        })
    };
    let all: Vec<LaidPoint> = (0..AI_LINE_SAMPLES)
        .filter_map(|i| {
            let s = i as f64 * step;
            let near = frames[frames.partition_point(|f| f.0 < s).saturating_sub(1)..].first()?;
            if !same(&near.1) {
                return None;
            }
            let value = |lane: usize| line[lane * AI_LINE_SAMPLES + i] as i8;
            let lanes: [Option<f32>; AI_LINE_LANES] = std::array::from_fn(|lane| (value(lane) != NO_POINT).then(|| f32::from(value(lane)) / 128.0));
            Some(LaidPoint { place: near.1.origin.map(|v| v as f32), lanes })
        })
        .collect();
    // Only what the line between the others does not say already.
    let mut kept: Vec<LaidPoint> = Vec::new();
    let mut last = 0;
    for i in 0..all.len() {
        let says = |to: usize| {
            (last + 1..to).all(|k| {
                let share = (k - last) as f32 / (to - last) as f32;
                let (a, b, own) = (&all[last], &all[to], &all[k]);
                let near = (0..3).all(|n| (a.place[n] + (b.place[n] - a.place[n]) * share - own.place[n]).abs() < 1.0);
                near && a.lanes.iter().zip(&b.lanes).zip(&own.lanes).all(|((a, b), own)| match (a, b, own) {
                    (Some(a), Some(b), Some(own)) => (a + (b - a) * share - own).abs() < 0.02,
                    (None, None, None) => true,
                    _ => false,
                })
            })
        };
        let far = |to: usize| apart(all[last].place, all[to].place) > 100.0;
        if i == 0 || i + 1 == all.len() || !says(i + 1) || far(i + 1) {
            kept.push(all[i]);
            last = i;
        }
    }
    Ok(kept)
}

fn lowest(road: &[[f32; 3]]) -> f32 {
    road.iter().map(|p| p[1]).fold(f32::MAX, f32::min)
}

fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Whether the models of the course of `stage` are built unlit when it is
/// raced in `slot` (`ProjectFolder::light_for_night`).
pub fn course_unlit(stage: CourseSlot, slot: CourseSlot) -> bool {
    crate::road_unlit(slot) && !crate::road_unlit(stage)
}

impl ProjectFolder {
    /// Make this project, a fresh copy of an in-game course, ready for a
    /// road of normal points in its surroundings: `track`, for `slot`. The
    /// course's own road models and boost boards go, and the models a normal
    /// road is drawn through come in. Returns the course's other surfaces
    /// (its walls) beside road that has not moved.
    ///
    /// Where `plan` keeps the course's road, all that is on it stays.
    pub(crate) fn prepare_converted(&mut self, layout: &Layout, plan: Option<&Plan>, track: &GeneratedTrack, slot: CourseSlot, iso: &Path) -> Result<Vec<SurfacePolygon>, ProjectError> {
        let own = self.target_slot.get();
        let Some(course) = &layout.course else { return Ok(Vec::new()) };
        if own != course.stage {
            return Err(refuse(format!("this track is made from course {}, but its folder was made from course {own}. Make a new track from the course and copy layout.json into it", course.stage)));
        }
        let graph = coli_layout::read_track_graph(self.coli.bytes())?;
        let was: Vec<[f32; 3]> = gx_track::convert::driven_frames(&graph, 10.0).map_err(refuse)?.into_iter().map(|(_, f)| f.origin.map(|v| v as f32)).collect();
        let now: Vec<[f32; 3]> = track.road_samples().iter().map(|s| s.centre).collect();
        let near = |of: &[[f32; 3]], p: [f32; 3]| of.iter().copied().min_by(|a, b| apart(*a, p).total_cmp(&apart(*b, p)));
        let map = LapMap::new(&graph).map_err(refuse)?;
        let space = RoadSpace::new(&map);
        let stays = |p: [f32; 3]| plan.is_some_and(|plan| space.locate(p.map(f64::from)).is_some_and(|at| plan.keeps(at.s)));
        let kept = surfaces_of(self.coli.bytes())?
            .into_iter()
            .filter(|p| {
                let middle: [f32; 3] = std::array::from_fn(|k| p.vertices.iter().map(|v| v[k]).sum::<f32>() / p.vertices.len().max(1) as f32);
                if stays(middle) {
                    return true;
                }
                if PAD_LAYERS.contains(&p.layer) {
                    return false;
                }
                // (Samples of the new road are some way apart along it.)
                near(&was, middle).is_some_and(|old| near(&now, old).is_some_and(|new| apart(old, new) < 20.0))
            })
            .collect();

        self.change_objects(&course.objects)?;
        let plates: Vec<[f32; 3]> = track.dash_frames(&layout.effects).map_err(refuse)?.iter().map(|f| f.position).collect();
        let mut bytes = self.coli.bytes().to_vec();
        for object in coli_layout::dynamic_objects(&bytes)? {
            let named = |test: &dyn Fn(&str) -> bool| object.models.iter().any(|m| test(m));
            if named(&|m| m.starts_with("DASH")) && stays(object.translation) {
                continue;
            }
            // Every pad gets a board of the build's; the course's signs stay
            // at the pads that are still there.
            let board = named(&|m| m.starts_with("DASH") && ["BOARD", "BOAD", "BASE"].iter().any(|part| m.contains(part)));
            let sign = named(&|m| m.starts_with("DASH")) && !plates.iter().any(|p| apart(*p, object.translation) < 60.0);
            if board || sign || (plan.is_none() && own != 1 && named(&|m| is_road_model(m, own))) {
                bytes[object.offset..object.offset + 4].copy_from_slice(&(object.flags | OBJECT_HIDDEN).to_be_bytes());
            }
        }
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        if picks_a_sky(&layout.atmosphere, own) {
            self.hide_own_sky()?;
        }
        self.fit_the_slot(slot, iso)?;
        if let Some(plan) = plan {
            self.cut_road_models(plan, &space)?;
        }
        if own != 1 || plan.is_some() {
            self.borrow_road_models(plan.is_some(), iso)?;
        }
        Ok(kept)
    }

    /// Cut out of the course's own road models what `plan` replaces.
    fn cut_road_models(&mut self, plan: &Plan, space: &RoadSpace) -> Result<(), ProjectError> {
        let out = plan.replaced();
        if out.is_empty() {
            return Ok(());
        }
        let own = self.target_slot.get();
        let gma_name = format!("stage/st{own:02}.gma.lz");
        let mut stage = self.asset_bytes(&gma_name)?;
        let was = stage.clone();
        let coli = self.coli.bytes();
        let objects = coli_layout::dynamic_objects(coli)?;
        for (name, start, end) in gma::named_models(&was)? {
            if !is_road_model(&name, own) {
                continue;
            }
            // Most are made in their place in the world; an object may put
            // one elsewhere.
            let place = objects.iter().find(|o| o.models.contains(&name)).map(|o| crate::looks::place_of(coli, o)).transpose()?.flatten();
            let along = |strip: &[[f32; 3]]| {
                let there: Vec<[f32; 3]> = strip.iter().map(|&p| place.as_ref().map_or(p, |m| crate::looks::placed(m, p, &mut []))).collect();
                space.locate_strip(&there).into_iter().map(|at| at.map(|at| at.s)).collect()
            };
            match gcmf::cut_along(&was[start..end], along, &out, plan.lap) {
                Ok(Some(cut)) => stage = gma::resize_model(&stage, &name, &cut)?,
                Ok(None) => {}
                Err(error) => return Err(refuse(format!("the course's model {name} cannot be cut: {error}"))),
            }
        }
        self.set_asset(&gma_name, &stage);
        Ok(())
    }

    /// Put the course's own pieces of the lap back into the generated track
    /// (`track`) that is in this project now. `graph` is the course's.
    pub(crate) fn splice_course(&mut self, plan: &Plan, graph: &coli_layout::TrackGraph, track: &GeneratedTrack, zones: &[[u8; 20]], iso: &Path) -> Result<Spliced, ProjectError> {
        let coli = self.coli.bytes().to_vec();
        let mut spliced = plan.splice(graph, &coli_layout::read_track_graph(&coli)?);
        track.hover_over_course(&mut spliced);
        let bytes = gx_track::edit::write_joined(&coli, &mut spliced.graph)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        self.coli.validate_bounds()?;
        let made_zones = gx_track::ai_line::generate_surface_attribute_areas_with_sampler(Some(&track.surface_sampler()), &plan.layout.effects, track.lap_length());
        let bytes = coli_layout::set_cpu_zones(self.coli.bytes(), &spliced.zones(zones, &made_zones))?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        // The computer's racers' lines, unless the layout has its own.
        if plan.layout.ai_line.is_default() {
            let name = format!("enemy_line/line{:02}.bin", self.target_slot.get());
            let disc = gx_formats::disc::Disc::open(iso)?;
            if disc.find_raw(name.as_bytes()).is_some() {
                let course = disc.read_raw(name.as_bytes())?;
                if let Some(asset) = self.assets.iter_mut().find(|a| a.name == name) {
                    asset.bytes = spliced.ai_lines(&course, &asset.bytes, f64::from(track.lap_length()));
                }
            }
        }
        Ok(spliced)
    }

    /// Where the road goes, and which of the course's scenery is drawn from
    /// there: one of each for every track node.
    pub(crate) fn scenery_seen(&self) -> Result<Vec<([f32; 3], u32)>, ProjectError> {
        let graph = coli_layout::read_track_graph(self.coli.bytes())?;
        let word = |bytes: &[u8], at: usize| <[u8; 4]>::try_from(&bytes[at..at + 4]).expect("four bytes");
        Ok(graph
            .nodes
            .iter()
            .map(|node| {
                // (Where its first checkpoint begins and ends.)
                let place = node.checkpoints.first().map_or([f32::NAN; 3], |record| std::array::from_fn(|k| (f32::from_be_bytes(word(record, 0x18 + 4 * k)) + f32::from_be_bytes(word(record, 0x34 + 4 * k))) / 2.0));
                (place, u32::from_be_bytes(word(&graph.roots[node.root].fields, 0x38)))
            })
            .collect())
    }

    /// Draw from this road what the course drew from its own (`was`, from
    /// [`Self::scenery_seen`]) near it, and everything where it left that.
    /// The nodes `own` holds are the course's and stay.
    pub(crate) fn show_scenery(&mut self, was: &[([f32; 3], u32)], own: impl Fn(usize) -> bool) -> Result<(), ProjectError> {
        const EVERYTHING: u32 = 1 << 31;
        let seen = self.scenery_seen()?;
        let now: Vec<[f32; 3]> = seen.iter().map(|node| node.0).collect();
        let mut areas = vec![0; now.len()];
        for (area, place) in areas.iter_mut().zip(&now) {
            let near = was.iter().min_by(|a, b| apart(a.0, *place).total_cmp(&apart(b.0, *place)));
            *area = near.filter(|old| apart(old.0, *place) < 200.0).map_or(EVERYTHING, |old| old.1);
        }
        // (A long node takes the place of several short ones.)
        for (place, area) in was {
            if let Some(node) = (0..now.len()).min_by(|&a, &b| apart(now[a], *place).total_cmp(&apart(now[b], *place))) {
                areas[node] |= area;
            }
        }
        for (node, area) in areas.iter_mut().enumerate().filter(|(node, _)| own(*node)) {
            *area = seen[node].1;
        }
        self.coli = gx_formats::coli::ColiFile::from_bytes(&coli_layout::set_draw_areas(self.coli.bytes(), &areas)?)?;
        Ok(())
    }

    /// Add course 1's models that a normal road is drawn through, and empty
    /// the course's own road models; with `kept` they stay, and those that
    /// came in are called otherwise ([`carrier`]).
    fn borrow_road_models(&mut self, kept: bool, iso: &Path) -> Result<(), ProjectError> {
        let own = self.target_slot.get();
        let (gma_name, tpl_name) = (format!("stage/st{own:02}.gma.lz"), format!("stage/st{own:02}.tpl.lz"));
        let (mut stage, mut tpl) = (self.asset_bytes(&gma_name)?, self.asset_bytes(&tpl_name)?);
        let was = stage.clone();
        for (name, start, end) in gma::named_models(&was)? {
            if !kept
                && is_road_model(&name, own)
                && let Ok(empty) = gcmf::empty_model(&was[start..end])
            {
                stage = gma::resize_model(&stage, &name, &empty)?;
            }
        }
        let disc = gx_formats::disc::Disc::open(iso)?;
        let read = |path: &str| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?) };
        let (from, from_tpl, from_coli) = (read("stage/st01.gma.lz")?, read("stage/st01.tpl.lz")?, read("stage/COLI_COURSE01.lz")?);
        let theirs = coli_layout::dynamic_objects(&from_coli)?;
        let (mut models, mut objects) = (Vec::new(), Vec::new());
        for (name, start, end) in gma::named_models(&from)? {
            if !ROAD_MODELS.contains(&name.as_str()) && name != ROAD_MATERIAL {
                continue;
            }
            let model = &from[start..end];
            let uses = gcmf::config_textures(model)?;
            let wanted: Vec<usize> = uses.iter().map(|&t| usize::from(t)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            let (next, map) = stage_tpl::import_textures(&tpl, &from_tpl, &wanted)?;
            tpl = next;
            let to = |t: u16| wanted.iter().position(|&w| w == usize::from(t)).and_then(|k| map.get(k)).map_or(t, |&i| i as u16);
            if name != ROAD_MATERIAL {
                let object = theirs.iter().find(|o| o.models.first() == Some(&name)).ok_or_else(|| refuse(format!("course 1 has no object {name}")))?;
                let mut object = coli_layout::object_as_new(&from_coli, object.index)?;
                if kept {
                    object.model = carrier(&name);
                }
                objects.push(object);
            }
            models.push((if kept { carrier(&name) } else { name }, gcmf::retexture_configs(model, &uses.iter().map(|&t| to(t)).collect::<Vec<_>>())?));
        }
        let named: Vec<(&str, &[u8])> = models.iter().map(|(name, model)| (name.as_str(), model.as_slice())).collect();
        self.set_asset(&gma_name, &gma::append_models(&stage, &named)?);
        self.set_asset(&tpl_name, &tpl);
        self.coli = gx_formats::coli::ColiFile::from_bytes(&coli_layout::append_objects(self.coli.bytes(), &objects)?)?;
        Ok(())
    }

    /// Bring what the course takes from its venue, which `slot` may not load.
    fn fit_the_slot(&mut self, slot: CourseSlot, iso: &Path) -> Result<(), ProjectError> {
        if bg_archive_for_slot(slot.get()) != bg_archive_for_slot(self.target_slot.get()) {
            self.bring_venue(iso)?;
        }
        if course_unlit(self.target_slot, slot) {
            self.light_for_night()?;
        }
        Ok(())
    }

    /// The picked sky, the fog, the rules and the floor of a track in the
    /// surroundings of its course: `road` is its centre, and `floor` how low
    /// the course's own road goes.
    pub(crate) fn dress_course(&mut self, layout: &Layout, slot: CourseSlot, iso: &Path, root: &Path, enforce_budget: bool, road: &[[f32; 3]], floor: f32) -> Result<Option<crate::sky::SkyReport>, ProjectError> {
        let (own, atmosphere) = (self.target_slot.get(), &layout.atmosphere);
        let sky = if picks_a_sky(atmosphere, own) { Some(self.append_sky_that_fits(iso, root, &atmosphere.layers(own), road, crate::road_unlit(slot), enforce_budget)?) } else { None };
        // (A picked sky alone leaves the course its fog.)
        let fog = VenueAtmosphere { sky: None, custom_skybox: None, ..atmosphere.clone() };
        if !fog.is_default() {
            apply_fog(self, layout, own)?;
        }
        // The course has a fall-off floor of its own; a road bent lower than
        // the course's lowest takes it down as far.
        let mut rules = layout.clone();
        rules.studio.rules.auto_min_y = false;
        apply_stage_studio_to_coli(&mut self.coli, &rules)?;
        let sunk = floor - lowest(road);
        if layout.studio.rules.min_y_override.is_none() && sunk > 0.01
            && let Some(min_y) = coli_layout::read_min_y(self.coli.bytes())?
        {
            let bytes = coli_layout::set_min_y(self.coli.bytes(), min_y - sunk)?;
            self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        }
        Ok(sky)
    }

    /// How low the course's own road goes.
    pub(crate) fn course_floor(&self) -> Result<f32, ProjectError> {
        Ok(lowest(&self.course_frames()?.1))
    }

    /// Build `layout`, whose road is this project's course, for `slot`.
    /// What the layout leaves alone stays byte for byte.
    pub(crate) fn build_course(&mut self, layout: &Layout, slot: CourseSlot, iso: &Path, visuals: &TrackVisuals, root: &Path) -> Result<BuildReport, ProjectError> {
        layout.check().map_err(refuse)?;
        let (Some(course), Some(lens)) = (&layout.course, layout.course_lens()) else {
            return Err(refuse("this track is not made from an in-game course"));
        };
        let own = self.target_slot.get();
        if own != course.stage {
            return Err(refuse(format!("this track is made from course {}, but its folder was made from course {own}. Make a new track from the course and copy layout.json into it", course.stage)));
        }
        let unbuilt = layout.needs_normal_points();
        if !unbuilt.is_empty() {
            return Err(refuse(format!("an in-game course's own road cannot carry {}. Convert the road to normal points first", unbuilt.join(", "))));
        }
        let coli_before = self.coli.bytes().len();
        let floor = self.course_floor()?;
        let bent = self.apply_lens(&lens, gx_track::edit::EditOptions { allow_stale: visuals.allow_over_budget })?;
        self.change_objects(&course.objects)?;

        // Placed models, on top of the course's own.
        let custom = if visuals.custom.is_empty() { CustomAssets::from_layout(layout, root)? } else { visuals.custom.clone() };
        let placed: Vec<_> = custom.retail_scenery.into_iter().filter(|item| !item.hidden).collect();
        for item in &placed {
            self.add_library_model(iso, item.stage, &item.model)?;
        }
        let scenery = if placed.is_empty() {
            None
        } else {
            self.set_scenery(&placed)?;
            Some(self.append_scenery_with_budget(slot, !visuals.allow_over_budget)?)
        };

        // The venue: its archive is loaded by the slot, not by the course.
        if picks_a_sky(&layout.atmosphere, own) {
            self.hide_own_sky()?;
        }
        self.fit_the_slot(slot, iso)?;
        let road = self.course_frames()?.1;
        let sky = self.dress_course(layout, slot, iso, root, !visuals.allow_over_budget, &road, floor)?;
        if (scenery.is_some() || sky.is_some()) && !visuals.allow_over_budget {
            self.check_stage_budget()?;
        }
        self.bring_ai_line(iso)?;

        let graph = coli_layout::read_track_graph(self.coli.bytes())?;
        Ok(BuildReport {
            minimap_slot: slot.get(),
            minimap_extent: [0.0; 4],
            minimap_camera: None,
            dash: 0,
            recover: 0,
            surface_polygons: 0,
            moving: 0,
            gma: None,
            coli_before,
            coli_after: self.coli.bytes().len(),
            nodes: graph.nodes.len(),
            segments: graph.roots.len(),
            lap: bent.track.edit.track_length_after,
            custom: None,
            scenery,
            sky,
            sky_left_out: None,
        })
    }

    /// The course's stage files as `layout` has them, for drawing: its own
    /// models and objects, bent, moved and hidden. A picked sky is not in
    /// them, only the course's own left out for it. The second value is the
    /// layout file before objects were moved or hidden.
    pub fn course_art(&self, layout: &Layout, iso: &Path) -> Result<(scenery::StageFiles, Vec<u8>), ProjectError> {
        let Some(course) = &layout.course else {
            return Err(refuse("this track is not made from an in-game course"));
        };
        let mut project = self.clone();
        match layout.course_lens() {
            Some(lens) => {
                project.apply_lens(&lens, gx_track::edit::EditOptions { allow_stale: true })?;
            }
            None => {
                let mut plan = None;
                if let Some(was) = course.converted.as_deref() {
                    project.apply_lens(&was.lens(), gx_track::edit::EditOptions { allow_stale: true })?;
                    let graph = coli_layout::read_track_graph(project.coli.bytes())?;
                    plan = gx_track::keep::plan(layout, &graph).map_err(refuse)?.map(|plan| (plan, graph));
                }
                match plan {
                    // What is still the course's own road.
                    Some((plan, graph)) => {
                        let map = LapMap::new(&graph).map_err(refuse)?;
                        let space = RoadSpace::new(&map);
                        let mut bytes = project.coli.bytes().to_vec();
                        for object in coli_layout::dynamic_objects(&bytes)?.into_iter().filter(|o| o.models.iter().any(|m| m.starts_with("DASH"))) {
                            if !space.locate(object.translation.map(f64::from)).is_some_and(|at| plan.keeps(at.s)) {
                                bytes[object.offset..object.offset + 4].copy_from_slice(&(object.flags | OBJECT_HIDDEN).to_be_bytes());
                            }
                        }
                        project.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
                        project.cut_road_models(&plan, &space)?;
                    }
                    // The editor draws a road of normal points itself.
                    None => project.hide_own_road()?,
                }
            }
        }
        let before = project.coli.bytes().to_vec();
        project.change_objects(&course.objects)?;
        if picks_a_sky(&layout.atmosphere, course.stage) {
            project.hide_own_sky()?;
        }
        let own = project.target_slot.get();
        let asset = |name: String| -> Result<Vec<u8>, ProjectError> {
            let a = project.assets.iter().find(|a| a.name == name).ok_or(ProjectError::MissingProjectColiAsset(name))?;
            Ok(lz::decompress(&a.bytes)?)
        };
        let files = scenery::StageFiles::of_project(own, asset(format!("stage/st{own:02}.gma.lz"))?, asset(format!("stage/st{own:02}.tpl.lz"))?, project.coli.bytes().to_vec(), iso);
        Ok((files, before))
    }

    /// The lap length of the course as it is now, and its road's centre
    /// every 20 units.
    fn course_frames(&self) -> Result<(f64, Vec<[f32; 3]>), ProjectError> {
        let graph = coli_layout::read_track_graph(self.coli.bytes())?;
        let map = LapMap::new(&graph).map_err(refuse)?;
        let count = (map.length() / 20.0).ceil().clamp(16.0, 4000.0) as usize;
        Ok((map.length(), (0..count).filter_map(|k| map.frame(map.length() * k as f64 / count as f64)).map(|f| f.origin.map(|v| v as f32)).collect()))
    }

    /// What a course pack says about the track.
    pub(crate) fn course_track_info(&self) -> Result<crate::pack::TrackInfo, ProjectError> {
        let graph = coli_layout::read_track_graph(self.coli.bytes())?;
        let map = LapMap::new(&graph).map_err(refuse)?;
        let (lap, points) = self.course_frames()?;
        let height = points.iter().fold([f32::MAX, f32::MIN], |h, p| [h[0].min(p[1]), h[1].max(p[1])]);
        let outline = points.iter().step_by(3).map(|p| [p[0].round(), p[2].round()]).collect();
        Ok(crate::pack::TrackInfo { lap: lap as f32, width: map.frame(0.0).map_or(0.0, |f| f.width as f32), outline, height })
    }

    /// Move, turn, resize and hide the course's own objects.
    fn change_objects(&mut self, changes: &[ObjectChange]) -> Result<(), ProjectError> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut bytes = self.coli.bytes().to_vec();
        let objects = coli_layout::dynamic_objects(&bytes)?;
        for change in changes {
            let index = usize::from(change.index);
            let object = objects.get(index).filter(|o| o.models.first() == Some(&change.name)).ok_or_else(|| refuse(format!("the course has no object {index} called {}", change.name)))?;
            if change.hidden {
                bytes[object.offset..object.offset + 4].copy_from_slice(&(object.flags | OBJECT_HIDDEN).to_be_bytes());
            }
            if change.position.is_some() || change.scale.is_some() {
                let old = coli_layout::object_as_new(&bytes, index)?.scale;
                let (to, size) = (change.position.unwrap_or(object.translation), change.scale.unwrap_or(old));
                let grow = std::array::from_fn(|k| if old[k] == 0.0 { 1.0 } else { size[k] / old[k] });
                bytes = coli_layout::carry_object_anim(&bytes, index, std::array::from_fn(|k| to[k] - object.translation[k]), grow)?;
            }
            if let Some(scale) = change.scale {
                if !scale.iter().all(|v| v.is_finite() && *v > 0.0) {
                    return Err(refuse(format!("{}: its size must be above 0", change.name)));
                }
                for (k, value) in scale.iter().enumerate() {
                    let at = object.offset + 0x20 + 4 * k;
                    bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
                }
            }
            if change.position.is_some() || change.rotation.is_some() || change.scale.is_some() {
                let rotation = match change.rotation {
                    Some(degrees) => gx_track::curve::rotation_zyx(degrees.map(f64::from)).map(|row| row.map(|v| v as f32)),
                    None => coli_layout::dynamic_object_rotation(&bytes, index)?,
                };
                bytes = coli_layout::set_dynamic_object_transform(&bytes, index, rotation, change.position.unwrap_or(object.translation))?;
            }
        }
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(())
    }

    fn hide_own_road(&mut self) -> Result<(), ProjectError> {
        let own = self.target_slot.get();
        self.hide_objects(|model| is_road_model(model, own) || (model.starts_with("DASH") && ["BOARD", "BOAD", "BASE"].iter().any(|part| model.contains(part))))
    }

    /// Hide the course's own sky, whichever file its models are in.
    fn hide_own_sky(&mut self) -> Result<(), ProjectError> {
        let sky: HashSet<String> = venue_for_slot(self.target_slot.get()).sky_layers().into_iter().map(|layer| layer.model).collect();
        self.hide_objects(|model| sky.contains(model))
    }

    /// Hide every object with a model that `which` picks.
    fn hide_objects(&mut self, which: impl Fn(&str) -> bool) -> Result<(), ProjectError> {
        let mut bytes = self.coli.bytes().to_vec();
        for object in coli_layout::dynamic_objects(&bytes)? {
            if object.models.iter().any(|model| which(model)) {
                bytes[object.offset..object.offset + 4].copy_from_slice(&(object.flags | OBJECT_HIDDEN).to_be_bytes());
            }
        }
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(())
    }

    /// Put the models that the course's objects take from its venue's archive
    /// into the stage's own, for a slot that loads another venue's: how many.
    fn bring_venue(&mut self, iso: &Path) -> Result<usize, ProjectError> {
        let own = self.target_slot.get();
        let Some(stem) = bg_archive_for_slot(own) else { return Ok(0) };
        let archive = scenery::StageFiles::read_bg_archive(iso, stem)?;
        let (gma_name, tpl_name) = (format!("stage/st{own:02}.gma.lz"), format!("stage/st{own:02}.tpl.lz"));
        let asset = |name: &str| -> Result<Vec<u8>, ProjectError> {
            let a = self.assets.iter().find(|a| a.name == name).ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))?;
            Ok(lz::decompress(&a.bytes)?)
        };
        let (stage_gma, mut tpl) = (asset(&gma_name)?, asset(&tpl_name)?);
        let there: HashSet<String> = gma::named_models(&stage_gma)?.into_iter().map(|m| m.0).collect();
        let shown: HashSet<String> = coli_layout::dynamic_objects(self.coli.bytes())?.into_iter().filter(|o| o.flags & OBJECT_HIDDEN == 0).flat_map(|o| o.models).collect();
        let mut models = Vec::new();
        for (name, start, end) in gma::named_models(&archive.gma)? {
            if there.contains(&name) || !shown.iter().any(|wanted| scenery::coli_model_name_matches(&name, wanted)) {
                continue;
            }
            let model = &archive.gma[start..end];
            let own = gcmf::config_textures(model)?;
            let wanted: Vec<usize> = own.iter().map(|&t| usize::from(t)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            let (next, map) = stage_tpl::import_textures(&tpl, &archive.tpl, &wanted)?;
            tpl = next;
            let to = |t: u16| wanted.iter().position(|&w| w == usize::from(t)).and_then(|k| map.get(k)).map_or(t, |&i| i as u16);
            models.push((name, gcmf::retexture_configs(model, &own.iter().map(|&t| to(t)).collect::<Vec<_>>())?));
        }
        if models.is_empty() {
            return Ok(0);
        }
        let named: Vec<(&str, &[u8])> = models.iter().map(|(name, model)| (name.as_str(), model.as_slice())).collect();
        let stage_gma = gma::append_models(&stage_gma, &named)?;
        self.set_asset(&gma_name, &stage_gma);
        self.set_asset(&tpl_name, &tpl);
        Ok(models.len())
    }

    /// Draw the stage's models at their own brightness: a slot of a dark
    /// venue has lights that leave a course made for daylight black.
    fn light_for_night(&mut self) -> Result<(), ProjectError> {
        let name = format!("stage/st{:02}.gma.lz", self.target_slot.get());
        let Some(asset) = self.assets.iter().find(|a| a.name == name) else { return Ok(()) };
        let mut stage = lz::decompress(&asset.bytes)?;
        for (_, start, end) in gma::named_models(&stage)? {
            // (A model of a kind this cannot read keeps its lighting.)
            if let Ok(model) = gcmf::with_unlit_submeshes(&stage[start..end])
                && model.len() == end - start
            {
                stage[start..end].copy_from_slice(&model);
            }
        }
        self.set_asset(&name, &stage);
        Ok(())
    }

    /// The line the course's own racers follow (kept by lap fraction, so it
    /// goes with a bent road), which another slot would not have.
    fn bring_ai_line(&mut self, iso: &Path) -> Result<(), ProjectError> {
        let name = format!("enemy_line/line{:02}.bin", self.target_slot.get());
        let disc = gx_formats::disc::Disc::open(iso)?;
        if disc.find_raw(name.as_bytes()).is_some() && !self.assets.iter().any(|a| a.name == name) {
            self.assets.push(OpaqueAsset { bytes: disc.read_raw(name.as_bytes())?, name });
        }
        Ok(())
    }
}
