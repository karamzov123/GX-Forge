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
    /// One of the in-game course's own ([`Layout::course_object`]).
    Course(usize),
}

/// What can be changed about an object's place, whatever kind it is.
pub struct Place<'a> {
    pub position: &'a mut [f32; 3],
    pub yaw: &'a mut f32,
    pub pitch: &'a mut f32,
    pub roll: &'a mut f32,
    pub scale: &'a mut f32,
    pub scale_xyz: &'a mut Option<[f32; 3]>,
}

/// `[pitch, yaw, roll]` turned `degrees` more about the world's `axis`, which
/// is one of ±x, ±y and ±z. The angles build on each other, so for an object
/// that is turned already this is not one of them plus `degrees`.
pub fn turned(angles: [f32; 3], axis: V3, degrees: f32) -> [f32; 3] {
    use gx_track::curve::{euler_zyx, mul, rotation_zyx};
    let [pitch, yaw, roll] = angles;
    if axis[1] != 0.0 && pitch == 0.0 && roll == 0.0 {
        return [pitch, yaw + axis[1] * degrees, roll];
    }
    let more = rotation_zyx(axis.map(|a| f64::from(a * degrees)));
    let [x, y, z] = euler_zyx(mul(more, rotation_zyx(angles.map(f64::from))));
    // The same place can be said in two ways: the one nearer to upright.
    // (Rounded, or many small steps would add up to crooked numbers.)
    let wrap = |a: f64| (a + 180.0).rem_euclid(360.0) - 180.0;
    let ways = [[x, y, z], [x + 180.0, 180.0 - y, z + 180.0]].map(|way| way.map(|a| (wrap(a) * 1000.0).round() / 1000.0));
    let tipped = |way: &[f64; 3]| way[0].abs() + way[2].abs();
    let best = if tipped(&ways[1]) < tipped(&ways[0]) { ways[1] } else { ways[0] };
    best.map(|a| a as f32 + 0.0)
}

/// Change where `id` is, if it is there.
pub fn change_place(layout: &mut Layout, id: ObjectId, change: impl FnOnce(Place)) {
    macro_rules! place {
        ($m:expr) => {
            Place { position: &mut $m.position, yaw: &mut $m.yaw, pitch: &mut $m.pitch, roll: &mut $m.roll, scale: &mut $m.scale, scale_xyz: &mut $m.scale_xyz }
        };
    }
    match id {
        ObjectId::Retail(k) => {
            if let Some(m) = layout.retail_scenery.get_mut(k) {
                change(place!(m));
            }
        }
        ObjectId::Glb(k) => {
            if let Some(m) = layout.scenery.get_mut(k) {
                change(place!(m));
            }
        }
        ObjectId::Course(k) => {
            layout.change_course_object(k, |place| {
                let [pitch, yaw, roll] = &mut place.rotation;
                let (mut scale, mut each) = (place.scale[0], None);
                change(Place { position: &mut place.position, yaw, pitch, roll, scale: &mut scale, scale_xyz: &mut each });
                if let Some(each) = each {
                    place.scale = each;
                } else if scale != place.scale[0] {
                    let times = scale / place.scale[0];
                    place.scale = place.scale.map(|s| s * times);
                }
            });
        }
    }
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
            Asset::Retail { stage, .. } => format!("{} ({})", self.title(), crate::asset_browser::stage_label(*stage)),
            Asset::Glb(_) => self.title(),
        }
    }

    /// Its name alone: the one the user gave it, else the disc's in words
    /// (a file: its path).
    pub fn title(&self) -> String {
        let given = crate::names::card(&self.key()).name;
        if !given.is_empty() {
            return given;
        }
        match self {
            Asset::Retail { model, .. } => crate::names::in_words(model),
            Asset::Glb(path) => path.clone(),
        }
    }

    /// What it is known by in the settings and in `names.json`.
    pub fn key(&self) -> String {
        match self {
            Asset::Glb(path) => format!("glb:{path}"),
            Asset::Retail { stage, model } => format!("retail:{stage}:{model}"),
        }
    }
}

/// Every object id of `layout`, retail first.
pub fn object_ids(layout: &Layout) -> Vec<ObjectId> {
    (0..layout.retail_scenery.len()).map(ObjectId::Retail).chain((0..layout.scenery.len()).map(ObjectId::Glb)).collect()
}

/// The in-game course's own objects that are known, as [`object_ids`].
pub fn course_ids(layout: &Layout) -> Vec<ObjectId> {
    (0..layout.course.as_ref().map_or(0, |c| c.known.0.len())).map(ObjectId::Course).collect()
}

