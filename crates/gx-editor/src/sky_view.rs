//! The track's sky in the 3D view: the models the build puts in the race,
//! at the places it puts them (`gx_project::sky`), read from the disc and the
//! track's folder on a thread of its own.

use crate::gl_view::AtmosphereGl;
use crate::jobs;
use crate::game_view::{GameView, How, Prepared};
use eframe::egui;
use gx_project::road_art::{GameMesh, game_meshes, moved};
use gx_project::scenery::{TexturedSubmesh, textured_mesh};
use gx_project::sky::{SkyModel, SkyReader, layer_objects, lowered, sky_scale, vertex_key};
use gx_formats::coli_layout::NewObject;
use gx_formats::gcmf::DrawnVertex;
use gx_track::atmosphere::{VENUES, Venue};
use gx_track::sky::{Made, SkyLayer};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

/// What a layer's model is made from, and when its file was last changed.
type Name = String;

/// Floats per vertex of a [`Batch`]: position, texture coordinate, shade.
const STRIDE: usize = 6;

/// How a batch goes over what is behind it.
#[derive(Clone, Copy, PartialEq)]
enum BlendMode {
    Opaque,
    AlphaBlend,
    Additive,
}

/// One texture and its triangles, for a venue's small picture.
struct Batch {
    rgba: Arc<Vec<u8>>,
    width: u32,
    height: u32,
    vertices: Vec<f32>,
    blend: BlendMode,
}

/// One layer's model, ready to be drawn.
pub struct Ready {
    sky: SkyModel,
    /// In the model's own coordinates, to the bit: `lowered` goes by them.
    meshes: Vec<GameMesh>,
}

type Read = Vec<(Name, Result<Arc<Ready>, String>)>;

#[derive(Default)]
pub struct SkyView {
    /// What each venue's sky looks like, for the picker.
    pictures: HashMap<Venue, egui::TextureHandle>,
    painting: Option<Receiver<(Venue, egui::ColorImage)>>,
    view: GameView,
    models: HashMap<Name, Result<Arc<Ready>, String>>,
    /// What each layer was last drawn with, for while it is read again.
    last: Vec<(SkyLayer, Name, Arc<Ready>)>,
    job: Option<Receiver<Read>>,
    /// The disc and the track's folder `models` were read from.
    from: (PathBuf, PathBuf),
    /// Where the camera was before it went to look at the sky.
    pub came_from: Option<crate::camera::Camera>,
}

fn name(layer: &SkyLayer, root: &Path) -> Name {
    let changed = layer.made.as_ref().and_then(Made::file).and_then(|file| std::fs::metadata(gx_project::find_own(root, file).ok()?).ok()).map(|m| (m.len(), m.modified().ok()));
    format!("{} {changed:?}", serde_json::to_string(&layer.source()).unwrap_or_default())
}

/// Whether `a` and `b` are one layer with other colours.
fn is_much_the_same(a: &SkyLayer, b: &SkyLayer) -> bool {
    let same = match (&a.made, &b.made) {
        (Some(Made::Gradient { .. }), Some(Made::Gradient { .. })) => true,
        (a, b) => a == b,
    };
    same && (a.course, &a.model) == (b.course, &b.model)
}

/// `mesh`'s first texture coloured by those over it.
fn whole_colour(mesh: &mut TexturedSubmesh) {
    if mesh.look.by_alpha && mesh.over == [1.0; 4] {
        return;
    }
    let pixel = |p: &[u8; 4]| -> [u8; 4] {
        let mut p = std::array::from_fn(|k| (f32::from(p[k]) * mesh.over[k]) as u8);
        // Added whole: the game does not look at its alpha.
        if !mesh.look.by_alpha {
            p[3] = 255;
        }
        p
    };
    mesh.rgba = Arc::new(mesh.rgba.as_chunks::<4>().0.iter().flat_map(pixel).collect());
}

/// How `mesh` goes over what is behind it, and its brightness.
fn blend_of(mesh: &TexturedSubmesh) -> (BlendMode, f32) {
    let look = mesh.look;
    let blend = match (look.added, look.translucent) {
        (true, _) => BlendMode::Additive,
        (false, true) => BlendMode::AlphaBlend,
        (false, false) => BlendMode::Opaque,
    };
    (blend, if look.added && look.by_alpha { f32::from(look.alpha) / 255.0 } else { 1.0 })
}

