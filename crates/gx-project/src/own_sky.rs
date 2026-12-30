//! Sky layers of the owner's own: the model of a picture, of three colours
//! or of a `.glb` ([`Made`]), and the recolouring of any layer's textures.
//!
//! A made model is a [`SkyModel`] like one from the disc, so the build and
//! the editor treat both alike. Its headers are written here, with the
//! values the game's own domes have.

use crate::sky::SkyModel;
use crate::{MAX_PNG_BYTES, ProjectError, read_own};
use gx_formats::coli_layout::NewObject;
use gx_formats::gcmf::{self, MaterialPart, SUBMESH_UNLIT, SourceMaterial};
use gx_formats::stage_tpl::{self, Chain};
use gx_formats::texture::{self, RgbaImage};
use gx_formats::{glb, minimap};
use gx_track::layout::Adjust;
use gx_track::sky::{LayerKind, Made};
use std::path::Path;

/// The longest side of a picture in the race, and what it may shrink to for
/// the stage to fit.
pub const SIDES: [u16; 3] = [1024, 512, 256];

/// As far out as Port Town's and Green Plant's domes, so that what is in
/// front of those is in front of this too.
const RADIUS: f32 = 40_000.0;
/// Round the dome, and from top to bottom.
const PARTS: [usize; 2] = [48, 24];

/// Submesh flag bit 2: no fog (`gcmf::SubmeshLook::fogged`).
const NO_FOG: u32 = 4;
/// Submesh flag bit 1: seen from both sides.
const BOTH_SIDES: u32 = 2;
/// Texture config flags of `TOW_SKY`, and those that repeat a texture across
/// and down.
const CONFIG: u32 = 0x780;
const REPEAT: [u32; 2] = [0x4, 0x10];
/// Object flags of the retail domes ([`gx_formats::coli::flags`]).
const DOME_FLAGS: u32 = 0x20_000f;
const MODEL_FLAGS: u32 = 0xf;

/// The GCMF header with nothing counted yet.
fn header() -> [u8; 0x40] {
    let mut out = [0u8; 0x40];
    out[..4].copy_from_slice(b"GCMF");
    out[0x28..0x30].fill(0xff);
    out
}

/// One opaque, unlit texture (TPL index 0) on vertices of place, normal and
/// texture place.
fn material(flags: u32, repeat: u32) -> SourceMaterial {
    let mut header = [0u8; 0x60];
    header[..4].copy_from_slice(&(SUBMESH_UNLIT | flags).to_be_bytes());
    header[4..12].fill(0xff); // material and ambient colour
    header[0x11] = 0xff; // alpha
    header[0x12] = 1; // textures
    header[0x14] = 0xff;
    header[0x18..0x1c].fill(0xff); // no second and third texture
    header[0x1c..0x20].copy_from_slice(&0x2600u32.to_be_bytes());
    header[0x20..0x28].fill(0xff);
    let mut config = [0u8; 0x20];
    config[..4].copy_from_slice(&(CONFIG | repeat).to_be_bytes());
    config[0x13] = 0x30;
    SourceMaterial { header, configs: vec![config] }
}

fn sky_model(material: SourceMaterial, strips: Vec<Vec<Vec<f32>>>, image: &RgbaImage, flags: u32) -> Result<SkyModel, ProjectError> {
    let chain = texture::encode_chain(image)?;
    let (tpl, _) = stage_tpl::of_chains(&[Chain { format: stage_tpl::CMPR, width: chain.width, height: chain.height, levels: chain.levels, data: &chain.data }])?;
    let model = gcmf::material_model(&header(), &[MaterialPart { material, strips, unlit: true }])?;
    let object = NewObject { flags, field_04: u32::MAX, model: String::new(), translation: [0.0; 3], angles: [0; 3], scale: [1.0; 3], block_34: None, anim: None, raw_anim: None };
    Ok(SkyModel { model, tpl, objects: vec![object], middle: [0.0; 3] })
}

/// Black and white squares, 2 × 2 in the picture, on `strips`: the line at a
/// goal. Seen from both sides.
pub(crate) fn squares(strips: Vec<Vec<Vec<f32>>>) -> Result<SkyModel, ProjectError> {
    let rgba = (0..64 * 64).flat_map(|i| if (i % 64 / 32 + i / 64 / 32) % 2 == 0 { [235, 235, 235, 255] } else { [12, 12, 12, 255] }).collect();
    let image = RgbaImage { width: 64, height: 64, rgba };
    sky_model(material(BOTH_SIDES, REPEAT[0] | REPEAT[1]), strips, &image, MODEL_FLAGS)
}

