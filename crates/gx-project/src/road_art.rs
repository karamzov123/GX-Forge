//! The road as a build draws it, for a view: the retail road looks laid on
//! it, the boost boards, and the art of the recover lanes and of the surface
//! patches. Made with the build's own steps, without a project.

use crate::lanes::{COLUMNS, LANE_LIFT, raise_lanes};
use crate::scenery::{StageFiles, board_object, board_size, read_board};
use crate::{ProjectError, SURFACE_ART, TrackVisuals};
use gx_formats::coli_layout::{Block34, uv_speeds};
use gx_formats::gcmf::{DrawnMaterial, DrawnVertex, SUBMESH_UNLIT, drawn_submeshes};
use gx_formats::stage_tpl;
use gx_formats::texture::RgbaImage;
use gx_track::generate::{Effects, SurfaceSampler};
use gx_track::layout::RoadLook;
use gx_track::look::onto_road;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How high over the road a build draws a surface patch.
const PATCH_LIFT: f32 = 0.5;

/// Triangles with all that the game draws them by.
#[derive(Clone, Debug)]
pub struct GameMesh {
    pub material: DrawnMaterial,
    /// The texture of each of the material's layers.
    pub textures: Vec<Option<Arc<RgbaImage>>>,
    pub triangles: Vec<[DrawnVertex; 3]>,
    /// How fast its textures move ([`gx_formats::coli_layout::uv_speeds`]).
    pub speeds: [[f32; 2]; 4],
}

impl GameMesh {
    fn with(&self, triangles: Vec<[DrawnVertex; 3]>) -> Self {
        Self { material: self.material.clone(), textures: self.textures.clone(), triangles, speeds: self.speeds }
    }

    /// With its textures moving as those of an object with `flags` and `block` do.
    pub fn moving(mut self, flags: u32, block: Option<&Block34>) -> Self {
        self.speeds = uv_speeds(flags, block);
        self
    }

    fn unlit(mut self, unlit: bool) -> Self {
        if unlit {
            self.material.flags |= SUBMESH_UNLIT;
        }
        self
    }
}

/// The textures of one file, each read once however many models use it.
pub struct Textures {
    file: stage_tpl::File,
    read: HashMap<u16, Option<Arc<RgbaImage>>>,
}

impl Textures {
    pub fn new(tpl: &[u8]) -> Result<Self, ProjectError> {
        Ok(Self { file: stage_tpl::File::parse(tpl)?, read: HashMap::new() })
    }

    fn get(&mut self, k: u16) -> Option<Arc<RgbaImage>> {
        let file = &self.file;
        let read = || {
            let mut image = stage_tpl::decode_rgba(file, usize::from(k))?;
            // (Brightness only, I4 and I8: the game reads it as alpha too.)
            if file.descriptors().get(usize::from(k))?.format <= 1 {
                image.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = p[0]);
            }
            Some(Arc::new(image))
        };
        self.read.entry(k).or_insert_with(read).clone()
    }

    /// The submeshes of `model` with these textures.
    pub fn meshes(&mut self, model: &[u8]) -> Result<Vec<GameMesh>, ProjectError> {
        let meshes = drawn_submeshes(model)?.into_iter();
        Ok(meshes.map(|(material, triangles)| GameMesh { textures: material.layers.iter().map(|l| self.get(l.texture)).collect(), material, triangles, speeds: [[0.0; 2]; 4] }).collect())
    }
}

/// A vertex of a [`gx_formats::gcmf::MaterialPart`]: position, normal, then
/// one to three texture coordinates, a colour before them in the form of 11.
pub fn vertex_of(v: &[f32]) -> DrawnVertex {
    let at = |k: usize| v.get(k).copied().unwrap_or(0.0);
    let coloured = v.len() == 11;
    let uv = 6 + usize::from(coloured);
    DrawnVertex {
        position: [at(0), at(1), at(2)],
        normal: [at(3), at(4), at(5)],
        tangents: [[0.0; 3]; 2],
        color: if coloured { at(6).to_bits().to_be_bytes() } else { [255; 4] },
        uv: [0, 2, 4].map(|k| [at(uv + k), at(uv + k + 1)]),
    }
}

