//! Milestone 4 step 2: checked edits of an imported retail track graph.
//!
//! The model is `gx_formats::coli_layout::TrackGraph` (exact tree). Edits
//! change segment keyframes, move or scale a whole root, or change a road's
//! width; checkpoint records are then recompiled from the edited curves with
//! the same rule the generator uses (`crate::checkpoints::compile`), and the
//! checkpoint grid is rebuilt. Everything not addressed by an edit stays
//! byte-identical.

use crate::checkpoints::{CompiledCheckpoint, RECORD_SIZE, arc_length, compile};
use crate::generate::PROFILE_FLAGS;
use crate::curve::{Channel, Keyframe, SHAPE_MASK, SegmentChain, SegmentCurves};
use gx_formats::coli_layout::{CURVE_CHANNELS, TrackGraph, TrackSegment};
use serde::Deserialize;
use thiserror::Error;

/// Segment flag of a junction route (working notes "2026-09-25-m5-junctions-and-corners").
pub const ROUTE_FLAG: u32 = 0x0400_0000;

fn f32_at(bytes: &[u8], at: usize) -> f32 {
    f32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// A keyframe as stored: 20 big-endian bytes.
pub fn keyframe_of(raw: &[u8; 20]) -> Keyframe {
    Keyframe {
        interpolation: u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]),
        time: f32_at(raw, 4),
        value: f32_at(raw, 8),
        tangent_in: f32_at(raw, 12),
        tangent_out: f32_at(raw, 16),
    }
}

/// The curves of one segment (statics from `+0x14`, channels as stored).
pub fn segment_curves(segment: &TrackSegment) -> SegmentCurves {
    let mut curves = SegmentCurves::default();
    for (index, value) in curves.statics.iter_mut().enumerate() {
        *value = f32_at(&segment.fields, 0x14 + 4 * index);
    }
    for (channel, keys) in curves.channels.iter_mut().zip(&segment.channels) {
        *channel = Channel { keys: keys.iter().map(keyframe_of).collect() };
    }
    curves
}

/// The segment chain that record `record` of a node on `root` follows.
///
/// Record 0 is the root down through single children to the first shape
/// leaf; at a junction path (several children) it stops at the path.
/// A profile-road leaf is dropped (its checkpoints follow the chain above it).
/// Record `k >= 1` follows the k-th route child (flag [`ROUTE_FLAG`]) of the
/// junction path and then single children to the leaf. `None` when the tree
/// does not fit (the record is then not modelled).
pub fn record_chain(root: &TrackSegment, record: usize) -> Option<SegmentChain> {
    let mut segments = Vec::new();
    let mut current = root;
    loop {
        segments.push(segment_curves(current));
        let flags = current.flags();
        if flags & SHAPE_MASK != 0 {
            // A profile road's checkpoints follow the chain above its leaf.
            if flags & SHAPE_MASK == PROFILE_FLAGS & SHAPE_MASK {
                segments.pop();
            }
            return Some(SegmentChain { segments, leaf_flags: flags });
        }
        match current.children.len() {
            0 => return None,
            1 => current = &current.children[0],
            _ if record == 0 => return Some(SegmentChain { segments, leaf_flags: 0 }),
            _ => current = current.children.iter().filter(|child| child.flags() & ROUTE_FLAG != 0).nth(record - 1)?,
        }
    }
}

// --- edit operations -------------------------------------------------------

/// Largest keyframe count a channel may reach (retail's largest is far below).
pub const MAX_KEYFRAMES: usize = 4096;
/// Largest magnitude accepted for a value, tangent or time.
pub const MAX_MAGNITUDE: f32 = 1.0e7;
/// Interpolation codes retail uses: 0 step, 1 linear, 2 and 3 cubic.
pub const MAX_INTERPOLATION: u32 = 3;
/// Radius in world units the checkpoint grid pads every node's extent with
/// (retail's grid never needs more, and never less than a subset of it).
pub const GRID_PADDING: f32 = 500.0;

/// A curve channel by index (0..9) or name (`sx sy sz rx ry rz tx ty tz`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ChannelRef {
    Index(usize),
    Name(String),
}

impl ChannelRef {
    fn resolve(&self) -> Result<usize, EditError> {
        match self {
            Self::Index(index) if *index < 9 => Ok(*index),
            Self::Index(index) => Err(EditError::Channel(index.to_string())),
            Self::Name(name) => {
                CURVE_CHANNELS.iter().position(|known| known == name).ok_or_else(|| EditError::Channel(name.clone()))
            }
        }
    }
}

fn default_interpolation() -> u32 {
    2
}

fn default_pivot() -> [f32; 3] {
    [0.0; 3]
}

/// One edit. `root` indexes `TrackGraph::roots`; `segment` is the child-index
/// path from that root (`[]` is the root itself, `[1, 0]` its second child's
/// first child).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditOp {
    /// Change fields of keyframe `index` (at least one of the optional fields).
    SetKeyframe {
        root: usize,
        #[serde(default)]
        segment: Vec<usize>,
        channel: ChannelRef,
        index: usize,
        value: Option<f32>,
        time: Option<f32>,
        tangent_in: Option<f32>,
        tangent_out: Option<f32>,
        interpolation: Option<u32>,
    },
    /// Insert a keyframe at `time` (kept sorted; a duplicate time is refused).
    AddKeyframe {
        root: usize,
        #[serde(default)]
        segment: Vec<usize>,
        channel: ChannelRef,
        time: f32,
        value: f32,
        #[serde(default)]
        tangent_in: f32,
        #[serde(default)]
        tangent_out: f32,
        #[serde(default = "default_interpolation")]
        interpolation: u32,
    },
    /// Remove keyframe `index`; the channel keeps at least one key.
    RemoveKeyframe {
        root: usize,
        #[serde(default)]
        segment: Vec<usize>,
        channel: ChannelRef,
        index: usize,
    },
    /// Set the segment's static transform value for a channel (used while
    /// the channel has no keyframes).
    SetStatic {
        root: usize,
        #[serde(default)]
        segment: Vec<usize>,
        channel: ChannelRef,
        value: f32,
    },
    /// Move a whole root (and everything under it) rigidly.
    TranslateRoot { root: usize, delta: [f32; 3] },
    /// Scale a whole root uniformly about `pivot` (world units): its path,
    /// offsets and widths all scale by `factor`.
    ScaleRoot {
        root: usize,
        factor: f32,
        #[serde(default = "default_pivot")]
        pivot: [f32; 3],
    },
    /// Set the road width (scale x) of one segment, or of every shape leaf
    /// (road, pipe, ...) under the root; a keyed width becomes constant.
    SetWidth {
        root: usize,
        #[serde(default)]
        segment: Option<Vec<usize>>,
        width: f32,
    },
    /// Multiply the road width, keeping its shape along the road.
    ScaleWidth {
        root: usize,
        #[serde(default)]
        segment: Option<Vec<usize>>,
        factor: f32,
    },
}

