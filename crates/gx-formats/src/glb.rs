//! Static scenery from binary glTF (`.glb`): triangles with positions,
//! normals and one texture coordinate set, and a single embedded PNG
//! base-colour texture. Everything else (animation, skins, cameras, morph
//! targets, extensions, external buffers or images, sparse accessors, JPEG
//! textures) is refused with a message that says so.
//!
//! The output is a flat triangle list in world space (node transforms
//! applied) with the winding made to follow the vertex normals the way retail
//! and generated road strips do, plus a greedy triangle-strip builder for the
//! GX display lists the stage GMA uses. Clean-room: written from the public
//! glTF 2.0 specification.

#![allow(clippy::needless_range_loop, clippy::chunks_exact_to_as_chunks)]

use crate::{Error, Result};
use serde_json::Value;
use std::collections::HashMap;

/// Largest `.glb` accepted.
pub const MAX_GLB_BYTES: usize = 32 << 20;
/// Most triangles one model may carry (a budget guard; the stage heap is the
/// real limit and is checked when the model is written).
pub const MAX_TRIANGLES: usize = 200_000;
const MAX_VISITS: usize = 4096;
const MAX_DEPTH: usize = 32;
const MAX_ACCESSOR_COUNT: usize = 1 << 22;
const JSON_CHUNK: u32 = 0x4E4F_534A;
const BIN_CHUNK: u32 = 0x004E_4942;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// Vertex: position, normal, texture coordinate.
pub type Vertex = [f32; 8];

/// A parsed model: triangles over shared vertices and the PNG bytes of its
/// only base-colour texture.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneryMesh {
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<[u32; 3]>,
    pub texture_png: Vec<u8>,
}

fn glb(message: impl Into<String>) -> Error {
    Error::Asset(format!("glTF: {}", message.into()))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).ok_or_else(|| glb("offset overflow"))?;
    let word = bytes.get(at..end).ok_or_else(|| glb("file is cut short"))?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

fn number(value: &Value, what: &str) -> Result<usize> {
    value.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| glb(format!("{what} is not a non-negative integer")))
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|v| !v.is_null())
}

struct Accessor<'a> {
    count: usize,
    component: u64,
    data: &'a [u8],
    offset: usize,
    stride: usize,
}

impl Accessor<'_> {
    fn size(&self) -> usize {
        match self.component {
            5121 => 1,
            5123 => 2,
            _ => 4,
        }
    }
    fn float(&self, i: usize, c: usize) -> f32 {
        let at = self.offset + i * self.stride + c * 4;
        f32::from_le_bytes([self.data[at], self.data[at + 1], self.data[at + 2], self.data[at + 3]])
    }
    fn index(&self, i: usize) -> u32 {
        let at = self.offset + i * self.stride;
        match self.size() {
            1 => u32::from(self.data[at]),
            2 => u32::from(u16::from_le_bytes([self.data[at], self.data[at + 1]])),
            _ => u32::from_le_bytes([self.data[at], self.data[at + 1], self.data[at + 2], self.data[at + 3]]),
        }
    }
}

fn buffer_view<'a>(json: &Value, bin: &'a [u8], index: usize) -> Result<(&'a [u8], Option<usize>)> {
    let view = json["bufferViews"].get(index).ok_or_else(|| glb(format!("bufferView {index} does not exist")))?;
    if number(field(view, "buffer").ok_or_else(|| glb("bufferView without a buffer"))?, "bufferView.buffer")? != 0 {
        return Err(glb("only the embedded binary chunk (buffer 0) is supported"));
    }
    let start = field(view, "byteOffset").map_or(Ok(0), |v| number(v, "bufferView.byteOffset"))?;
    let length = number(field(view, "byteLength").ok_or_else(|| glb("bufferView without byteLength"))?, "bufferView.byteLength")?;
    let end = start.checked_add(length).ok_or_else(|| glb("bufferView range overflows"))?;
    let data = bin.get(start..end).ok_or_else(|| glb("bufferView reaches past the binary chunk"))?;
    let stride = field(view, "byteStride").map(|v| number(v, "bufferView.byteStride")).transpose()?;
    Ok((data, stride))
}

fn accessor<'a>(json: &Value, bin: &'a [u8], index: usize, allowed: &[u64], comps: usize) -> Result<Accessor<'a>> {
    let a = json["accessors"].get(index).ok_or_else(|| glb(format!("accessor {index} does not exist")))?;
    if field(a, "sparse").is_some() {
        return Err(glb("sparse accessors are not supported"));
    }
    let want = match comps {
        1 => "SCALAR",
        2 => "VEC2",
        _ => "VEC3",
    };
    if a["type"].as_str() != Some(want) {
        return Err(glb(format!("accessor {index} is not {want}")));
    }
    let component = a["componentType"].as_u64().unwrap_or(0);
    if !allowed.contains(&component) {
        return Err(glb(format!("accessor {index} has unsupported component type {component}")));
    }
    let count = number(field(a, "count").ok_or_else(|| glb("accessor without count"))?, "accessor.count")?;
    if count > MAX_ACCESSOR_COUNT {
        return Err(glb(format!("accessor {index} has {count} elements; at most {MAX_ACCESSOR_COUNT}")));
    }
    let view = number(field(a, "bufferView").ok_or_else(|| glb("accessor without a bufferView"))?, "accessor.bufferView")?;
    let (data, stride) = buffer_view(json, bin, view)?;
    let offset = field(a, "byteOffset").map_or(Ok(0), |v| number(v, "accessor.byteOffset"))?;
    let mut out = Accessor { count, component, data, offset, stride: 0 };
    let element = comps * out.size();
    out.stride = stride.unwrap_or(element);
    if out.stride < element {
        return Err(glb("byteStride is smaller than one element"));
    }
    if count > 0 {
        let last = (count - 1)
            .checked_mul(out.stride)
            .and_then(|v| v.checked_add(offset))
            .and_then(|v| v.checked_add(element))
            .ok_or_else(|| glb("accessor range overflows"))?;
        if last > data.len() {
            return Err(glb(format!("accessor {index} reaches past its bufferView")));
        }
    }
    Ok(out)
}