/// The submeshes of `model` with their textures.
pub fn game_meshes(model: &[u8], tpl: &[u8]) -> Result<Vec<GameMesh>, ProjectError> {
    Textures::new(tpl)?.meshes(model)
}

/// The models of a stage as the game draws them; those of one texture file
/// share its textures.
pub struct StageModels<'a> {
    files: &'a StageFiles,
    /// By where the texture file lies: the stage's own and its venue's.
    textures: HashMap<*const u8, Textures>,
}

impl<'a> StageModels<'a> {
    pub fn new(files: &'a StageFiles) -> Self {
        Self { files, textures: HashMap::new() }
    }

    /// Model `name` in its own coordinates.
    pub fn read(&mut self, name: &str) -> Result<Vec<GameMesh>, ProjectError> {
        let (model, tpl) = self.files.model(name)?;
        let textures = match self.textures.entry(tpl.as_ptr()) {
            std::collections::hash_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::hash_map::Entry::Vacant(new) => new.insert(Textures::new(tpl)?),
        };
        textures.meshes(model)
    }

    /// Model `name` about its [`crate::scenery::pivot`], as it is placed, its
    /// textures moving as a placed copy's do.
    pub fn placed(&mut self, name: &str) -> Result<Vec<GameMesh>, ProjectError> {
        let pivot = crate::scenery::pivot(self.files.model(name)?.0)?;
        let mut meshes = self.read(name)?;
        if let Some((flags, block)) = self.files.coli.as_deref().and_then(|coli| crate::scenery::object_fields(coli, name).ok()) {
            meshes = meshes.into_iter().map(|m| m.moving(flags, block.as_ref())).collect();
        }
        for v in meshes.iter_mut().flat_map(|m| &mut m.triangles).flatten() {
            v.position = std::array::from_fn(|k| v.position[k] - pivot[k]);
        }
        Ok(meshes)
    }
}

/// How `point` moves a vertex, its normal too.
pub fn moved(point: impl Fn([f32; 3]) -> [f32; 3]) -> impl Fn(DrawnVertex) -> DrawnVertex {
    let from = point([0.0; 3]);
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|axis| {
        let to = point(axis);
        [0, 1, 2].map(|k| to[k] - from[k])
    });
    let turned = move |d: [f32; 3]| std::array::from_fn(|k| (0..3).map(|a| axes[a][k] * d[a]).sum());
    move |v| DrawnVertex { position: point(v.position), normal: turned(v.normal), tangents: v.tangents.map(&turned), ..v }
}

/// Retail art read once and kept.
pub struct ArtLibrary {
    iso: PathBuf,
    /// By course and stretch; in road space (`gx_track::look`).
    looks: HashMap<(u8, u32, u32), Result<Arc<Vec<GameMesh>>, String>>,
    board: Option<Result<Arc<(Vec<GameMesh>, [f32; 2])>, String>>,
    lane: Option<Result<GameMesh, String>>,
    patches: HashMap<usize, Result<GameMesh, String>>,
}

/// A road and what lies on it.
pub struct Dressed<'a> {
    pub sampler: &'a SurfaceSampler,
    pub looks: &'a [RoadLook],
    pub effects: &'a Effects,
}

/// What [`ArtLibrary::dress`] made. A kind is `true` when its art could be read.
#[derive(Default)]
pub struct RoadArt {
    pub meshes: Vec<GameMesh>,
    pub looks: bool,
    pub boards: bool,
    pub lanes: bool,
    pub patches: bool,
    /// Why something is missing.
    pub problem: Option<String>,
}

