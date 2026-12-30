//! A course's sky, taken from the player's disc into another track.
//!
//! A layer ([`SkyLayer`]) names a model of a retail course. It is found in
//! that course's stage GMA or in the venue archive the game loads for the
//! course, and comes with every object that draws it there: flags, motion
//! and all. The objects are moved as one from the middle of their course to
//! the middle of the track, so ground that lay below the old road lies as
//! far below the new one. Everything goes into the track's own stage files,
//! so a sky is the same in every slot and on every kind of build.

use crate::scenery::{coli_model_name_matches, extract, sanitize_static_object_flags};
use crate::{ProjectError, ProjectFolder};
use gx_formats::coli::flags::{OBJECT_HIDDEN, OBJECT_VIEWS, OBJECT_MOVES};
use gx_formats::coli_layout::{self, NewObject};
use gx_formats::{gcmf, gma, lz, stage_tpl};
use gx_track::CourseSlot;
use gx_track::atmosphere::{VenueAtmosphere, bg_archive_for_slot, venue_for_slot};
use gx_track::layout::Adjust;
use gx_track::sky::{LayerKind, SkyLayer, fit_scale};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The course every track's files begin from (`TrackWorkspace::create`).
const TEMPLATE: u8 = 1;

/// Whether the sky of a track in `slot` is what its files hold already: the
/// slot loads the template's venue, and no other sky was asked for.
pub fn is_the_slots_own(atmosphere: &VenueAtmosphere, slot: u8) -> bool {
    loads_the_templates_venue(slot) && !atmosphere.has_own_layers() && atmosphere.venue.resolve_for_slot(slot) == venue_for_slot(TEMPLATE)
}

/// Whether `slot` loads the archive that the template's own scenery is in.
pub(crate) fn loads_the_templates_venue(slot: u8) -> bool {
    bg_archive_for_slot(slot) == bg_archive_for_slot(TEMPLATE)
}

/// The middle of a road: half way across x and z, at its lowest point.
pub type Middle = [f32; 3];

/// The middle of `points`, or the origin of none.
pub fn middle(points: &[[f32; 3]]) -> Middle {
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points.iter().filter(|p| p.iter().all(|v| v.is_finite())) {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if lo[0] > hi[0] { [0.0; 3] } else { [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0] }
}

/// A layer's model with its own textures (renumbered from 0) and every
/// object that draws it, where its course has them.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyModel {
    pub model: Vec<u8>,
    pub tpl: Vec<u8>,
    pub objects: Vec<NewObject>,
    /// Of the course it comes from.
    pub middle: Middle,
}

impl SkyModel {
    /// Bounding sphere of the model where its first object has it.
    pub fn sphere(&self) -> Option<([f32; 3], f32)> {
        let object = self.objects.first()?;
        let points = gcmf::vertex_positions(&self.model).ok()?;
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for p in &points {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        if points.is_empty() {
            return None;
        }
        // (Half the widest side: a dome's corners are not its size.)
        let radius = (0..3).map(|k| (hi[k] - lo[k]) / 2.0 * object.scale[k]).fold(0.0, f32::max);
        Some((std::array::from_fn(|k| object.translation[k] + (lo[k] + hi[k]) / 2.0 * object.scale[k]), radius))
    }
}

/// The decompressed files of one course that hold its sky.
struct Course {
    /// (GMA, TPL) of the stage, then of the venue's archive.
    archives: Vec<(Vec<u8>, Vec<u8>)>,
    coli: Vec<u8>,
    middle: Middle,
}

/// Reads sky models from a disc, each course's files once, and makes the
/// owner's own from the files in the track's folder.
pub struct SkyReader {
    iso: PathBuf,
    /// Opened for the first layer that needs it.
    disc: Option<gx_formats::disc::Disc>,
    courses: HashMap<u8, Course>,
    root: PathBuf,
    /// The longest side of the owner's own pictures.
    side: u16,
}

impl SkyReader {
    /// For the disc `iso` and the track in the folder `root`.
    pub fn new(iso: &Path, root: &Path) -> Self {
        Self { iso: iso.to_owned(), disc: None, courses: HashMap::new(), root: root.to_owned(), side: crate::own_sky::SIDES[0] }
    }