type Matrix = [f32; 16];

fn identity() -> Matrix {
    let mut m = [0.0; 16];
    for i in 0..4 {
        m[i * 5] = 1.0;
    }
    m
}

/// Column-major product `a * b`.
fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [0.0; 16];
    for col in 0..4 {
        for row in 0..4 {
            out[col * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum();
        }
    }
    out
}

fn floats<const N: usize>(value: &Value, what: &str) -> Result<[f32; N]> {
    let list = value.as_array().filter(|l| l.len() == N).ok_or_else(|| glb(format!("{what} needs {N} numbers")))?;
    let mut out = [0.0f32; N];
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_f64().ok_or_else(|| glb(format!("{what} holds a non-number")))? as f32;
        if !slot.is_finite() {
            return Err(glb(format!("{what} holds a non-finite number")));
        }
    }
    Ok(out)
}

fn local_matrix(node: &Value) -> Result<Matrix> {
    if let Some(m) = field(node, "matrix") {
        return floats::<16>(m, "node.matrix");
    }
    let t = field(node, "translation").map_or(Ok([0.0; 3]), |v| floats::<3>(v, "node.translation"))?;
    let r = field(node, "rotation").map_or(Ok([0.0, 0.0, 0.0, 1.0]), |v| floats::<4>(v, "node.rotation"))?;
    let s = field(node, "scale").map_or(Ok([1.0; 3]), |v| floats::<3>(v, "node.scale"))?;
    let len = r.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len < 1e-6 {
        return Err(glb("node.rotation is a zero quaternion"));
    }
    let [x, y, z, w] = r.map(|v| v / len);
    let rotation = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
        0.0,
        2.0 * (x * y - z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + x * w),
        0.0,
        2.0 * (x * z + y * w),
        2.0 * (y * z - x * w),
        1.0 - 2.0 * (x * x + y * y),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ];
    let mut m = rotation;
    for col in 0..3 {
        for row in 0..3 {
            m[col * 4 + row] *= s[col];
        }
    }
    m[12..15].copy_from_slice(&t);
    Ok(m)
}

/// Inverse transpose of the upper 3x3, for normals.
fn normal_matrix(m: &Matrix) -> Result<[[f32; 3]; 3]> {
    let a = |r: usize, c: usize| f64::from(m[c * 4 + r]);
    let cof = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        a(r1, c1) * a(r2, c2) - a(r1, c2) * a(r2, c1)
    };
    let det = a(0, 0) * cof(0, 0) + a(0, 1) * cof(0, 1) + a(0, 2) * cof(0, 2);
    if !det.is_finite() || det.abs() < 1e-12 {
        return Err(glb("a node transform is singular"));
    }
    // inverse-transpose = cofactor matrix / det
    let mut out = [[0.0f32; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = (cof(r, c) / det) as f32;
        }
    }
    Ok(out)
}

struct Collector<'a> {
    json: &'a Value,
    bin: &'a [u8],
    vertices: Vec<Vertex>,
    triangles: Vec<[u32; 3]>,
    image: Option<usize>,
    visits: usize,
}