impl ArtLibrary {
    pub fn new(iso: PathBuf) -> Self {
        Self { iso, looks: HashMap::new(), board: None, lane: None, patches: HashMap::new() }
    }

    fn look(&mut self, look: &RoadLook) -> Result<Arc<Vec<GameMesh>>, String> {
        let iso = &self.iso;
        let read = || -> Result<Arc<Vec<GameMesh>>, ProjectError> {
            let mut all = Vec::new();
            for (_, library) in crate::looks::read_look(iso, look)? {
                all.extend(game_meshes(&library.model, &library.tpl)?.into_iter().map(|m| m.moving(library.flags, library.block_34.as_ref())));
            }
            // What was cut off lies flat in the stretch's end.
            for mesh in &mut all {
                mesh.triangles.retain(|t| t[0].position != t[1].position && t[1].position != t[2].position && t[2].position != t[0].position);
            }
            Ok(Arc::new(all))
        };
        self.looks.entry((look.stage, look.source_from.to_bits(), look.source_to.to_bits())).or_insert_with(|| read().map_err(|e| e.to_string())).clone()
    }

    fn board(&mut self) -> Result<Arc<(Vec<GameMesh>, [f32; 2])>, String> {
        let iso = &self.iso;
        let read = || -> Result<_, ProjectError> {
            let library = read_board(iso, None)?;
            let meshes = game_meshes(&library.model, &library.tpl)?.into_iter().map(|m| m.moving(library.flags, library.block_34.as_ref()));
            Ok(Arc::new((meshes.collect(), board_size(&library.model)?)))
        };
        self.board.get_or_insert_with(|| read().map_err(|e| e.to_string())).clone()
    }

    /// The material of the recover lanes.
    fn lane(&mut self) -> Result<GameMesh, String> {
        let iso = &self.iso;
        self.lane
            .get_or_insert_with(|| {
                let own = TrackVisuals::course01_default();
                material(iso, 1, own.pit_template.as_deref().unwrap_or_default(), own.pit_submesh)
            })
            .clone()
    }

    fn patch(&mut self, layer: usize) -> Result<GameMesh, String> {
        let iso = &self.iso;
        self.patches
            .entry(layer)
            .or_insert_with(|| {
                let art = SURFACE_ART.iter().find(|art| art.layer == layer).ok_or("this surface has no art")?;
                material(iso, art.stage, art.model, art.submesh)
            })
            .clone()
    }

