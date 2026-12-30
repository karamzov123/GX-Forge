//! Milestone 4 step 2 in the editor: the imported retail course's track
//! graph as a read-only tree (roots, segments, channels) with numeric
//! keyframe editing. Every change is an `EditOp` that the editor applies
//! through `ProjectFolder::edit_track_graph` (checked, recompiled, saved).

use crate::kit::Choices as _;
use eframe::egui;
use gx_formats::coli_layout::{CURVE_CHANNELS, TrackGraph, TrackSegment, read_track_graph};
use gx_track::edit::{ChannelRef, EditOp, keyframe_of};

/// One line of the segment list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub root: usize,
    pub path: Vec<usize>,
    pub label: String,
}

/// The segment list of `graph`, depth first (roots in order).
pub fn rows(graph: &TrackGraph) -> Vec<Row> {
    fn walk(out: &mut Vec<Row>, root: usize, segment: &TrackSegment, path: &mut Vec<usize>) {
        let keyed: Vec<String> = segment
            .channels
            .iter()
            .enumerate()
            .filter(|(_, keys)| !keys.is_empty())
            .map(|(channel, keys)| format!("{}[{}]", CURVE_CHANNELS[channel], keys.len()))
            .collect();
        out.push(Row {
            root,
            path: path.clone(),
            label: format!("{}{:#010x} {}", "  ".repeat(path.len()), segment.flags(), keyed.join(" ")),
        });
        for (index, child) in segment.children.iter().enumerate() {
            path.push(index);
            walk(out, root, child, path);
            path.pop();
        }
    }
    let mut out = Vec::new();
    for (index, root) in graph.roots.iter().enumerate() {
        walk(&mut out, index, root, &mut Vec::new());
    }
    out
}

/// The segment at `path` under `root`, if it exists.
pub fn segment<'a>(graph: &'a TrackGraph, root: usize, path: &[usize]) -> Option<&'a TrackSegment> {
    let mut segment = graph.roots.get(root)?;
    for &child in path {
        segment = segment.children.get(child)?;
    }
    Some(segment)
}

/// Staged numbers of one keyframe: `[time, value, tangent_in, tangent_out]`.
pub type KeyNumbers = [f32; 4];

/// The `SetKeyframe` op for the fields of `staged` that differ from `old`,
/// or `None` when nothing changed.
pub fn key_op(root: usize, path: &[usize], channel: usize, index: usize, old: KeyNumbers, staged: KeyNumbers) -> Option<EditOp> {
    let changed = |i: usize| (staged[i].to_bits() != old[i].to_bits()).then_some(staged[i]);
    let (time, value, tangent_in, tangent_out) = (changed(0), changed(1), changed(2), changed(3));
    if time.is_none() && value.is_none() && tangent_in.is_none() && tangent_out.is_none() {
        return None;
    }
    Some(EditOp::SetKeyframe {
        root,
        segment: path.to_vec(),
        channel: ChannelRef::Index(channel),
        index,
        value,
        time,
        tangent_in,
        tangent_out,
        interpolation: None,
    })
}

/// Cheap change detector for the project's COLI bytes (edits always append,
/// so length plus a sampled hash is enough to refresh a cached tree).
fn signature(bytes: &[u8]) -> (usize, u64) {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes.iter().step_by(61) {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    (bytes.len(), hash)
}

/// What the tree asks the editor to do.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub ops: Vec<EditOp>,
    pub allow_stale: bool,
}

pub struct RetailTree {
    graph: Option<Result<TrackGraph, String>>,
    seen: (usize, u64),
    root: usize,
    path: Vec<usize>,
    channel: usize,
    key: usize,
    staged: KeyNumbers,
    staged_for: Option<(usize, Vec<usize>, usize, usize)>,
    new_time: f32,
    new_value: f32,
    translate: [f32; 3],
    factor: f32,
    width: f32,
    pub allow_stale: bool,
}

impl Default for RetailTree {
    fn default() -> Self {
        Self {
            graph: None,
            seen: (0, 0),
            root: 0,
            path: Vec::new(),
            channel: 8,
            key: 0,
            staged: [0.0; 4],
            staged_for: None,
            new_time: 0.0,
            new_value: 0.0,
            translate: [0.0; 3],
            factor: 1.0,
            width: 64.0,
            allow_stale: false,
        }
    }
}

impl RetailTree {
    /// Reload the cached graph when `coli` changed.
    pub fn sync(&mut self, coli: &[u8]) {
        let now = signature(coli);
        if self.graph.is_none() || now != self.seen {
            self.graph = Some(read_track_graph(coli).map_err(|error| error.to_string()));
            self.seen = now;
            self.staged_for = None;
        }
    }

