//! The track view's triangles on the GPU, depth-tested (eframe's glow
//! backend, through an egui paint callback). Optionally renders an atmospheric
//! sky dome (venue gradient or custom panoramic PNG skybox) and applies
//! distance fog + ambient lighting tint. Road and barriers are drawn first;
//! pads and patches ([`Tri::decal`]) follow with a polygon offset so they lie
//! on the road instead of fighting it. Lines, points and the gizmo stay on
//! egui's painter, on top.

use crate::camera::{Camera, cross, dot, norm, sub};
use crate::scene::Tri;
use eframe::egui;
use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use std::sync::{Arc, Mutex};

/// Near and far clip planes, in world units (the painter culled at 1).
const NEAR: f32 = 2.0;
const FAR: f32 = 200_000.0;

/// Floats per vertex: position, then premultiplied RGBA.
const STRIDE: usize = 7;

/// Atmosphere parameters for the 3D viewport sky dome and distance fog.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmosphereGl {
    pub sky_zenith: [f32; 3],
    pub sky_horizon: [f32; 3],
    pub sky_ground: [f32; 3],
    pub fog_enabled: bool,
    pub fog_color: [f32; 3],
    pub fog_start: f32,
    pub fog_end: f32,
    /// GX fog type: 2 = linear, 4 = exp, 5 = exp2.
    pub fog_type: u8,
    pub ambient_tint: [f32; 3],
    /// True when "Game Lit" preview mode is active (full venue lighting & fog contrast).
    pub game_lighting: bool,
    /// True for night/indoor venues whose retail roads draw unlit/emissive.
    pub unlit_roads: bool,
}

impl AtmosphereGl {
    pub fn from_resolved(atmo: &gx_track::atmosphere::ResolvedAtmosphere) -> Self {
        let rgb = |c: [u8; 3]| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0];
        Self {
            sky_zenith: rgb(atmo.sky_zenith),
            sky_horizon: rgb(atmo.sky_horizon),
            sky_ground: rgb(atmo.sky_ground),
            fog_enabled: atmo.fog_enabled,
            fog_color: rgb(atmo.fog_color),
            fog_start: atmo.fog_start,
            fog_end: atmo.fog_end,
            fog_type: atmo.fog_type,
            ambient_tint: rgb(atmo.ambient_tint),
            game_lighting: false,
            unlit_roads: atmo.unlit_roads,
        }
    }

    pub fn with_game_lighting(mut self, enabled: bool) -> Self {
        self.game_lighting = enabled;
        self
    }
}

/// GL objects, made on the first paint with the painter's context.
struct Gpu {
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    sky_program: glow::Program,
    sky_vao: glow::VertexArray,
    _sky_vbo: glow::Buffer,
    sky_tex: Option<glow::Texture>,
    sky_tex_key: Option<u64>,
}

#[derive(Default)]
struct State {
    gpu: Option<Gpu>,
    /// Key of the uploaded vertices, and the (solid, decal) vertex counts.
    uploaded: Option<(u64, i32, i32)>,
    failed: bool,
}

/// Vertices waiting for the GPU: key, floats, solid and decal vertex counts.
type Upload = (u64, Vec<f32>, i32, i32);
/// Optional panoramic skybox texture waiting for the GPU: `(key, Option<(w, h, rgba)>)`.
type SkyUpload = (u64, Option<(u32, u32, Vec<u8>)>);

/// Shared between the UI thread (which hands over new triangles) and the
/// paint callback (which uploads and draws them).
#[derive(Clone, Default)]
pub struct GlView {
    state: Arc<Mutex<State>>,
    pending: Arc<Mutex<Option<Upload>>>,
    pending_sky: Arc<Mutex<Option<SkyUpload>>>,
}

/// Flat shading from a fixed light, two-sided (as the painter view).
pub fn shade(tri: &Tri) -> [f32; 4] {
    let light = norm([0.3, 1.0, 0.2]);
    let normal = norm(cross(sub(tri.v[1], tri.v[0]), sub(tri.v[2], tri.v[0])));
    let shade = 0.55 + 0.45 * dot(normal, light).abs();
    let alpha = f32::from(tri.color[3]) / 255.0;
    let c = |k: usize| (f32::from(tri.color[k]) / 255.0 * shade).min(1.0) * alpha;
    [c(0), c(1), c(2), alpha]
}