    fn course(&mut self, course: u8) -> Result<&Course, ProjectError> {
        if !self.courses.contains_key(&course) {
            if self.disc.is_none() {
                self.disc = Some(gx_formats::disc::Disc::open(&self.iso)?);
            }
            let disc = self.disc.as_ref().expect("just opened");
            let read = |path: String| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?) };
            let coli = read(format!("stage/COLI_COURSE{course:02}.lz"))?;
            let mut archives = vec![(read(format!("stage/st{course:02}.gma.lz"))?, read(format!("stage/st{course:02}.tpl.lz"))?)];
            if let Some(stem) = bg_archive_for_slot(course) {
                archives.push((read(format!("bg/{stem}.gma.lz"))?, read(format!("bg/{stem}.tpl.lz"))?));
            }
            let graph = coli_layout::read_track_graph(&coli)?;
            let map = gx_track::refit::LapMap::new(&graph).map_err(|e| ProjectError::Verification(format!("course {course}: {e}")))?;
            let road: Vec<[f32; 3]> = (0..256).filter_map(|i| map.frame(map.length() * f64::from(i) / 256.0)).map(|f| f.origin.map(|v| v as f32)).collect();
            self.courses.insert(course, Course { archives, coli, middle: middle(&road) });
        }
        Ok(&self.courses[&course])
    }

    /// The model `layer` names, recoloured as it says, or why it cannot be
    /// had.
    pub fn read(&mut self, layer: &SkyLayer) -> Result<SkyModel, ProjectError> {
        let adjust = Adjust::some(layer.adjust.as_ref());
        match &layer.made {
            Some(made) => crate::own_sky::model(made, layer.kind, adjust, &self.root, self.side),
            None => {
                let sky = self.retail(layer)?;
                Ok(match adjust {
                    Some(adjust) => crate::own_sky::recoloured(sky, adjust)?,
                    None => sky,
                })
            }
        }
    }

    fn retail(&mut self, layer: &SkyLayer) -> Result<SkyModel, ProjectError> {
        let (number, name) = (layer.course, &layer.model);
        let course = self.course(number)?;
        for (gma, tpl) in &course.archives {
            if !gma::named_models(gma)?.iter().any(|(n, _, _)| n == name) {
                continue;
            }
            let library = extract(gma, tpl, &course.coli, name)?;
            let mut objects = Vec::new();
            for object in coli_layout::dynamic_objects(&course.coli)? {
                if !object.models.first().is_some_and(|m| coli_model_name_matches(name, m)) {
                    continue;
                }
                let mut new = coli_layout::object_as_new(&course.coli, object.index)?;
                new.flags = sanitize_static_object_flags(new.flags) & !OBJECT_MOVES;
                // (Aeropolis's `FAR_BILD` stands in for its real towers with
                // three players and more. As a sky it is seen by one too.)
                if new.flags & 1 == 0 {
                    new.flags |= OBJECT_VIEWS;
                }
                // Seen from the whole lap: the areas are the old course's.
                new.field_04 = u32::MAX;
                if new.scale.iter().all(|&s| s.is_finite() && s > 0.0) {
                    objects.push(new);
                }
            }
            if objects.is_empty() {
                return Err(ProjectError::Verification(format!("no object of course {number} draws {name}")));
            }
            return Ok(SkyModel { model: library.model, tpl: library.tpl, objects, middle: course.middle });
        }
        Err(ProjectError::Verification(format!("course {number} has no sky model {name}")))
    }
}

/// How many times larger the whole sky must be for a road through `points`
/// to be inside its domes.
pub fn sky_scale(models: &[(&SkyLayer, &SkyModel)], points: &[[f32; 3]]) -> f32 {
    let to = middle(points);
    models
        .iter()
        .filter(|(layer, _)| layer.kind == LayerKind::Dome)
        .filter_map(|(_, sky)| {
            let (centre, radius) = sky.sphere()?;
            Some(fit_scale(radius, std::array::from_fn(|k| centre[k] - sky.middle[k] + to[k]), points))
        })
        .fold(1.0, f32::max)
}

/// How far below the road the ground lies at least.
const GROUND_BELOW: f32 = 60.0;

