//! Game models drawn by the game's own material rules: up to three texture
//! layers, each with its own coordinates and its own way of joining the ones
//! before it, reflections, and any blend (decomp `avmaterial.c`). Drawn over
//! [`crate::gl_view`]'s scene, into its depth, or alone.
//!
//! Not drawn: refraction (material flag `0x200`), which the game never
//! switches on either, and what a venue's own code does to its materials.

use crate::camera::Camera;
use crate::gl_view::AtmosphereGl;
use eframe::egui;
use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use gx_formats::gcmf::{DrawnLayer, DrawnMaterial, DrawnVertex, SUBMESH_DOUBLE_SIDED, SUBMESH_UNLIT};
use gx_formats::texture::RgbaImage;
use gx_project::road_art::GameMesh;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The scene's depth range ([`crate::gl_view`]).
const NEAR: f32 = 2.0;
const FAR: f32 = 200_000.0;
const GL_TEXTURE_MAX_ANISOTROPY_EXT: u32 = 0x84FE;
/// Floats per vertex: position, normal, colour, three texture coordinates;
/// with a bump map two more directions.
const STRIDE: usize = 16;
const BUMPED: usize = 22;
const PARTS: [(u32, i32); 8] = [(0, 3), (1, 3), (2, 4), (3, 2), (4, 2), (5, 2), (6, 3), (7, 3)];

// Material flags (`gcmf::DrawnMaterial::flags`).
const NO_FOG: u32 = 0x4;
const OWN_COLOR: u32 = 0x8;
const UNTEXTURED: u32 = 0x80;
const OWN_SOURCE: u32 = 0x20;
const OWN_DEST: u32 = 0x40;
const VERTEX_COLOR: u32 = 0x100;

// Layer flags (`gcmf::DrawnLayer::flags`).
const BUMP: u32 = 0x2;
const MOVED: u32 = 0x2_0000;

/// How a mesh is drawn, beside its own material.
#[derive(Clone, Copy)]
pub struct How {
    /// How many times as bright.
    pub bright: f32,
    /// Unlit whatever its material says.
    pub unlit: bool,
    /// Part of the sky: the light to work by does not fall on it.
    pub sky: bool,
    /// How fast its textures move, when not as the mesh says.
    pub speeds: Option<[[f32; 2]; 4]>,
}

impl Default for How {
    fn default() -> Self {
        Self { bright: 1.0, unlit: false, sky: false, speeds: None }
    }
}

/// Whether some of `rgba`'s pixels are half seen through.
pub fn has_partial_alpha(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|p| p[3] < 250)
}

/// One mesh made ready.
struct Packed {
    material: DrawnMaterial,
    textures: Vec<Option<Arc<RgbaImage>>>,
    bytes: Vec<u8>,
    bright: f32,
    sky: bool,
    speeds: [[f32; 2]; 4],
}

fn stride(material: &DrawnMaterial) -> usize {
    if material.layers.iter().any(|l| l.flags & BUMP != 0) { BUMPED } else { STRIDE }
}

/// How far a layer's texture has moved after `seconds` (`avmaterial.c`: a
/// picture goes by the matrix its blend word names, an alpha mask by the
/// first).
fn shifted(layer: &DrawnLayer, speeds: &[[f32; 2]; 4], seconds: f64) -> [f32; 2] {
    if layer.flags & MOVED == 0 || layer.flags & 0x3 != 0 {
        return [0.0; 2];
    }
    let matrix = if layer.flags & 0x2000 != 0 { 0 } else { layer.blend >> 8 & 3 };
    // (Two whole turns: a mirrored texture is the same again after two.)
    speeds[matrix as usize].map(|speed| (f64::from(speed) * seconds).rem_euclid(2.0) as f32)
}

/// Meshes made ready for the GPU (on any thread).
#[derive(Default)]
pub struct Prepared(Vec<Packed>);

