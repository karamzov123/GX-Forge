//! High-fidelity textured 3D view (used by both the Texture Preview studio and
//! the 3D track viewport road/barrier overlay): mipmapped + anisotropically
//! filtered repeating textures, alpha/additive TEV blend approximation,
//! directional + hemisphere lighting with road specular sheen, and venue
//! distance fog matching [`crate::gl_view`].

use crate::camera::Camera;
use crate::gl_view::AtmosphereGl;
use eframe::egui;
use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use std::sync::{Arc, Mutex};

const NEAR: f32 = 1.0;
const FAR: f32 = 20_000.0;
/// The track view's own depth range ([`crate::gl_view`]): what is drawn
/// over its scene must share it.
const SCENE_NEAR: f32 = 2.0;
const SCENE_FAR: f32 = 200_000.0;
/// Floats per vertex: position (3), texture coordinate (2), shade (1).
pub const STRIDE: usize = 6;
/// `GL_TEXTURE_MAX_ANISOTROPY_EXT` constant (standard across desktop GL & ANGLE).
const GL_TEXTURE_MAX_ANISOTROPY_EXT: u32 = 0x84FE;

/// Blend mode approximating GameCube GX TEV/blend layers.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BlendMode {
    /// Solid opaque surface (alpha-tested at 0.08).
    #[default]
    Opaque,
    /// Smooth alpha-blended layer (translucent energy barriers, decal overlays).
    AlphaBlend,
    /// Additive glow layer (neon road trim, boost glow strips).
    Additive,
}

/// One mesh: an RGBA8 texture and its triangles' vertices ([`STRIDE`]
/// floats each: x, y, z, u, v, shade 0..1).
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub vertices: Vec<f32>,
    pub blend: BlendMode,
}

#[allow(dead_code)]
impl Batch {
    pub fn opaque(rgba: Vec<u8>, width: u32, height: u32, vertices: Vec<f32>) -> Self {
        Self { rgba, width, height, vertices, blend: BlendMode::Opaque }
    }
}

struct Drawn {
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    texture: glow::Texture,
    count: i32,
    blend: BlendMode,
}

#[derive(Default)]
struct State {
    program: Option<glow::Program>,
    drawn: Vec<Drawn>,
    uploaded: Option<u64>,
    failed: bool,
}

/// Batches waiting for the GPU, with their key.
type Upload = (u64, Vec<Batch>);

/// Shared between the UI thread (new batches) and the paint callback.
#[derive(Clone, Default)]
pub struct TexView {
    state: Arc<Mutex<State>>,
    pending: Arc<Mutex<Option<Upload>>>,
    /// Drawn over the track view's scene, into its depth (see [`TexView::over_scene`]).
    over: bool,
}

impl TexView {
    /// A view drawn right after [`crate::gl_view`]'s scene in the same
    /// rectangle: it keeps the scene's depth, so the scene hides what lies
    /// behind it, and wins where the two lie in the same plane.
    pub fn over_scene() -> Self {
        Self { over: true, ..Self::default() }
    }

    /// Whether `key` is what the GPU holds or is about to.
    pub fn has(&self, key: u64) -> bool {
        let current = self.state.lock().ok().and_then(|s| s.uploaded);
        let queued = self.pending.lock().ok().and_then(|p| p.as_ref().map(|p| p.0));
        current == Some(key) || queued == Some(key)
    }

    /// Queue `batches` for the GPU under `key`.
    pub fn set(&self, key: u64, batches: Vec<Batch>) {
        if let Ok(mut pending) = self.pending.lock() {
            *pending = Some((key, batches));
        }
    }

    pub fn failed(&self) -> bool {
        self.state.lock().map(|s| s.failed).unwrap_or(true)
    }

    /// A paint callback drawing the uploaded batches over `rect` from `camera`.
    #[allow(dead_code)]
    pub fn callback(&self, rect: egui::Rect, camera: &Camera) -> egui::PaintCallback {
        self.callback_with_atmosphere(rect, camera, None)
    }