/// How much lower to put a layer whose `objects` would lie over the road at
/// one of `points`: the sand, the sea and the hills of a course leave room
/// for its own road only. The user's own height comes on top of it.
fn sink(layer: &SkyLayer, model: &[u8], objects: &[NewObject], points: &[[f32; 3]]) -> f32 {
    if !matches!(layer.kind, LayerKind::Dome | LayerKind::Ground) {
        return 0.0;
    }
    let (Ok(triangles), Ok(looks)) = (gcmf::textured_triangles(model), gcmf::submesh_looks(model)) else { return 0.0 };
    let mut down = 0.0f32;
    for object in objects {
        for (submesh, corners) in &triangles {
            let [a, b, c] = corners.map(|(p, _)| object.point(p));
            // Seen from above (a dome's top is seen from below).
            let area = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
            if area == 0.0 || (area < 0.0 && !looks[*submesh].two_sided) {
                continue;
            }
            let (lo, hi) = ([0, 2].map(|k| a[k].min(b[k]).min(c[k])), [0, 2].map(|k| a[k].max(b[k]).max(c[k])));
            for p in points.iter().filter(|p| p[0] >= lo[0] && p[0] <= hi[0] && p[2] >= lo[1] && p[2] <= hi[1]) {
                let v = ((p[2] - a[2]) * (c[0] - a[0]) - (p[0] - a[0]) * (c[2] - a[2])) / area;
                let w = ((b[2] - a[2]) * (p[0] - a[0]) - (b[0] - a[0]) * (p[2] - a[2])) / area;
                if v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
                    let height = a[1] + v * (b[1] - a[1]) + w * (c[1] - a[1]);
                    down = down.max(height - layer.offset[1] - (p[1] - GROUND_BELOW));
                }
            }
        }
    }
    down
}

/// How near the road, and how high over it, nothing of a skyline stands.
const ROAD_CLEAR: (f32, f32) = (90.0, 150.0);

/// How far `p` is from the triangle `t`, seen from above.
fn distance_from_above(p: [f32; 3], t: &[[f32; 3]; 3]) -> f32 {
    let cross = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (p[2] - a[2]) - (b[2] - a[2]) * (p[0] - a[0]);
    let sides = [cross(t[0], t[1]), cross(t[1], t[2]), cross(t[2], t[0])];
    if sides.iter().all(|&s| s > 0.0) || sides.iter().all(|&s| s < 0.0) {
        return 0.0;
    }
    (0..3)
        .map(|k| {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let along = [b[0] - a[0], b[2] - a[2]];
            let length = along[0] * along[0] + along[1] * along[1];
            let at = if length > 0.0 { (((p[0] - a[0]) * along[0] + (p[2] - a[2]) * along[1]) / length).clamp(0.0, 1.0) } else { 0.0 };
            (a[0] + along[0] * at - p[0]).hypot(a[2] + along[1] * at - p[2])
        })
        .fold(f32::MAX, f32::min)
}

/// How much lower some vertices of a model go, by their position in it.
pub type Lowered = HashMap<[u32; 3], f32>;

/// The key of a vertex in [`Lowered`].
pub fn vertex_key(p: [f32; 3]) -> [u32; 3] {
    p.map(f32::to_bits)
}