impl Prepared {
    /// `mesh` once for each of `places`, as `how` says.
    pub fn add<F: Fn(DrawnVertex) -> DrawnVertex>(&mut self, mesh: &GameMesh, how: How, places: impl ExactSizeIterator<Item = F>) {
        let stride = stride(&mesh.material);
        let mut bytes = Vec::with_capacity(places.len() * mesh.triangles.len() * 3 * stride * 4);
        for at in places {
            for v in mesh.triangles.iter().flatten().map(|v| at(*v)) {
                let floats = v.position.into_iter().chain(v.normal).chain(v.color.map(|c| f32::from(c) / 255.0)).chain(v.uv.into_iter().flatten()).chain(v.tangents.into_iter().flatten()).take(stride);
                floats.for_each(|f| bytes.extend_from_slice(&f.to_ne_bytes()));
            }
        }
        if !bytes.is_empty() {
            let mut material = mesh.material.clone();
            material.flags |= if how.unlit { SUBMESH_UNLIT } else { 0 };
            self.0.push(Packed { material, textures: mesh.textures.clone(), bytes, bright: how.bright, sky: how.sky, speeds: how.speeds.unwrap_or(mesh.speeds) });
        }
    }

    /// How many meshes and triangles, and whether every number is one.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize, bool) {
        let finite = |p: &Packed| p.bytes.as_chunks::<4>().0.iter().all(|f| f32::from_ne_bytes(*f).is_finite());
        (self.0.len(), self.0.iter().map(|p| p.bytes.len() / stride(&p.material) / 12).sum(), self.0.iter().all(finite))
    }

    /// Whether any texture moves.
    pub fn moves(&self) -> bool {
        self.0.iter().any(|p| p.material.layers.iter().any(|l| shifted(l, &p.speeds, 0.1) != [0.0; 2]))
    }

    /// In the order they are drawn: solid ones, those seen through, light.
    pub fn sorted(mut self) -> Self {
        self.0.sort_by_key(|p| (p.material.translucent, factors(&p.material).1 == 1));
        self
    }
}

/// `meshes` where they are.
pub fn prepare(meshes: &[GameMesh]) -> Prepared {
    let mut out = Prepared::default();
    for mesh in meshes {
        out.add(mesh, How::default(), std::iter::once(|v| v));
    }
    out.sorted()
}

struct Drawn {
    material: DrawnMaterial,
    textures: Vec<Option<glow::Texture>>,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    count: i32,
    bright: f32,
    sky: bool,
    speeds: [[f32; 2]; 4],
}

/// A picture on the GPU and the ways it repeats there.
type Kept = (Arc<RgbaImage>, u32, glow::Texture);

#[derive(Default)]
struct State {
    program: Option<glow::Program>,
    drawn: Vec<Drawn>,
    pictures: Vec<Kept>,
    failed: bool,
    /// What of [`GameView::set`] is on the GPU.
    key: Option<u64>,
}

/// Shared between the UI thread (new meshes) and the paint callback.
#[derive(Clone, Default)]
pub struct GameView {
    state: Arc<Mutex<State>>,
    pending: Arc<Mutex<Option<(u64, Prepared)>>>,
    moves: Arc<AtomicBool>,
    alone: bool,
}

impl GameView {
    /// One with no scene behind it.
    pub fn alone() -> Self {
        Self { alone: true, ..Self::default() }
    }

    /// Whether any of its textures moves: then it wants to be drawn again.
    pub fn moves(&self) -> bool {
        self.moves.load(Ordering::Relaxed)
    }

    /// Draw `meshes` from now on, known as `key`.
    pub fn set(&self, key: u64, meshes: Prepared) {
        self.moves.store(meshes.moves(), Ordering::Relaxed);
        if let Ok(mut pending) = self.pending.lock() {
            *pending = Some((key, meshes));
        }
    }