/// The asset, position, yaw, scale and hidden flag of `id`.
pub fn object_asset(layout: &Layout, id: ObjectId) -> Option<(Asset, [f32; 3], f32, f32, bool)> {
    match id {
        ObjectId::Retail(k) => layout
            .retail_scenery
            .get(k)
            .map(|m| (Asset::Retail { stage: m.stage, model: m.model.clone() }, m.position, m.yaw, m.scale, m.hidden)),
        ObjectId::Glb(k) => layout.scenery.get(k).map(|s| (Asset::Glb(s.model.clone()), s.position, s.yaw, s.scale, false)),
        ObjectId::Course(k) => layout.course_object(k).map(|(o, at)| {
            let stage = layout.course.as_ref().map_or(0, |c| c.stage);
            (Asset::Retail { stage, model: o.name.clone() }, at.position, at.rotation[1], at.scale[0], at.hidden)
        }),
    }
}

/// The vertical pitch angle (degrees) of `id`.
pub fn object_pitch(layout: &Layout, id: ObjectId) -> f32 {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map_or(0.0, |m| m.pitch),
        ObjectId::Glb(k) => layout.scenery.get(k).map_or(0.0, |s| s.pitch),
        ObjectId::Course(k) => layout.course_object(k).map_or(0.0, |o| o.1.rotation[0]),
    }
}

/// The roll angle (degrees) of `id`.
pub fn object_roll(layout: &Layout, id: ObjectId) -> f32 {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map_or(0.0, |m| m.roll),
        ObjectId::Glb(k) => layout.scenery.get(k).map_or(0.0, |s| s.roll),
        ObjectId::Course(k) => layout.course_object(k).map_or(0.0, |o| o.1.rotation[2]),
    }
}

/// The effective `[x, y, z]` scale of `id`.
pub fn object_scale_xyz(layout: &Layout, id: ObjectId) -> [f32; 3] {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map_or([1.0; 3], |m| m.effective_scale()),
        ObjectId::Glb(k) => layout.scenery.get(k).map_or([1.0; 3], |s| s.effective_scale()),
        ObjectId::Course(k) => layout.course_object(k).map_or([1.0; 3], |o| o.1.scale),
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

/// Where an object is drawn: its place, `[pitch, yaw, roll]` in degrees and
/// its size along each axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: V3,
    pub angles: [f32; 3],
    pub scale: [f32; 3],
}

impl Pose {
    /// What takes a point of the model to its place in the world.
    pub fn transform(&self) -> impl Fn(V3) -> V3 + use<> {
        let Pose { position, angles, scale } = *self;
        let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(|a| a.to_radians().sin_cos());
        move |v| {
            let (x, y, z) = (v[0] * scale[0], v[1] * scale[1], v[2] * scale[2]);
            let (px, py, pz) = (x, cx * y - sx * z, sx * y + cx * z);
            let (yx, yy, yz) = (cy * px + sy * pz, py, -sy * px + cy * pz);
            [position[0] + cz * yx - sz * yy, position[1] + sz * yx + cz * yy, position[2] + yz]
        }
    }
}

/// The course's own object `k` as a placed model that looks the same.
pub fn course_model(layout: &Layout, k: usize) -> Option<gx_track::layout::PlacedModel> {
    let stage = layout.course.as_ref()?.stage;
    let (object, place) = layout.course_object(k)?;
    let [pitch, yaw, roll] = place.rotation;
    Some(gx_track::layout::PlacedModel {
        stage,
        model: object.name.clone(),
        position: place.position,
        yaw,
        pitch,
        roll,
        scale: place.scale[0],
        scale_xyz: Some(place.scale),
        behavior: Default::default(),
        hidden: false,
    })
}

/// Whether `id` moves by itself: keyframes or the wobble (retail models
/// only; a `.glb` is built into the road's own model).
pub fn object_moves(layout: &Layout, id: ObjectId) -> bool {
    match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).is_some_and(|m| !m.hidden && (m.behavior.wobbles || (m.behavior.animation.enabled && !m.behavior.animation.keyframes.is_empty()))),
        ObjectId::Glb(_) | ObjectId::Course(_) => false,
    }
}