/// Vertex floats for `tris`, solid triangles first: (floats, solid count, decal count).
pub fn vertices(tris: &[Tri]) -> (Vec<f32>, i32, i32) {
    let mut out = Vec::with_capacity(tris.len() * 3 * STRIDE);
    let mut counts = [0i32; 2];
    for decal in [false, true] {
        for tri in tris.iter().filter(|t| t.decal == decal) {
            let color = shade(tri);
            for v in tri.v {
                out.extend_from_slice(&v);
                out.extend_from_slice(&color);
            }
            counts[usize::from(decal)] += 3;
        }
    }
    (out, counts[0], counts[1])
}

impl GlView {
    /// Queue `tris` for the GPU when `key` differs from what it holds.
    pub fn set(&self, key: u64, tris: &[Tri]) {
        let current = self.state.lock().ok().and_then(|s| s.uploaded).map(|u| u.0);
        let queued = self.pending.lock().ok().and_then(|p| p.as_ref().map(|p| p.0));
        if current != Some(key) && queued != Some(key) {
            let (floats, solid, decal) = vertices(tris);
            if let Ok(mut pending) = self.pending.lock() {
                *pending = Some((key, floats, solid, decal));
            }
        }
    }

    /// Queue (or clear) a panoramic RGBA8 skybox texture under `key`.
    pub fn set_skybox(&self, key: u64, image: Option<(u32, u32, Vec<u8>)>) {
        let current = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.gpu.as_ref().and_then(|g| g.sky_tex_key));
        let queued = self.pending_sky.lock().ok().and_then(|p| p.as_ref().map(|p| p.0));
        if current != Some(key) && queued != Some(key)
            && let Ok(mut pending) = self.pending_sky.lock() {
                *pending = Some((key, image));
            }
    }

    /// Whether GL setup failed (the caller falls back to the painter).
    pub fn failed(&self) -> bool {
        self.state.lock().map(|s| s.failed).unwrap_or(true)
    }

    /// A paint callback drawing the uploaded triangles over `rect` from `camera`.
    pub fn callback(&self, rect: egui::Rect, camera: &Camera) -> egui::PaintCallback {
        self.callback_with_atmosphere(rect, camera, None)
    }

    /// Like [`Self::callback`], also drawing an atmospheric sky dome and
    /// distance fog when `atmo` is `Some`.
    pub fn callback_with_atmosphere(
        &self,
        rect: egui::Rect,
        camera: &Camera,
        atmo: Option<AtmosphereGl>,
    ) -> egui::PaintCallback {
        let (state, pending, pending_sky, camera) = (
            self.state.clone(),
            self.pending.clone(),
            self.pending_sky.clone(),
            *camera,
        );
        let size = [rect.width(), rect.height()];
        egui::PaintCallback {
            rect,
            callback: Arc::new(egui_glow::CallbackFn::new(move |_info, painter| {
                let gl = painter.gl();
                let (Ok(mut state), Ok(mut pending), Ok(mut pending_sky)) =
                    (state.lock(), pending.lock(), pending_sky.lock())
                else {
                    return;
                };
                // SAFETY: called by egui_glow on its GL thread with its context current.
                unsafe {
                    paint(
                        gl,
                        &mut state,
                        pending.take(),
                        pending_sky.take(),
                        &camera,
                        size,
                        atmo,
                    )
                };
            })),
        }
    }
}