    /// Whether what is drawn (or about to be) is `key`.
    pub fn has(&self, key: u64) -> bool {
        let queued = self.pending.lock().ok().and_then(|p| p.as_ref().map(|p| p.0));
        queued.or_else(|| self.state.lock().ok().and_then(|s| s.key)) == Some(key)
    }

    pub fn failed(&self) -> bool {
        self.state.lock().map(|s| s.failed).unwrap_or(true)
    }

    /// Its textures as they are after `seconds`. What the scene hides is
    /// drawn too, faded to `hidden` (0 to 1).
    pub fn callback(&self, rect: egui::Rect, camera: &Camera, atmo: Option<AtmosphereGl>, seconds: f64, hidden: f32) -> egui::PaintCallback {
        let (state, pending, camera) = (self.state.clone(), self.pending.clone(), *camera);
        let look = Look { size: [rect.width(), rect.height()], seconds, hidden, alone: self.alone };
        egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                let (Ok(mut state), Ok(mut pending)) = (state.lock(), pending.lock()) else { return };
                // SAFETY: called by egui_glow on its GL thread with its context current.
                unsafe { paint(painter.gl(), &mut state, pending.take(), &camera, atmo, look) };
            })),
        }
    }
}

/// How a view is painted.
#[derive(Clone, Copy)]
struct Look {
    size: [f32; 2],
    seconds: f64,
    hidden: f32,
    alone: bool,
}

/// The OpenGL factor for a GX one, as a source or as a destination.
fn factor(gx: u32, source: bool) -> u32 {
    match gx {
        0 => glow::ZERO,
        1 => glow::ONE,
        2 => if source { glow::DST_COLOR } else { glow::SRC_COLOR },
        3 => if source { glow::ONE_MINUS_DST_COLOR } else { glow::ONE_MINUS_SRC_COLOR },
        4 => glow::SRC_ALPHA,
        5 => glow::ONE_MINUS_SRC_ALPHA,
        6 => glow::DST_ALPHA,
        _ => glow::ONE_MINUS_DST_ALPHA,
    }
}

/// The source and destination factor of `material`.
fn factors(material: &DrawnMaterial) -> (u32, u32) {
    let own = |bit: u32, shift: u32, usual: u32| if material.flags & bit != 0 { material.blend >> shift & 0xf } else { usual };
    (own(OWN_SOURCE, 0, 4), own(OWN_DEST, 4, 5))
}

unsafe fn upload(gl: &glow::Context, state: &mut State, meshes: Prepared) {
    unsafe {
        for old in state.drawn.drain(..) {
            gl.delete_vertex_array(old.vao);
            gl.delete_buffer(old.vbo);
        }
        // Pictures that are drawn again stay on the GPU.
        let mut before = std::mem::take(&mut state.pictures);
        for Packed { material, textures, bytes, bright, sky, speeds } in meshes.0 {
            let floats_each = stride(&material);
            let count = (bytes.len() / floats_each / 4) as i32;
            let (Ok(vao), Ok(vbo)) = (gl.create_vertex_array(), gl.create_buffer()) else { continue };
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            let mut at = 0;
            for (slot, floats) in PARTS.into_iter().take(if floats_each == BUMPED { 8 } else { 6 }) {
                gl.enable_vertex_attrib_array(slot);
                gl.vertex_attrib_pointer_f32(slot, floats, glow::FLOAT, false, floats_each as i32 * 4, at);
                at += floats * 4;
            }
            let textures = textures.iter().zip(&material.layers).map(|(image, layer)| {
                let image = image.as_ref()?;
                let ways = layer.flags >> 2 & 0xf;
                let same = |kept: &Kept| Arc::ptr_eq(&kept.0, image) && kept.1 == ways;
                if let Some(kept) = state.pictures.iter().find(|kept| same(kept)) {
                    return Some(kept.2);
                }
                let texture = match before.iter().position(same) {
                    Some(k) => before.swap_remove(k).2,
                    None => picture(gl, image, ways)?,
                };
                state.pictures.push((image.clone(), ways, texture));
                Some(texture)
            });
            let textures = textures.collect();
            state.drawn.push(Drawn { material, textures, vao, vbo, count, bright, sky, speeds });
        }
        for (_, _, unused) in before {
            gl.delete_texture(unused);
        }
    }
}