/// Where `id` is at `frame` of its animation (`None`: where it was put).
pub fn object_pose(layout: &Layout, id: ObjectId, frame: Option<f32>) -> Option<Pose> {
    let (_, position, yaw, _, _) = object_asset(layout, id)?;
    let mut pose = Pose { position, angles: [object_pitch(layout, id), yaw, object_roll(layout, id)], scale: object_scale_xyz(layout, id) };
    if let (Some(frame), ObjectId::Retail(k)) = (frame, id)
        && object_moves(layout, id)
    {
        let behavior = &layout.retail_scenery[k].behavior;
        if behavior.animation.enabled && !behavior.animation.keyframes.is_empty() {
            let key = behavior.animation.sample(frame);
            for a in 0..3 {
                pose.position[a] += key.offset[a];
                pose.angles[a] += key.rot_deg[a];
                pose.scale[a] *= key.scale[a];
            }
        }
        if behavior.wobbles {
            let sway = (frame * 0.12).sin() * 6.0;
            pose.angles[0] += sway;
            pose.angles[2] += sway * 0.5;
        }
    }
    Some(pose)
}

/// The nearest visible object the ray meets, with its distance. `frame` is
/// the one the objects are drawn at (see [`object_pose`]).
pub fn pick_object(layout: &Layout, meshes: &HashMap<Asset, Arc<Vec<PreviewTriangle>>>, frame: Option<f32>, origin: V3, dir: V3) -> Option<(ObjectId, f32)> {
    object_ids(layout)
        .into_iter()
        .filter_map(|id| {
            let (asset, .., hidden) = object_asset(layout, id)?;
            if hidden {
                return None;
            }
            let mesh = meshes.get(&asset)?;
            let pose = object_pose(layout, id, frame)?;
            crate::asset_browser::placed_tris_full(mesh, pose.position, pose.angles, pose.scale, None)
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
    Ok(vec![gx_project::scenery::TexturedSubmesh { rgba: Arc::new(rgba), width, height, triangles, look: gx_formats::gcmf::SubmeshLook { translucent: false, added: false, by_alpha: true, two_sided: true, fogged: true, alpha: 255 }, over: [1.0; 4] }])
}

/// How fast the layout has the textures of `id` move (0: as its model says).
/// (A `.glb` is part of the track's own mesh in a build: it cannot.)
pub fn own_speed(layout: &Layout, id: ObjectId) -> [f32; 2] {
    let behavior = match id {
        ObjectId::Retail(k) => layout.retail_scenery.get(k).map(|p| &p.behavior),
        _ => None,
    };
    behavior.filter(|b| b.has_uv_scroll()).map_or([0.0; 2], |b| b.uv_scroll)
}

/// A `.glb` as it is drawn in the map.
pub fn glb_drawn(bytes: &[u8]) -> Result<gx_project::road_art::GameMesh, String> {
    use gx_formats::gcmf::{DrawnLayer, DrawnMaterial, DrawnVertex, SUBMESH_DOUBLE_SIDED};
    let mesh = glb_textured_preview(bytes)?.remove(0);
    let translucent = crate::game_view::has_partial_alpha(&mesh.rgba);
    // (One texture, repeated both ways.)
    let layers = vec![DrawnLayer { texture: 0, flags: 0x14, strength: 0, blend: 0 }];
    let triangle = |t: &[([f32; 3], [f32; 2]); 3]| {
        use crate::camera::{cross, norm, sub};
        let normal = norm(cross(sub(t[1].0, t[0].0), sub(t[2].0, t[0].0)));
        t.map(|(position, uv)| DrawnVertex { position, normal, tangents: [[0.0; 3]; 2], color: [255; 4], uv: [uv, [0.0; 2], [0.0; 2]] })
    };
    Ok(gx_project::road_art::GameMesh {
        material: DrawnMaterial { flags: SUBMESH_DOUBLE_SIDED, color: [255; 4], alpha: 255, blend: 0, translucent, layers },
        triangles: mesh.triangles.iter().map(triangle).collect(),
        textures: vec![Some(Arc::new(gx_formats::texture::RgbaImage { width: mesh.width, height: mesh.height, rgba: Arc::unwrap_or_clone(mesh.rgba) }))],
        speeds: [[0.0; 2]; 4],
    })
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
        let (id, t) = pick_object(&layout, &meshes, None, [0.0, 4.0, 100.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(id, ObjectId::Retail(0));
        assert!((t - 400.0).abs() < 1e-3);
        // At x = 100 the box is hit first.
        assert_eq!(pick_object(&layout, &meshes, None, [100.0, 4.0, 100.0], [0.0, 0.0, -1.0]).unwrap().0, ObjectId::Glb(0));
        layout.retail_scenery[0].hidden = true;
        assert_eq!(pick_object(&layout, &meshes, None, [0.0, 4.0, 100.0], [0.0, 0.0, -1.0]), None, "hidden objects are not picked");
        assert_eq!(ray_triangle([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], &[[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [0.0, 1.0, 0.0]]), None, "behind the ray");
    }
}