unsafe fn paint(
    gl: &glow::Context,
    state: &mut State,
    upload: Option<Upload>,
    sky_upload: Option<SkyUpload>,
    camera: &Camera,
    size: [f32; 2],
    atmo: Option<AtmosphereGl>,
) {
    if state.failed {
        return;
    }
    if state.gpu.is_none() {
        match unsafe { setup(gl) } {
            Ok(gpu) => state.gpu = Some(gpu),
            Err(error) => {
                eprintln!("gx-editor: GL view unavailable, using the painter: {error}");
                state.failed = true;
                return;
            }
        }
    }
    let Some(gpu) = &mut state.gpu else { return };
    unsafe {
        // Upload optional custom panoramic skybox texture.
        if let Some((key, image)) = sky_upload {
            if let Some(old) = gpu.sky_tex.take() {
                gl.delete_texture(old);
            }
            if let Some((w, h, rgba)) = image
                && w > 0 && h > 0 && rgba.len() == w as usize * h as usize * 4
                    && let Ok(tex) = gl.create_texture() {
                        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                        gl.tex_image_2d(
                            glow::TEXTURE_2D,
                            0,
                            glow::RGBA as i32,
                            w as i32,
                            h as i32,
                            0,
                            glow::RGBA,
                            glow::UNSIGNED_BYTE,
                            glow::PixelUnpackData::Slice(Some(&rgba)),
                        );
                        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
                        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                        gl.bind_texture(glow::TEXTURE_2D, None);
                        gpu.sky_tex = Some(tex);
                    }
            gpu.sky_tex_key = Some(key);
        }

        let (forward, right, up) = camera.basis();
        let eye = camera.eye();
        let t = (camera.fov_y / 2.0).tan();
        let scale_x = size[1] / size[0].max(1.0) / t;
        let scale_y = 1.0 / t;

        // 1. Sky dome pass (when atmosphere is active).
        if let Some(atmo) = atmo {
            gl.disable(glow::DEPTH_TEST);
            gl.depth_mask(false);
            gl.use_program(Some(gpu.sky_program));
            gl.bind_vertex_array(Some(gpu.sky_vao));
            let su = |name: &str| gl.get_uniform_location(gpu.sky_program, name);
            gl.uniform_3_f32_slice(su("u_right").as_ref(), &right);
            gl.uniform_3_f32_slice(su("u_up").as_ref(), &up);
            gl.uniform_3_f32_slice(su("u_fwd").as_ref(), &forward);
            gl.uniform_2_f32(su("u_inv_scale").as_ref(), 1.0 / scale_x.max(1e-5), 1.0 / scale_y.max(1e-5));
            gl.uniform_3_f32_slice(su("u_zenith").as_ref(), &atmo.sky_zenith);
            gl.uniform_3_f32_slice(su("u_horizon").as_ref(), &atmo.sky_horizon);
            gl.uniform_3_f32_slice(su("u_ground").as_ref(), &atmo.sky_ground);
            let has_tex = if let Some(tex) = gpu.sky_tex {
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.uniform_1_i32(su("u_sky_tex").as_ref(), 0);
                1
            } else {
                0
            };
            gl.uniform_1_i32(su("u_has_tex").as_ref(), has_tex);
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
            if gpu.sky_tex.is_some() {
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.bind_vertex_array(None);
        }

        // 2. Scene triangles pass.
        gl.bind_vertex_array(Some(gpu.vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(gpu.vbo));
        if let Some((key, floats, solid, decal)) = upload {
            let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_ne_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::DYNAMIC_DRAW);
            state.uploaded = Some((key, solid, decal));
        }
        let Some((_, solid, decal)) = state.uploaded else { return };
        gl.use_program(Some(gpu.program));
        let uniform = |name: &str| gl.get_uniform_location(gpu.program, name);
        gl.uniform_3_f32_slice(uniform("u_eye").as_ref(), &eye);
        gl.uniform_3_f32_slice(uniform("u_right").as_ref(), &right);
        gl.uniform_3_f32_slice(uniform("u_up").as_ref(), &up);
        gl.uniform_3_f32_slice(uniform("u_fwd").as_ref(), &forward);
        gl.uniform_2_f32(uniform("u_scale").as_ref(), scale_x, scale_y);
        gl.uniform_2_f32(uniform("u_depth").as_ref(), (FAR + NEAR) / (FAR - NEAR), -2.0 * FAR * NEAR / (FAR - NEAR));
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
        // egui has set the scissor to this view: clear only its depth.
        gl.depth_mask(true);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::DEPTH_BUFFER_BIT);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LEQUAL);
        gl.draw_arrays(glow::TRIANGLES, 0, solid);
        gl.enable(glow::POLYGON_OFFSET_FILL);
        gl.polygon_offset(-1.0, -4.0);
        gl.draw_arrays(glow::TRIANGLES, solid, decal);
        gl.disable(glow::POLYGON_OFFSET_FILL);
        gl.disable(glow::DEPTH_TEST);
        gl.bind_vertex_array(None);
    }
}

