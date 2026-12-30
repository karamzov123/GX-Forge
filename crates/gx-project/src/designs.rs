//! Road designs (`gx_track::layout::Design`): captured from a retail
//! course's road at one spot of its lap, and drawn along a generated road.
//!
//! Capturing cuts every `*ROAD*` model of the stage with the road's
//! cross-section plane at that spot. Each submesh the plane goes through
//! gives one or more lines across the section — the driving surface, the
//! trim, a wall — with the vertex data (normal, texture coordinates) on
//! them and how the texture coordinates run on along the road. Drawing
//! sweeps each line along the generated road as triangle strips in the
//! submesh's own material (read again from the retail ISO at build time,
//! its textures imported into the stage TPL): the retail form of a road,
//! several submeshes with their own materials.

use crate::{ProjectError, ProjectFolder};
use gx_formats::{gcmf, gma, lz};
use gx_track::generate::GeneratedTrack;
use gx_track::layout::{Design, DesignPart, DesignUse, MaterialRef, SectionPoint};
use gx_track::look::{RoadSpace, hand};

/// A vertex on the cross-section plane: across (units), above, normal in
/// the road frame, the tail, and the tail's change per unit along the road.
#[derive(Debug, Clone, PartialEq)]
struct Cut {
    across: f64,
    above: f64,
    normal: [f64; 3],
    tail: Vec<f64>,
    along: Vec<f64>,
}

/// The index of a colour among a vertex's tail values (its bits are kept,
/// not blended), for the 11-float form.
fn colour_at(floats: usize) -> Option<usize> {
    (floats == 11).then_some(0)
}