/// `image` on the GPU; `ways` it repeats: across in bits 0-1, down in 2-3.
unsafe fn picture(gl: &glow::Context, image: &RgbaImage, ways: u32) -> Option<glow::Texture> {
    if image.rgba.is_empty() || image.rgba.len() != image.width as usize * image.height as usize * 4 {
        return None;
    }
    unsafe {
        let texture = gl.create_texture().ok()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA as i32, image.width as i32, image.height as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(&image.rgba)));
        gl.generate_mipmap(glow::TEXTURE_2D);
        let way = |bits: u32| match bits & 3 {
            1 => glow::REPEAT,
            2 => glow::MIRRORED_REPEAT,
            _ => glow::CLAMP_TO_EDGE,
        } as i32;
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, way(ways));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, way(ways >> 2));
        gl.tex_parameter_f32(glow::TEXTURE_2D, GL_TEXTURE_MAX_ANISOTROPY_EXT, 8.0);
        // (Not every renderer has it.)
        let _ = gl.get_error();
        Some(texture)
    }
}

unsafe fn paint(gl: &glow::Context, state: &mut State, new: Option<(u64, Prepared)>, camera: &Camera, atmo: Option<AtmosphereGl>, look: Look) {
    let Look { size, seconds, hidden, alone } = look;
    if state.failed {
        return;
    }
    if state.program.is_none() {
        match unsafe { setup(gl) } {
            Ok(program) => state.program = Some(program),
            Err(error) => {
                eprintln!("gx-editor: the game's materials can't be drawn: {error}");
                state.failed = true;
                return;
            }
        }
    }
    let Some(program) = state.program else { return };
    unsafe {
        if let Some((key, new)) = new {
            upload(gl, state, new);
            state.key = Some(key);
        }
        gl.use_program(Some(program));
        let uniform = |name: &str| gl.get_uniform_location(program, name);
        let (forward, right, up) = camera.basis();
        let t = (camera.fov_y / 2.0).tan();
        gl.uniform_3_f32_slice(uniform("u_eye").as_ref(), &camera.eye());
        gl.uniform_3_f32_slice(uniform("u_right").as_ref(), &right);
        gl.uniform_3_f32_slice(uniform("u_up").as_ref(), &up);
        gl.uniform_3_f32_slice(uniform("u_fwd").as_ref(), &forward);
        gl.uniform_2_f32(uniform("u_scale").as_ref(), size[1] / size[0].max(1.0) / t, 1.0 / t);
        gl.uniform_2_f32(uniform("u_depth").as_ref(), (FAR + NEAR) / (FAR - NEAR), -2.0 * FAR * NEAR / (FAR - NEAR));
        let game_lit = atmo.is_some_and(|a| a.game_lighting);
        let (ambient, fog_color, fog) = atmo.map_or(([1.0; 3], [0.0; 3], [0.0, 1.0, 0.0]), |a| (a.ambient_tint, a.fog_color, [a.fog_start, a.fog_end, if a.fog_enabled { f32::from(a.fog_type) } else { 0.0 }]));
        gl.uniform_3_f32_slice(uniform("u_ambient").as_ref(), &ambient);
        gl.uniform_3_f32_slice(uniform("u_fog_color").as_ref(), &fog_color);
        gl.uniform_3_f32_slice(uniform("u_fog").as_ref(), &fog);
        gl.uniform_1_f32(uniform("u_game_lit").as_ref(), if game_lit { 1.0 } else { 0.0 });
        // The course's light, as the game has it.
        let light = atmo.map_or_else(|| gx_track::atmosphere::light_for_slot(0), |a| a.light);
        let colour = |c: [u8; 3]| c.map(|v| f32::from(v) / 255.0);
        gl.uniform_3_f32_slice(uniform("u_dark").as_ref(), &colour(light.ambient));
        gl.uniform_3_f32_slice(uniform("u_sun").as_ref(), &colour(light.color));
        let [x, y, z] = light.place;
        gl.uniform_4_f32(uniform("u_place").as_ref(), x, y, z, light.lamp.unwrap_or(-1.0));
        for k in 0..3 {
            gl.uniform_1_i32(uniform(&format!("u_tex{k}")).as_ref(), k);
        }
        if alone {
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
        }
        gl.enable(glow::DEPTH_TEST);
        gl.enable(glow::BLEND);
        gl.front_face(glow::CCW);
        gl.cull_face(glow::BACK);
        // Toward the eye a little: the scene's flat road lies in the same plane.
        gl.enable(glow::POLYGON_OFFSET_FILL);
        gl.polygon_offset(-1.0, -1.0);
        let layers: Vec<_> = (0..3).map(|k| (uniform(&format!("u_layer{k}")), uniform(&format!("u_from{k}")), uniform(&format!("u_moved{k}")))).collect();
        let (base, fade, options, bright) = (uniform("u_base"), uniform("u_fade"), uniform("u_options"), uniform("u_bright"));
        // What lies behind the scene first, faded: what is in front goes over it.
        for behind in [true, false] {
            if behind && hidden <= 0.0 {
                continue;
            }
            gl.depth_func(if behind { glow::GREATER } else { glow::LEQUAL });
            gl.uniform_1_f32(fade.as_ref(), if behind { hidden } else { 1.0 });
            for drawn in &state.drawn {
                let m = &drawn.material;
                let (source, dest) = factors(m);
                if behind && (source, dest) != (4, 5) {
                    continue;
                }
                gl.depth_mask(!behind && !m.translucent);
                gl.blend_func_separate(factor(source, true), factor(dest, false), glow::ZERO, glow::ONE);
                if m.flags & SUBMESH_DOUBLE_SIDED != 0 { gl.disable(glow::CULL_FACE) } else { gl.enable(glow::CULL_FACE) }
                let own = if m.flags & (OWN_COLOR | UNTEXTURED) != 0 { m.color.map(|c| f32::from(c) / 255.0) } else { [1.0; 4] };
                gl.uniform_4_f32(base.as_ref(), own[0], own[1], own[2], f32::from(m.alpha) / 255.0);
                gl.uniform_1_f32(bright.as_ref(), drawn.bright);
                let on = |yes: bool| if yes { 1.0 } else { 0.0 };
                gl.uniform_3_f32(options.as_ref(), on(m.flags & SUBMESH_UNLIT != 0 || (drawn.sky && !game_lit)), on(m.flags & VERTEX_COLOR != 0), on(m.flags & NO_FOG == 0 && dest != 1));
                for (k, (how, from, moved)) in layers.iter().enumerate() {
                    let texture = drawn.textures.get(k).copied().flatten();
                    let layer = m.layers.get(k).filter(|_| texture.is_some());
                    gl.active_texture(glow::TEXTURE0 + k as u32);
                    gl.bind_texture(glow::TEXTURE_2D, texture);
                    let [kind, color, alpha, strength] = layer.map_or([0.0; 4], how_joined);
                    gl.uniform_4_f32(how.as_ref(), kind, color, alpha, strength);
                    let [x, y] = layer.map_or([0.0; 2], |l| shifted(l, &drawn.speeds, seconds));
                    gl.uniform_2_f32(moved.as_ref(), x, y);
                    let channel = layer.map_or(0, |l| l.flags >> 18 & 3) as usize;
                    let mut mask = [0.0; 4];
                    mask[channel] = 1.0;
                    gl.uniform_4_f32_slice(from.as_ref(), &mask);
                }
                gl.bind_vertex_array(Some(drawn.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, drawn.count);
            }
        }
        gl.depth_mask(true);
        gl.depth_func(glow::LEQUAL);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::POLYGON_OFFSET_FILL);
        gl.bind_vertex_array(None);
        for k in (0..3).rev() {
            gl.active_texture(glow::TEXTURE0 + k);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
}

/// A layer as the shader takes it: its kind (1 a picture, 2 alpha only, 3 a
/// reflection added, 4 one multiplied, 5 a bump map, 0 none), its colour and alpha mode,
/// its strength.
fn how_joined(layer: &DrawnLayer) -> [f32; 4] {
    let kind = match layer.flags & 0x2003 {
        0 => 1.0,
        kind if kind & 0x2000 != 0 => 2.0,
        kind if kind & BUMP != 0 => 5.0,
        _ if layer.flags & 0x40_0000 != 0 => 4.0,
        _ => 3.0,
    };
    let strength = if layer.flags & 0x10_0000 != 0 { layer.strength } else { 0x80 };
    [kind, (layer.blend & 0xf) as f32, (layer.blend >> 4 & 0xf) as f32, f32::from(strength) / 255.0]
}

unsafe fn setup(gl: &glow::Context) -> Result<glow::Program, String> {
    let version = egui_glow::ShaderVersion::get(gl);
    let new = version.is_new_shader_interface();
    let (attribute, out, into, target, declared, sample) = if new { ("in", "out", "in", "out_color", "out vec4 out_color;", "texture") } else { ("attribute", "varying", "varying", "gl_FragColor", "", "texture2D") };
    let vertex = format!(
        "{}
        {attribute} vec3 a_pos; {attribute} vec3 a_normal; {attribute} vec4 a_color;
        {attribute} vec2 a_uv0; {attribute} vec2 a_uv1; {attribute} vec2 a_uv2; {attribute} vec3 a_across; {attribute} vec3 a_down;
        {out} vec3 v_world; {out} vec3 v_normal; {out} vec4 v_color; {out} vec2 v_uv0; {out} vec2 v_uv1; {out} vec2 v_uv2; {out} float v_depth; {out} vec2 v_bump;
        uniform vec3 u_eye; uniform vec3 u_right; uniform vec3 u_up; uniform vec3 u_fwd;
        uniform vec2 u_scale; uniform vec2 u_depth; uniform vec4 u_place;
        void main() {{
            vec3 d = a_pos - u_eye;
            float depth = dot(d, u_fwd);
            gl_Position = vec4(dot(d, u_right) * u_scale.x, dot(d, u_up) * u_scale.y, depth * u_depth.x + u_depth.y, depth);
            v_world = a_pos; v_normal = a_normal; v_color = a_color; v_uv0 = a_uv0; v_uv1 = a_uv1; v_uv2 = a_uv2; v_depth = depth;
            // How far the bumps' shadow falls (GX_TG_BUMP0).
            vec3 to = normalize((u_place.w < 0.0 ? -u_place.xyz : u_place.xyz - a_pos) + vec3(0.0, 1e-6, 0.0));
            v_bump = vec2(dot(to, a_across), dot(to, a_down));
        }}",
        version.version_declaration()
    );
    let layer = |k: usize| format!("now = joined(now, lit, {sample}(u_tex{k}, u_layer{k}.x > 2.5 && u_layer{k}.x < 4.5 ? ball : v_uv{k} + u_moved{k}) - (u_layer{k}.x > 4.5 ? {sample}(u_tex{k}, v_uv{k} + v_bump) : vec4(0.0)), u_layer{k}, u_from{k});");
    let precision = if version.version_declaration().contains("es") || new { "precision highp float;" } else { "" };
    let fragment = format!(
        "{}
        {precision}
        {into} vec3 v_world; {into} vec3 v_normal; {into} vec4 v_color; {into} vec2 v_uv0; {into} vec2 v_uv1; {into} vec2 v_uv2; {into} float v_depth; {into} vec2 v_bump;
        uniform vec2 u_moved0; uniform vec2 u_moved1; uniform vec2 u_moved2;
        uniform vec3 u_right; uniform vec3 u_up; uniform vec3 u_ambient; uniform vec3 u_fog_color; uniform vec3 u_fog;
        uniform vec3 u_dark; uniform vec3 u_sun; uniform vec4 u_place; uniform float u_game_lit; uniform float u_fade; uniform float u_bright; uniform vec4 u_base; uniform vec3 u_options;
        uniform sampler2D u_tex0; uniform sampler2D u_tex1; uniform sampler2D u_tex2;
        uniform vec4 u_layer0; uniform vec4 u_layer1; uniform vec4 u_layer2;
        uniform vec4 u_from0; uniform vec4 u_from1; uniform vec4 u_from2;
        {declared}
        vec4 joined(vec4 now, vec3 lit, vec4 t, vec4 how, vec4 from) {{
            if (how.x < 0.5) return now;
            if (how.x > 4.5) return vec4(clamp(now.rgb + t.rgb, 0.0, 1.0), now.a);
            if (how.x > 3.5) return vec4(now.rgb * t.rgb, now.a);
            if (how.x > 2.5) return vec4(min(now.rgb + t.rgb * how.w, 1.0), now.a);
            if (how.x > 1.5) return vec4(now.rgb, now.a * dot(t, from));
            vec4 next = now;
            if (how.y < 0.5) next.rgb = now.rgb * t.rgb;
            else if (how.y < 1.5) next.rgb = now.rgb + t.rgb;
            else if (how.y < 2.5) next.rgb = now.rgb - t.rgb;
            else if (how.y > 3.5) next.rgb = mix(now.rgb, t.rgb * lit, t.a);
            if (how.z < 0.5) next.a = now.a * t.a;
            else if (how.z < 1.5) next.a = now.a + t.a;
            else if (how.z < 2.5) next.a = now.a - t.a;
            else if (how.z > 4.5) next.a = 1.0;
            else if (how.z > 3.5) next.a = t.a;
            return clamp(next, 0.0, 1.0);
        }}
        void main() {{
            vec3 n = normalize(v_normal + vec3(0.0, 1e-6, 0.0));
            // Reflections are looked up by the camera's axes alone, as in the game.
            vec2 ball = vec2(0.5 + 0.5 * dot(n, u_right), 0.5 - 0.5 * dot(n, u_up));
            vec4 now = u_options.y > 0.5 ? v_color : u_base;
            if (u_options.x < 0.5) {{
                if (u_game_lit > 0.5) {{
                    vec3 to = u_place.w < 0.0 ? -u_place.xyz : u_place.xyz - v_world;
                    float reach = u_place.w < 0.0 ? 1.0 : 1.0 / (1.0 + u_place.w * length(to));
                    now.rgb *= min(u_dark + u_sun * reach * max(dot(n, normalize(to + vec3(0.0, 1e-6, 0.0))), 0.0), 1.0);
                }} else {{
                    // Enough to work by, on every side.
                    now.rgb *= (0.75 + 0.25 * max(dot(n, normalize(vec3(0.35, 0.85, 0.25))), 0.0)) * mix(vec3(1.0), u_ambient, 0.4);
                }}
            }}
            vec3 lit = now.rgb;
            {}
            {}
            {}
            if (now.a < 0.01) discard;
            now.rgb = min(now.rgb * u_bright, 1.0);
            if (u_options.z > 0.5 && u_fog.z > 0.5) {{
                float t = clamp((v_depth - u_fog.x) / max(u_fog.y - u_fog.x, 1.0), 0.0, 1.0);
                float f = u_fog.z > 4.5 ? 1.0 - exp(-mix(2.8, 5.545, u_game_lit) * t * t) : u_fog.z > 3.5 ? 1.0 - exp(-mix(2.2, 5.545, u_game_lit) * t) : t;
                now.rgb = mix(now.rgb, u_fog_color, min(f, 1.0) * mix(0.85, 1.0, u_game_lit));
            }}
            {target} = vec4(now.rgb, now.a * u_fade);
        }}",
        version.version_declaration(),
        layer(0),
        layer(1),
        layer(2)
    );
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            // (It lives as long as the program.)
            gl.delete_shader(shader);
        }
        for (slot, name) in ["a_pos", "a_normal", "a_color", "a_uv0", "a_uv1", "a_uv2", "a_across", "a_down"].into_iter().enumerate() {
            gl.bind_attrib_location(program, slot as u32, name);
        }
        if new {
            gl.bind_frag_data_location(program, 0, "out_color");
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_formats::gcmf::DrawnLayer;

    #[test]
    fn a_texture_moves_by_the_matrix_its_layer_names() {
        let speeds = [[0.0, -2.0], [0.5, 0.0], [0.0; 2], [3.0, 0.0]];
        let layer = |flags: u32, blend: u32| DrawnLayer { texture: 0, flags, strength: 0, blend };
        assert_eq!(shifted(&layer(MOVED, 0x030), &speeds, 0.25), [0.0, 1.5], "back half a turn");
        assert_eq!(shifted(&layer(MOVED, 0x130), &speeds, 1.0), [0.5, 0.0]);
        assert_eq!(shifted(&layer(MOVED | 0x2000, 0x130), &speeds, 0.25), [0.0, 1.5], "a mask goes by the first");
        for still in [layer(0, 0), layer(MOVED | 1, 0), layer(MOVED | BUMP, 0)] {
            assert_eq!(shifted(&still, &speeds, 0.25), [0.0; 2]);
        }
        // After hours it is still exact.
        assert!((shifted(&layer(MOVED, 0x130), &speeds, 100_001.0)[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn retail_boards_move_and_bumped_roads_have_their_directions() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(std::path::PathBuf::from) else { return };
        let files = gx_project::scenery::StageFiles::read(&iso, 32).unwrap();
        let meshes = gx_project::road_art::StageModels::new(&files).read("C32_ROAD01").unwrap();
        let bumped = meshes.iter().find(|m| stride(&m.material) == BUMPED).expect("a bump map");
        assert!(bumped.triangles.iter().flatten().any(|v| v.tangents.iter().all(|d| d.iter().any(|x| *x != 0.0))));
        let mut drawn = Prepared::default();
        drawn.add(bumped, How::default(), std::iter::once(|v| v));
        assert_eq!((drawn.counts().1, drawn.moves()), (bumped.triangles.len(), false));
        drawn.0[0].material.layers[0].flags |= MOVED;
        drawn.0[0].speeds = [[0.0, 1.0]; 4];
        assert!(drawn.moves());
    }

    #[test]
    fn layers_and_blends_are_read_as_the_game_reads_them() {
        let layer = |flags, blend| DrawnLayer { texture: 0, flags, strength: 0x40, blend };
        assert_eq!(how_joined(&layer(0x790, 0x31)), [1.0, 1.0, 3.0, 128.0 / 255.0], "added, alpha kept");
        assert_eq!(how_joined(&layer(0x27d0, 0x30))[0], 2.0, "a mask");
        assert_eq!(how_joined(&layer(0x10_0795, 0x30)), [3.0, 0.0, 3.0, 64.0 / 255.0], "a reflection with its own strength");
        assert_eq!(how_joined(&layer(0x40_0001, 0))[0], 4.0);
        let mut material = DrawnMaterial { flags: 0, color: [0; 4], alpha: 255, blend: 0x14, translucent: true, layers: vec![] };
        assert_eq!(factors(&material), (4, 5), "the usual ones, whatever it holds");
        material.flags = OWN_SOURCE | OWN_DEST;
        assert_eq!(factors(&material), (4, 1), "added");
    }
}