impl Collector<'_> {
    fn node(&mut self, index: usize, parent: &Matrix, depth: usize) -> Result<()> {
        self.visits += 1;
        if self.visits > MAX_VISITS || depth > MAX_DEPTH {
            return Err(glb("the node tree is too deep or too large (or cyclic)"));
        }
        let node = self.json["nodes"].get(index).ok_or_else(|| glb(format!("node {index} does not exist")))?;
        for unsupported in ["skin", "camera"] {
            if field(node, unsupported).is_some() {
                return Err(glb(format!("node {index} uses {unsupported}s, which are not supported")));
            }
        }
        let world = multiply(parent, &local_matrix(node)?);
        if let Some(mesh) = field(node, "mesh") {
            self.mesh(number(mesh, "node.mesh")?, &world)?;
        }
        if let Some(children) = field(node, "children") {
            for child in children.as_array().ok_or_else(|| glb("node.children is not a list"))? {
                self.node(number(child, "child index")?, &world, depth + 1)?;
            }
        }
        Ok(())
    }

    fn mesh(&mut self, index: usize, world: &Matrix) -> Result<()> {
        let mesh = self.json["meshes"].get(index).ok_or_else(|| glb(format!("mesh {index} does not exist")))?;
        let normals = normal_matrix(world)?;
        for primitive in mesh["primitives"].as_array().ok_or_else(|| glb(format!("mesh {index} has no primitives")))? {
            let mode = field(primitive, "mode").map_or(Ok(4), |v| number(v, "primitive.mode"))?;
            if mode != 4 {
                return Err(glb(format!("primitive mode {mode} is not triangles (4)")));
            }
            if field(primitive, "targets").is_some() {
                return Err(glb("morph targets are not supported"));
            }
            let attributes = primitive.get("attributes").ok_or_else(|| glb("primitive without attributes"))?;
            let get = |name: &str| -> Result<usize> {
                number(field(attributes, name).ok_or_else(|| glb(format!("primitive lacks {name}; positions, normals and TEXCOORD_0 are required")))?, name)
            };
            let position = accessor(self.json, self.bin, get("POSITION")?, &[5126], 3)?;
            let normal = accessor(self.json, self.bin, get("NORMAL")?, &[5126], 3)?;
            let uv = accessor(self.json, self.bin, get("TEXCOORD_0")?, &[5126], 2)?;
            if normal.count != position.count || uv.count != position.count {
                return Err(glb("POSITION, NORMAL and TEXCOORD_0 have different counts"));
            }
            let image = self.primitive_image(primitive)?;
            match self.image {
                None => self.image = Some(image),
                Some(first) if first != image => return Err(glb("more than one base-colour texture; only a single texture is supported")),
                Some(_) => {}
            }
            let base = u32::try_from(self.vertices.len()).map_err(|_| glb("too many vertices"))?;
            if self.vertices.len() + position.count > MAX_ACCESSOR_COUNT {
                return Err(glb("too many vertices"));
            }
            for i in 0..position.count {
                let p: [f32; 3] = std::array::from_fn(|k| position.float(i, k));
                let n: [f32; 3] = std::array::from_fn(|k| normal.float(i, k));
                let (u, v) = (uv.float(i, 0), uv.float(i, 1));
                if p.iter().chain(&n).chain(&[u, v]).any(|x| !x.is_finite()) {
                    return Err(glb("a vertex holds a non-finite number"));
                }
                let world_p: [f32; 3] = std::array::from_fn(|r| (0..3).map(|c| world[c * 4 + r] * p[c]).sum::<f32>() + world[12 + r]);
                let mut world_n: [f32; 3] = std::array::from_fn(|r| (0..3).map(|c| normals[r][c] * n[c]).sum::<f32>());
                let len = world_n.iter().map(|x| x * x).sum::<f32>().sqrt();
                if len > 1e-9 {
                    world_n = world_n.map(|x| x / len);
                }
                self.vertices.push([world_p[0], world_p[1], world_p[2], world_n[0], world_n[1], world_n[2], u, v]);
            }
            let indices: Vec<u32> = match field(primitive, "indices") {
                Some(i) => {
                    let a = accessor(self.json, self.bin, number(i, "primitive.indices")?, &[5121, 5123, 5125], 1)?;
                    (0..a.count).map(|k| a.index(k)).collect()
                }
                None => (0..position.count as u32).collect(),
            };
            if !indices.len().is_multiple_of(3) {
                return Err(glb("the index count is not a multiple of 3"));
            }
            if self.triangles.len() + indices.len() / 3 > MAX_TRIANGLES {
                return Err(glb(format!("more than {MAX_TRIANGLES} triangles; simplify the model")));
            }
            for tri in indices.chunks_exact(3) {
                if tri.iter().any(|&i| i as usize >= position.count) {
                    return Err(glb("an index points past the vertex list"));
                }
                self.triangles.push([base + tri[0], base + tri[1], base + tri[2]]);
            }
        }
        Ok(())
    }

    /// The image index of the primitive's base-colour texture.
    fn primitive_image(&self, primitive: &Value) -> Result<usize> {
        let material = number(field(primitive, "material").ok_or_else(|| glb("a primitive has no material; a base-colour texture is required"))?, "primitive.material")?;
        let material = self.json["materials"].get(material).ok_or_else(|| glb("primitive names a missing material"))?;
        let texture = field(&material["pbrMetallicRoughness"], "baseColorTexture").ok_or_else(|| glb("a material has no base-colour texture"))?;
        if field(texture, "texCoord").is_some_and(|v| v.as_u64() != Some(0)) {
            return Err(glb("the base-colour texture must use TEXCOORD_0"));
        }
        let texture = number(texture.get("index").ok_or_else(|| glb("baseColorTexture without an index"))?, "baseColorTexture.index")?;
        let texture = self.json["textures"].get(texture).ok_or_else(|| glb("baseColorTexture names a missing texture"))?;
        number(texture.get("source").ok_or_else(|| glb("a texture has no image source"))?, "texture.source")
    }
}