/// Capture the road design of course `stage` at lap distance `at`, from
/// the retail ISO at `iso`. The notes name what could not be captured.
pub fn capture(iso: &std::path::Path, stage: u8, at: f32, name: &str) -> Result<(Design, Vec<String>), ProjectError> {
    let disc = gx_formats::disc::Disc::open(iso)?;
    let read = |path: String| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?) };
    let (stage_gma, coli) = (read(format!("stage/st{stage:02}.gma.lz"))?, read(format!("stage/COLI_COURSE{stage:02}.lz"))?);
    let graph = gx_formats::coli_layout::read_track_graph(&coli)?;
    let map = gx_track::refit::LapMap::new(&graph).map_err(|e| ProjectError::Verification(format!("stage {stage}: {e}")))?;
    let lap = map.length();
    let at = f64::from(at);
    if !(0.0..lap).contains(&at) {
        return Err(ProjectError::Verification(format!("stage {stage}'s lap is {lap:.0} long")));
    }
    let frame = map.road_frame(at).ok_or_else(|| ProjectError::Verification("the road has no frame there".into()))?;
    let width = frame.width.max(1.0);
    let space = RoadSpace::new(&map);
    let (world, _) = crate::follow::world_models(&coli)?;
    let (mut parts, mut notes) = (Vec::new(), Vec::new());
    for (model_name, start, end) in gma::named_models(&stage_gma)? {
        // Road models, and the guardrail models beside them (barrier meshes).
        let barrier = ["GUARDRAIL", "GARDRAIL"].iter().any(|word| model_name.contains(word));
        if !(model_name.contains("ROAD") || barrier) || !world.contains(&model_name) {
            continue;
        }
        let model = &stage_gma[start..end];
        let submeshes = gcmf::submesh_base_textures(model).map_or(0, |v| v.len());
        for submesh in 0..submeshes {
            let strips = match gcmf::decode_all_strips(model, submesh) {
                Ok(strips) => strips,
                Err(error) => {
                    // Only worth a note when the mesh is at this spot.
                    if gcmf::vertex_positions(model).is_ok_and(|ps| ps.iter().any(|p| space.locate(p.map(f64::from)).is_some_and(|on| ((on.s - at + lap / 2.0).rem_euclid(lap) - lap / 2.0).abs() < 30.0))) {
                        notes.push(format!("{model_name} part {submesh} is left out: {error}"));
                    }
                    continue;
                }
            };
            let floats = strips.iter().flatten().next().map_or(0, Vec::len);
            let mut segments: Vec<[Cut; 2]> = Vec::new();
            for strip in &strips {
                for tri in strip.windows(3) {
                    // Each corner on the road: along from the plane, across, above.
                    let mut corners = Vec::with_capacity(3);
                    for v in tri {
                        let Some(on) = space.locate([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]) else { break };
                        let ds = (on.s - at + lap / 2.0).rem_euclid(lap) - lap / 2.0;
                        if ds.abs() > 250.0 {
                            break;
                        }
                        let side = hand(on.frame.right, on.frame.up, on.frame.forward);
                        let n = [f64::from(v[3]), f64::from(v[4]), f64::from(v[5])];
                        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                        let normal = if n.iter().all(|x| x.is_finite()) { [side * dot(n, on.frame.right), dot(n, on.frame.up), dot(n, on.frame.forward)] } else { [0.0, 1.0, 0.0] };
                        corners.push((ds, on.across * on.frame.width, on.above, normal, v[6..].iter().map(|&x| f64::from(x)).collect::<Vec<f64>>()));
                    }
                    if corners.len() < 3 {
                        continue;
                    }
                    let (low, high) = corners.iter().fold((f64::MAX, f64::MIN), |(l, h), c| (l.min(c.0), h.max(c.0)));
                    if low > 0.0 || high < 0.0 || high - low < 1e-6 {
                        continue;
                    }
                    // How the tail runs on along the road over this triangle
                    // (held still across it).
                    let (c0, c1, c2) = (&corners[0], &corners[1], &corners[2]);
                    let along: Vec<f64> = (0..floats - 6)
                        .map(|k| {
                            if colour_at(floats) == Some(k) {
                                return 0.0;
                            }
                            let solve = |w: [f64; 3]| {
                                let det = (c1.0 - c0.0) * (w[2] - w[0]) - (c2.0 - c0.0) * (w[1] - w[0]);
                                (det.abs() > 1e-6).then(|| (((c1.4[k] - c0.4[k]) * (w[2] - w[0]) - (c2.4[k] - c0.4[k]) * (w[1] - w[0])) / det, det.abs()))
                            };
                            // Across or above, whichever spreads the triangle more.
                            match (solve([c0.1, c1.1, c2.1]), solve([c0.2, c1.2, c2.2])) {
                                (Some(a), Some(b)) => if a.1 >= b.1 { a.0 } else { b.0 },
                                (Some(a), None) | (None, Some(a)) => a.0,
                                (None, None) => 0.0,
                            }
                        })
                        .collect();
                    // Where its edges go through the plane.
                    let mut crossings = Vec::new();
                    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                        let (a, b) = (&corners[i], &corners[j]);
                        if (a.0 < 0.0) == (b.0 < 0.0) || (a.0 - b.0).abs() < 1e-9 {
                            continue;
                        }
                        let t = a.0 / (a.0 - b.0);
                        let mix = |x: f64, y: f64| x + (y - x) * t;
                        let tail = (0..floats - 6).map(|k| if colour_at(floats) == Some(k) { a.4[k] } else { mix(a.4[k], b.4[k]) }).collect();
                        crossings.push(Cut { across: mix(a.1, b.1), above: mix(a.2, b.2), normal: std::array::from_fn(|k| mix(a.3[k], b.3[k])), tail, along: along.clone() });
                    }
                    if let [a, b] = crossings.as_slice() {
                        let length = (a.across - b.across).hypot(a.above - b.above);
                        let known = segments.iter().any(|s| {
                            let near = |p: &Cut, q: &Cut| (p.across - q.across).hypot(p.above - q.above) < 0.05;
                            (near(&s[0], a) && near(&s[1], b)) || (near(&s[0], b) && near(&s[1], a))
                        });
                        if length > 0.01 && !known {
                            segments.push([a.clone(), b.clone()]);
                        }
                    }
                }
            }
            for (n, line) in chain(segments).into_iter().enumerate() {
                let along: Vec<f32> = (0..floats - 6).map(|k| (line.iter().map(|c| c.along[k]).sum::<f64>() / line.len() as f64) as f32).collect();
                let points = line
                    .iter()
                    .map(|c| SectionPoint { across: (c.across / width) as f32, above: c.above as f32, normal: c.normal.map(|v| v as f32), tail: c.tail.iter().map(|&v| v as f32).collect() })
                    .collect();
                let _ = n;
                let mut part = DesignPart { name: String::new(), material: MaterialRef { stage, model: model_name.clone(), submesh }, points, along, textures: Vec::new(), adjust: Vec::new(), barrier, hidden: false };
                // Named for what it is; a second one of the same kind is numbered.
                let what = match barrier {
                    true => format!("{} barrier", if part.span().0 > 0.0 { "Left" } else { "Right" }),
                    false => part.describe(),
                };
                let same = parts.iter().filter(|p: &&DesignPart| p.name == what || p.name.starts_with(&format!("{what} "))).count();
                part.name = if same == 0 { what } else { format!("{what} {}", same + 1) };
                parts.push(part);
            }
        }
    }
    if parts.is_empty() {
        return Err(ProjectError::Verification(format!("no road mesh of stage {stage} could be captured at {at:.0}{}", if notes.is_empty() { String::new() } else { format!(" ({})", notes.join("; ")) })));
    }
    Ok((Design { name: name.to_owned(), parts }, notes))
}