fn read(iso: &Path, root: &Path, wanted: Vec<SkyLayer>) -> Read {
    let mut reader = SkyReader::new(iso, root);
    wanted
        .into_iter()
        .map(|layer| {
            let name = name(&layer, root);
            let mut ready = || -> Result<Ready, gx_project::ProjectError> {
                let sky = reader.read(&layer)?;
                Ok(Ready { meshes: game_meshes(&sky.model, &sky.tpl)?, sky })
            };
            (name, ready().map(Arc::new).map_err(|e| e.to_string()))
        })
        .collect()
}

/// The objects of the shown layers round a road through `points`, each with
/// how it moves a point of its layer's model; with `own` where their course
/// has them.
fn placed(shown: &[(&SkyLayer, &SkyModel)], points: &[[f32; 3]], own: bool, mut each: impl FnMut(usize, &NewObject, &dyn Fn([f32; 3]) -> [f32; 3])) {
    let scale = if own { 1.0 } else { sky_scale(shown, points) };
    for (k, (layer, sky)) in shown.iter().enumerate() {
        let objects = if own { sky.objects.clone() } else { layer_objects(layer, sky, points, scale) };
        let low = if own { Default::default() } else { lowered(layer, &sky.model, &objects, points) };
        for object in &objects {
            each(k, object, &|mut p| {
                p[1] -= if low.is_empty() { 0.0 } else { low.get(&vertex_key(p)).copied().unwrap_or(0.0) };
                object.point(p)
            });
        }
    }
}

/// The shown layers as the game draws them.
fn drawn(shown: &[(&SkyLayer, &Ready)], points: &[[f32; 3]], own: bool) -> Prepared {
    let mut out = Prepared::default();
    placed(&shown.iter().map(|(l, r)| (*l, &r.sky)).collect::<Vec<_>>(), points, own, |k, object, at| {
        let speeds = Some(gx_formats::coli_layout::uv_speeds(object.flags, object.block_34.as_ref()));
        // (Its directions turn with the object alone, not with what is lowered.)
        let turned = moved(|p| object.point(p));
        for mesh in &shown[k].1.meshes {
            out.add(mesh, How { sky: true, speeds, ..How::default() }, std::iter::once(|v: DrawnVertex| DrawnVertex { position: at(v.position), ..turned(v) }));
        }
    });
    out.sorted()
}

/// The shown layers for a small picture: one texture each.
fn batches(shown: &[(&SkyLayer, &SkyModel, &[TexturedSubmesh])], points: &[[f32; 3]]) -> Vec<Batch> {
    let mut out = Vec::new();
    placed(&shown.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), points, false, |k, _, at| {
        for mesh in shown[k].2.iter().filter(|m| !m.triangles.is_empty()) {
            let (blend, shade) = blend_of(mesh);
            let mut vertices = Vec::with_capacity(mesh.triangles.len() * 3 * STRIDE);
            let mut push = |(p, uv): &([f32; 3], [f32; 2])| {
                let [x, y, z] = at(*p);
                vertices.extend_from_slice(&[x, y, z, uv[0], uv[1], shade]);
            };
            for tri in &mesh.triangles {
                tri.iter().for_each(&mut push);
                if mesh.look.two_sided {
                    tri.iter().rev().for_each(&mut push);
                }
            }
            out.push(Batch { rgba: mesh.rgba.clone(), width: mesh.width, height: mesh.height, vertices, blend });
        }
    });
    out
}

/// Pixels of a venue's picture.
const PICTURE: [usize; 2] = [128, 64];