/// The parts of a skyline (towers, rocks) that would stand on the road
/// through `points`, and how far down they go to be under it. A part is what
/// hangs together.
pub fn lowered(layer: &SkyLayer, model: &[u8], objects: &[NewObject], points: &[[f32; 3]]) -> Lowered {
    let mut out = Lowered::new();
    // (Only a model whose vertices can be rewritten.)
    if layer.kind != LayerKind::Skyline || gcmf::map_vertices(model, |p, _| p).is_err() {
        return out;
    }
    let Ok(triangles) = gcmf::triangles(model) else { return out };
    // Which part each vertex belongs to.
    let mut index: HashMap<[u32; 3], usize> = HashMap::new();
    let mut part: Vec<usize> = Vec::new();
    fn root(part: &mut [usize], mut k: usize) -> usize {
        while part[k] != k {
            part[k] = part[part[k]];
            k = part[k];
        }
        k
    }
    let corners: Vec<[usize; 3]> = triangles
        .iter()
        .map(|(_, t)| {
            let ids = t.map(|p| {
                *index.entry(vertex_key(p)).or_insert_with(|| {
                    part.push(part.len());
                    part.len() - 1
                })
            });
            let to = root(&mut part, ids[0]);
            for &id in &ids[1..] {
                let from = root(&mut part, id);
                part[from] = to;
            }
            ids
        })
        .collect();
    let mut down = vec![0.0f32; part.len()];
    for object in objects {
        let placed: Vec<[[f32; 3]; 3]> = triangles.iter().map(|(_, t)| t.map(|p| object.point(p))).collect();
        let mut top = vec![f32::MIN; part.len()];
        for (t, ids) in placed.iter().zip(&corners) {
            let of = root(&mut part, ids[0]);
            top[of] = t.iter().map(|p| p[1]).fold(top[of], f32::max);
        }
        for (t, ids) in placed.iter().zip(&corners) {
            let (lo, hi): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| t[0][k].min(t[1][k]).min(t[2][k])), std::array::from_fn(|k| t[0][k].max(t[1][k]).max(t[2][k])));
            let (near, high) = ROAD_CLEAR;
            let beside = |p: &&[f32; 3]| [0, 2].iter().all(|&k| p[k] > lo[k] - near && p[k] < hi[k] + near) && lo[1] < p[1] + high && hi[1] > p[1] - GROUND_BELOW;
            for p in points.iter().filter(beside).filter(|p| distance_from_above(**p, t) < near) {
                let of = root(&mut part, ids[0]);
                down[of] = down[of].max((top[of] - (p[1] - GROUND_BELOW)) / object.scale[1]);
            }
        }
    }
    for (key, id) in index {
        let far = down[root(&mut part, id)];
        if far > 0.0 {
            out.insert(key, far);
        }
    }
    out
}

/// `object` of a sky whose course has its middle at `from`, for a track with
/// its middle at `to`: grown and turned about it with the layer's own change.
pub fn place(object: &NewObject, layer: &SkyLayer, from: Middle, to: Middle, sky_scale: f32) -> NewObject {
    let scale = sky_scale * layer.scale;
    let mut new = object.clone();
    // (A moving object keeps its heading: its keys say how it turns.)
    let turn = if object.raw_anim.is_some() { 0.0 } else { layer.yaw };
    let (sin, cos) = turn.to_radians().sin_cos();
    let d: [f32; 3] = std::array::from_fn(|k| (object.translation[k] - from[k]) * scale);
    let turned = [cos * d[0] + sin * d[2], d[1], -sin * d[0] + cos * d[2]];
    new.translation = std::array::from_fn(|k| to[k] + turned[k] + layer.offset[k]);
    new.scale = object.scale.map(|s| s * scale);
    new.angles[1] = object.angles[1].wrapping_add(((turn / 360.0).rem_euclid(1.0) * 65536.0).round() as i32 as i16);
    if let Some(anim) = &mut new.raw_anim {
        for k in 0..3 {
            anim.map(k, scale, 0.0);
            anim.map(6 + k, scale, to[k] + layer.offset[k] - from[k] * scale);
        }
    }
    new
}

/// The objects of `layer` round a road through `points`, as they are built
/// and as the editor draws them.
pub fn layer_objects(layer: &SkyLayer, sky: &SkyModel, points: &[[f32; 3]], sky_scale: f32) -> Vec<NewObject> {
    let to = middle(points);
    let mut objects: Vec<NewObject> = sky.objects.iter().map(|o| place(o, layer, sky.middle, to, sky_scale)).collect();
    let down = sink(layer, &sky.model, &objects, points);
    if down > 0.0 {
        let lower = SkyLayer { offset: [layer.offset[0], layer.offset[1] - down, layer.offset[2]], ..layer.clone() };
        objects = sky.objects.iter().map(|o| place(o, &lower, sky.middle, to, sky_scale)).collect();
    }
    objects
}

/// What [`ProjectFolder::append_sky`] put into the track.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkyReport {
    pub layers: usize,
    pub objects: usize,
    pub scale: f32,
    /// The longest side the owner's own pictures were given, when there are any.
    pub pictures_at: Option<u16>,
}