    /// Everything drawn on `roads` that is not the generated road itself,
    /// which is `plain`; `unlit` where the venue draws its roads so
    /// ([`crate::road_unlit`]). (What is hidden is to be left out of them.)
    pub fn dress(&mut self, roads: &[Dressed], plain: impl Iterator<Item = [[f32; 3]; 3]>, unlit: bool) -> RoadArt {
        let mut art = RoadArt { looks: true, boards: true, lanes: true, patches: true, ..Default::default() };
        let mut problem = None;
        for road in roads {
            for look in road.looks {
                match self.look(look) {
                    Ok(meshes) => art.meshes.extend(meshes.iter().filter_map(|mesh| Some(lay(mesh, road.sampler, look)?.unlit(unlit)))),
                    Err(error) => (art.looks, problem) = (false, Some(error)),
                }
            }
        }
        let on_looks = !art.meshes.is_empty();
        let mut lanes: Vec<_> = roads.iter().flat_map(|road| road.sampler.pit_strips(road.effects, LANE_LIFT, if on_looks { COLUMNS } else { 1 })).collect();
        if !lanes.is_empty() {
            match self.lane() {
                Ok(material) => {
                    raise_lanes(plain.chain(art.meshes.iter().flat_map(|m| &m.triangles).map(|t| t.map(|v| v.position))), &mut lanes);
                    art.meshes.push(material.with(of_strips(lanes.iter().map(|strip| strip.iter().map(|v| vertex_of(v)).collect()))));
                }
                Err(error) => (art.lanes, problem) = (false, Some(error)),
            }
        }
        for layer in SURFACE_ART.iter() {
            let strips: Vec<Vec<DrawnVertex>> =
                roads.iter().flat_map(|road| road.sampler.surface_layer_strips(road.effects, layer.layer, layer.uv, PATCH_LIFT)).map(|strip| strip.iter().map(|v| vertex_of(v)).collect()).collect();
            if strips.is_empty() {
                continue;
            }
            match self.patch(layer.layer) {
                Ok(material) => art.meshes.push(material.with(of_strips(strips.into_iter())).unlit(unlit)),
                Err(error) => (art.patches, problem) = (false, Some(error)),
            }
        }
        let boards: Vec<_> = roads.iter().flat_map(|road| road.effects.dash.iter().filter_map(|pad| Some((road.sampler.frame(pad.at, pad.lateral)?, [pad.width, pad.length])))).collect();
        if !boards.is_empty() {
            match self.board() {
                Ok(board) => {
                    let objects: Vec<_> = boards.iter().map(|(frame, plate)| board_object(frame, *plate, board.1)).collect();
                    art.meshes.extend(board.0.iter().map(|mesh| {
                        mesh.with(objects.iter().flat_map(|object| {
                            let at = moved(|p| object.point(p));
                            mesh.triangles.iter().map(move |t| t.map(&at))
                        }).collect())
                    }));
                }
                Err(error) => (art.boards, problem) = (false, Some(error)),
            }
        }
        art.problem = problem;
        art
    }
}

/// The material of submesh `submesh` of a stage's model.
fn material(iso: &Path, stage: u8, model: &str, submesh: usize) -> Result<GameMesh, String> {
    let read = || -> Result<Vec<GameMesh>, ProjectError> {
        let files = StageFiles::read(iso, stage)?;
        let (model, tpl) = files.model(model)?;
        game_meshes(model, tpl)
    };
    let meshes = read().map_err(|e| e.to_string())?;
    meshes.get(submesh).map(|m| m.with(Vec::new())).ok_or_else(|| format!("st{stage:02} {model} has no submesh {submesh}"))
}

/// `mesh`, in road space, on the road; `None` when it does not fit there.
fn lay(mesh: &GameMesh, sampler: &SurfaceSampler, look: &RoadLook) -> Option<GameMesh> {
    let laid = crate::looks::laid_as(look);
    // (A vertex is in several triangles.)
    let mut known: HashMap<[u32; 9], ([f32; 3], [[f32; 3]; 3])> = HashMap::with_capacity(mesh.triangles.len());
    let mut at = |v: DrawnVertex| -> Option<DrawnVertex> {
        let (p, n, t) = (v.position.map(f32::to_bits), v.normal.map(f32::to_bits), v.tangents[0].map(f32::to_bits));
        let key = [p[0], p[1], p[2], n[0], n[1], n[2], t[0], t[1], t[2]];
        let (position, [normal, across, down]) = match known.get(&key) {
            Some(there) => *there,
            None => {
                let mut directions = [v.normal, v.tangents[0], v.tangents[1]];
                let count = if v.tangents == [[0.0; 3]; 2] { 1 } else { 3 };
                let there = (onto_road(sampler, laid, v.position, &mut directions[..count])?, directions);
                known.insert(key, there);
                there
            }
        };
        Some(DrawnVertex { position, normal, tangents: [across, down], ..v })
    };
    let triangles = mesh.triangles.iter().map(|[a, b, c]| Some([at(*a)?, at(*b)?, at(*c)?])).collect::<Option<Vec<_>>>()?;
    Some(mesh.with(triangles))
}