/// `batches` as seen from `eye` towards −z, a little upwards, with nothing
/// behind them but the game's black.
fn picture(batches: &[Batch], eye: [f32; 3]) -> egui::ColorImage {
    use crate::camera::{cross, dot, sub};
    const FINE: usize = 2;
    let size = PICTURE.map(|n| n * FINE);
    let mut light = vec![[0.0f32; 3]; size[0] * size[1]];
    let mut depth = vec![f32::MAX; light.len()];
    for solid in [true, false] {
        for batch in batches.iter().filter(|b| (b.blend == BlendMode::Opaque) == solid) {
            for corners in batch.vertices.as_chunks::<{ 3 * STRIDE }>().0 {
                let at = |k: usize| &corners[k * STRIDE..][..STRIDE];
                let [a, b, c] = [0, 1, 2].map(|k| sub([at(k)[0], at(k)[1], at(k)[2]], eye));
                let volume = dot(a, cross(b, c));
                // Behind the eye, or seen from its back.
                if volume >= 0.0 || (a[2] >= 0.0 && b[2] >= 0.0 && c[2] >= 0.0) {
                    continue;
                }
                let sides = [cross(b, c), cross(c, a), cross(a, b)];
                for y in 0..size[1] {
                    for x in 0..size[0] {
                        let ray = [(x as f32 + 0.5) / size[0] as f32 * 2.4 - 1.2, 0.85 - (y as f32 + 0.5) / size[1] as f32 * 1.2, -1.0];
                        let w = sides.map(|side| dot(ray, side));
                        let (sum, k) = (w[0] + w[1] + w[2], y * size[0] + x);
                        if w.iter().any(|&w| w > 0.0) || sum >= 0.0 || volume / sum >= depth[k] {
                            continue;
                        }
                        let uv = [3, 4].map(|n| (0..3).map(|k| at(k)[n] * w[k]).sum::<f32>() / sum);
                        let texel = |v: f32, n: u32| ((v.rem_euclid(1.0) * n as f32) as usize).min(n as usize - 1);
                        let p = 4 * (texel(uv[1], batch.height) * batch.width as usize + texel(uv[0], batch.width));
                        let [r, g, b, alpha] = std::array::from_fn(|n| f32::from(batch.rgba[p + n]) / 255.0);
                        if alpha < 0.04 {
                            continue;
                        }
                        let behind = if batch.blend == BlendMode::Additive { 1.0 } else { 1.0 - alpha };
                        for (old, new) in light[k].iter_mut().zip([r, g, b]) {
                            *old = (*old * behind + new * corners[5] * alpha).min(1.0);
                        }
                        if solid {
                            depth[k] = volume / sum;
                        }
                    }
                }
            }
        }
    }
    let pixels = (0..PICTURE[0] * PICTURE[1]).map(|k| {
        let (x, y) = (k % PICTURE[0] * FINE, k / PICTURE[0] * FINE);
        let sum = |n: usize| (0..FINE * FINE).map(|s| light[(y + s / FINE) * size[0] + x + s % FINE][n]).sum::<f32>();
        let [r, g, b] = [0, 1, 2].map(|n| (sum(n) * 255.0 / (FINE * FINE) as f32) as u8);
        egui::Color32::from_rgb(r, g, b)
    });
    egui::ColorImage::new(PICTURE, pixels.collect())
}

/// The picture of `venue`'s sky, over a track a little above its ground.
fn venue_picture(iso: &Path, venue: Venue) -> Option<egui::ColorImage> {
    let mut layers = venue.sky_layers();
    // (Aeropolis has a tower straight ahead.)
    let turn = if venue == Venue::Aeropolis { 90.0 } else { 0.0 };
    layers.iter_mut().for_each(|l| l.yaw = turn);
    let mut reader = SkyReader::new(iso, Path::new(""));
    let mut read = |layer: &SkyLayer| {
        let sky = reader.read(layer).ok()?;
        let mut meshes = textured_mesh(&sky.model, &sky.tpl).ok()?;
        meshes.iter_mut().for_each(whole_colour);
        Some((sky, meshes))
    };
    let ready = layers.iter().map(&mut read).collect::<Option<Vec<_>>>()?;
    let shown: Vec<_> = layers.iter().zip(&ready).map(|(layer, (sky, meshes))| (layer, sky, meshes.as_slice())).collect();
    let road = [[-800.0, 0.0, -800.0], [800.0, 0.0, 800.0], [0.0, 0.0, 0.0]];
    Some(picture(&batches(&shown, &road), [0.0, 60.0, 0.0]))
}