/// Parse a `.glb`. See the module documentation for what is accepted.
pub fn parse_glb(bytes: &[u8]) -> Result<SceneryMesh> {
    if bytes.len() > MAX_GLB_BYTES {
        return Err(glb(format!("file is {} bytes; at most {MAX_GLB_BYTES}", bytes.len())));
    }
    if bytes.get(0..4) != Some(b"glTF") {
        return Err(glb("not a binary glTF (.glb) file; convert .gltf to .glb with embedded buffers"));
    }
    if u32_at(bytes, 4)? != 2 {
        return Err(glb("only glTF version 2 is supported"));
    }
    let total = u32_at(bytes, 8)? as usize;
    if total > bytes.len() || total < 12 {
        return Err(glb("the header length does not match the file"));
    }
    let (mut json, mut bin) = (None, None);
    let mut at = 12;
    while at < total {
        let length = u32_at(bytes, at)? as usize;
        let kind = u32_at(bytes, at + 4)?;
        let start = at + 8;
        let end = start.checked_add(length).filter(|&e| e <= total).ok_or_else(|| glb("a chunk reaches past the file"))?;
        match kind {
            JSON_CHUNK if json.is_none() => json = Some(&bytes[start..end]),
            BIN_CHUNK if bin.is_none() => bin = Some(&bytes[start..end]),
            _ => {}
        }
        at = end.checked_add(3).map(|v| v & !3).ok_or_else(|| glb("chunk padding overflows"))?;
    }
    let json: Value = serde_json::from_slice(json.ok_or_else(|| glb("no JSON chunk"))?).map_err(|e| glb(format!("JSON: {e}")))?;
    let bin = bin.unwrap_or(&[]);
    if let Some(required) = field(&json, "extensionsRequired").and_then(Value::as_array).filter(|l| !l.is_empty()) {
        return Err(glb(format!("required extensions are not supported: {required:?}")));
    }
    if field(&json, "animations").is_some_and(|a| a.as_array().is_some_and(|l| !l.is_empty())) {
        return Err(glb("animations are not supported; scenery is static"));
    }
    if json["buffers"].as_array().is_some_and(|buffers| buffers.iter().any(|b| field(b, "uri").is_some())) {
        return Err(glb("external or data-URI buffers are not supported; export a .glb with embedded buffers"));
    }
    let mut collector = Collector { json: &json, bin, vertices: Vec::new(), triangles: Vec::new(), image: None, visits: 0 };
    let scene_nodes: Vec<usize> = match json["scenes"].as_array().filter(|s| !s.is_empty()) {
        Some(scenes) => {
            let scene = field(&json, "scene").map_or(Ok(0), |v| number(v, "scene"))?;
            let scene = scenes.get(scene).ok_or_else(|| glb("the default scene does not exist"))?;
            scene["nodes"].as_array().map(|l| l.iter().map(|n| number(n, "scene node")).collect::<Result<Vec<_>>>()).transpose()?.unwrap_or_default()
        }
        None => Vec::new(),
    };
    for node in scene_nodes {
        collector.node(node, &identity(), 0)?;
    }
    let image = collector.image.ok_or_else(|| glb("the scene has no mesh"))?;
    if collector.triangles.is_empty() {
        return Err(glb("the scene has no triangles"));
    }
    let image = json["images"].get(image).ok_or_else(|| glb("the base-colour texture names a missing image"))?;
    if let Some(mime) = image["mimeType"].as_str().filter(|m| *m != "image/png") {
        return Err(glb(format!("the base-colour texture is {mime}, not a PNG; convert it (JPEG is not supported)")));
    }
    let view = number(field(image, "bufferView").ok_or_else(|| glb("the texture image is not embedded (no bufferView)"))?, "image.bufferView")?;
    let (data, _) = buffer_view(&json, bin, view)?;
    if data.get(..8) != Some(&PNG_SIGNATURE[..]) {
        return Err(glb("the base-colour texture is not a PNG; convert it (JPEG is not supported)"));
    }
    let Collector { mut vertices, mut triangles, .. } = collector;
    normalize_winding(&vertices, &mut triangles);
    triangles.retain(|t| !degenerate(&vertices, *t));
    if triangles.is_empty() {
        return Err(glb("every triangle is degenerate"));
    }
    vertices.shrink_to_fit();
    Ok(SceneryMesh { vertices, triangles, texture_png: data.to_vec() })
}

fn geometric_normal(vertices: &[Vertex], t: [u32; 3]) -> [f32; 3] {
    let p = |i: u32| &vertices[i as usize];
    let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
    let e1: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
    let e2: [f32; 3] = std::array::from_fn(|k| c[k] - a[k]);
    [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]]
}

fn degenerate(vertices: &[Vertex], t: [u32; 3]) -> bool {
    let g = geometric_normal(vertices, t);
    !g.iter().all(|v| v.is_finite()) || g.iter().map(|v| v * v).sum::<f32>() < 1e-12
}

/// Retail winding: a triangle in source order has its geometric normal
/// `(p1 - p0) x (p2 - p0)` pointing the way its vertex normals do (checked on
/// every generated road and barrier strip by
/// `generated_road_and_barrier_strips_face_along_their_normals`). Triangles
/// that disagree are flipped, so glTF exporters' winding, mirrored nodes and
/// hand-authored meshes all come out drawn from the normal side.
fn normalize_winding(vertices: &[Vertex], triangles: &mut [[u32; 3]]) {
    for t in triangles.iter_mut() {
        let g = geometric_normal(vertices, *t);
        let facing: f32 = t.iter().map(|&i| (0..3).map(|k| vertices[i as usize][3 + k] * g[k]).sum::<f32>()).sum();
        if facing < 0.0 {
            t.swap(1, 2);
        }
    }
}

