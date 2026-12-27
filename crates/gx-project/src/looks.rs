//! A retail road's look on a generated road: the `*ROAD*` models of a
//! stretch of a retail course, kept in the project library in road space
//! and laid on the generated lap at build time (`gx_track::look`). Looks
//! only: the course data is not touched.

use crate::scenery::{LibraryModel, decode_object_fields, encode_object_fields, extract};
use crate::{CUSTOM_PREFIX, ProjectError, ProjectFolder};
use gx_formats::{gcmf, gma, lz, stage_tpl};
use gx_track::generate::GeneratedTrack;
use gx_track::layout::RoadLook;
use gx_track::look::{Laid, RoadSpace, SLACK, onto_road};

/// What [`ProjectFolder::append_looks`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LooksBake {
    /// The stage models added, one per retail road model per look.
    pub models: Vec<String>,
    pub vertices: usize,
}

/// The library folder of a look's models (the stretch is part of the name:
/// the models are stored cut to it).
fn look_base(look: &RoadLook) -> String {
    format!("{CUSTOM_PREFIX}library/look-st{:02}-{:.1}-{:.1}", look.stage, look.source_from, look.source_to)
}

fn index_name(look: &RoadLook) -> String {
    format!("{}/index.json", look_base(look))
}

fn model_names(look: &RoadLook, model: &str) -> [String; 3] {
    let base = format!("{}/{model}", look_base(look));
    [format!("{base}.gcmf"), format!("{base}.tpl"), format!("{base}.flags")]
}