/// A ball seen from inside. The picture runs once round it to the right,
/// its middle straight ahead (−z) at the horizon; from top to bottom it
/// covers `half` radians up and as many down, and its edges run on.
fn dome(half: f32) -> Vec<Vec<Vec<f32>>> {
    use std::f32::consts::{PI, TAU};
    let [round, down] = PARTS;
    let vertex = |i: usize, j: usize| {
        let (up, turn) = (PI / 2.0 - PI * j as f32 / down as f32, TAU * i as f32 / round as f32 - PI);
        let out = [up.cos() * turn.sin(), up.sin(), -up.cos() * turn.cos()];
        // (Never outside the picture: a console repeats what it may not clamp.)
        let v = (0.5 - 0.5 * up / half).clamp(0.002, 0.998);
        vec![out[0] * RADIUS, out[1] * RADIUS, out[2] * RADIUS, -out[0], -out[1], -out[2], i as f32 / round as f32, v]
    };
    (0..down).map(|j| (0..=round).flat_map(|i| [vertex(i, j), vertex(i, j + 1)]).collect()).collect()
}

/// `top` over `horizon` over `below`, from straight up to straight down.
fn gradient(top: [u8; 3], horizon: [u8; 3], below: [u8; 3]) -> RgbaImage {
    let (width, height) = (32usize, 512usize);
    let mut rgba = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        // −1 straight up, 0 at the horizon, 1 straight down.
        let at = (y as f32 + 0.5) / height as f32 * 2.0 - 1.0;
        // Air is thick near the horizon: most of the change is there.
        let (to, part) = if at < 0.0 { (top, (-at).powf(0.65)) } else { (below, (at * 3.0).min(1.0)) };
        let part = part * part * (3.0 - 2.0 * part) * 0.5 + part * 0.5;
        let colour: [f32; 3] = std::array::from_fn(|k| f32::from(horizon[k]) + (f32::from(to[k]) - f32::from(horizon[k])) * part);
        for x in 0..width {
            // Spread what the few colours of a texture cannot say (4x4 Bayer).
            const SPREAD: [[f32; 4]; 4] = [[0.0, 8.0, 2.0, 10.0], [12.0, 4.0, 14.0, 6.0], [3.0, 11.0, 1.0, 9.0], [15.0, 7.0, 13.0, 5.0]];
            let shift = (SPREAD[y % 4][x % 4] - 7.5) / 16.0 * 2.0;
            rgba.extend(colour.map(|c| (c + shift).round().clamp(0.0, 255.0) as u8));
            rgba.push(255);
        }
    }
    RgbaImage { width: width as u32, height: height as u32, rgba }
}

/// The model of `made`, its pictures no larger than `side`.
pub(crate) fn model(made: &Made, kind: LayerKind, adjust: Option<&Adjust>, root: &Path, side: u16) -> Result<SkyModel, ProjectError> {
    let wrong = |file: &str, why: &dyn std::fmt::Display| ProjectError::Verification(format!("{file}: {why}"));
    let recolour = |image: &mut RgbaImage| {
        if let Some(adjust) = adjust {
            adjust.apply(&mut image.rgba);
        }
    };
    match made {
        Made::Gradient { top, horizon, below } => {
            let turned = |colour: [u8; 3]| adjust.map_or(colour, |a| a.colour(colour));
            sky_model(material(NO_FOG, REPEAT[0]), dome(std::f32::consts::FRAC_PI_2), &gradient(turned(*top), turned(*horizon), turned(*below)), DOME_FLAGS)
        }
        Made::Picture(file) => {
            let image = texture::decode_png(&read_own(root, file, MAX_PNG_BYTES, "sky picture")?).map_err(|e| wrong(file, &e))?;
            // Its width is once round, so its shape says how high it reaches.
            let half = (std::f32::consts::PI * image.height as f32 / image.width as f32).clamp(0.05, std::f32::consts::FRAC_PI_2);
            let mut image = texture::fit_power_of_two(&image, side).map_err(|e| wrong(file, &e))?;
            recolour(&mut image);
            // Nothing is behind the sky.
            image.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            sky_model(material(NO_FOG, REPEAT[0]), dome(half), &image, DOME_FLAGS)
        }
        Made::Model(file) => {
            let mesh = glb::parse_glb(&read_own(root, file, glb::MAX_GLB_BYTES as u64, "sky model")?).map_err(|e| wrong(file, &e))?;
            let mut image = texture::decode_png(&mesh.texture_png).and_then(|i| texture::fit_power_of_two(&i, side)).map_err(|e| wrong(file, &e))?;
            recolour(&mut image);
            let strips = mesh.placed_strips([0.0; 3], 0.0, 1.0).map_err(|e| wrong(file, &e))?;
            // What stands on the ground fades with the fog; the sky does not.
            let far = if matches!(kind, LayerKind::Skyline | LayerKind::Ground) { 0 } else { NO_FOG };
            sky_model(material(far, REPEAT[0] | REPEAT[1]), strips, &image, MODEL_FLAGS)
        }
    }
}