/// Join segments end to end into lines (at most 64 points each).
fn chain(mut segments: Vec<[Cut; 2]>) -> Vec<Vec<Cut>> {
    let near = |p: &Cut, q: &Cut| (p.across - q.across).hypot(p.above - q.above) < 0.05;
    let mut lines = Vec::new();
    while let Some([a, b]) = segments.pop() {
        let mut line = std::collections::VecDeque::from([a, b]);
        loop {
            let (first, last) = (line.front().cloned(), line.back().cloned());
            let Some(i) = segments.iter().position(|s| s.iter().any(|end| last.as_ref().is_some_and(|l| near(end, l)) || first.as_ref().is_some_and(|f| near(end, f)))) else { break };
            let [p, q] = segments.swap_remove(i);
            let (last, first) = (last.expect("a line has ends"), first.expect("a line has ends"));
            if near(&p, &last) {
                line.push_back(q);
            } else if near(&q, &last) {
                line.push_back(p);
            } else if near(&p, &first) {
                line.push_front(q);
            } else {
                line.push_front(p);
            }
            if line.len() >= 64 {
                break;
            }
        }
        lines.push(line.into_iter().collect());
    }
    lines
}

/// One vertex of `part` swept along a road: its cross-section point
/// `point` at the road's cross-section `section`, `along` units from where
/// the design starts — position, normal, then the point's tail (colour,
/// texture coordinates) run on along the road.
pub fn section_vertex(part: &DesignPart, along: f32, section: &gx_track::generate::CrossSection, point: &SectionPoint) -> Vec<f32> {
    let colour = colour_at(6 + part.along.len());
    let f = |v: [f32; 3]| v.map(f64::from);
    let (right, up, forward) = (f(section.right), f(section.up), f(section.forward));
    let side = hand(right, up, forward);
    let across = side * f64::from(point.across) * 2.0 * f64::from(section.half_width);
    let n = f(point.normal);
    let mut v: Vec<f32> = (0..3).map(|k| (f64::from(section.centre[k]) + across * right[k] + f64::from(point.above) * up[k]) as f32).collect();
    v.extend((0..3).map(|k| (side * n[0] * right[k] + n[1] * up[k] + n[2] * forward[k]) as f32));
    v.extend(point.tail.iter().zip(&part.along).enumerate().map(|(k, (&value, &per))| if colour == Some(k) { value } else { value + per * along }));
    v
}