impl ProjectFolder {
    /// Copy the road models of `look`'s stretch from the retail ISO at
    /// `iso` into the project library (once): every world-space model of
    /// the stage whose name holds `ROAD` and that has vertices on the
    /// stretch, with its textures, its vertices in the stretch's road
    /// space. Returns how many models the look has.
    pub fn add_library_look(&mut self, iso: &std::path::Path, look: &RoadLook) -> Result<usize, ProjectError> {
        if let Some(index) = self.assets.iter().find(|a| a.name == index_name(look)) {
            return Ok(serde_json::from_slice::<Vec<String>>(&index.bytes)?.len());
        }
        let disc = gx_formats::disc::Disc::open(iso)?;
        let stage = look.stage;
        let read = |path: String| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?) };
        let (stage_gma, stage_tpl_bytes, coli) = (read(format!("stage/st{stage:02}.gma.lz"))?, read(format!("stage/st{stage:02}.tpl.lz"))?, read(format!("stage/COLI_COURSE{stage:02}.lz"))?);
        let graph = gx_formats::coli_layout::read_track_graph(&coli)?;
        let map = gx_track::refit::LapMap::new(&graph).map_err(|e| ProjectError::Verification(format!("stage {stage}: {e}")))?;
        let (from, to) = (f64::from(look.source_from), f64::from(look.source_to));
        if from >= map.length() || to - from > map.length() {
            return Err(ProjectError::Verification(format!("stage {stage}'s lap is {:.0} long: a look starts inside it and is at most one lap", map.length())));
        }
        let space = RoadSpace::new(&map);
        let (world, _) = crate::follow::world_models(&coli)?;
        let mut kept = Vec::new();
        for name in world.iter().filter(|n| n.contains("ROAD")) {
            let Ok(library) = extract(&stage_gma, &stage_tpl_bytes, &coli, name) else { continue };
            let mut inside = 0usize;
            let Some(model) = gcmf::map_vertices(&library.model, |p, directions| {
                let (q, on) = space.into_stretch(from, to, p, directions);
                inside += usize::from(on);
                q
            })?
            else {
                continue;
            };
            if inside == 0 {
                continue;
            }
            let [gcmf_name, tpl_name, flags_name] = model_names(look, name);
            self.set_custom_asset(&gcmf_name, model);
            self.set_custom_asset(&tpl_name, library.tpl);
            self.set_custom_asset(&flags_name, encode_object_fields(library.flags, library.block_34.as_ref()));
            kept.push(name.clone());
        }
        if kept.is_empty() {
            return Err(ProjectError::Verification(format!("stage {stage} has no road model on {from:.0} to {to:.0} of its lap")));
        }
        self.set_custom_asset(&index_name(look), serde_json::to_vec(&kept)?);
        Ok(kept.len())
    }

    /// Whether `look`'s models are in the library.
    pub fn has_library_look(&self, look: &RoadLook) -> bool {
        self.assets.iter().any(|a| a.name == index_name(look))
    }

    fn look_models(&self, look: &RoadLook) -> Result<Vec<(String, LibraryModel)>, ProjectError> {
        let get = |name: &str| {
            self.assets.iter().find(|a| a.name == name).map(|a| a.bytes.clone()).ok_or_else(|| {
                ProjectError::Verification(format!("the road look of stage {} is not in the project library (copy it from a retail ISO first: `--retail-iso`)", look.stage))
            })
        };
        let names: Vec<String> = serde_json::from_slice(&get(&index_name(look))?)?;
        names
            .into_iter()
            .map(|name| {
                let [gcmf_name, tpl_name, flags_name] = model_names(look, &name);
                let (flags, block_34) = decode_object_fields(&get(&flags_name)?);
                Ok((name, LibraryModel { model: get(&gcmf_name)?, tpl: get(&tpl_name)?, flags, block_34 }))
            })
            .collect()
    }

    /// Lay each look's models on `track`'s lap road and add them to the
    /// stage GMA, TPL and COLI (one object each, at the identity). The
    /// generated road is to be left undrawn there
    /// (`GeneratedTrack::road_strips_without`). With `unlit` every submesh
    /// is drawn unlit, as the destination venue draws its own roads.
    pub(crate) fn append_looks_with_budget(&mut self, track: &GeneratedTrack, looks: &[RoadLook], unlit: bool, enforce_budget: bool) -> Result<LooksBake, ProjectError> {
        if looks.is_empty() {
            return Ok(LooksBake::default());
        }
        let slot = self.target_slot.get();
        let (gma_name, tpl_name) = (format!("stage/st{slot:02}.gma.lz"), format!("stage/st{slot:02}.tpl.lz"));
        let asset = |name: &str| -> Result<Vec<u8>, ProjectError> {
            let a = self.assets.iter().find(|a| a.name == name).ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))?;
            Ok(lz::decompress(&a.bytes)?)
        };
        let (mut stage_gma, mut tpl) = (asset(&gma_name)?, asset(&tpl_name)?);
        let sampler = track.surface_sampler();
        let mut bake = LooksBake::default();
        let mut objects = Vec::new();
        for (n, look) in looks.iter().enumerate() {
            let (from, to) = look.span();
            if from < 0.0 || to > sampler.length() + SLACK {
                return Err(ProjectError::Verification(format!("retail road look {}: it runs from {from:.0} to {to:.0}, off the lap road (0 to {:.0})", n + 1, sampler.length())));
            }
            for (i, (source, library)) in self.look_models(look)?.into_iter().enumerate() {
                let count = stage_tpl::File::parse(&library.tpl)?.descriptors().len();
                let (next, map) = stage_tpl::import_textures(&tpl, &library.tpl, &(0..count).collect::<Vec<_>>())?;
                tpl = next;
                let own = gcmf::config_textures(&library.model)?;
                let remapped: Vec<u16> = own.iter().map(|&t| map.get(usize::from(t)).map_or(t, |&i| i as u16)).collect();
                let model = gcmf::retexture_configs(&library.model, &remapped)?;
                let mut off_road = false;
                let laid = gcmf::map_vertices(&model, |p, directions| {
                    bake.vertices += 1;
                    onto_road(&sampler, Laid { at: from, length: to - from, reversed: look.reversed }, p, directions).unwrap_or_else(|| {
                        off_road = true;
                        p
                    })
                })?
                .unwrap_or(model);
                if off_road {
                    return Err(ProjectError::Verification(format!("retail road look {}: {source} does not fit on the lap road", n + 1)));
                }
                let laid = if unlit { gcmf::with_unlit_submeshes(&laid)? } else { laid };
                let name = format!("GXF_LOOK{}_{}", n + 1, i + 1);
                stage_gma = gma::append_models(&stage_gma, &[(name.as_str(), laid.as_slice())])?;
                objects.push(gx_formats::coli_layout::NewObject {
                    flags: library.flags,
                    field_04: u32::MAX,
                    model: name.clone(),
                    translation: [0.0; 3],
                    angles: [0; 3],
                    scale: [1.0; 3],
                    block_34: library.block_34,
                    anim: None,
                });
                bake.models.push(name);
            }
        }
        let coli = gx_formats::coli_layout::append_objects(self.coli.bytes(), &objects)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&coli)?;
        self.set_asset(&gma_name, &stage_gma);
        self.set_asset(&tpl_name, &tpl);
        if enforce_budget {
            self.check_stage_budget()?;
        }
        Ok(bake)
    }
}