/// GX texture formats: grey with 4 and 8 bits, and colour with alpha.
const I4: u32 = 0;
const I8: u32 = 1;
const RGB5A3: u32 = 5;

/// `sky` with the textures that give it its colours adjusted; those that
/// only say where it is seen stay.
pub(crate) fn recoloured(sky: SkyModel, adjust: &Adjust) -> Result<SkyModel, ProjectError> {
    let file = stage_tpl::File::parse(&sky.tpl)?;
    let coloured: Vec<u16> = gcmf::submesh_layers(&sky.model)?.iter().flatten().filter(|l| l.colours() || !l.masks()).map(|l| l.texture).collect();
    let mut chains: Vec<(u32, u16, u16, u16, Vec<u8>)> = Vec::new();
    for (index, d) in file.descriptors().iter().enumerate() {
        let image = u16::try_from(index).ok().filter(|i| coloured.contains(i)).and_then(|_| stage_tpl::decode_rgba(&file, index));
        chains.push(match image {
            Some(mut image) => {
                let grey = matches!(d.format, I4 | I8);
                if grey {
                    // Its alpha is its grey, as the console reads it.
                    image.rgba.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = p[0]);
                }
                adjust.apply(&mut image.rgba);
                let image = texture::fit_power_of_two(&image, 1024)?;
                let (width, height) = (image.width as u16, image.height as u16);
                let levels = texture::full_levels(width, height);
                if grey || d.format == RGB5A3 {
                    (RGB5A3, width, height, levels, minimap::rgb5a3_chain(width.into(), height.into(), &image.rgba, levels.into()))
                } else {
                    (stage_tpl::CMPR, width, height, levels, texture::encode_chain(&image)?.data)
                }
            }
            None => {
                let data = file.descriptor_data(index).unwrap_or_default();
                let length = stage_tpl::chain_len(d.format, d.width, d.height, d.auxiliary).unwrap_or(data.len());
                (d.format, d.width, d.height, d.auxiliary, data[..length.min(data.len())].to_vec())
            }
        });
    }
    let chains: Vec<Chain<'_>> = chains.iter().map(|(format, width, height, levels, data)| Chain { format: *format, width: *width, height: *height, levels: *levels, data }).collect();
    let (tpl, map) = stage_tpl::of_chains(&chains)?;
    let textures: Vec<u16> = gcmf::config_textures(&sky.model)?.iter().map(|&t| map.get(usize::from(t)).map_or(t, |&i| i as u16)).collect();
    Ok(SkyModel { model: gcmf::retexture_configs(&sky.model, &textures)?, tpl, ..sky })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenery::{TexturedSubmesh, textured_mesh};
    use crate::sky::SkyReader;
    use gx_track::sky::SkyLayer;

    fn png(width: u32, height: u32, colour: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        let pixels: Vec<u8> = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| colour(x, y)).collect();
        encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
        out
    }

    /// (No disc is there: none is needed.)
    fn read(root: &Path, layer: &SkyLayer) -> Result<Vec<TexturedSubmesh>, String> {
        let sky = SkyReader::new(Path::new("/no.iso"), root).read(layer).map_err(|e| e.to_string())?;
        Ok(textured_mesh(&sky.model, &sky.tpl).unwrap())
    }

    /// The colour seen from the middle towards `to`.
    fn seen(meshes: &[TexturedSubmesh], to: [f32; 3]) -> [u8; 4] {
        let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        for mesh in meshes {
            for t in &mesh.triangles {
                let [a, b, c] = t.map(|(p, _)| p);
                let w = [cross(b, c), cross(c, a), cross(a, b)].map(|side| dot(to, side));
                // Only from its front.
                let front = dot(cross([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k])), a) < 0.0;
                if front && (w.iter().all(|&w| w >= 0.0) || w.iter().all(|&w| w <= 0.0)) && dot(to, a) > 0.0 {
                    let sum: f32 = w.iter().sum();
                    let uv = [0, 1].map(|n| (0..3).map(|k| t[k].1[n] * w[k]).sum::<f32>() / sum);
                    let texel = |v: f32, n: u32| ((v.rem_euclid(1.0) * n as f32) as u32).min(n - 1);
                    let at = 4 * (texel(uv[1], mesh.height) * mesh.width + texel(uv[0], mesh.width)) as usize;
                    return mesh.rgba[at..at + 4].try_into().unwrap();
                }
            }
        }
        panic!("nothing is seen towards {to:?}");
    }

    const NEARLY: i32 = 14;
    fn alike(a: [u8; 4], b: [u8; 3]) -> bool {
        a[3] == 255 && (0..3).all(|k| (i32::from(a[k]) - i32::from(b[k])).abs() <= NEARLY)
    }

    #[test]
    fn a_picture_is_all_round_its_middle_ahead_and_its_right_to_the_right() {
        let dir = tempfile::tempdir().unwrap();
        // Quarters of the width, from the left; the top fifth is white, the
        // bottom one see-through (and black).
        let quarter = |x: u32| [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 0, 255]][(x / 64) as usize];
        std::fs::write(dir.path().join("a.png"), png(256, 128, |x, y| if y < 25 { [255; 4] } else if y > 102 { [0; 4] } else { quarter(x) })).unwrap();
        let layer = SkyLayer::own(LayerKind::Dome, Made::Picture("a.png".into()));
        let sky = read(dir.path(), &layer).unwrap();
        for (to, colour) in [([0.3, 0.01, -1.0], [0, 0, 255]), ([-0.3, 0.01, -1.0], [0, 255, 0]), ([0.3, 0.01, 1.0], [255, 255, 0]), ([-0.3, 0.01, 1.0], [255, 0, 0]), ([0.01, 1.0, 0.02], [255; 3]), ([0.01, -1.0, 0.02], [0; 3])] {
            assert!(alike(seen(&sky, to), colour), "{to:?}: {:?}", seen(&sky, to));
        }
        // A strip reaches as high as its shape says, and its edge runs on.
        std::fs::write(dir.path().join("strip.png"), png(1000, 125, |_, y| if y < 20 { [0, 0, 255, 255] } else { [255, 0, 0, 255] })).unwrap();
        let strip = read(dir.path(), &SkyLayer::own(LayerKind::Dome, Made::Picture("strip.png".into()))).unwrap();
        let up = |degrees: f32| [0.02, degrees.to_radians().sin(), -degrees.to_radians().cos()];
        for (degrees, colour) in [(8.0, [255, 0, 0]), (21.0, [0, 0, 255]), (80.0, [0, 0, 255]), (-80.0, [255, 0, 0])] {
            assert!(alike(seen(&strip, up(degrees)), colour), "{degrees}: {:?}", seen(&strip, up(degrees)));
        }
        // Any shape and size will do.
        for (w, h) in [(1, 1), (3, 700), (1500, 40)] {
            std::fs::write(dir.path().join("odd.png"), png(w, h, |_, _| [9, 200, 9, 255])).unwrap();
            read(dir.path(), &SkyLayer::own(LayerKind::Dome, Made::Picture("odd.png".into()))).unwrap();
        }
    }

    #[test]
    fn colours_go_from_top_to_horizon_to_below_and_are_recoloured() {
        let (top, horizon, below) = ([20, 40, 200], [250, 180, 90], [60, 60, 60]);
        let mut layer = SkyLayer::own(LayerKind::Dome, Made::Gradient { top, horizon, below });
        let sky = read(Path::new(""), &layer).unwrap();
        for (to, colour) in [([0.01, 1.0, 0.02], top), ([0.4, 0.001, 0.5], horizon), ([0.01, -1.0, 0.02], below)] {
            assert!(alike(seen(&sky, to), colour), "{to:?}: {:?}", seen(&sky, to));
        }
        let look = sky[0].look;
        assert!(!look.translucent && !look.fogged && sky.len() == 1, "{look:?}");
        layer.adjust = Some(Adjust { saturation: 0.0, ..Adjust::default() });
        let [r, g, b, _] = seen(&read(Path::new(""), &layer).unwrap(), [0.4, 0.001, 0.5]);
        assert!(r.abs_diff(g) < 9 && g.abs_diff(b) < 9, "{r} {g} {b}");
    }

    #[test]
    fn a_file_that_is_not_there_or_not_whole_is_named() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bad.png"), b"no picture").unwrap();
        std::fs::write(dir.path().join("bad.glb"), b"no model").unwrap();
        for made in [Made::Picture("gone.png".into()), Made::Picture("bad.png".into()), Made::Model("gone.glb".into()), Made::Model("bad.glb".into()), Made::Picture("../bad.png".into())] {
            let error = read(dir.path(), &SkyLayer::own(LayerKind::Dome, made.clone())).err().unwrap();
            assert!(error.contains(made.file().unwrap()), "{error}");
        }
    }
}