#[derive(Debug, Error)]
pub enum EditError {
    #[error("the edited graph has other roots or nodes than the original")]
    Structure,
    #[error("root {0} does not exist")]
    Root(usize),
    #[error("root {root} has no segment at path {path:?}")]
    Segment { root: usize, path: Vec<usize> },
    #[error("unknown channel {0:?} (use 0..9 or sx sy sz rx ry rz tx ty tz)")]
    Channel(String),
    #[error("channel {channel} has {count} keyframes; index {index} is out of range")]
    Index { channel: &'static str, index: usize, count: usize },
    #[error("{what} must be finite, got {value}")]
    NotFinite { what: &'static str, value: f32 },
    #[error("{what} {value} is outside {min}..={max}")]
    Range { what: &'static str, value: f32, min: f32, max: f32 },
    #[error("keyframe times of channel {0} must not decrease, and an added key needs a new time")]
    Order(&'static str),
    #[error("channel {channel} would have {count} keyframes (limit {limit})")]
    TooMany { channel: &'static str, count: usize, limit: usize },
    #[error("a channel keeps at least one keyframe")]
    LastKeyframe,
    #[error("set_keyframe changes nothing: give value, time, tangent_in, tangent_out or interpolation")]
    NoFields,
    #[error("interpolation {0} is not 0..={MAX_INTERPOLATION}")]
    Interpolation(u32),
    #[error("root {0} has no shape leaf to set the width of")]
    NoLeaf(usize),
    #[error("the edit needs the root's translation x to move, but the root is a capsule tunnel (its tx is a floor half-width)")]
    TunnelRoot,
    #[error("{count} checkpoint records are not modelled by the curve compiler (their chain does not reproduce retail); edit them with translate_root or pass allow_stale to leave them unchanged")]
    Stale { count: usize },
    #[error("checkpoint record {node}/{record} would be non-finite")]
    NonFiniteRecord { node: usize, record: usize },
    #[error(transparent)]
    Coli(#[from] gx_formats::Error),
}

/// Options for [`edit_track`].
#[derive(Debug, Clone, Copy, Default)]
pub struct EditOptions {
    /// Leave checkpoint records the curve compiler cannot reproduce unchanged
    /// (they stay at their retail values) instead of refusing the edit.
    pub allow_stale: bool,
}

/// What an edit did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditReport {
    pub roots_touched: Vec<usize>,
    /// Records whose planes and width followed the edited curves.
    pub records_recompiled: usize,
    /// Records moved rigidly (translate only; exact for every record).
    pub records_shifted: usize,
    /// Records left at retail values (`allow_stale`).
    pub records_stale: usize,
    /// Records whose cumulative distances moved.
    pub records_redistanced: usize,
    pub grid_rebuilt: bool,
    pub track_length_before: f32,
    pub track_length_after: f32,
}

fn finite(what: &'static str, value: f32) -> Result<f32, EditError> {
    if !value.is_finite() {
        return Err(EditError::NotFinite { what, value });
    }
    if value.abs() > MAX_MAGNITUDE {
        return Err(EditError::Range { what, value, min: -MAX_MAGNITUDE, max: MAX_MAGNITUDE });
    }
    Ok(value)
}

fn put_f32(bytes: &mut [u8], at: usize, value: f32) {
    bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

fn segment_mut<'a>(graph: &'a mut TrackGraph, root: usize, path: &[usize]) -> Result<&'a mut TrackSegment, EditError> {
    let mut segment = graph.roots.get_mut(root).ok_or(EditError::Root(root))?;
    for &child in path {
        segment = segment
            .children
            .get_mut(child)
            .ok_or_else(|| EditError::Segment { root, path: path.to_vec() })?;
    }
    Ok(segment)
}

fn check_order(channel: usize, keys: &[[u8; 20]]) -> Result<(), EditError> {
    if keys.len() > MAX_KEYFRAMES {
        return Err(EditError::TooMany { channel: CURVE_CHANNELS[channel], count: keys.len(), limit: MAX_KEYFRAMES });
    }
    let times: Vec<f32> = keys.iter().map(|key| keyframe_of(key).time).collect();
    if times.windows(2).any(|pair| pair[1] < pair[0]) {
        return Err(EditError::Order(CURVE_CHANNELS[channel]));
    }
    Ok(())
}

fn key_bytes(interpolation: u32, time: f32, value: f32, tangent_in: f32, tangent_out: f32) -> Result<[u8; 20], EditError> {
    if interpolation > MAX_INTERPOLATION {
        return Err(EditError::Interpolation(interpolation));
    }
    Ok(Keyframe {
        interpolation,
        time: finite("keyframe time", time)?,
        value: finite("keyframe value", value)?,
        tangent_in: finite("keyframe tangent", tangent_in)?,
        tangent_out: finite("keyframe tangent", tangent_out)?,
    }
    .to_bytes())
}

/// Apply `f` to a channel's value (and, for keys, tangents scale too when
/// `scale_tangents`): keyed channels map every key, an unkeyed one its static.
fn map_channel(segment: &mut TrackSegment, channel: usize, value: impl Fn(f32) -> f32, tangent: impl Fn(f32) -> f32) -> Result<(), EditError> {
    if segment.channels[channel].is_empty() {
        let at = 0x14 + 4 * channel;
        let new = finite("static value", value(f32_at(&segment.fields, at)))?;
        put_f32(&mut segment.fields, at, new);
        return Ok(());
    }
    for key in &mut segment.channels[channel] {
        let old = keyframe_of(key);
        *key = key_bytes(
            old.interpolation,
            old.time,
            value(old.value),
            tangent(old.tangent_in),
            tangent(old.tangent_out),
        )?;
    }
    Ok(())
}

pub(crate) fn shape_leaves(segment: &TrackSegment, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    if segment.flags() & SHAPE_MASK != 0 {
        out.push(path.clone());
    }
    for (index, child) in segment.children.iter().enumerate() {
        path.push(index);
        shape_leaves(child, path, out);
        path.pop();
    }
}

/// Per-root state while ops apply: `rigid` stays `Some(total delta)` while
/// only `translate_root` touched the root.
#[derive(Debug, Clone, Copy, Default)]
struct RootState {
    touched: bool,
    rigid: Option<[f32; 3]>,
}

fn apply_op(graph: &mut TrackGraph, states: &mut [RootState], op: &EditOp) -> Result<(), EditError> {
    let root = match op {
        EditOp::SetKeyframe { root, .. }
        | EditOp::AddKeyframe { root, .. }
        | EditOp::RemoveKeyframe { root, .. }
        | EditOp::SetStatic { root, .. }
        | EditOp::ScaleRoot { root, .. }
        | EditOp::SetWidth { root, .. }
        | EditOp::ScaleWidth { root, .. }
        | EditOp::TranslateRoot { root, .. } => *root,
    };
    if root >= graph.roots.len() {
        return Err(EditError::Root(root));
    }
    match op {
        EditOp::SetKeyframe { segment, channel, index, value, time, tangent_in, tangent_out, interpolation, .. } => {
            if value.is_none() && time.is_none() && tangent_in.is_none() && tangent_out.is_none() && interpolation.is_none() {
                return Err(EditError::NoFields);
            }
            let channel = channel.resolve()?;
            let target = segment_mut(graph, root, segment)?;
            let keys = &mut target.channels[channel];
            let count = keys.len();
            let old = keyframe_of(keys.get(*index).ok_or(EditError::Index { channel: CURVE_CHANNELS[channel], index: *index, count })?);
            keys[*index] = key_bytes(
                interpolation.unwrap_or(old.interpolation),
                time.unwrap_or(old.time),
                value.unwrap_or(old.value),
                tangent_in.unwrap_or(old.tangent_in),
                tangent_out.unwrap_or(old.tangent_out),
            )?;
            check_order(channel, keys)?;
        }
        EditOp::AddKeyframe { segment, channel, time, value, tangent_in, tangent_out, interpolation, .. } => {
            let channel = channel.resolve()?;
            let key = key_bytes(*interpolation, *time, *value, *tangent_in, *tangent_out)?;
            let keys = &mut segment_mut(graph, root, segment)?.channels[channel];
            if keys.iter().any(|existing| keyframe_of(existing).time == *time) {
                return Err(EditError::Order(CURVE_CHANNELS[channel]));
            }
            let at = keys.iter().position(|existing| keyframe_of(existing).time > *time).unwrap_or(keys.len());
            keys.insert(at, key);
            check_order(channel, keys)?;
        }
        EditOp::RemoveKeyframe { segment, channel, index, .. } => {
            let channel = channel.resolve()?;
            let keys = &mut segment_mut(graph, root, segment)?.channels[channel];
            if *index >= keys.len() {
                return Err(EditError::Index { channel: CURVE_CHANNELS[channel], index: *index, count: keys.len() });
            }
            if keys.len() == 1 {
                return Err(EditError::LastKeyframe);
            }
            keys.remove(*index);
        }
        EditOp::SetStatic { segment, channel, value, .. } => {
            let channel = channel.resolve()?;
            let value = finite("static value", *value)?;
            put_f32(&mut segment_mut(graph, root, segment)?.fields, 0x14 + 4 * channel, value);
        }
        EditOp::TranslateRoot { delta, .. } => {
            for value in delta {
                finite("translation", *value)?;
            }
            let target = &mut graph.roots[root];
            if target.flags() & SHAPE_MASK == crate::curve::TUNNEL_FLAGS && delta[0] != 0.0 {
                return Err(EditError::TunnelRoot);
            }
            for (axis, &d) in delta.iter().enumerate() {
                if d != 0.0 {
                    map_channel(target, 6 + axis, |v| v + d, |t| t)?;
                }
            }
        }
        EditOp::ScaleRoot { factor, pivot, .. } => {
            if !factor.is_finite() || !(0.01..=100.0).contains(factor) {
                return Err(EditError::Range { what: "scale factor", value: *factor, min: 0.01, max: 100.0 });
            }
            for value in pivot {
                finite("pivot", *value)?;
            }
            let (f, target) = (*factor, &mut graph.roots[root]);
            // A factor of one changes nothing (and must not turn -0.0 into 0.0).
            for axis in (0..3).filter(|_| f != 1.0) {
                let p = pivot[axis];
                map_channel(target, 6 + axis, |v| p + f * (v - p), |t| t * f)?;
                map_channel(target, axis, |v| v * f, |t| t * f)?;
            }
        }
        EditOp::SetWidth { segment, width, .. } => {
            if !width.is_finite() || *width <= 0.0 || *width > 1.0e5 {
                return Err(EditError::Range { what: "road width", value: *width, min: f32::MIN_POSITIVE, max: 1.0e5 });
            }
            for path in width_targets(graph, root, segment.as_deref())? {
                let target = segment_mut(graph, root, &path)?;
                put_f32(&mut target.fields, 0x14, *width);
                target.channels[0].clear();
            }
        }
        EditOp::ScaleWidth { segment, factor, .. } => {
            if !factor.is_finite() || !(0.01..=100.0).contains(factor) {
                return Err(EditError::Range { what: "width factor", value: *factor, min: 0.01, max: 100.0 });
            }
            let f = *factor;
            for path in width_targets(graph, root, segment.as_deref())? {
                map_channel(segment_mut(graph, root, &path)?, 0, |v| v * f, |t| t * f)?;
            }
        }
    }
    let state = &mut states[root];
    match (op, state.touched, state.rigid) {
        (EditOp::TranslateRoot { delta, .. }, false, _) => state.rigid = Some(*delta),
        (EditOp::TranslateRoot { delta, .. }, true, Some(total)) => state.rigid = Some(std::array::from_fn(|i| total[i] + delta[i])),
        _ => state.rigid = None,
    }
    state.touched = true;
    Ok(())
}

fn width_targets(graph: &mut TrackGraph, root: usize, segment: Option<&[usize]>) -> Result<Vec<Vec<usize>>, EditError> {
    match segment {
        Some(path) => {
            segment_mut(graph, root, path)?;
            Ok(vec![path.to_vec()])
        }
        None => {
            let mut leaves = Vec::new();
            shape_leaves(&graph.roots[root], &mut Vec::new(), &mut leaves);
            if leaves.is_empty() {
                return Err(EditError::NoLeaf(root));
            }
            Ok(leaves)
        }
    }
}

// --- recompute -------------------------------------------------------------

/// Record layout: start plane `{d +0x08, normal +0x0c, position +0x18}`, end
/// plane `{d +0x24, normal +0x28, position +0x34}`, distances `+0x40/+0x44`,
/// width `+0x48`.
fn record_f32(record: &[u8; RECORD_SIZE], at: usize) -> f32 {
    f32_at(record, at)
}

/// Whether the curve compiler reproduces a stored record's geometry (the
/// tolerances of the retail compiler tests: 0.05 position, 0.005 normal,
/// 0.001 width).
pub(crate) fn geometry_matches(record: &[u8; RECORD_SIZE], compiled: &CompiledCheckpoint) -> bool {
    let close = |at: usize, values: [f32; 3], tolerance: f32| (0..3).all(|i| (record_f32(record, at + 4 * i) - values[i]).abs() < tolerance);
    close(0x18, compiled.start.position, 0.05)
        && close(0x34, compiled.end.position, 0.05)
        && close(0x0c, compiled.start.normal, 0.005)
        && close(0x28, compiled.end.normal, 0.005)
        && (record_f32(record, 0x48) - compiled.width).abs() < 0.001
}

/// `record` moved by the model's change from `old` to `new`, field by field;
/// a field the model did not change stays byte-identical.
fn patch_record(record: &mut [u8; RECORD_SIZE], old: &CompiledCheckpoint, new: &CompiledCheckpoint) {
    let mut apply = |at: usize, old: f32, new: f32| {
        if old.to_bits() != new.to_bits() {
            let value = record_f32(record, at) + (new - old);
            put_f32(record, at, value);
        }
    };
    for (base, old, new) in [(0x08, &old.start, &new.start), (0x24, &old.end, &new.end)] {
        apply(base, old.d, new.d);
        for i in 0..3 {
            apply(base + 4 + 4 * i, old.normal[i], new.normal[i]);
            apply(base + 0x10 + 4 * i, old.position[i], new.position[i]);
        }
    }
    apply(0x48, old.width, new.width);
}

/// `record` moved rigidly by `delta` (planes stay parallel: `d' = d - n·delta`).
fn shift_record(record: &mut [u8; RECORD_SIZE], delta: [f32; 3]) {
    for base in [0x08, 0x24] {
        let normal: [f64; 3] = std::array::from_fn(|i| f64::from(record_f32(record, base + 4 + 4 * i)));
        let dot: f64 = (0..3).map(|i| normal[i] * f64::from(delta[i])).sum();
        let d = (f64::from(record_f32(record, base)) - dot) as f32;
        put_f32(record, base, d);
        for (i, d) in delta.iter().enumerate() {
            let at = base + 0x10 + 4 * i;
            let position = record_f32(record, at) + d;
            put_f32(record, at, position);
        }
    }
}

#[derive(Default)]
struct Counts {
    recompiled: usize,
    shifted: usize,
    stale: usize,
    redistanced: usize,
    track_shift: f64,
}

/// Bring every checkpoint record, the distances and the track length in line
/// with the edited roots (see [`EditOp`]).
fn retrace(original: &TrackGraph, graph: &mut TrackGraph, states: &[RootState]) -> Result<Counts, EditError> {
    let mut counts = Counts::default();
    let mut shift = 0f64;
    for n in 0..graph.nodes.len() {
        let root = graph.nodes[n].root;
        let state = states[root];
        let before = &original.nodes[n].checkpoints;
        if before.is_empty() {
            continue;
        }
        let (start0, end0) = (f64::from(record_f32(&before[0], 0x40)), f64::from(record_f32(&before[0], 0x44)));
        let mut ratio = 1.0f64;
        if state.touched && state.rigid.is_none() {
            let (t0, t1) = (record_f32(&before[0], 0), record_f32(&before[0], 4));
            if let (Some(old), Some(new)) = (record_chain(&original.roots[root], 0), record_chain(&graph.roots[root], 0)) {
                let (la, lb) = (arc_length(&old, t0, t1), arc_length(&new, t0, t1));
                if la > 1e-6 && lb.is_finite() {
                    ratio = lb / la;
                    if (ratio - 1.0).abs() < 1e-6 {
                        ratio = 1.0;
                    }
                }
            }
        }
        for (k, stored) in before.iter().copied().enumerate() {
            let record = &mut graph.nodes[n].checkpoints[k];
            if state.touched {
                match state.rigid {
                    Some(delta) if delta != [0.0; 3] => {
                        shift_record(record, delta);
                        counts.shifted += 1;
                    }
                    Some(_) => {}
                    None => {
                        let (t0, t1) = (record_f32(&stored, 0), record_f32(&stored, 4));
                        let chains = (record_chain(&original.roots[root], k), record_chain(&graph.roots[root], k));
                        match chains {
                            (Some(old), Some(new)) => {
                                let (old, new) = (compile(&old, t0, t1, 0.0), compile(&new, t0, t1, 0.0));
                                let unchanged = old.start == new.start && old.end == new.end && old.width.to_bits() == new.width.to_bits();
                                if unchanged {
                                    // the edit does not reach this record
                                } else if geometry_matches(&stored, &old) {
                                    patch_record(record, &old, &new);
                                    counts.recompiled += 1;
                                } else {
                                    counts.stale += 1;
                                }
                            }
                            _ => counts.stale += 1,
                        }
                    }
                }
            }
            if shift != 0.0 || ratio != 1.0 {
                let (s, e) = (f64::from(record_f32(&stored, 0x40)), f64::from(record_f32(&stored, 0x44)));
                let start = s + shift;
                put_f32(record, 0x40, start as f32);
                put_f32(record, 0x44, (start + (e - s) * ratio) as f32);
                counts.redistanced += 1;
            }
            for at in (0..0x4c).step_by(4) {
                if !record_f32(record, at).is_finite() {
                    return Err(EditError::NonFiniteRecord { node: n, record: k });
                }
            }
        }
        shift += (end0 - start0) * ratio - (end0 - start0);
    }
    counts.track_shift = shift;
    Ok(counts)
}

/// Apply `ops` in order to `graph`, then recompute checkpoint records,
/// cumulative distances and the track length. Atomic: on error `graph` is
/// unchanged. The checkpoint grid is not touched here ([`rebuild_grid`]).
pub fn apply_edits(graph: &mut TrackGraph, ops: &[EditOp], options: EditOptions) -> Result<EditReport, EditError> {
    let original = graph.clone();
    let mut work = graph.clone();
    let mut states = vec![RootState::default(); work.roots.len()];
    for op in ops {
        apply_op(&mut work, &mut states, op)?;
    }
    let counts = retrace(&original, &mut work, &states)?;
    finish(&original, work, &states, counts, options, graph)
}

/// The checkpoint grid for `graph` under header bounds `[min_x, min_z,
/// cell_x, cell_z]` and `subdivisions`: a node is listed in every cell its
/// checkpoint extent (start and end plane positions of all its records,
/// on x and z) touches after padding by [`GRID_PADDING`]. Retail's grid never
/// lists a node outside that rule (all 37 courses; the rule adds a few cells
/// beyond retail's), and a cell nobody touches is null, as in retail.
pub fn rebuild_grid(graph: &TrackGraph, bounds: [f32; 4], subdivisions: [usize; 2]) -> Vec<Option<Vec<u16>>> {
    let [sub_x, sub_z] = subdivisions;
    let [min_x, min_z, cell_x, cell_z] = bounds;
    let mut grid: Vec<Option<Vec<u16>>> = vec![None; sub_x * sub_z];
    for (n, node) in graph.nodes.iter().enumerate() {
        let mut low = [f32::MAX; 2];
        let mut high = [f32::MIN; 2];
        for record in &node.checkpoints {
            for at in [0x18, 0x34] {
                let (x, z) = (record_f32(record, at), record_f32(record, at + 8));
                low = [low[0].min(x), low[1].min(z)];
                high = [high[0].max(x), high[1].max(z)];
            }
        }
        if node.checkpoints.is_empty() {
            continue;
        }
        for (cell, list) in grid.iter_mut().enumerate() {
            let (cx, cz) = ((cell % sub_x) as f32, (cell / sub_x) as f32);
            let (x0, x1) = (min_x + cx * cell_x, min_x + (cx + 1.0) * cell_x);
            let (z0, z1) = (min_z + cz * cell_z, min_z + (cz + 1.0) * cell_z);
            if x1 >= low[0] - GRID_PADDING && x0 <= high[0] + GRID_PADDING && z1 >= low[1] - GRID_PADDING && z0 <= high[1] + GRID_PADDING {
                list.get_or_insert_with(Vec::new).push(n as u16);
            }
        }
    }
    grid
}

/// Write `graph` into `coli` through the exact tree writer, cutting the
/// previous edit's dead copy off the file tail when that is provably safe
/// (`write_track_graph_compact`), so repeated edits do not grow the COLI.
pub fn write_graph(coli: &[u8], graph: &TrackGraph, recompute_bounds: bool) -> Result<Vec<u8>, gx_formats::Error> {
    use gx_formats::coli_layout::{write_track_graph, write_track_graph_compact};
    write_track_graph_compact(coli, graph, recompute_bounds).or_else(|_| write_track_graph(coli, graph, recompute_bounds))
}

/// Recompute checkpoint records, distances and the track length of
/// `edited`, a copy of `original` whose root curves were changed by other
/// means than [`EditOp`]s (e.g. [`crate::refit`]); every root that differs
/// is treated as a non-rigid edit. The grid is not touched here.
pub fn recompute_edited(original: &TrackGraph, edited: &mut TrackGraph, options: EditOptions) -> Result<EditReport, EditError> {
    if original.roots.len() != edited.roots.len() || original.nodes.len() != edited.nodes.len() {
        return Err(EditError::Structure);
    }
    let states: Vec<RootState> =
        original.roots.iter().zip(&edited.roots).map(|(a, b)| RootState { touched: a != b, rigid: None }).collect();
    let mut work = edited.clone();
    let counts = retrace(original, &mut work, &states)?;
    finish(original, work, &states, counts, options, edited)
}

fn finish(
    original: &TrackGraph,
    mut work: TrackGraph,
    states: &[RootState],
    counts: Counts,
    options: EditOptions,
    graph: &mut TrackGraph,
) -> Result<EditReport, EditError> {
    if counts.stale > 0 && !options.allow_stale {
        return Err(EditError::Stale { count: counts.stale });
    }
    if counts.track_shift != 0.0 {
        let length = (f64::from(original.track_length) + counts.track_shift) as f32;
        if !length.is_finite() || length <= 0.0 {
            return Err(EditError::Range { what: "track length", value: length, min: f32::MIN_POSITIVE, max: f32::MAX });
        }
        work.track_length = length;
    }
    let report = EditReport {
        roots_touched: states.iter().enumerate().filter(|(_, state)| state.touched).map(|(root, _)| root).collect(),
        records_recompiled: counts.recompiled,
        records_shifted: counts.shifted,
        records_stale: counts.stale,
        records_redistanced: counts.redistanced,
        grid_rebuilt: false,
        track_length_before: original.track_length,
        track_length_after: work.track_length,
    };
    *graph = work;
    Ok(report)
}

/// Write `graph` (an edit of the graph decoded from `coli`) into `coli`,
/// recomputing the header bounds and the grid when a record moved.
pub fn write_edited(coli: &[u8], original: &TrackGraph, graph: &mut TrackGraph, report: &mut EditReport) -> Result<Vec<u8>, EditError> {
    let moved = graph.nodes.iter().zip(&original.nodes).any(|(a, b)| a.checkpoints != b.checkpoints);
    if !moved {
        return Ok(write_graph(coli, graph, false)?);
    }
    // The bounds follow from the new records; the grid follows from the bounds.
    let scratch = write_graph(coli, graph, true)?;
    let header = |at: usize| f32::from_be_bytes([scratch[at], scratch[at + 1], scratch[at + 2], scratch[at + 3]]);
    let count = |at: usize| u32::from_be_bytes([coli[at], coli[at + 1], coli[at + 2], coli[at + 3]]) as usize;
    graph.grid = rebuild_grid(graph, [header(0xc0), header(0xc4), header(0xc8), header(0xcc)], [count(0xd0), count(0xd4)]);
    report.grid_rebuilt = true;
    Ok(write_graph(coli, graph, true)?)
}

/// Write `graph`, put together from the pieces of more than one, into
/// `coli`: the header's bounds and the grid are made for it.
pub fn write_joined(coli: &[u8], graph: &mut TrackGraph) -> Result<Vec<u8>, gx_formats::Error> {
    let count = |at: usize| u32::from_be_bytes([coli[at], coli[at + 1], coli[at + 2], coli[at + 3]]) as usize;
    let subdivisions = [count(0xd0), count(0xd4)];
    graph.grid = vec![None; subdivisions[0] * subdivisions[1]];
    let scratch = write_graph(coli, graph, true)?;
    let header = |at: usize| f32::from_be_bytes([scratch[at], scratch[at + 1], scratch[at + 2], scratch[at + 3]]);
    graph.grid = rebuild_grid(graph, [header(0xc0), header(0xc4), header(0xc8), header(0xcc)], subdivisions);
    write_graph(coli, graph, true)
}

/// Edit the retail track graph of a decompressed COLI: decode it, apply
/// `ops`, recompute records, distances and (when any record moved) bounds and
/// grid, and write it back through the exact tree writer. An edit that moves
/// nothing leaves the result byte-identical to an unedited re-import.
pub fn edit_track(coli: &[u8], ops: &[EditOp], options: EditOptions) -> Result<(Vec<u8>, EditReport), EditError> {
    use gx_formats::coli_layout::read_track_graph;
    let original = read_track_graph(coli)?;
    let mut graph = original.clone();
    let mut report = apply_edits(&mut graph, ops, options)?;
    Ok((write_edited(coli, &original, &mut graph, &mut report)?, report))
}

/// A readable tree of `graph` so edits can be addressed (`root`, `segment`
/// paths and channel names as in [`EditOp`]).
pub fn describe(graph: &TrackGraph) -> String {
    use std::fmt::Write;
    let records: usize = graph.nodes.iter().map(|node| node.checkpoints.len()).sum();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} roots, {} nodes, {records} checkpoint records, track length {}, grid {} cells",
        graph.roots.len(),
        graph.nodes.len(),
        graph.track_length,
        graph.grid.len()
    );
    for (index, root) in graph.roots.iter().enumerate() {
        let nodes: Vec<usize> = graph.nodes.iter().enumerate().filter(|(_, node)| node.root == index).map(|(n, _)| n).collect();
        let _ = writeln!(out, "root {index}: nodes {}..={} ({})", nodes[0], nodes[nodes.len() - 1], nodes.len());
        describe_segment(&mut out, root, &mut Vec::new());
    }
    out
}

fn describe_segment(out: &mut String, segment: &TrackSegment, path: &mut Vec<usize>) {
    use std::fmt::Write;
    let indent = "  ".repeat(path.len() + 1);
    let mut line = format!("{indent}segment {path:?} flags {:#010x}", segment.flags());
    for (channel, keys) in segment.channels.iter().enumerate() {
        if keys.is_empty() {
            let value = f32_at(&segment.fields, 0x14 + 4 * channel);
            let default = if channel < 3 { 1.0 } else { 0.0 };
            if value != default {
                let _ = write!(line, " {}={value}", CURVE_CHANNELS[channel]);
            }
        } else {
            let (first, last) = (keyframe_of(&keys[0]), keyframe_of(&keys[keys.len() - 1]));
            let _ = write!(line, " {}[{}]={}..{}", CURVE_CHANNELS[channel], keys.len(), first.value, last.value);
        }
    }
    let _ = writeln!(out, "{line}");
    for (index, child) in segment.children.iter().enumerate() {
        path.push(index);
        describe_segment(out, child, path);
        path.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_formats::coli_layout::TrackGraphNode;

    const ROAD: u32 = 0x0200_0000;

    fn key(time: f32, value: f32, tangent: f32) -> [u8; 20] {
        Keyframe { interpolation: 2, time, value, tangent_in: tangent, tangent_out: tangent }.to_bytes()
    }

    /// A straight road, 64 wide, along -z for 100 units, in two nodes.
    fn graph() -> TrackGraph {
        let mut fields = [0u8; 0x50];
        fields[0..4].copy_from_slice(&ROAD.to_be_bytes());
        for (i, value) in [64.0f32, 1.0, 1.0].iter().enumerate() {
            put_f32(&mut fields, 0x14 + 4 * i, *value);
        }
        let mut root = TrackSegment { fields, channels: Default::default(), children: Vec::new(), extra: None };
        root.channels[8] = vec![key(0.0, 0.0, -100.0), key(1.0, -100.0, -100.0)];
        let curves = segment_curves(&root);
        let first = compile(&curves, 0.0, 0.5, 0.0);
        let second = compile(&curves, 0.5, 1.0, first.distance_end);
        let node = |record: CompiledCheckpoint| TrackGraphNode { checkpoints: vec![record.to_bytes([1, 1, 0, 0])], root: 0 };
        TrackGraph {
            roots: vec![root],
            nodes: vec![node(first), node(second)],
            grid: vec![Some(vec![0, 1]); 4],
            track_length: second.distance_end,
        }
    }

    fn ops(json: &str) -> Vec<EditOp> {
        serde_json::from_str(json).unwrap()
    }

    fn apply(graph: &mut TrackGraph, json: &str) -> Result<EditReport, EditError> {
        apply_edits(graph, &ops(json), EditOptions::default())
    }

    fn f(graph: &TrackGraph, node: usize, at: usize) -> f32 {
        record_f32(&graph.nodes[node].checkpoints[0], at)
    }

    #[test]
    fn translate_root_moves_every_plane_exactly() {
        let mut edited = graph();
        let report = apply(&mut edited, r#"[{"op":"translate_root","root":0,"delta":[10,5,-20]}]"#).unwrap();
        let before = graph();
        assert_eq!((report.records_shifted, report.roots_touched.clone()), (2, vec![0]));
        assert_eq!(f(&edited, 0, 0x18), f(&before, 0, 0x18) + 10.0);
        assert_eq!(f(&edited, 1, 0x38), f(&before, 1, 0x38) + 5.0);
        assert_eq!(f(&edited, 1, 0x3c), f(&before, 1, 0x3c) - 20.0);
        // d follows the plane: d = -(n . p).
        for node in 0..2 {
            for base in [0x08, 0x24] {
                let dot: f32 = (0..3).map(|i| f(&edited, node, base + 4 + 4 * i) * f(&edited, node, base + 0x10 + 4 * i)).sum();
                assert!((f(&edited, node, base) + dot).abs() < 1e-3);
            }
        }
        // Distances, widths and the track length do not change.
        assert_eq!(edited.nodes[1].checkpoints[0][0x40..0x4c], before.nodes[1].checkpoints[0][0x40..0x4c]);
        assert_eq!(edited.track_length, before.track_length);
        // The moved chain still compiles to the moved records.
        let curves = segment_curves(&edited.roots[0]);
        let compiled = compile(&curves, 0.5, 1.0, 0.0);
        assert!((compiled.end.position[2] - f(&edited, 1, 0x3c)).abs() < 1e-3);
    }

    #[test]
    fn scale_root_scales_path_width_distance_and_length() {
        let mut edited = graph();
        apply(&mut edited, r#"[{"op":"scale_root","root":0,"factor":2,"pivot":[0,0,0]}]"#).unwrap();
        assert!((f(&edited, 1, 0x3c) + 200.0).abs() < 1e-2);
        assert!((f(&edited, 0, 0x48) - 128.0).abs() < 1e-3);
        assert!((edited.track_length - 200.0).abs() < 0.1);
        assert!((f(&edited, 1, 0x40) - 100.0).abs() < 0.1, "second node starts where the first now ends");
        assert!((f(&edited, 1, 0x44) - edited.track_length).abs() < 0.1);
        assert!((0..2).all(|node| {
            let compiled = compile(&segment_curves(&edited.roots[0]), 0.0, 0.5, 0.0);
            node == 1 || (compiled.width - f(&edited, 0, 0x48)).abs() < 1e-3
        }));
    }

    #[test]
    fn width_edits_reach_the_records() {
        let mut edited = graph();
        apply(&mut edited, r#"[{"op":"set_width","root":0,"width":90}]"#).unwrap();
        assert_eq!(f(&edited, 0, 0x48), 90.0);
        apply(&mut edited, r#"[{"op":"scale_width","root":0,"segment":[],"factor":0.5}]"#).unwrap();
        assert_eq!(f(&edited, 1, 0x48), 45.0);
        assert_eq!(f(&edited, 0, 0x08), f(&graph(), 0, 0x08), "planes did not move");
    }

    #[test]
    fn keyframe_edits_recompute_the_road() {
        let mut edited = graph();
        // Drag the far end sideways: 40 units of x at the end, straight ramp.
        apply(
            &mut edited,
            r#"[{"op":"add_keyframe","root":0,"channel":"tx","time":0,"value":0,"interpolation":1},
                {"op":"add_keyframe","root":0,"channel":"tx","time":1,"value":40,"interpolation":1}]"#,
        )
        .unwrap();
        assert!((f(&edited, 1, 0x34) - 40.0).abs() < 1e-3);
        assert!((f(&edited, 0, 0x34) - 20.0).abs() < 1e-3);
        assert!(edited.track_length > 100.0 && edited.track_length < 108.0, "{}", edited.track_length);
        // Edit a key's value, then remove it again.
        apply(&mut edited, r#"[{"op":"set_keyframe","root":0,"channel":6,"index":1,"value":10}]"#).unwrap();
        assert!((f(&edited, 1, 0x34) - 10.0).abs() < 1e-3);
        apply(&mut edited, r#"[{"op":"remove_keyframe","root":0,"channel":"tx","index":0}]"#).unwrap();
        assert_eq!(edited.roots[0].channels[6].len(), 1);
        assert!(matches!(
            apply(&mut edited, r#"[{"op":"remove_keyframe","root":0,"channel":"tx","index":0}]"#),
            Err(EditError::LastKeyframe)
        ));
    }

    #[test]
    fn a_no_op_edit_changes_nothing() {
        let before = graph();
        let mut edited = graph();
        let same = format!(r#"[{{"op":"set_keyframe","root":0,"channel":"tz","index":1,"value":{}}},{{"op":"translate_root","root":0,"delta":[0,0,0]}}]"#, -100.0);
        let report = apply(&mut edited, &same).unwrap();
        assert_eq!(edited, before);
        assert_eq!((report.records_recompiled, report.records_shifted, report.records_redistanced), (0, 0, 0));
        assert_eq!(report.track_length_before, report.track_length_after);
    }

    #[test]
    fn invalid_edits_are_refused_and_leave_the_graph_alone() {
        let before = graph();
        let mut edited = graph();
        for bad in [
            r#"[{"op":"translate_root","root":0,"delta":[1,2,3]},{"op":"translate_root","root":3,"delta":[0,0,0]}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":"tz","index":9,"value":1}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":"tz","index":0}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":"tz","index":0,"time":5}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":"tz","index":0,"value":1e30}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":"tz","index":0,"interpolation":9}]"#,
            r#"[{"op":"set_keyframe","root":0,"segment":[0],"channel":"tz","index":0,"value":1}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":"up","index":0,"value":1}]"#,
            r#"[{"op":"set_keyframe","root":0,"channel":12,"index":0,"value":1}]"#,
            r#"[{"op":"add_keyframe","root":0,"channel":"tz","time":0.0,"value":3}]"#,
            r#"[{"op":"scale_root","root":0,"factor":0}]"#,
            r#"[{"op":"scale_root","root":0,"factor":-2}]"#,
            r#"[{"op":"scale_root","root":0,"factor":1000}]"#,
            r#"[{"op":"set_width","root":0,"width":0}]"#,
            r#"[{"op":"set_width","root":0,"width":-4}]"#,
            r#"[{"op":"scale_width","root":0,"factor":0.0}]"#,
            r#"[{"op":"translate_root","root":0,"delta":[1e30,0,0]}]"#,
        ] {
            assert!(apply(&mut edited, bad).is_err(), "{bad}");
            assert_eq!(edited, before, "{bad}");
        }
        // NaN and infinity cannot come from JSON, but can from the API.
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let op = EditOp::TranslateRoot { root: 0, delta: [value, 0.0, 0.0] };
            assert!(apply_edits(&mut edited, &[op], EditOptions::default()).is_err());
            let op = EditOp::SetKeyframe {
                root: 0,
                segment: vec![],
                channel: ChannelRef::Index(8),
                index: 0,
                value: Some(value),
                time: None,
                tangent_in: None,
                tangent_out: None,
                interpolation: None,
            };
            assert!(apply_edits(&mut edited, &[op], EditOptions::default()).is_err());
        }
        assert_eq!(edited, before);
    }

    #[test]
    fn added_keys_stay_sorted_and_times_stay_ordered() {
        let mut edited = graph();
        apply(&mut edited, r#"[{"op":"add_keyframe","root":0,"channel":"tz","time":0.5,"value":-50}]"#).unwrap();
        let times: Vec<f32> = edited.roots[0].channels[8].iter().map(|k| keyframe_of(k).time).collect();
        assert_eq!(times, [0.0, 0.5, 1.0]);
        assert!(apply(&mut edited, r#"[{"op":"set_keyframe","root":0,"channel":"tz","index":1,"time":2}]"#).is_err());
        assert!(apply(&mut edited, r#"[{"op":"add_keyframe","root":0,"channel":"tz","time":0.5,"value":1}]"#).is_err());
    }

    #[test]
    fn json_edits_reject_unknown_fields_and_ops() {
        assert!(serde_json::from_str::<Vec<EditOp>>(r#"[{"op":"translate_root","root":0,"delta":[0,0,0],"extra":1}]"#).is_err());
        assert!(serde_json::from_str::<Vec<EditOp>>(r#"[{"op":"explode","root":0}]"#).is_err());
        assert!(serde_json::from_str::<Vec<EditOp>>(r#"[{"op":"translate_root","root":-1,"delta":[0,0,0]}]"#).is_err());
        assert!(serde_json::from_str::<Vec<EditOp>>(r#"{"op":"translate_root"}"#).is_err());
    }

    #[test]
    fn the_grid_lists_nodes_by_padded_extent() {
        let edited = graph();
        // Bounds x 0..100 in 2 cells, z -100..0 in 2 cells; the road is at x 0.
        let grid = rebuild_grid(&edited, [0.0, -100.0, 50.0, 50.0], [2, 2]);
        assert_eq!(grid.len(), 4);
        assert!(grid.iter().all(|cell| cell.as_deref() == Some(&[0u16, 1][..])), "500 units of padding cover a 100-unit field");
        let far = rebuild_grid(&edited, [5000.0, 5000.0, 50.0, 50.0], [2, 2]);
        assert!(far.iter().all(Option::is_none));
    }

    #[test]
    fn describe_lists_roots_segments_and_channels() {
        let text = describe(&graph());
        assert!(text.contains("1 roots, 2 nodes, 2 checkpoint records"), "{text}");
        assert!(text.contains("root 0: nodes 0..=1 (2)"), "{text}");
        assert!(text.contains("segment [] flags 0x02000000 sx=64 tz[2]=0..-100"), "{text}");
    }
}
