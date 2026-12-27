//! Placed objects of a generated layout (retail models and `.glb` scenery)
//! as one kind of thing for the Track tab: ids, the asset each draws,
//! picking, arrow-key steps, the track folder's `.glb` files.

use crate::camera::V3;
use gx_project::scenery::PreviewTriangle;
use gx_track::layout::Layout;
use std::collections::HashMap;
use std::sync::Arc;

/// A placed object: index into `layout.retail_scenery` or `layout.scenery`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectId {
    Retail(usize),
    Glb(usize),
}

/// What an object draws: a retail stage model or a `.glb` path (relative
/// to the track folder).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Asset {
    Retail { stage: u8, model: String },
    Glb(String),
}

impl Asset {
    pub fn label(&self) -> String {
        match self {
            Asset::Retail { stage: 0, model } => match model.split_once('/') {
                Some((stem, name)) => format!("{name} ({stem})"),
                None => model.clone(),
            },
            Asset::Retail { stage, model } => format!("{model} ({})", crate::asset_browser::stage_label(*stage)),
            Asset::Glb(path) => path.clone(),
        }
    }
}

/// Every object id of `layout`, retail first.
pub fn object_ids(layout: &Layout) -> Vec<ObjectId> {
    (0..layout.retail_scenery.len()).map(ObjectId::Retail).chain((0..layout.scenery.len()).map(ObjectId::Glb)).collect()
}

/// The asset, position, yaw, scale and hidden flag of `id`.
pub fn object_asset(layout: &Layout, id: ObjectId) -> Option<(Asset, [f32; 3], f32, f32, bool)> {
    match id {
        ObjectId::Retail(k) => layout
            .retail_scenery
            .get(k)
            .map(|m| (Asset::Retail { stage: m.stage, model: m.model.clone() }, m.position, m.yaw, m.scale, m.hidden)),
        ObjectId::Glb(k) => layout.scenery.get(k).map(|s| (Asset::Glb(s.model.clone()), s.position, s.yaw, s.scale, false)),
    }
}

/// The vertical pitch angle (degrees) of `id`.
pub fn object_pitch(layout: &Layout, id: ObjectId) -> f32 {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map_or(0.0, |m| m.pitch),
        ObjectId::Glb(k) => layout.scenery.get(k).map_or(0.0, |s| s.pitch),
    }
}

/// The roll angle (degrees) of `id`.
pub fn object_roll(layout: &Layout, id: ObjectId) -> f32 {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map_or(0.0, |m| m.roll),
        ObjectId::Glb(k) => layout.scenery.get(k).map_or(0.0, |s| s.roll),
    }
}

/// The effective `[x, y, z]` scale of `id`.
pub fn object_scale_xyz(layout: &Layout, id: ObjectId) -> [f32; 3] {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map_or([1.0; 3], |m| m.effective_scale()),
        ObjectId::Glb(k) => layout.scenery.get(k).map_or([1.0; 3], |s| s.effective_scale()),
    }
}