    #[cfg(test)]
    pub fn graph(&self) -> Option<&TrackGraph> {
        self.graph.as_ref().and_then(|graph| graph.as_ref().ok())
    }

    /// Draw the tree and the numeric editor for `coli`; a returned request
    /// is for the editor to apply.
    pub fn ui(&mut self, ui: &mut egui::Ui, coli: &[u8]) -> Option<Request> {
        self.sync(coli);
        let graph = match self.graph.as_ref()? {
            Ok(graph) => graph,
            Err(error) => {
                ui.colored_label(egui::Color32::YELLOW, format!("Track graph unreadable: {error}"));
                return None;
            }
        };
        let mut request = None;
        ui.small(format!(
            "{} roots, {} nodes, length {}. The tree is read-only; numbers below edit keyframes and recompute checkpoints.",
            graph.roots.len(),
            graph.nodes.len(),
            graph.track_length
        ));
        egui::ScrollArea::vertical().id_salt("retail_rows").max_height(200.0).show(ui, |ui| {
            for row in rows(graph) {
                if row.path.is_empty() {
                    ui.strong(format!("Root {}", row.root));
                }
                let selected = self.root == row.root && self.path == row.path;
                if ui.selectable_label(selected, egui::RichText::new(&row.label).monospace()).clicked() {
                    self.root = row.root;
                    self.path = row.path.clone();
                    self.key = 0;
                    self.staged_for = None;
                }
            }
        });
        let target = segment(graph, self.root, &self.path)?;
        ui.separator();
        ui.label(format!("Segment: root {} path {:?} flags {:#010x}", self.root, self.path, target.flags()));
        ui.horizontal(|ui| {
            ui.label("Channel");
            egui::ComboBox::from_id_salt("retail_channel").selected_text(CURVE_CHANNELS[self.channel]).show_ui(ui, |ui| {
                for (index, name) in CURVE_CHANNELS.iter().enumerate() {
                    if ui.selectable_value(&mut self.channel, index, format!("{name} ({})", target.channels[index].len())).changed() {
                        self.key = 0;
                        self.staged_for = None;
                    }
                }
            });
        });
        let keys = &target.channels[self.channel];
        if keys.is_empty() {
            ui.small("No keyframes: this channel uses the segment's static value.");
        } else {
            self.key = self.key.min(keys.len() - 1);
            ui.horizontal(|ui| {
                ui.label("Key");
                if crate::fields::resettable(ui, &mut self.key, |v| egui::DragValue::new(v).range(0..=keys.len() - 1)).changed() {
                    self.staged_for = None;
                }
                ui.label(format!("of {}", keys.len()));
            });
            let identity = (self.root, self.path.clone(), self.channel, self.key);
            let old = keyframe_of(&keys[self.key]);
            let old_numbers = [old.time, old.value, old.tangent_in, old.tangent_out];
            if self.staged_for.as_ref() != Some(&identity) {
                self.staged = old_numbers;
                self.staged_for = Some(identity);
            }
            for (index, label) in ["Time", "Value", "Tangent in", "Tangent out"].into_iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(label);
                    crate::fields::resettable(ui, &mut self.staged[index], |v| egui::DragValue::new(v).speed(0.05));
                });
            }
            ui.horizontal(|ui| {
                let dirty = key_op(self.root, &self.path, self.channel, self.key, old_numbers, self.staged);
                if ui.add_enabled(dirty.is_some(), egui::Button::new("Apply key")).clicked() {
                    request = dirty.map(|op| Request { ops: vec![op], allow_stale: self.allow_stale });
                }
                if ui.add_enabled(keys.len() > 1, egui::Button::new("Remove key")).clicked() {
                    request = Some(Request {
                        ops: vec![EditOp::RemoveKeyframe {
                            root: self.root,
                            segment: self.path.clone(),
                            channel: ChannelRef::Index(self.channel),
                            index: self.key,
                        }],
                        allow_stale: self.allow_stale,
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label("Add key: time");
            crate::fields::resettable(ui, &mut self.new_time, |v| egui::DragValue::new(v).speed(0.05));
            ui.label("value");
            crate::fields::resettable(ui, &mut self.new_value, |v| egui::DragValue::new(v).speed(0.05));
            if ui.button("Add").clicked() {
                request = Some(Request {
                    ops: vec![EditOp::AddKeyframe {
                        root: self.root,
                        segment: self.path.clone(),
                        channel: ChannelRef::Index(self.channel),
                        time: self.new_time,
                        value: self.new_value,
                        tangent_in: 0.0,
                        tangent_out: 0.0,
                        interpolation: 2,
                    }],
                    allow_stale: self.allow_stale,
                });
            }
        });
        ui.separator();
        ui.label(format!("Whole root {}", self.root));
        ui.horizontal(|ui| {
            for (axis, name) in ["dx", "dy", "dz"].into_iter().enumerate() {
                ui.label(name);
                crate::fields::resettable(ui, &mut self.translate[axis], |v| egui::DragValue::new(v).speed(1.0));
            }
            if ui.button("Move").clicked() {
                request = Some(Request { ops: vec![EditOp::TranslateRoot { root: self.root, delta: self.translate }], allow_stale: self.allow_stale });
            }
        });
        ui.horizontal(|ui| {
            ui.label("scale");
            crate::fields::resettable(ui, &mut self.factor, |v| egui::DragValue::new(v).speed(0.01).range(0.01..=100.0));
            if ui.button("Scale about origin").clicked() {
                request = Some(Request { ops: vec![EditOp::ScaleRoot { root: self.root, factor: self.factor, pivot: [0.0; 3] }], allow_stale: self.allow_stale });
            }
            ui.label("width");
            crate::fields::resettable(ui, &mut self.width, |v| egui::DragValue::new(v).speed(0.5).range(0.1..=10000.0));
            if ui.button("Set road width").clicked() {
                request = Some(Request { ops: vec![EditOp::SetWidth { root: self.root, segment: None, width: self.width }], allow_stale: self.allow_stale });
            }
        });
        ui.check(&mut self.allow_stale, "Leave checkpoint records the compiler cannot model unchanged");
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_formats::coli_layout::TrackGraphNode;
    use gx_track::curve::Keyframe;

    fn graph() -> TrackGraph {
        let mut fields = [0u8; 0x50];
        fields[0..4].copy_from_slice(&0x0800_0000u32.to_be_bytes());
        let key = |time: f32, value: f32| Keyframe { interpolation: 2, time, value, tangent_in: 0.0, tangent_out: 0.0 }.to_bytes();
        let mut leaf = TrackSegment { fields, channels: Default::default(), children: vec![], extra: None };
        leaf.fields[0..4].copy_from_slice(&0x0200_0000u32.to_be_bytes());
        let mut root = TrackSegment { fields, channels: Default::default(), children: vec![leaf], extra: None };
        root.channels[8] = vec![key(0.0, 0.0), key(1.0, -50.0)];
        TrackGraph { roots: vec![root], nodes: vec![TrackGraphNode { checkpoints: vec![], root: 0 }], grid: vec![], track_length: 1.0 }
    }

    #[test]
    fn the_segment_list_walks_roots_depth_first_with_their_keyed_channels() {
        let rows = rows(&graph());
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].root, rows[0].path.clone()), (0, vec![]));
        assert!(rows[0].label.contains("0x08000000") && rows[0].label.contains("tz[2]"), "{}", rows[0].label);
        assert_eq!(rows[1].path, [0]);
        assert!(rows[1].label.starts_with("  0x02000000"), "{}", rows[1].label);
        assert!(segment(&graph(), 0, &[0]).is_some() && segment(&graph(), 0, &[1]).is_none() && segment(&graph(), 3, &[]).is_none());
    }

    #[test]
    fn key_op_names_only_the_fields_that_changed() {
        let old = [0.0, -50.0, 1.0, 2.0];
        assert_eq!(key_op(0, &[], 8, 1, old, old), None);
        let Some(EditOp::SetKeyframe { value, time, tangent_in, tangent_out, index, channel, .. }) = key_op(0, &[], 8, 1, old, [0.0, -60.0, 1.0, 3.0]) else {
            panic!("a changed key gives a set_keyframe");
        };
        assert_eq!((value, time, tangent_in, tangent_out, index), (Some(-60.0), None, None, Some(3.0), 1));
        assert_eq!(channel, ChannelRef::Index(8));
    }

    #[test]
    fn the_tree_draws_a_frame_and_asks_for_nothing_until_clicked() {
        let context = egui::Context::default();
        // A cached graph is kept while the bytes stay the same.
        let mut tree = RetailTree { graph: Some(Ok(graph())), seen: signature(&[1, 2, 3]), ..Default::default() };
        let mut asked = None;
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                asked = tree.ui(ui, &[1, 2, 3]);
            });
        });
        assert_eq!(asked, None);
        assert_eq!(tree.graph().map(|g| g.roots.len()), Some(1));
    }

    #[test]
    fn unreadable_coli_shows_an_error_instead_of_panicking() {
        let context = egui::Context::default();
        let mut tree = RetailTree::default();
        let _ = context.run(egui::RawInput::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                assert_eq!(tree.ui(ui, &[0u8; 64]), None);
            });
        });
        assert!(matches!(tree.graph.as_ref(), Some(Err(_))));
    }
}