/// Greedy triangle strips over `triangles` (each strip's vertex indices,
/// at least 3). Strip triangle `i` is `(s[i], s[i+1], s[i+2])`, flipped when
/// `i` is odd, so a strip reproduces each source triangle's winding exactly;
/// every source triangle appears once.
pub fn stripify(triangles: &[[u32; 3]]) -> Vec<Vec<u32>> {
    // Directed edge (a, b) -> triangles that contain it in that order.
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (i, t) in triangles.iter().enumerate() {
        for k in 0..3 {
            edges.entry((t[k], t[(k + 1) % 3])).or_default().push(i);
        }
    }
    let mut used = vec![false; triangles.len()];
    let mut strips = Vec::new();
    for first in 0..triangles.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let t = triangles[first];
        let mut strip = vec![t[0], t[1], t[2]];
        loop {
            let n = strip.len();
            let (a, b) = (strip[n - 2], strip[n - 1]);
            // The next strip triangle is index n-2: even keeps the source
            // order (a, b, x), odd needs the source order (b, a, x).
            let edge = if (n - 2) % 2 == 0 { (a, b) } else { (b, a) };
            let next = edges.get(&edge).and_then(|list| list.iter().copied().find(|&i| !used[i]));
            let Some(next) = next else { break };
            let t = triangles[next];
            let Some(x) = (0..3).map(|k| (t[k], t[(k + 1) % 3], t[(k + 2) % 3])).find(|&(p, q, _)| (p, q) == edge).map(|(_, _, x)| x) else {
                break;
            };
            used[next] = true;
            strip.push(x);
        }
        strips.push(strip);
    }
    strips
}

impl SceneryMesh {
    /// The mesh scaled by `scale`, turned `yaw_degrees` about +y and moved to
    /// `position`, as GX strips of position, normal and uv vertices.
    pub fn placed_strips(&self, position: [f32; 3], yaw_degrees: f32, scale: f32) -> Result<Vec<Vec<Vec<f32>>>> {
        if !scale.is_finite() || scale <= 0.0 || !yaw_degrees.is_finite() || position.iter().any(|v| !v.is_finite()) {
            return Err(glb("scenery placement needs finite numbers and a positive scale"));
        }
        let (sin, cos) = yaw_degrees.to_radians().sin_cos();
        let turn = |v: [f32; 3]| [cos * v[0] + sin * v[2], v[1], -sin * v[0] + cos * v[2]];
        let placed: Vec<Vec<f32>> = self
            .vertices
            .iter()
            .map(|v| {
                let p = turn([v[0] * scale, v[1] * scale, v[2] * scale]);
                let n = turn([v[3], v[4], v[5]]);
                vec![p[0] + position[0], p[1] + position[1], p[2] + position[2], n[0], n[1], n[2], v[6], v[7]]
            })
            .collect();
        if placed.iter().flatten().any(|v| !v.is_finite()) {
            return Err(glb("the placed model is not finite (scale too large)"));
        }
        Ok(stripify(&self.triangles).into_iter().map(|strip| strip.into_iter().map(|i| placed[i as usize].clone()).collect()).collect())
    }