/// Möller–Trumbore: distance along `dir` (unit) to `tri`, both faces.
pub fn ray_triangle(origin: V3, dir: V3, tri: &[V3; 3]) -> Option<f32> {
    use crate::camera::{cross, dot, sub};
    let (e1, e2) = (sub(tri[1], tri[0]), sub(tri[2], tri[0]));
    let p = cross(dir, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = sub(origin, tri[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e1);
    let v = dot(dir, q) / det;
    let t = dot(e2, q) / det;
    ((0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && t > 1e-4).then_some(t)
}

/// The nearest visible object the ray meets, with its distance.
pub fn pick_object(layout: &Layout, meshes: &HashMap<Asset, Arc<Vec<PreviewTriangle>>>, origin: V3, dir: V3) -> Option<(ObjectId, f32)> {
    object_ids(layout)
        .into_iter()
        .filter_map(|id| {
            let (asset, position, yaw, _scale, hidden) = object_asset(layout, id)?;
            if hidden {
                return None;
            }
            let mesh = meshes.get(&asset)?;
            let pitch = object_pitch(layout, id);
            let roll = object_roll(layout, id);
            let scale_xyz = object_scale_xyz(layout, id);
            crate::asset_browser::placed_tris_full(mesh, position, [pitch, yaw, roll], scale_xyz, None)
                .iter()
                .filter_map(|tri| ray_triangle(origin, dir, &tri.v))
                .min_by(f32::total_cmp)
                .map(|t| (id, t))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Preview triangles of a `.glb`, relative to its bottom centre, coloured
/// with its texture's average colour.
pub fn glb_preview(bytes: &[u8]) -> Result<Vec<PreviewTriangle>, String> {
    let mesh = gx_formats::glb::parse_glb(bytes).map_err(|e| e.to_string())?;
    let colour = gx_formats::texture::decode_png(&mesh.texture_png)
        .ok()
        .filter(|image| !image.rgba.is_empty())
        .map(|image| {
            let n = (image.rgba.len() / 4) as u64;
            let mut sum = [0u64; 3];
            for px in image.rgba.as_chunks::<4>().0 {
                for k in 0..3 {
                    sum[k] += u64::from(px[k]);
                }
            }
            sum.map(|s| (s / n.max(1)) as u8)
        })
        .unwrap_or([160, 160, 160]);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in &mesh.vertices {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    let pivot = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    let at = |i: u32| -> Option<[f32; 3]> {
        let v = mesh.vertices.get(i as usize)?;
        Some([v[0] - pivot[0], v[1] - pivot[1], v[2] - pivot[2]])
    };
    mesh.triangles
        .iter()
        .map(|t| Some(([at(t[0])?, at(t[1])?, at(t[2])?], colour)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "a triangle names a missing vertex".to_string())
}

/// Textured preview submesh of a `.glb`, relative to its bottom centre, using
/// its embedded PNG texture and UVs.
pub fn glb_textured_preview(bytes: &[u8]) -> Result<Vec<gx_project::scenery::TexturedSubmesh>, String> {
    let mesh = gx_formats::glb::parse_glb(bytes).map_err(|e| e.to_string())?;
    let (rgba, width, height) = gx_formats::texture::decode_png(&mesh.texture_png)
        .ok()
        .filter(|img| img.width > 0 && img.height > 0 && !img.rgba.is_empty())
        .map(|img| (img.rgba, img.width, img.height))
        .unwrap_or_else(|| (vec![168, 174, 186, 255], 1, 1));
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for v in &mesh.vertices {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    let pivot = [(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0];
    let vtx = |i: u32| -> Option<([f32; 3], [f32; 2])> {
        let p = mesh.vertices.get(i as usize)?;
        Some(([p[0] - pivot[0], p[1] - pivot[1], p[2] - pivot[2]], [p[6], p[7]]))
    };
    let triangles = mesh
        .triangles
        .iter()
        .map(|t| Some([vtx(t[0])?, vtx(t[1])?, vtx(t[2])?]))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| "a triangle names a missing vertex".to_string())?;
    Ok(vec![gx_project::scenery::TexturedSubmesh { rgba, width, height, triangles }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_track::layout::{PlacedModel, Scenery};

    fn layout_with_objects() -> Layout {
        let mut l: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        l.scenery = vec![Scenery { model: "art/box.glb".into(), position: [100.0, 0.0, -50.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, bake_collision: false, behavior: Default::default() }];
        l.retail_scenery = vec![PlacedModel { stage: 25, model: "SAN_BIG_GATE".into(), position: [0.0, 0.0, -300.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 2.0, scale_xyz: None, behavior: Default::default(), hidden: false }];
        l
    }

    #[test]
    fn a_junk_glb_preview_is_an_error() {
        assert!(glb_preview(b"glTF junk").is_err());
        assert!(glb_preview(&[]).is_err());
    }

    #[test]
    fn a_ray_hits_the_nearest_placed_object_and_skips_hidden_ones() {
        let mut layout = layout_with_objects();
        // A 10-unit wall facing +z at the pivot of each object.
        let wall: Vec<PreviewTriangle> = vec![([[-5.0, 0.0, 0.0], [5.0, 0.0, 0.0], [0.0, 10.0, 0.0]], [1, 2, 3])];
        let mut meshes = HashMap::new();
        meshes.insert(Asset::Glb("art/box.glb".into()), Arc::new(wall.clone()));
        meshes.insert(Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() }, Arc::new(wall));
        // From z = +100 looking down -z at x = 0, y = 4: the gate (scale 2) at z = -300.
        let (id, t) = pick_object(&layout, &meshes, [0.0, 4.0, 100.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(id, ObjectId::Retail(0));
        assert!((t - 400.0).abs() < 1e-3);
        // At x = 100 the box is hit first.
        assert_eq!(pick_object(&layout, &meshes, [100.0, 4.0, 100.0], [0.0, 0.0, -1.0]).unwrap().0, ObjectId::Glb(0));
        layout.retail_scenery[0].hidden = true;
        assert_eq!(pick_object(&layout, &meshes, [0.0, 4.0, 100.0], [0.0, 0.0, -1.0]), None, "hidden objects are not picked");
        assert_eq!(ray_triangle([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], &[[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]]), None, "behind the ray");
    }
}