impl ProjectFolder {
    /// The carrier submeshes drawing each used design along `track`'s lap
    /// road: one per part, in the part's own material read from the retail
    /// ISO at `iso`, its textures imported into this project's stage TPL.
    /// Each line is swept from the use's start to its end and drawn in both
    /// windings.
    pub(crate) fn import_designs(
        &mut self,
        track: &GeneratedTrack,
        designs: &[Design],
        uses: &[DesignUse],
        textures: &[(gx_track::layout::TextureRef, crate::custom::TextureSource)],
        iso: Option<&std::path::Path>,
        unlit: bool,
    ) -> Result<Vec<gcmf::MaterialPart>, ProjectError> {
        if uses.is_empty() {
            return Ok(Vec::new());
        }
        // The meshes' own textures go into the stage TPL first, each once.
        let mut own = Vec::new();
        for (texture, source) in textures {
            own.push((texture, self.import_texture(source, "design texture", &mut crate::custom::CustomReport::default())?));
        }
        let iso = iso.ok_or_else(|| ProjectError::Verification("road designs are drawn with retail materials: the build needs the retail ISO (`--retail-iso`)".into()))?;
        let disc = gx_formats::disc::Disc::open(iso)?;
        let tpl_name = format!("stage/st{:02}.tpl.lz", self.target_slot.get());
        let tpl_asset = self.assets.iter().position(|asset| asset.name == tpl_name).ok_or_else(|| ProjectError::MissingProjectColiAsset(tpl_name.clone()))?;
        let mut tpl = lz::decompress(&self.assets[tpl_asset].bytes)?;
        let sampler = track.surface_sampler();
        let mut sources: std::collections::BTreeMap<u8, (Vec<u8>, Vec<u8>)> = std::collections::BTreeMap::new();
        let mut parts = Vec::new();
        for (n, used) in uses.iter().enumerate() {
            let design = designs.iter().find(|d| d.name == used.design).ok_or_else(|| ProjectError::Verification(format!("there is no design {:?}", used.design)))?;
            let (from, to) = (used.from.max(0.0), used.to.min(sampler.length()));
            if to - from < 4.0 {
                return Err(ProjectError::Verification(format!("design use {}: it does not lie on the lap road", n + 1)));
            }
            let rows = ((to - from) / 16.0).ceil().max(1.0) as usize;
            let sections: Vec<(f32, gx_track::generate::CrossSection)> = (0..=rows)
                .filter_map(|r| {
                    let d = from + (to - from) * r as f32 / rows as f32;
                    sampler.cross_section(d).map(|section| (d - from, section))
                })
                .collect();
            // The rails the road has at each row (a barrier mesh is drawn
            // only where its side has one).
            let rails = track.rails_along(&sections.iter().map(|(along, _)| from + along).collect::<Vec<_>>());
            for part in design.parts.iter().filter(|p| !p.hidden) {
                let stage = part.material.stage;
                let (source_gma, source_tpl) = match sources.entry(stage) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let read = |ext: &str| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(format!("stage/st{stage:02}.{ext}.lz").as_bytes())?)?) };
                        entry.insert((read("gma")?, read("tpl")?))
                    }
                };
                let (source_gma, source_tpl) = (&*source_gma, &*source_tpl);
                let (_, start, end) = gma::named_models(source_gma)?
                    .into_iter()
                    .find(|entry| entry.0 == part.material.model)
                    .ok_or_else(|| ProjectError::Verification(format!("st{stage:02}.gma has no model {}", part.material.model)))?;
                let material = gcmf::SourceMaterial::from_model(&source_gma[start..end], part.material.submesh)?;
                let wanted: Vec<usize> = material.textures().into_iter().map(usize::from).collect();
                let (imported, indices) = gx_formats::stage_tpl::import_textures(&tpl, source_tpl, &wanted)?;
                tpl = imported;
                let mut indices = indices.into_iter().map(|i| u16::try_from(i).map_err(|_| ProjectError::Verification("stage TPL index overflow".into()))).collect::<Result<Vec<_>, _>>()?;
                // A layer with a texture of the mesh's own samples that one.
                for (layer, texture) in part.textures.iter().enumerate().filter_map(|(layer, t)| Some((layer, t.as_ref()?))) {
                    let index = own.iter().find(|(known, _)| *known == texture).map(|(_, index)| *index).ok_or_else(|| ProjectError::Verification(format!("design {:?}, mesh {:?}: its own texture was not read", design.name, part.name)))?;
                    if let Some(slot) = indices.get_mut(layer) {
                        *slot = index;
                    }
                }
                // A layer with an adjustment samples a recoloured copy of its
                // texture, made here (the same pixels and adjustment give the
                // same texture, imported once).
                for (layer, slot) in indices.iter_mut().enumerate() {
                    let steps: Vec<&gx_track::layout::Adjust> = part.adjustment(layer).into_iter().chain(gx_track::layout::Adjust::some(used.adjust.as_ref())).collect();
                    if steps.is_empty() {
                        continue;
                    }
                    let unreadable = || ProjectError::Verification(format!("design {:?}, mesh {:?}: its texture cannot be read to be adjusted", design.name, part.name));
                    let image = match part.textures.get(layer).and_then(Option::as_ref) {
                        Some(texture) => match textures.iter().find(|(known, _)| known == texture).map(|(_, source)| source) {
                            Some(crate::custom::TextureSource::Png(png)) => Some(gx_formats::texture::fit_power_of_two(&gx_formats::texture::decode_png(png)?, crate::custom::MAX_TEXTURE_SIDE)?),
                            Some(crate::custom::TextureSource::Retail { stage, texture }) => gx_formats::stage_tpl::decode_rgba(&gx_formats::stage_tpl::File::parse(&self.library_texture(*stage, *texture)?)?, 0),
                            None => None,
                        },
                        None => wanted.get(layer).and_then(|&index| gx_formats::stage_tpl::decode_rgba(&gx_formats::stage_tpl::File::parse(source_tpl).ok()?, index)),
                    };
                    let mut image = image.ok_or_else(unreadable)?;
                    for step in steps {
                        step.apply(&mut image.rgba);
                    }
                    if !gx_formats::texture::is_fitted(&image, 1024) {
                        image = gx_formats::texture::fit_power_of_two(&image, 1024)?;
                    }
                    let (imported, index) = gx_formats::stage_tpl::import_cmpr(&tpl, &gx_formats::texture::encode_chain(&image)?)?;
                    tpl = imported;
                    *slot = u16::try_from(index).map_err(|_| ProjectError::Verification("stage TPL index overflow".into()))?;
                }
                let vertex = |(along, section): &(f32, gx_track::generate::CrossSection), point: &SectionPoint| section_vertex(part, *along, section, point);
                let mut strips = Vec::new();
                // The rows it is swept over, in runs: all of them, or for a
                // barrier mesh those where its side of the road has a rail.
                let towards = part.span().0;
                let railed = |row: usize| {
                    let section = &sections[row].1;
                    let f = |v: [f32; 3]| v.map(f64::from);
                    let side = f64::from(towards) * hand(f(section.right), f(section.up), f(section.forward));
                    !part.barrier || rails[row].has(side as f32)
                };
                let mut runs: Vec<Vec<&(f32, gx_track::generate::CrossSection)>> = vec![Vec::new()];
                for (row, section) in sections.iter().enumerate() {
                    match railed(row) {
                        true => runs.last_mut().expect("one run").push(section),
                        false => runs.push(Vec::new()),
                    }
                }
                for pair in part.points.windows(2) {
                    for run in &runs {
                        for rows in run.chunks(48).zip(std::iter::once(None).chain(run.chunks(48).map(|c| c.last()))).map(|(chunk, before)| before.into_iter().chain(chunk).collect::<Vec<_>>()) {
                            if rows.len() < 2 {
                                continue;
                            }
                            let strip: Vec<Vec<f32>> = rows.iter().flat_map(|row| [vertex(row, &pair[0]), vertex(row, &pair[1])]).collect();
                            strips.push(strip);
                        }
                    }
                }
                if strips.is_empty() {
                    continue;
                }
                // Use hardware GX_CULL_NONE (`SUBMESH_DOUBLE_SIDED = 0x002`,
                // proven in `fzgx` `avdisp_mat.c`) instead of emitting duplicate
                // back-wound strips, halving design mesh size.
                let material = material.with_textures(&indices)?.with_flag_bits(gcmf::SUBMESH_DOUBLE_SIDED);
                parts.push(gcmf::MaterialPart { material, strips, unlit });
            }
        }
        self.assets[tpl_asset].bytes = lz::compress(&tpl);
        Ok(parts)
    }
}