impl SkyView {
    /// The pictures of the venues' skies there are so far; the first call
    /// has them made, one after another.
    pub fn pictures(&mut self, ctx: &egui::Context, iso: &Path) -> &HashMap<Venue, egui::TextureHandle> {
        if self.painting.is_none() && self.pictures.is_empty() && iso.is_file() {
            let (tx, rx) = std::sync::mpsc::channel();
            let (iso, ctx) = (iso.to_owned(), ctx.clone());
            std::thread::spawn(move || {
                for venue in VENUES {
                    let made = std::panic::catch_unwind(|| venue_picture(&iso, venue)).ok().flatten();
                    if made.is_some_and(|picture| tx.send((venue, picture)).is_err()) {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
            self.painting = Some(rx);
        }
        while let Some((venue, picture)) = self.painting.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.pictures.insert(venue, ctx.load_texture(format!("sky-{venue:?}"), picture, egui::TextureOptions::LINEAR));
        }
        &self.pictures
    }

    /// Whether `layer` can be turned: one that moves by itself says how it
    /// turns.
    pub fn turns(&self, layer: &SkyLayer) -> bool {
        !matches!(self.models.get(&name(layer, &self.from.1)), Some(Ok(ready)) if ready.sky.objects.iter().any(|o| o.raw_anim.is_some()))
    }

    /// Read what `layers` still need from `iso` and the track's folder
    /// `root`, and take in what has come.
    pub fn update(&mut self, ctx: &egui::Context, iso: &Path, root: &Path, layers: &[SkyLayer]) {
        if (self.from.0.as_path(), self.from.1.as_path()) != (iso, root) {
            *self = Self { view: self.view.clone(), pictures: std::mem::take(&mut self.pictures), painting: self.painting.take(), came_from: self.came_from, from: (iso.to_owned(), root.to_owned()), ..Self::default() };
        }
        if let Some(ended) = jobs::poll(&mut self.job) {
            self.models.extend(ended.answer().unwrap_or_default());
        }
        let names: Vec<Name> = layers.iter().map(|l| name(l, root)).collect();
        // (A colour that is dragged leaves many behind.)
        if self.models.len() > 80 {
            self.models.retain(|name, _| names.contains(name));
        }
        let disc = iso.is_file();
        let wanted: Vec<SkyLayer> = layers.iter().zip(&names).filter(|(l, name)| !l.hidden && (l.made.is_some() || disc) && !self.models.contains_key(*name)).map(|(l, _)| l.clone()).collect();
        if self.job.is_none() && !wanted.is_empty() {
            let (iso, root, ctx) = (iso.to_owned(), root.to_owned(), ctx.clone());
            let names: Vec<Name> = wanted.iter().map(|l| name(l, &root)).collect();
            self.job = Some(jobs::start(move || {
                // (A crash in one model must not have it read again each frame.)
                let read = std::panic::catch_unwind(|| read(&iso, &root, wanted)).unwrap_or_else(|_| names.into_iter().map(|n| (n, Err("it could not be read".into()))).collect());
                ctx.request_repaint();
                read
            }));
        }
    }

    /// Whether every layer that is to be seen has been read.
    pub fn shows(&self, layers: &[SkyLayer]) -> bool {
        layers.iter().filter(|l| !l.hidden).all(|l| matches!(self.models.get(&name(l, &self.from.1)), Some(Ok(_))))
    }

    /// Whether any of its textures moves.
    pub fn moves(&self) -> bool {
        !self.last.is_empty() && self.view.moves()
    }

    pub fn reading(&self) -> bool {
        self.job.is_some()
    }

    /// Why `layer` cannot be shown, when it cannot.
    pub fn problem(&self, layer: &SkyLayer) -> Option<&str> {
        self.models.get(&name(layer, &self.from.1))?.as_ref().err().map(String::as_str)
    }

    /// Draw the layers that are ready into the scene's depth.
    pub fn paint(&mut self, painter: &egui::Painter, rect: egui::Rect, camera: &crate::camera::Camera, layers: &[SkyLayer], points: &[[f32; 3]], own: bool, fog: Option<AtmosphereGl>, seconds: f64) {
        let last: Vec<(SkyLayer, Name, Arc<Ready>)> = layers
            .iter()
            .filter(|l| !l.hidden)
            .filter_map(|l| {
                let name = name(l, &self.from.1);
                match self.models.get(&name) {
                    Some(ready) => Some((l.clone(), name, ready.as_ref().ok()?.clone())),
                    None => self.last.iter().find(|(old, _, _)| is_much_the_same(old, l)).map(|(_, name, ready)| (l.clone(), name.clone(), ready.clone())),
                }
            })
            .collect();
        self.last = last;
        let shown: Vec<(&SkyLayer, &Ready)> = self.last.iter().map(|(l, _, ready)| (l, ready.as_ref())).collect();
        if shown.is_empty() || self.view.failed() || (points.is_empty() && !own) {
            return;
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        for (layer, name, _) in &self.last {
            (name, layer.offset.map(f32::to_bits), layer.yaw.to_bits(), layer.scale.to_bits()).hash(&mut hash);
        }
        (own, points.iter().map(|p| p.map(f32::to_bits)).collect::<Vec<_>>()).hash(&mut hash);
        let key = hash.finish();
        if !self.view.has(key) {
            self.view.set(key, drawn(&shown, points, own));
        }
        painter.add(self.view.callback(rect, camera, fog, seconds, 0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_track::atmosphere::VENUES;
    use gx_track::sky::LayerKind;

    #[test]
    fn a_sky_without_a_disc_reads_nothing_and_does_not_wait() {
        let mut view = SkyView::default();
        view.update(&egui::Context::default(), Path::new("/nowhere.iso"), Path::new(""), &[SkyLayer::new(LayerKind::Dome, 10, "FOR_SKY")]);
        assert!(!view.reading());
    }

    #[test]
    fn ones_own_layer_needs_no_disc_and_is_read_again_when_its_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, nowhere) = (egui::Context::default(), Path::new("/nowhere.iso"));
        let mut view = SkyView::default();
        let settle = |view: &mut SkyView, layers: &[SkyLayer]| {
            for _ in 0..500 {
                view.update(&ctx, nowhere, dir.path(), layers);
                if !view.reading() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("it is never read");
        };
        let colours = [SkyLayer::own(LayerKind::Dome, Made::DUSK)];
        settle(&mut view, &colours);
        assert!(view.shows(&colours) && view.problem(&colours[0]).is_none());
        let picture = [SkyLayer::own(LayerKind::Dome, Made::Picture("sky.png".into()))];
        settle(&mut view, &picture);
        assert!(view.problem(&picture[0]).is_some_and(|why| why.contains("sky.png")) && !view.shows(&picture));
        let mut png = Vec::new();
        png::Encoder::new(&mut png, 1, 1).write_header().unwrap().write_image_data(&[7]).unwrap();
        std::fs::write(dir.path().join("sky.png"), png).unwrap();
        settle(&mut view, &picture);
        assert!(view.shows(&picture));
    }

    #[test]
    fn a_layers_file_outside_the_track_is_not_even_looked_at() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("track");
        std::fs::create_dir(&root).unwrap();
        let outside = dir.path().join("sky.png");
        std::fs::write(&outside, b"theirs").unwrap();
        std::fs::write(root.join("own.png"), b"own").unwrap();
        let seen = |file: &str| !name(&SkyLayer::own(LayerKind::Dome, Made::Picture(file.into())), &root).ends_with(" None");
        assert!(seen("own.png"));
        assert!(!seen(&outside.to_string_lossy()));
        assert!(!seen("../sky.png"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link.png")).unwrap();
            assert!(!seen("link.png"));
        }
    }

    #[test]
    fn every_venues_sky_has_something_to_draw_and_a_bad_layer_says_why() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else { return };
        let mut layers: Vec<SkyLayer> = VENUES.iter().flat_map(|v| v.sky_layers()).collect();
        layers.push(SkyLayer::new(LayerKind::Dome, 10, "NO_SUCH_SKY"));
        let read = read(&iso, Path::new(""), layers.clone());
        assert!(read.last().unwrap().1.as_ref().is_err_and(|e| e.contains("NO_SUCH_SKY")));
        let points = [[0.0, 700.0, 0.0], [3000.0, 200.0, -4000.0]];
        for (layer, (_, ready)) in layers.iter().zip(&read).take(layers.len() - 1) {
            let ready = ready.as_ref().unwrap_or_else(|e| panic!("{e}"));
            let (meshes, _, finite) = drawn(&[(layer, ready.as_ref())], &points, false).counts();
            if layer.kind == LayerKind::Dome && !["CAS_SKY_TOP", "SAN_GROUND_C26Z"].contains(&layer.model.as_str()) {
                // Seen from inside: most of its triangles face its middle.
                let mid = gx_project::scenery::pivot(&ready.sky.model).unwrap();
                let facing = ready.meshes.iter().flat_map(|m| &m.triangles).map(|t| {
                    use crate::camera::{cross, dot, sub};
                    let [a, b, c] = t.map(|v| v.position);
                    dot(cross(sub(b, a), sub(c, a)), sub(mid, a)) >= 0.0
                });
                let (inward, all) = facing.fold((0, 0), |(n, all), f| (n + usize::from(f), all + 1));
                assert!(inward * 3 > all * 2, "{}: {inward} of {all} face inwards", layer.model);
            }
            assert!(meshes > 0 && finite, "{}", layer.model);
        }
    }
}