/// The triangles of strips.
pub fn of_strips(strips: impl Iterator<Item = Vec<DrawnVertex>>) -> Vec<[DrawnVertex; 3]> {
    let mut triangles = Vec::new();
    for strip in strips {
        triangles.extend(strip.windows(3).enumerate().map(|(k, t)| if k % 2 == 0 { [t[0], t[1], t[2]] } else { [t[1], t[0], t[2]] }));
    }
    triangles
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_track::layout::Layout;

    #[test]
    fn a_normal_turns_with_its_model_and_does_not_move_with_it() {
        let v = DrawnVertex { position: [1.0, 0.0, 0.0], normal: [0.0, 0.0, 1.0], tangents: [[0.5, 0.0, 0.0], [0.0; 3]], color: [255; 4], uv: [[0.0; 2]; 3] };
        // A quarter turn about y, far away.
        let there = moved(|p| [p[2] + 5000.0, p[1], -p[0]])(v);
        assert_eq!((there.position, there.normal, there.tangents[0]), ([5000.0, 0.0, -1.0], [1.0, 0.0, 0.0], [0.0, 0.0, -0.5]));
    }

    #[test]
    fn a_dark_slot_draws_guests_unlit_and_its_own_lit() {
        let slot = |k| gx_track::CourseSlot::new(k).unwrap();
        assert!(crate::scenery::placed_unlit(11, slot(9)) && !crate::scenery::placed_unlit(8, slot(9)) && !crate::scenery::placed_unlit(11, slot(1)));
        assert!(crate::course::course_unlit(slot(1), slot(9)) && !crate::course::course_unlit(slot(8), slot(9)));
    }

    /// What a build puts into the stage is what the view draws.
    #[test]
    fn the_view_draws_the_road_that_a_build_makes() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else { return };
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        layout.branches.clear();
        layout.looks = vec![serde_json::from_value(serde_json::json!({ "stage": 8, "source_from": 200.0, "source_to": 900.0, "at": 150.0 })).unwrap()];
        layout.effects.recover.push(serde_json::from_value(serde_json::json!({ "from": 300.0, "to": 500.0, "side": "left" })).unwrap());
        layout.effects.surfaces.push(serde_json::from_value(serde_json::json!({ "layer": gx_formats::coli_layout::SURFACE_JUMP, "from": 1200.0, "to": 1240.0, "lateral": 0.0, "width": 30.0 })).unwrap());
        let dir = tempfile::tempdir().unwrap();
        crate::ProjectFolder::import_iso(&iso, dir.path().join("t"), 1).unwrap();
        let mut project = crate::ProjectFolder::load(dir.path().join("t")).unwrap();
        let track = layout.track().unwrap();
        let mut visuals = TrackVisuals::course01_default();
        visuals.surface_art = Some(iso.clone());
        visuals.custom.looks = layout.looks.clone();
        project.add_dash_board(&iso).unwrap();
        project.add_library_look(&iso, &layout.looks[0]).unwrap();
        project.build_generated_track(&track, &layout.effects, &visuals, None).unwrap();
        let file = |name: &str| gx_formats::lz::decompress(&project.assets.iter().find(|a| a.name == name).unwrap().bytes).unwrap();
        let (gma, tpl) = (file("stage/st01.gma.lz"), file("stage/st01.tpl.lz"));
        let objects = gx_formats::coli_layout::dynamic_objects(project.coli.bytes()).unwrap();
        let mut built = Vec::new();
        for (name, start, end) in gx_formats::gma::named_models(&gma).unwrap() {
            let meshes = || crate::scenery::textured_mesh(&gma[start..end], &tpl).unwrap();
            if name.starts_with("GXF_LOOK") || Some(&name) == visuals.pit_model.as_ref() || Some(&name) == visuals.surface_model.as_ref() {
                built.extend(meshes().into_iter().flat_map(|m| m.triangles));
            } else if name == crate::scenery::BOARD_MODEL {
                for object in objects.iter().filter(|o| o.models.first() == Some(&name)) {
                    let object = gx_formats::coli_layout::object_as_new(project.coli.bytes(), object.index).unwrap();
                    built.extend(meshes().into_iter().flat_map(|m| m.triangles).map(|t| t.map(|(p, uv)| (object.point(p), uv))));
                }
            }
        }
        let sampler = track.surface_sampler();
        let model = gx_formats::gma::named_models(&gma).unwrap().into_iter().find(|m| Some(&m.0) == visuals.road_model.as_ref()).unwrap();
        let road: Vec<_> = gx_formats::gcmf::triangles(&gma[model.1..model.2]).unwrap().into_iter().map(|t| t.1).collect();
        let art = ArtLibrary::new(iso.clone()).dress(&[Dressed { sampler: &sampler, looks: &layout.looks, effects: &layout.effects }], road.into_iter(), false);
        assert_eq!(art.problem, None);
        assert!(art.looks && art.boards && art.lanes && art.patches);
        // (Folded-away triangles are left out; corners to a tenth of a unit.)
        let key = |t: &[([f32; 3], [f32; 2]); 3]| t.map(|(p, _)| p.map(|v| (v * 10.0).round() as i32));
        let near = |a: &[[i32; 3]; 3], b: &[[i32; 3]; 3]| a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() <= 1);
        let real = |k: &[[i32; 3]; 3]| k[0] != k[1] && k[1] != k[2] && k[2] != k[0];
        let mut ours: Vec<_> = art.meshes.iter().flat_map(|m| &m.triangles).map(|t| key(&t.map(|v| (v.position, v.uv[0])))).filter(real).collect();
        let mut theirs: Vec<_> = built.iter().map(key).filter(real).collect();
        ours.sort_unstable();
        theirs.sort_unstable();
        assert!(theirs.len() > 1000, "{}", theirs.len());
        let missing = theirs.iter().filter(|t| {
            let from = ours.partition_point(|o| o[0][0] < t[0][0] - 1);
            !ours[from..].iter().take_while(|o| o[0][0] <= t[0][0] + 1).any(|o| near(o, t))
        });
        assert_eq!((missing.count(), ours.len().abs_diff(theirs.len()) < theirs.len() / 50), (0, true), "{} drawn, {} built", ours.len(), theirs.len());
    }

    /// Where a course's road runs over or beside itself, a triangle of its
    /// look must not have a corner on each: laid on another road it would
    /// reach right across the track.
    #[test]
    fn no_triangle_of_a_look_reaches_across_the_track() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else { return };
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let sampler = layout.track().unwrap().surface_sampler();
        let stages: Vec<u8> = std::env::var("GX_LOOK_STAGES").map_or(vec![1, 8, 10, 11, 21, 29, 33, 35, 44], |s| s.split(',').map(|s| s.parse().unwrap()).collect());
        let mut wrong = Vec::new();
        for stage in stages {
            let mut library = ArtLibrary::new(iso.clone().into());
            for from in [300.0, 3000.0] {
                let look: RoadLook = serde_json::from_value(serde_json::json!({"stage": stage, "source_from": from, "source_to": from + 2400.0, "at": 100.0})).unwrap();
                let art = library.dress(&[Dressed { sampler: &sampler, looks: &[look], effects: &Default::default() }], std::iter::empty(), true);
                let sizes: Vec<f32> = art.meshes.iter().flat_map(|m| &m.triangles).map(|t| (0..3).map(|i| (0..3).map(|k| (t[i].position[k] - t[(i + 1) % 3].position[k]).powi(2)).sum::<f32>().sqrt()).fold(0.0, f32::max)).collect();
                let long = sizes.iter().filter(|&&s| s > 500.0).count();
                eprintln!("LOOK {stage} from {from}: {} triangles, {long} long, longest {:.0} {:?}", sizes.len(), sizes.iter().fold(0.0f32, |a, &b| a.max(b)), art.problem);
                if long > 0 || sizes.is_empty() {
                    wrong.push((stage, from, long));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }
}