impl ProjectFolder {
    /// [`Self::append_sky`]; with `enforce_budget` the owner's own pictures
    /// are made smaller until the stage is no larger than the game's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_sky_that_fits(&mut self, iso: &Path, root: &Path, layers: &[SkyLayer], points: &[[f32; 3]], night: bool, enforce_budget: bool) -> Result<SkyReport, ProjectError> {
        let own = layers.iter().any(|l| !l.hidden && l.made.as_ref().is_some_and(|m| m.file().is_some()));
        let sides = if own && enforce_budget { &crate::own_sky::SIDES[..] } else { &crate::own_sky::SIDES[..1] };
        let mut too_large = None;
        for &side in sides {
            let mut project = self.clone();
            let mut reader = SkyReader { side, ..SkyReader::new(iso, root) };
            let sky = project.append_sky(&mut reader, layers, points, night)?;
            match if enforce_budget { project.check_stage_budget().map(|_| ()) } else { Ok(()) } {
                Ok(()) => {
                    *self = project;
                    return Ok(SkyReport { pictures_at: own.then_some(side), ..sky });
                }
                Err(error) => too_large = Some(error),
            }
        }
        Err(too_large.expect("at least one size was tried"))
    }

    /// Build `layers` into the stage files, round a road through `points`.
    /// With `night` (the slot is lit as a dark venue) what comes from a
    /// course in daylight is drawn unlit: its ground would be black.
    fn append_sky(&mut self, reader: &mut SkyReader, layers: &[SkyLayer], points: &[[f32; 3]], night: bool) -> Result<SkyReport, ProjectError> {
        let shown: Vec<&SkyLayer> = layers.iter().filter(|l| !l.hidden).collect();
        if shown.is_empty() {
            return Ok(SkyReport { scale: 1.0, ..Default::default() });
        }
        if let Some(bad) = shown.iter().find(|l| !l.is_sound()) {
            return Err(ProjectError::Verification(format!("sky layer {}: its place, turn and size must be finite, and the size above 0", bad.name())));
        }
        let models = shown.iter().map(|l| reader.read(l)).collect::<Result<Vec<_>, _>>()?;
        let scale = sky_scale(&shown.iter().copied().zip(&models).collect::<Vec<_>>(), points);
        let slot = self.target_slot.get();
        let (gma_name, tpl_name) = (format!("stage/st{slot:02}.gma.lz"), format!("stage/st{slot:02}.tpl.lz"));
        let asset = |name: &str| -> Result<Vec<u8>, ProjectError> {
            let a = self.assets.iter().find(|a| a.name == name).ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))?;
            Ok(lz::decompress(&a.bytes)?)
        };
        let (stage_gma, mut tpl) = (asset(&gma_name)?, asset(&tpl_name)?);
        let mut taken: Vec<String> = gma::named_models(&stage_gma)?.into_iter().map(|m| m.0).collect();
        let mut added: Vec<(SkyLayer, Option<usize>, String, Vec<u8>)> = Vec::new();
        let mut objects = Vec::new();
        for (nth, (layer, sky)) in shown.iter().zip(&models).enumerate() {
            let source = layer.source();
            let placed = layer_objects(layer, sky, points, scale);
            let low = lowered(layer, &sky.model, &placed, points);
            // (A model with parts lowered is this layer's alone.)
            let own_model = (!low.is_empty()).then_some(nth);
            let name = match added.iter().find(|a| (&a.0, a.1) == (&source, own_model)) {
                Some(there) => there.2.clone(),
                None => {
                    let count = stage_tpl::File::parse(&sky.tpl)?.descriptors().len();
                    let (next, map) = stage_tpl::import_textures(&tpl, &sky.tpl, &(0..count).collect::<Vec<_>>())?;
                    tpl = next;
                    let own: Vec<u16> = gcmf::config_textures(&sky.model)?.iter().map(|&t| map.get(usize::from(t)).map_or(t, |&i| i as u16)).collect();
                    // A name no archive has: the game looks in the venue's
                    // too, and has code for some names.
                    let name = (0..).map(|n| format!("GXF_SKY{n:02}")).find(|n| !taken.contains(n)).expect("a free name");
                    taken.push(name.clone());
                    let mut model = gcmf::retexture_configs(&sky.model, &own)?;
                    if !low.is_empty() {
                        let lower = |p: [f32; 3]| [p[0], p[1] - low.get(&vertex_key(p)).copied().unwrap_or(0.0), p[2]];
                        model = gcmf::map_vertices(&model, |p, _| lower(p))?.unwrap_or(model);
                    }
                    let day = layer.made.is_none() && CourseSlot::new(layer.course.into()).is_ok_and(|course| !crate::road_unlit(course));
                    added.push((source, own_model, name.clone(), if night && day { gcmf::with_unlit_submeshes(&model)? } else { model }));
                    name
                }
            };
            objects.extend(placed.into_iter().map(|o| NewObject { model: name.clone(), ..o }));
        }
        let models: Vec<(&str, &[u8])> = added.iter().map(|(_, _, name, model)| (name.as_str(), model.as_slice())).collect();
        let stage_gma = gma::append_models(&stage_gma, &models)?;
        let coli = coli_layout::append_objects(self.coli.bytes(), &objects)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&coli)?;
        self.set_asset(&gma_name, &stage_gma);
        self.set_asset(&tpl_name, &tpl);
        Ok(SkyReport { layers: shown.len(), objects: objects.len(), scale, pictures_at: None })
    }

    /// Hide the objects of the course this project began from that draw
    /// models of its venue's archive (the city round Mute City's courses), so
    /// they do not stand in another sky: how many. Boost boards stay.
    pub fn hide_own_venue(&mut self, iso: &Path) -> Result<usize, ProjectError> {
        let Some(stem) = bg_archive_for_slot(TEMPLATE) else { return Ok(0) };
        let disc = gx_formats::disc::Disc::open(iso)?;
        let archive = lz::decompress(&disc.read_raw(format!("bg/{stem}.gma.lz").as_bytes())?)?;
        let names: std::collections::HashSet<String> = gma::named_models(&archive)?.into_iter().map(|m| m.0).filter(|n| !n.starts_with("DASH")).collect();
        let mut bytes = self.coli.bytes().to_vec();
        let mut hidden = 0;
        for object in coli_layout::dynamic_objects(&bytes)? {
            if object.models.iter().any(|m| names.contains(m)) {
                bytes[object.offset..object.offset + 4].copy_from_slice(&(object.flags | OBJECT_HIDDEN).to_be_bytes());
                hidden += 1;
            }
        }
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(at: [f32; 3]) -> NewObject {
        NewObject { flags: 3, field_04: u32::MAX, model: "A".into(), translation: at, angles: [0; 3], scale: [1.0; 3], block_34: None, anim: None, raw_anim: None }
    }

    #[test]
    fn a_sky_keeps_its_place_round_the_road() {
        let layer = SkyLayer::new(LayerKind::Ground, 1, "A");
        let (from, to) = ([100.0, 50.0, 0.0], [0.0, 700.0, -500.0]);
        // Ground 1000 below the old road is 1000 below the new one.
        assert_eq!(place(&object([100.0, -950.0, 0.0]), &layer, from, to, 1.0).translation, [0.0, -300.0, -500.0]);
        // On its own course nothing changes.
        let same = object([12.0, 3.0, 4.0]);
        assert_eq!(place(&same, &layer, from, from, 1.0), same);
        // Turned a quarter and doubled: x goes to −z.
        let turned = SkyLayer { yaw: 90.0, scale: 2.0, ..layer };
        let new = place(&object([110.0, 50.0, 0.0]), &turned, from, to, 1.0);
        assert!((new.translation[2] + 520.0).abs() < 1e-3 && new.translation[0].abs() < 1e-3, "{:?}", new.translation);
        assert_eq!((new.angles[1], new.scale), (16384, [2.0; 3]));
    }

    #[test]
    fn the_middle_of_a_road_is_across_it_at_its_lowest() {
        assert_eq!(middle(&[[0.0, 5.0, 0.0], [10.0, 9.0, -20.0]]), [5.0, 5.0, -10.0]);
        assert_eq!(middle(&[]), [0.0; 3]);
        assert_eq!(middle(&[[f32::NAN; 3]]), [0.0; 3]);
    }
}