unsafe fn compile_program(
    gl: &glow::Context,
    vertex: &str,
    fragment: &str,
    attribs: &[(u32, &str)],
    new_iface: bool,
) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        for &(loc, name) in attribs {
            gl.bind_attrib_location(program, loc, name);
        }
        if new_iface {
            gl.bind_frag_data_location(program, 0, "out_color");
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }
        Ok(program)
    }
}

unsafe fn setup(gl: &glow::Context) -> Result<Gpu, String> {
    let version = egui_glow::ShaderVersion::get(gl);
    let new = version.is_new_shader_interface();
    let (attribute, varying_out, varying_in, frag_out, frag_decl, sample) = if new {
        ("in", "out", "in", "out_color", "out vec4 out_color;", "texture")
    } else {
        ("attribute", "varying", "varying", "gl_FragColor", "", "texture2D")
    };
    let strip_prec = |s: String| {
        if version.version_declaration().contains("es") || new {
            s
        } else {
            s.replace("precision mediump float;", "")
        }
    };

    // Main scene shader with ambient tint and GX-style distance fog.
    let vertex = format!(
        "{}
        {attribute} vec3 a_pos;
        {attribute} vec4 a_color;
        {varying_out} vec4 v_color;
        {varying_out} float v_depth;
        uniform vec3 u_eye; uniform vec3 u_right; uniform vec3 u_up; uniform vec3 u_fwd;
        uniform vec2 u_scale; uniform vec2 u_depth;
        void main() {{
            vec3 d = a_pos - u_eye;
            float depth = dot(d, u_fwd);
            gl_Position = vec4(dot(d, u_right) * u_scale.x, dot(d, u_up) * u_scale.y, depth * u_depth.x + u_depth.y, depth);
            v_color = a_color;
            v_depth = depth;
        }}",
        version.version_declaration()
    );
    let fragment = strip_prec(format!(
        "{}
        precision mediump float;
        {varying_in} vec4 v_color;
        {varying_in} float v_depth;
        uniform vec3 u_ambient;
        uniform vec3 u_fog_color;
        uniform vec3 u_fog_params;
        uniform vec2 u_lighting;
        {frag_decl}
        void main() {{
            float amb_mix = mix(0.45, 1.0, u_lighting.x);
            vec3 rgb = v_color.rgb * mix(vec3(1.0), u_ambient, amb_mix);
            if (u_lighting.x > 0.5) {{
                // In-game lighting contrast: slightly punchier gamma & deeper night atmosphere.
                float mult = mix(1.06, 0.78, u_lighting.y);
                rgb = pow(max(rgb, vec3(0.0)), vec3(1.08)) * mult;
            }}
            if (u_fog_params.z > 0.5) {{
                float span = max(u_fog_params.y - u_fog_params.x, 1.0);
                float t = clamp((v_depth - u_fog_params.x) / span, 0.0, 1.0);
                float f = t;
                if (u_fog_params.z > 4.5) {{
                    f = 1.0 - exp(-2.8 * t * t);
                }} else if (u_fog_params.z > 3.5) {{
                    f = 1.0 - exp(-2.2 * t);
                }}
                float max_fog = mix(0.85, 0.98, u_lighting.x);
                rgb = mix(rgb, u_fog_color * v_color.a, clamp(f * max_fog, 0.0, max_fog));
            }}
            {frag_out} = vec4(rgb, v_color.a);
        }}",
        version.version_declaration()
    ));

    // Sky dome shader: equirectangular texture or procedural atmospheric gradient + sun halo.
    let sky_vert = format!(
        "{}
        {attribute} vec2 a_ndc;
        {varying_out} vec2 v_ndc;
        void main() {{
            gl_Position = vec4(a_ndc, 0.9999, 1.0);
            v_ndc = a_ndc;
        }}",
        version.version_declaration()
    );
    let sky_frag = strip_prec(format!(
        "{}
        precision mediump float;
        {varying_in} vec2 v_ndc;
        uniform vec3 u_right; uniform vec3 u_up; uniform vec3 u_fwd;
        uniform vec2 u_inv_scale;
        uniform vec3 u_zenith; uniform vec3 u_horizon; uniform vec3 u_ground;
        uniform sampler2D u_sky_tex;
        uniform int u_has_tex;
        {frag_decl}
        void main() {{
            vec3 dir = normalize(u_fwd + u_right * (v_ndc.x * u_inv_scale.x) + u_up * (v_ndc.y * u_inv_scale.y));
            vec3 col;
            if (u_has_tex != 0) {{
                float u = atan(dir.z, dir.x) / 6.2831853 + 0.5;
                float v = acos(clamp(dir.y, -1.0, 1.0)) / 3.14159265;
                col = {sample}(u_sky_tex, vec2(u, v)).rgb;
            }} else {{
                float y = dir.y;
                if (y >= 0.0) {{
                    float k = pow(clamp(y, 0.0, 1.0), 0.55);
                    col = mix(u_horizon, u_zenith, k);
                }} else {{
                    float k = pow(clamp(-y, 0.0, 1.0), 0.45);
                    col = mix(u_horizon, u_ground, k);
                }}
                float band = exp(-abs(y) * 14.0) * 0.14;
                col += u_horizon * band;
                vec3 sun_dir = normalize(vec3(0.35, 0.32, -0.88));
                float sun = pow(max(dot(dir, sun_dir), 0.0), 48.0);
                col += vec3(0.28, 0.25, 0.20) * sun;
            }}
            {frag_out} = vec4(clamp(col, 0.0, 1.0), 1.0);
        }}",
        version.version_declaration()
    ));

    unsafe {
        let program = compile_program(gl, &vertex, &fragment, &[(0, "a_pos"), (1, "a_color")], new)?;
        let sky_program = compile_program(gl, &sky_vert, &sky_frag, &[(0, "a_ndc")], new)?;

        let vao = gl.create_vertex_array()?;
        let vbo = gl.create_buffer()?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let stride = (STRIDE * 4) as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 4, glow::FLOAT, false, stride, 12);

        let sky_vao = gl.create_vertex_array()?;
        let sky_vbo = gl.create_buffer()?;
        gl.bind_vertex_array(Some(sky_vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(sky_vbo));
        let quad: [f32; 12] = [-1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0];
        let quad_bytes: Vec<u8> = quad.iter().flat_map(|f| f.to_ne_bytes()).collect();
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &quad_bytes, glow::STATIC_DRAW);
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
        gl.bind_vertex_array(None);

        Ok(Gpu {
            program,
            vao,
            vbo,
            sky_program,
            sky_vao,
            _sky_vbo: sky_vbo,
            sky_tex: None,
            sky_tex_key: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_triangles_come_before_decals() {
        let tri = |y: f32, decal| Tri { v: [[0.0, y, 0.0], [1.0, y, 0.0], [0.0, y, 1.0]], color: [255, 0, 0, 255], decal };
        let (floats, solid, decal) = vertices(&[tri(1.0, true), tri(0.0, false)]);
        assert_eq!((solid, decal, floats.len()), (3, 3, 6 * STRIDE));
        assert_eq!(floats[1], 0.0, "the solid one first");
        assert_eq!(floats[3 * STRIDE + 1], 1.0);
        // Flat faces facing the light are brightest (0.55 + 0.45 · n·l).
        assert!(floats[3] > 0.9 && floats[6] == 1.0);
    }
}