    /// Like [`Self::callback`], also applying venue ambient tint and distance fog.
    pub fn callback_with_atmosphere(
        &self,
        rect: egui::Rect,
        camera: &Camera,
        atmo: Option<AtmosphereGl>,
    ) -> egui::PaintCallback {
        let (state, pending, camera, over) = (self.state.clone(), self.pending.clone(), *camera, self.over);
        let size = [rect.width(), rect.height()];
        egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                let gl = painter.gl();
                let (Ok(mut state), Ok(mut pending)) = (state.lock(), pending.lock()) else { return };
                // SAFETY: called by egui_glow on its GL thread with its context current.
                unsafe { paint(gl, &mut state, pending.take(), &camera, size, over, atmo) };
            })),
        }
    }
}

/// Inspect RGBA pixels to infer whether a texture has meaningful partial transparency.
pub fn has_partial_alpha(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 12 && px[3] < 244)
}

unsafe fn paint(
    gl: &glow::Context,
    state: &mut State,
    upload: Option<Upload>,
    camera: &Camera,
    size: [f32; 2],
    over: bool,
    atmo: Option<AtmosphereGl>,
) {
    if state.failed {
        return;
    }
    if state.program.is_none() {
        match unsafe { setup(gl) } {
            Ok(program) => state.program = Some(program),
            Err(error) => {
                eprintln!("gx-editor: textured preview unavailable: {error}");
                state.failed = true;
                return;
            }
        }
    }
    let Some(program) = state.program else { return };
    unsafe {
        if let Some((key, batches)) = upload {
            for old in state.drawn.drain(..) {
                gl.delete_vertex_array(old.vao);
                gl.delete_buffer(old.vbo);
                gl.delete_texture(old.texture);
            }
            for batch in &batches {
                let texels = batch.width as usize * batch.height as usize * 4;
                if batch.vertices.is_empty() || batch.rgba.len() != texels || texels == 0 {
                    continue;
                }
                let (Ok(vao), Ok(vbo), Ok(texture)) = (gl.create_vertex_array(), gl.create_buffer(), gl.create_texture()) else { continue };
                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                let bytes: Vec<u8> = batch.vertices.iter().flat_map(|f| f.to_ne_bytes()).collect();
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
                let stride = (STRIDE * 4) as i32;
                gl.enable_vertex_attrib_array(0);
                gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
                gl.enable_vertex_attrib_array(1);
                gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 12);
                gl.enable_vertex_attrib_array(2);
                gl.vertex_attrib_pointer_f32(2, 1, glow::FLOAT, false, stride, 20);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA as i32,
                    batch.width as i32,
                    batch.height as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&batch.rgba)),
                );
                // Mipmaps + anisotropic filtering so grazing road UVs stay crisp.
                gl.generate_mipmap(glow::TEXTURE_2D);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
                gl.tex_parameter_f32(glow::TEXTURE_2D, GL_TEXTURE_MAX_ANISOTROPY_EXT, 8.0);
                // Clear any GL error if anisotropy extension isn't supported on a software renderer.
                let _ = gl.get_error();
                state.drawn.push(Drawn {
                    vao,
                    vbo,
                    texture,
                    count: (batch.vertices.len() / STRIDE) as i32,
                    blend: batch.blend,
                });
            }
            state.uploaded = Some(key);
        }
        gl.use_program(Some(program));
        let (forward, right, up) = camera.basis();
        let eye = camera.eye();
        let t = (camera.fov_y / 2.0).tan();
        let uniform = |name: &str| gl.get_uniform_location(program, name);
        gl.uniform_3_f32_slice(uniform("u_eye").as_ref(), &eye);
        gl.uniform_3_f32_slice(uniform("u_right").as_ref(), &right);
        gl.uniform_3_f32_slice(uniform("u_up").as_ref(), &up);
        gl.uniform_3_f32_slice(uniform("u_fwd").as_ref(), &forward);
        gl.uniform_2_f32(uniform("u_scale").as_ref(), size[1] / size[0].max(1.0) / t, 1.0 / t);
        let (near, far) = if over { (SCENE_NEAR, SCENE_FAR) } else { (NEAR, FAR) };
        gl.uniform_2_f32(uniform("u_depth").as_ref(), (far + near) / (far - near), -2.0 * far * near / (far - near));
        gl.uniform_1_i32(uniform("u_tex").as_ref(), 0);
        if let Some(atmo) = atmo {
            gl.uniform_3_f32_slice(uniform("u_ambient").as_ref(), &atmo.ambient_tint);
            gl.uniform_3_f32_slice(uniform("u_fog_color").as_ref(), &atmo.fog_color);
            gl.uniform_3_f32(
                uniform("u_fog_params").as_ref(),
                atmo.fog_start,
                atmo.fog_end,
                if atmo.fog_enabled { f32::from(atmo.fog_type) } else { 0.0 },
            );
            gl.uniform_2_f32(
                uniform("u_lighting").as_ref(),
                if atmo.game_lighting { 1.0 } else { 0.0 },
                if atmo.unlit_roads { 1.0 } else { 0.0 },
            );
        } else {
            gl.uniform_3_f32(uniform("u_ambient").as_ref(), 1.0, 1.0, 1.0);
            gl.uniform_3_f32(uniform("u_fog_color").as_ref(), 0.0, 0.0, 0.0);
            gl.uniform_3_f32(uniform("u_fog_params").as_ref(), 0.0, 1.0, 0.0);
            gl.uniform_2_f32(uniform("u_lighting").as_ref(), 0.0, 0.0);
        }
        gl.depth_mask(true);
        if over {
            // Toward the eye a little: the scene's flat road lies in the same plane.
            gl.enable(glow::POLYGON_OFFSET_FILL);
            gl.polygon_offset(-1.0, -1.0);
        } else {
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
        }
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LEQUAL);
        gl.active_texture(glow::TEXTURE0);

        // Pass 1: Opaque batches (write depth).
        gl.enable(glow::BLEND);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        for drawn in state.drawn.iter().filter(|d| d.blend == BlendMode::Opaque) {
            gl.uniform_1_i32(uniform("u_additive").as_ref(), 0);
            gl.bind_vertex_array(Some(drawn.vao));
            gl.bind_texture(glow::TEXTURE_2D, Some(drawn.texture));
            gl.draw_arrays(glow::TRIANGLES, 0, drawn.count);
        }
        // Pass 2: Translucent & Additive layers (read depth, don't occlude behind).
        gl.depth_mask(false);
        for drawn in state.drawn.iter().filter(|d| d.blend != BlendMode::Opaque) {
            match drawn.blend {
                BlendMode::AlphaBlend => {
                    gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
                    gl.uniform_1_i32(uniform("u_additive").as_ref(), 0);
                }
                BlendMode::Additive => {
                    gl.blend_func(glow::ONE, glow::ONE);
                    gl.uniform_1_i32(uniform("u_additive").as_ref(), 1);
                }
                BlendMode::Opaque => {}
            }
            gl.bind_vertex_array(Some(drawn.vao));
            gl.bind_texture(glow::TEXTURE_2D, Some(drawn.texture));
            gl.draw_arrays(glow::TRIANGLES, 0, drawn.count);
        }
        gl.depth_mask(true);
        gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::POLYGON_OFFSET_FILL);
        gl.bind_vertex_array(None);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