    /// Bake this GLB mesh into COLI `TrianglePolygonRecord`s (`CourseTriangle`,
    /// 88 bytes each with precomputed face normal and 3 edge normals) for solid
    /// custom prop collision. Degenerate zero-area triangles are skipped.
    pub fn baked_collision_triangles(
        &self,
        position: [f32; 3],
        angles_deg: [f32; 3],
        scale_xyz: [f32; 3],
    ) -> Result<Vec<crate::collision::TrianglePolygonRecord>> {
        if scale_xyz.iter().any(|&s| !s.is_finite() || s <= 0.0)
            || angles_deg.iter().any(|a| !a.is_finite())
            || position.iter().any(|v| !v.is_finite())
        {
            return Err(glb("collision bake needs finite placement, angles, and positive scale"));
        }
        let (sx, cx) = angles_deg[0].to_radians().sin_cos();
        let (sy, cy) = angles_deg[1].to_radians().sin_cos();
        let (sz, cz) = angles_deg[2].to_radians().sin_cos();
        let xform = |v: [f32; 3]| -> [f32; 3] {
            let s = [v[0] * scale_xyz[0], v[1] * scale_xyz[1], v[2] * scale_xyz[2]];
            let p = [s[0], cx * s[1] - sx * s[2], sx * s[1] + cx * s[2]];
            let y = [cy * p[0] + sy * p[2], p[1], -sy * p[0] + cy * p[2]];
            let r = [cz * y[0] - sz * y[1], sz * y[0] + cz * y[1], y[2]];
            [r[0] + position[0], r[1] + position[1], r[2] + position[2]]
        };
        let mut records = Vec::with_capacity(self.triangles.len());
        for &[ia, ib, ic] in &self.triangles {
            let (Some(va), Some(vb), Some(vc)) = (
                self.vertices.get(ia as usize),
                self.vertices.get(ib as usize),
                self.vertices.get(ic as usize),
            ) else {
                continue;
            };
            let a = xform([va[0], va[1], va[2]]);
            let b = xform([vb[0], vb[1], vb[2]]);
            let c = xform([vc[0], vc[1], vc[2]]);
            if let Ok(rec) = crate::collision::TrianglePolygonRecord::from_vertices(a, b, c) {
                records.push(rec);
            }
        }
        Ok(records)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// A 1x1 PNG.
    pub(crate) fn tiny_png() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, 8, 8);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            let data: Vec<u8> = (0..64).flat_map(|i| [(i * 4) as u8, 120, 200 - i as u8]).collect();
            encoder.write_header().unwrap().write_image_data(&data).unwrap();
        }
        out
    }

    pub(crate) fn pad(mut v: Vec<u8>, byte: u8) -> Vec<u8> {
        while !v.len().is_multiple_of(4) {
            v.push(byte);
        }
        v
    }

    pub(crate) fn assemble(json: &Value, bin: &[u8]) -> Vec<u8> {
        let json = pad(serde_json::to_vec(json).unwrap(), b' ');
        let bin = pad(bin.to_vec(), 0);
        let total = 12 + 8 + json.len() + 8 + bin.len();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend((total as u32).to_le_bytes());
        out.extend((json.len() as u32).to_le_bytes());
        out.extend(JSON_CHUNK.to_le_bytes());
        out.extend(json);
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(BIN_CHUNK.to_le_bytes());
        out.extend(bin);
        out
    }

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A unit quad (two triangles) in the xz plane facing +y, one texture.
    /// `clockwise` swaps the winding the exporter wrote.
    pub(crate) fn quad_glb(clockwise: bool, node_extra: Value) -> Vec<u8> {
        let positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        let normals = [0.0, 1.0, 0.0].repeat(4);
        let uvs = [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0];
        let indices: [u16; 6] = if clockwise { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
        let mut bin = f32s(&positions);
        let n_at = bin.len();
        bin.extend(f32s(&normals));
        let uv_at = bin.len();
        bin.extend(f32s(&uvs));
        let i_at = bin.len();
        bin.extend(indices.iter().flat_map(|v| v.to_le_bytes()));
        let png_at = bin.len();
        let png = tiny_png();
        bin.extend(&png);
        let mut node = json!({"mesh": 0});
        if let (Some(dst), Some(src)) = (node.as_object_mut(), node_extra.as_object()) {
            dst.extend(src.clone());
        }
        let doc = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [node],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "indices": 3, "material": 0}]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}],
            "textures": [{"source": 0}],
            "images": [{"bufferView": 4, "mimeType": "image/png"}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": n_at},
                {"buffer": 0, "byteOffset": n_at, "byteLength": uv_at - n_at},
                {"buffer": 0, "byteOffset": uv_at, "byteLength": i_at - uv_at},
                {"buffer": 0, "byteOffset": i_at, "byteLength": 12},
                {"buffer": 0, "byteOffset": png_at, "byteLength": png.len()},
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 4, "type": "VEC2"},
                {"bufferView": 3, "componentType": 5123, "count": 6, "type": "SCALAR"},
            ],
        });
        assemble(&doc, &bin)
    }

    fn facing(mesh: &SceneryMesh) -> Vec<f32> {
        mesh.triangles
            .iter()
            .map(|&t| {
                let g = geometric_normal(&mesh.vertices, t);
                (0..3).map(|k| g[k] * mesh.vertices[t[0] as usize][3 + k]).sum()
            })
            .collect()
    }

    #[test]
    fn a_quad_parses_with_its_texture_and_retail_winding() {
        for clockwise in [false, true] {
            let mesh = parse_glb(&quad_glb(clockwise, json!({}))).unwrap();
            assert_eq!((mesh.vertices.len(), mesh.triangles.len()), (4, 2));
            assert_eq!(mesh.texture_png, tiny_png());
            assert!(facing(&mesh).iter().all(|&d| d > 0.0), "winding follows the +y normals (clockwise: {clockwise})");
        }
    }

    #[test]
    fn node_transforms_are_applied_to_positions_and_normals() {
        // Rotate 90 degrees about z (the +y normal becomes -x), scale 2, move by (10, 0, 0).
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let mesh = parse_glb(&quad_glb(false, json!({"translation": [10.0, 0.0, 0.0], "rotation": [0.0, 0.0, s, s], "scale": [2.0, 2.0, 2.0]}))).unwrap();
        let v = mesh.vertices[1]; // (1,0,0) -> rotated (0,1,0) -> scaled (0,2,0) -> +10
        assert!((v[0] - 10.0).abs() < 1e-4 && (v[1] - 2.0).abs() < 1e-4 && v[2].abs() < 1e-4, "{v:?}");
        assert!((v[3] + 1.0).abs() < 1e-4 && v[4].abs() < 1e-4, "normal turns with the node: {v:?}");
        assert!(facing(&mesh).iter().all(|&d| d > 0.0));
        // A mirroring node flips the geometry; winding still follows the normals.
        let mirrored = parse_glb(&quad_glb(false, json!({"scale": [-1.0, 1.0, 1.0]}))).unwrap();
        assert!(facing(&mirrored).iter().all(|&d| d > 0.0));
        // A matrix node.
        let matrix = parse_glb(&quad_glb(false, json!({"matrix": [1,0,0,0, 0,1,0,0, 0,0,1,0, 5,6,7,1]}))).unwrap();
        assert_eq!(&matrix.vertices[0][..3], &[5.0, 6.0, 7.0]);
        assert!(parse_glb(&quad_glb(false, json!({"scale": [0.0, 1.0, 1.0]}))).is_err(), "singular transform");
        assert!(parse_glb(&quad_glb(false, json!({"rotation": [0, 0, 0, 0]}))).is_err());
    }

    #[test]
    fn placement_scales_turns_and_moves_without_changing_the_facing() {
        let mesh = parse_glb(&quad_glb(false, json!({}))).unwrap();
        let strips = mesh.placed_strips([100.0, 5.0, -20.0], 90.0, 3.0).unwrap();
        let all: Vec<&Vec<f32>> = strips.iter().flatten().collect();
        // Vertex (1,0,0) * 3 turned 90 degrees about +y is (0, 0, -3): + position.
        assert!(all.iter().any(|v| (v[0] - 100.0).abs() < 1e-3 && (v[1] - 5.0).abs() < 1e-3 && (v[2] - -23.0).abs() < 1e-3), "{all:?}");
        assert!(all.iter().all(|v| (v[3].powi(2) + v[4].powi(2) + v[5].powi(2) - 1.0).abs() < 1e-4 && (v[4] - 1.0).abs() < 1e-4));
        assert!(mesh.placed_strips([0.0; 3], 0.0, 0.0).is_err());
        assert!(mesh.placed_strips([0.0; 3], f32::NAN, 1.0).is_err());
        assert!(mesh.placed_strips([f32::INFINITY, 0.0, 0.0], 0.0, 1.0).is_err());
        assert!(mesh.placed_strips([3e38; 3], 0.0, 3e38).is_err());
    }

    #[test]
    fn strips_reproduce_every_triangle_with_its_winding() {
        // A fan of quads with shared vertices.
        let mut triangles = Vec::new();
        for i in 0..6u32 {
            triangles.push([2 * i, 2 * i + 1, 2 * i + 2]);
            triangles.push([2 * i + 2, 2 * i + 1, 2 * i + 3]);
        }
        triangles.push([40, 41, 42]);
        let strips = stripify(&triangles);
        assert_eq!(strips.iter().map(|s| s.len() - 2).sum::<usize>(), triangles.len());
        assert!(strips.len() < triangles.len(), "adjacent triangles are joined: {strips:?}");
        let mut got: Vec<[u32; 3]> = Vec::new();
        for s in &strips {
            for i in 0..s.len() - 2 {
                got.push(if i % 2 == 0 { [s[i], s[i + 1], s[i + 2]] } else { [s[i + 1], s[i], s[i + 2]] });
            }
        }
        let canon = |t: [u32; 3]| {
            let k = (0..3).min_by_key(|&k| t[k]).unwrap();
            [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
        };
        let mut want: Vec<_> = triangles.iter().copied().map(canon).collect();
        let mut got: Vec<_> = got.into_iter().map(canon).collect();
        want.sort();
        got.sort();
        assert_eq!(got, want, "same triangles, same winding");
        assert!(stripify(&[]).is_empty());
    }

    #[test]
    fn unsupported_content_is_refused_with_a_reason() {
        let good = quad_glb(false, json!({}));
        let doc = |edit: &dyn Fn(&mut Value)| -> Result<SceneryMesh> {
            let (json, bin) = split(&good);
            let mut json = json;
            edit(&mut json);
            parse_glb(&assemble(&json, &bin))
        };
        let refuse = |edit: &dyn Fn(&mut Value), needle: &str| {
            let error = doc(edit).unwrap_err().to_string();
            assert!(error.contains(needle), "{error} should mention {needle}");
        };
        assert!(doc(&|_| {}).is_ok());
        refuse(&|j| j["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]), "extensions");
        refuse(&|j| j["animations"] = json!([{}]), "animations");
        refuse(&|j| j["buffers"][0]["uri"] = json!("x.bin"), "external");
        refuse(&|j| j["meshes"][0]["primitives"][0]["mode"] = json!(5), "not triangles");
        refuse(&|j| { j["meshes"][0]["primitives"][0]["attributes"].as_object_mut().unwrap().remove("NORMAL"); }, "NORMAL");
        refuse(&|j| { j["meshes"][0]["primitives"][0]["attributes"].as_object_mut().unwrap().remove("TEXCOORD_0"); }, "TEXCOORD_0");
        refuse(&|j| { j["meshes"][0]["primitives"][0].as_object_mut().unwrap().remove("material"); }, "material");
        refuse(&|j| j["accessors"][0]["sparse"] = json!({}), "sparse");
        refuse(&|j| j["accessors"][3]["count"] = json!(5), "multiple of 3");
        refuse(&|j| j["accessors"][0]["count"] = json!(400), "past");
        refuse(&|j| j["accessors"][0]["componentType"] = json!(5123), "component type");
        refuse(&|j| j["accessors"][1]["count"] = json!(3), "different counts");
        refuse(&|j| j["images"][0]["mimeType"] = json!("image/jpeg"), "PNG");
        refuse(&|j| { j["images"][0].as_object_mut().unwrap().remove("bufferView"); j["images"][0]["uri"] = json!("t.png"); }, "embedded");
        refuse(&|j| j["nodes"][0]["skin"] = json!(0), "skin");
        refuse(&|j| j["nodes"][0]["children"] = json!([0]), "deep");
        refuse(&|j| j["scenes"] = json!([{"nodes": []}]), "no mesh");
        refuse(&|j| j["scenes"][0]["nodes"] = json!([7]), "does not exist");
        refuse(&|j| j["bufferViews"][3]["buffer"] = json!(1), "buffer 0");
        refuse(&|j| j["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["texCoord"] = json!(1), "TEXCOORD_0");
        // Two different textures are refused.
        refuse(
            &|j| {
                j["meshes"][0]["primitives"] = json!([j["meshes"][0]["primitives"][0].clone(), j["meshes"][0]["primitives"][0].clone()]);
                j["meshes"][0]["primitives"][1]["material"] = json!(1);
                j["materials"] = json!([j["materials"][0].clone(), {"pbrMetallicRoughness": {"baseColorTexture": {"index": 1}}}]);
                j["textures"] = json!([{"source": 0}, {"source": 1}]);
                j["images"] = json!([j["images"][0].clone(), j["images"][0].clone()]);
            },
            "single texture",
        );
    }

    fn split(glb: &[u8]) -> (Value, Vec<u8>) {
        let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let json = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();
        let bin_at = 20 + json_len;
        let bin_len = u32::from_le_bytes(glb[bin_at..bin_at + 4].try_into().unwrap()) as usize;
        (json, glb[bin_at + 8..bin_at + 8 + bin_len].to_vec())
    }

    #[test]
    fn malformed_files_are_errors_not_panics() {
        let good = quad_glb(false, json!({}));
        assert!(parse_glb(&[]).is_err());
        assert!(parse_glb(b"glTF").is_err());
        assert!(parse_glb(b"OggS not a glb at all....").is_err());
        let mut v1 = good.clone();
        v1[4] = 1;
        assert!(parse_glb(&v1).is_err());
        let mut long = good.clone();
        long[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_glb(&long).is_err(), "declared length beyond the file");
        let mut chunk = good.clone();
        chunk[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_glb(&chunk).is_err(), "chunk beyond the file");
        for cut in (0..good.len()).step_by(7) {
            let _ = parse_glb(&good[..cut]);
        }
        let mut state = 0x1234_5678u32;
        for _ in 0..1500 {
            let mut m = good.clone();
            for _ in 0..4 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (state >> 8) as usize % m.len();
                m[at] ^= (state >> 5) as u8 | 1;
            }
            let _ = parse_glb(&m);
        }
        let huge = vec![b'x'; MAX_GLB_BYTES + 1];
        assert!(parse_glb(&huge).unwrap_err().to_string().contains("at most"));
    }

    #[test]
    fn too_many_triangles_and_out_of_range_indices_are_refused() {
        let (mut json, mut bin) = split(&quad_glb(false, json!({})));
        // Point an index past the four vertices.
        let i_at = json["bufferViews"][3]["byteOffset"].as_u64().unwrap() as usize;
        bin[i_at + 4..i_at + 6].copy_from_slice(&9u16.to_le_bytes());
        assert!(parse_glb(&assemble(&json, &bin)).unwrap_err().to_string().contains("past the vertex"));
        // A degenerate-only model.
        let (j2, mut b2) = split(&quad_glb(false, json!({})));
        b2[..48].fill(0);
        assert!(parse_glb(&assemble(&j2, &b2)).is_err());
        json["accessors"][0]["count"] = json!(0);
        assert!(parse_glb(&assemble(&json, &bin)).is_err());
    }

    #[test]
    fn strided_and_unindexed_accessors_are_read() {
        // Interleave position + normal in one view with a stride of 24.
        let positions = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0f32];
        let mut bin = Vec::new();
        for i in 0..3 {
            bin.extend(f32s(&positions[i * 3..i * 3 + 3]));
            bin.extend(f32s(&[0.0, 1.0, 0.0]));
        }
        let uv_at = bin.len();
        bin.extend(f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]));
        let png_at = bin.len();
        let png = tiny_png();
        bin.extend(&png);
        let doc = json!({
            "asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "material": 0}]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}],
            "textures": [{"source": 0}], "images": [{"bufferView": 2}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteLength": uv_at, "byteStride": 24},
                {"buffer": 0, "byteOffset": uv_at, "byteLength": 24},
                {"buffer": 0, "byteOffset": png_at, "byteLength": png.len()},
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 0, "byteOffset": 12, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"},
            ],
        });
        let mesh = parse_glb(&assemble(&doc, &bin)).unwrap();
        assert_eq!(mesh.triangles.len(), 1);
        assert_eq!(mesh.vertices[2], [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
        assert!(facing(&mesh)[0] > 0.0);
    }
}
