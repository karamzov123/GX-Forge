//! The goal of a built course ([`gx_track::goal`]): the finished track graph,
//! the header and what leads the computer's racers.

use crate::{BuildReport, OpaqueAsset, ProjectError, ProjectFolder};
use gx_formats::coli::ColiFile;
use gx_formats::{coli_layout, gcmf, gma, stage_tpl};
use gx_track::layout::Layout;
use gx_track::CourseSlot;
use std::path::Path;

/// The line drawn at a goal (a name no archive of the game has).
const GOAL_MODEL: &str = "GXF_GOAL";

impl ProjectFolder {
    /// Put the goal of `layout` into this course, built from it.
    pub(crate) fn apply_goal(&mut self, layout: &Layout, slot: CourseSlot, iso: &Path, report: &mut BuildReport) -> Result<(), ProjectError> {
        let refuse = |why: String| ProjectError::Verification(why);
        let graph = coli_layout::read_track_graph(self.coli.bytes())?;
        let (finish, lap) = if layout.is_course_road() {
            (layout.finish(None), graph.track_length)
        } else {
            let raced = layout.active().drivable().map_err(|e| refuse(e.to_string()))?.0;
            let track = raced.capped(crate::max_generated_nodes(slot)).track().map_err(|e| refuse(e.to_string()))?;
            if let Some(why) = raced.goal_problems(&track).into_iter().next() {
                return Err(refuse(why));
            }
            (raced.finish(Some(&track)), track.lap_length())
        };
        let Some(finish) = finish else { return Ok(()) };
        let mut made = gx_track::goal::apply(&graph, &finish, lap, crate::max_generated_nodes(slot)).map_err(refuse)?;
        let zones = made.zones(&coli_layout::cpu_zones(self.coli.bytes())?);
        let mut bytes = gx_track::edit::write_joined(self.coli.bytes(), &mut made.graph)?;
        bytes = coli_layout::set_cpu_zones(&bytes, &zones)?;
        if made.one_way {
            bytes = coli_layout::set_is_open(&bytes, true)?;
        }
        self.coli = ColiFile::from_bytes(&bytes)?;
        self.coli.validate_bounds()?;
        let name = format!("enemy_line/line{:02}.bin", self.target_slot.get());
        if !self.assets.iter().any(|a| a.name == name) {
            let disc = gx_formats::disc::Disc::open(iso)?;
            if disc.find_raw(name.as_bytes()).is_some() {
                self.assets.push(OpaqueAsset { bytes: disc.read_raw(name.as_bytes())?, name: name.clone() });
            }
        }
        if let Some(asset) = self.assets.iter_mut().find(|a| a.name == name) {
            asset.bytes = made.line(&asset.bytes);
        }
        self.draw_goal(made.drawn_lines())?;
        report.nodes = made.graph.nodes.len();
        report.lap = made.graph.track_length;
        report.coli_after = self.coli.bytes().len();
        Ok(())
    }

    /// A line of black and white squares on the road at each goal.
    fn draw_goal(&mut self, strips: Vec<Vec<Vec<f32>>>) -> Result<(), ProjectError> {
        if strips.is_empty() {
            return Ok(());
        }
        let made = crate::own_sky::squares(strips)?;
        let slot = self.target_slot.get();
        let (gma_name, tpl_name) = (format!("stage/st{slot:02}.gma.lz"), format!("stage/st{slot:02}.tpl.lz"));
        let (tpl, map) = stage_tpl::import_textures(&self.asset_bytes(&tpl_name)?, &made.tpl, &[0])?;
        let model = gcmf::retexture_configs(&made.model, &[map[0] as u16])?;
        let gma = gma::append_models(&self.asset_bytes(&gma_name)?, &[(GOAL_MODEL, model.as_slice())])?;
        let objects: Vec<_> = made.objects.into_iter().map(|o| coli_layout::NewObject { model: GOAL_MODEL.into(), ..o }).collect();
        self.coli = ColiFile::from_bytes(&coli_layout::append_objects(self.coli.bytes(), &objects)?)?;
        self.set_asset(&gma_name, &gma);
        self.set_asset(&tpl_name, &tpl);
        Ok(())
    }
}