unsafe fn setup(gl: &glow::Context) -> Result<glow::Program, String> {
    let version = egui_glow::ShaderVersion::get(gl);
    let new = version.is_new_shader_interface();
    let (attribute, varying_out, varying_in, frag_out, frag_decl, sample) = if new {
        ("in", "out", "in", "out_color", "out vec4 out_color;", "texture")
    } else {
        ("attribute", "varying", "varying", "gl_FragColor", "", "texture2D")
    };
    let vertex = format!(
        "{}
        {attribute} vec3 a_pos;
        {attribute} vec2 a_uv;
        {attribute} float a_shade;
        {varying_out} vec2 v_uv;
        {varying_out} float v_shade;
        {varying_out} float v_depth;
        {varying_out} vec3 v_world;
        uniform vec3 u_eye; uniform vec3 u_right; uniform vec3 u_up; uniform vec3 u_fwd;
        uniform vec2 u_scale; uniform vec2 u_depth;
        void main() {{
            vec3 d = a_pos - u_eye;
            float depth = dot(d, u_fwd);
            gl_Position = vec4(dot(d, u_right) * u_scale.x, dot(d, u_up) * u_scale.y, depth * u_depth.x + u_depth.y, depth);
            v_uv = a_uv;
            v_shade = a_shade;
            v_depth = depth;
            v_world = a_pos;
        }}",
        version.version_declaration()
    );
    let fragment = format!(
        "{}
        precision mediump float;
        {varying_in} vec2 v_uv;
        {varying_in} float v_shade;
        {varying_in} float v_depth;
        {varying_in} vec3 v_world;
        uniform vec3 u_eye;
        uniform sampler2D u_tex;
        uniform vec3 u_ambient;
        uniform vec3 u_fog_color;
        uniform vec3 u_fog_params;
        uniform vec2 u_lighting;
        uniform int u_additive;
        {frag_decl}
        void main() {{
            vec4 c = {sample}(u_tex, v_uv);
            if (c.a < 0.04) discard;
            // Subtle hemisphere + directional specular sheen for metallic F-Zero road surfaces.
            vec3 view_dir = normalize(u_eye - v_world);
            vec3 sun_dir = normalize(vec3(0.35, 0.85, 0.25));
            vec3 half_vec = normalize(view_dir + sun_dir);
            float spec_str = mix(0.14, 0.28, u_lighting.x);
            float spec = pow(max(half_vec.y, 0.0), 28.0) * spec_str;
            float fresnel = pow(1.0 - abs(view_dir.y), 3.0) * 0.09;
            float amb_mix = mix(0.40, 1.0, u_lighting.x);
            // Unlit night/indoor venues keep road textures vivid (emissive) under Game Lit.
            float shade_eff = (u_lighting.x > 0.5 && u_lighting.y > 0.5) ? mix(v_shade, 1.08, 0.72) : v_shade;
            vec3 lit = c.rgb * shade_eff * mix(vec3(1.0), u_ambient, amb_mix) + vec3(spec + fresnel) * c.rgb;
            if (u_additive == 0 && u_fog_params.z > 0.5) {{
                float span = max(u_fog_params.y - u_fog_params.x, 1.0);
                float t = clamp((v_depth - u_fog_params.x) / span, 0.0, 1.0);
                float f = t;
                if (u_fog_params.z > 4.5) {{
                    f = 1.0 - exp(-2.8 * t * t);
                }} else if (u_fog_params.z > 3.5) {{
                    f = 1.0 - exp(-2.2 * t);
                }}
                float max_fog = mix(0.85, 0.98, u_lighting.x);
                lit = mix(lit, u_fog_color, clamp(f * max_fog, 0.0, max_fog));
            }}
            {frag_out} = vec4(clamp(lit, 0.0, 1.5) * c.a, c.a);
        }}",
        version.version_declaration()
    );
    let fragment = if version.version_declaration().contains("es") || new {
        fragment
    } else {
        fragment.replace("precision mediump float;", "")
    };
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.bind_attrib_location(program, 0, "a_pos");
        gl.bind_attrib_location(program, 1, "a_uv");
        gl.bind_attrib_location(program, 2, "a_shade");
        if new {
            gl.bind_frag_data_location(program, 0, "out_color");
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_link_status_err(program));
        }
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }
        Ok(program)
    }
}

trait ProgramLogExt {
    unsafe fn get_program_link_status_err(&self, program: glow::Program) -> String;
}

impl ProgramLogExt for glow::Context {
    unsafe fn get_program_link_status_err(&self, program: glow::Program) -> String {
        unsafe { self.get_program_info_log(program) }
    }
}
