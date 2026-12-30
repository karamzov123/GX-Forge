//! Layout-changing COLI rewrites driven by the loader relocation inventory.
//!
//! [`relocation_sites`] lists every word the game turns into a pointer, so a
//! rewrite that moves bytes must move and rewrite exactly those words. Nothing
//! else in the file is treated as an offset.

use crate::coli::{ColiFile, HEADER_SIZE};
use crate::coli_relocation::{RelocationSite, relocation_sites};
use crate::{Error, Result};
use std::ops::Range;

/// Required gap granularity: a multiple of 32 keeps every shifted offset's
/// alignment, including the loader's 32-byte buffer rounding.
pub const GAP_ALIGNMENT: usize = 32;

fn check_gap(bytes: &[u8], at: usize, gap: usize) -> Result<()> {
    if gap == 0 || !gap.is_multiple_of(GAP_ALIGNMENT) {
        return Err(Error::Coli(format!(
            "gap {gap:#x} must be a non-zero multiple of {GAP_ALIGNMENT:#x}"
        )));
    }
    if at < HEADER_SIZE || at > bytes.len() {
        return Err(Error::Coli(format!(
            "gap offset {at:#x} must lie within {HEADER_SIZE:#x}..={:#x}",
            bytes.len()
        )));
    }
    Ok(())
}

fn write_site(bytes: &mut [u8], site: RelocationSite) -> Result<()> {
    let word = bytes
        .get_mut(site.offset..site.offset + 4)
        .ok_or_else(|| Error::Coli(format!("site {:#x} is outside the output", site.offset)))?;
    word.copy_from_slice(&site.target.to_be_bytes());
    Ok(())
}

/// Check that `output` has the same relocation inventory as `expected`, in
/// the same loader order, and still parses.
fn verify(output: &[u8], expected: &[RelocationSite]) -> Result<()> {
    let actual = relocation_sites(output)?;
    if actual != expected {
        return Err(Error::Coli(
            "rewritten COLI does not reproduce the moved relocation inventory".into(),
        ));
    }
    ColiFile::parse(output)?;
    Ok(())
}

/// Insert `gap` zero bytes at `at`, moving every relocation site and target
/// at or after `at` by `gap`.
pub fn insert_gap(bytes: &[u8], at: usize, gap: usize) -> Result<Vec<u8>> {
    check_gap(bytes, at, gap)?;
    let sites = relocation_sites(bytes)?;
    let shift = |value: usize| if value >= at { value.checked_add(gap) } else { Some(value) };
    let mut moved = Vec::new();
    moved
        .try_reserve_exact(sites.len())
        .map_err(|_| Error::Coli("gap site allocation failed".into()))?;
    for site in &sites {
        let offset = shift(site.offset);
        let target = shift(site.target as usize).and_then(|target| u32::try_from(target).ok());
        let (Some(offset), Some(target)) = (offset, target) else {
            return Err(Error::Coli(format!("gap overflows site {:#x}", site.offset)));
        };
        moved.push(RelocationSite { offset, target });
    }

    let len = bytes
        .len()
        .checked_add(gap)
        .ok_or_else(|| Error::Coli("gapped length overflows".into()))?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(len)
        .map_err(|_| Error::Coli("gapped COLI allocation failed".into()))?;
    output.extend_from_slice(&bytes[..at]);
    output.resize(at + gap, 0);
    output.extend_from_slice(&bytes[at..]);
    for &site in &moved {
        write_site(&mut output, site)?;
    }
    verify(&output, &moved)?;
    Ok(output)
}

/// Undo [`insert_gap`]: the `gap` bytes at `at` must be zero and must hold
/// neither a relocation site nor a relocation target.
pub fn remove_gap(bytes: &[u8], at: usize, gap: usize) -> Result<Vec<u8>> {
    check_gap(bytes, at, gap)?;
    let end = at
        .checked_add(gap)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| Error::Coli("gap extends past the end of the file".into()))?;
    if bytes[at..end].iter().any(|&byte| byte != 0) {
        return Err(Error::Coli(format!("gap {at:#x}..{end:#x} is not zero-filled")));
    }
    let sites = relocation_sites(bytes)?;
    let mut moved = Vec::new();
    moved
        .try_reserve_exact(sites.len())
        .map_err(|_| Error::Coli("gap site allocation failed".into()))?;
    for site in &sites {
        let target = site.target as usize;
        if (at..end).contains(&site.offset) || (at..end).contains(&target) {
            return Err(Error::Coli(format!(
                "relocation site {:#x} -> {target:#x} touches the gap",
                site.offset
            )));
        }
        let unshift = |value: usize| if value >= end { value - gap } else { value };
        moved.push(RelocationSite {
            offset: unshift(site.offset),
            // Lossless: the unshifted target is at most the original u32.
            target: unshift(target) as u32,
        });
    }
    let mut output = Vec::new();
    output
        .try_reserve_exact(bytes.len() - gap)
        .map_err(|_| Error::Coli("ungapped COLI allocation failed".into()))?;
    output.extend_from_slice(&bytes[..at]);
    output.extend_from_slice(&bytes[end..]);
    for &site in &moved {
        write_site(&mut output, site)?;
    }
    verify(&output, &moved)?;
    Ok(output)
}

fn in_file(bytes: &[u8], start: usize, len: usize, what: &str) -> Result<Range<usize>> {
    start
        .checked_add(len)
        .filter(|&end| start >= HEADER_SIZE && end <= bytes.len())
        .map(|end| start..end)
        .ok_or_else(|| {
            Error::Coli(format!("{what} {start:#x}+{len:#x} is outside {HEADER_SIZE:#x}..{:#x}", bytes.len()))
        })
}

fn word(bytes: &[u8], offset: usize) -> Result<u32> {
    offset
        .checked_add(4)
        .and_then(|end| bytes.get(offset..end))
        .map(|w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
        .ok_or_else(|| Error::Coli(format!("read outside the file at {offset:#x}")))
}

fn array(bytes: &[u8], start: u32, count: u32, stride: usize, what: &str) -> Result<Range<usize>> {
    let len = (count as usize)
        .checked_mul(stride)
        .ok_or_else(|| Error::Coli(format!("{what} size overflows")))?;
    in_file(bytes, start as usize, len, what)
}

/// Byte intervals of the COURSE track graph: node array, track-length f32,
/// checkpoint arrays, segments and child arrays, curve configs and keyframe
/// arrays. Layouts: working notes "2026-09-21-road-curve-transform-provenance".
pub fn track_graph_intervals(bytes: &[u8]) -> Result<Vec<Range<usize>>> {
    let mut intervals = Vec::new();
    let nodes = word(bytes, 0x0c)?;
    let count = word(bytes, 0x08)?;
    if nodes == 0 {
        return Ok(intervals);
    }
    intervals.push(array(bytes, nodes, count, 12, "track node array")?);
    intervals.push(in_file(bytes, word(bytes, 0x90)? as usize, 4, "track length")?);
    let mut pending = Vec::new();
    for index in 0..count as usize {
        let node = nodes as usize + index * 12;
        let checkpoints = word(bytes, node + 4)?;
        let checkpoint_count = word(bytes, node)?;
        if checkpoints != 0 && checkpoint_count != 0 {
            intervals.push(array(bytes, checkpoints, checkpoint_count, 0x50, "checkpoint array")?);
        }
        let segment = word(bytes, node + 8)?;
        if segment != 0 {
            pending.push(segment as usize);
        }
    }
    let mut seen = std::collections::HashSet::new();
    while let Some(segment) = pending.pop() {
        if !seen.insert(segment) {
            continue;
        }
        intervals.push(in_file(bytes, segment, 0x50, "track segment")?);
        let config = word(bytes, segment + 4)?;
        if config != 0 {
            intervals.push(in_file(bytes, config as usize, 0x48, "curve config")?);
            for channel in 0..9 {
                let keyframes = word(bytes, config as usize + 0x24 + 4 * channel)?;
                let keyframe_count = word(bytes, config as usize + 4 * channel)?;
                if keyframes != 0 && keyframe_count != 0 {
                    intervals.push(array(bytes, keyframes, keyframe_count, 20, "keyframes")?);
                }
            }
        }
        let children = word(bytes, segment + 0x10)?;
        let child_count = word(bytes, segment + 0xc)? as i32;
        if children != 0 && child_count > 0 {
            let block = array(bytes, children, child_count as u32, 0x50, "segment children")?;
            intervals.push(block.clone());
            pending.extend(block.step_by(0x50));
        }
    }
    Ok(intervals)
}

fn merge(mut intervals: Vec<Range<usize>>) -> Vec<Range<usize>> {
    intervals.retain(|range| !range.is_empty());
    intervals.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in intervals {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Copy `intervals` to the end of the file and rewrite every relocated
/// pointer inside the copies through the old-to-new map. Also rewrite the
/// `repoint` sites, which lie outside the intervals. With `scrub`, zero the
/// old intervals after checking that no remaining site targets them. The result is
/// verified against the relocation walk and the parser.
pub fn relocate_intervals(
    bytes: &[u8],
    intervals: &[Range<usize>],
    repoint: &[usize],
    scrub: bool,
) -> Result<Vec<u8>> {
    for range in intervals {
        in_file(bytes, range.start, range.len(), "interval")?;
    }
    let merged = merge(intervals.to_vec());
    let sites = relocation_sites(bytes)?;
    let mut output = Vec::new();
    output
        .try_reserve(bytes.len().saturating_add(merged.iter().map(|r| r.len() + 32).sum::<usize>()))
        .map_err(|_| Error::Coli("relocated COLI allocation failed".into()))?;
    output.extend_from_slice(bytes);
    let mut starts = Vec::with_capacity(merged.len());
    for range in &merged {
        while output.len() % GAP_ALIGNMENT != range.start % GAP_ALIGNMENT {
            output.push(0);
        }
        starts.push(output.len());
        output.extend_from_slice(&bytes[range.clone()]);
    }
    while !output.len().is_multiple_of(4) {
        output.push(0);
    }
    let map = |value: usize| -> Option<usize> {
        let index = merged.partition_point(|range| range.end <= value);
        merged
            .get(index)
            .filter(|range| range.contains(&value))
            .map(|range| starts[index] + (value - range.start))
    };
    let mut expected = Vec::with_capacity(sites.len());
    for site in &sites {
        let moved = map(site.offset);
        let repointed = repoint.contains(&site.offset);
        if repointed && moved.is_some() {
            return Err(Error::Coli(format!("repoint site {:#x} lies inside an interval", site.offset)));
        }
        let target = if moved.is_some() || repointed {
            map(site.target as usize).unwrap_or(site.target as usize)
        } else {
            site.target as usize
        };
        let target = u32::try_from(target)
            .map_err(|_| Error::Coli("relocated target does not fit u32".into()))?;
        let offset = moved.unwrap_or(site.offset);
        if moved.is_some() || repointed {
            write_site(&mut output, RelocationSite { offset, target })?;
        }
        if scrub && moved.is_none() && !repointed && map(site.target as usize).is_some() {
            return Err(Error::Coli(format!(
                "cannot scrub: site {:#x} still targets {:#x}",
                site.offset, site.target
            )));
        }
        expected.push(RelocationSite { offset, target });
    }
    for &offset in repoint {
        if !sites.iter().any(|site| site.offset == offset) {
            return Err(Error::Coli(format!("repoint offset {offset:#x} is not a relocation site")));
        }
    }
    if scrub {
        for range in &merged {
            output[range.clone()].fill(0);
        }
    }
    verify(&output, &expected)?;
    Ok(output)
}

/// Rung 2a: append a copy of the whole track graph and point header
/// `+0x0c` (track nodes) and `+0x90` (track length) at it.
pub fn append_track_graph(bytes: &[u8], scrub: bool) -> Result<Vec<u8>> {
    let intervals = track_graph_intervals(bytes)?;
    relocate_intervals(bytes, &intervals, &[0x0c, 0x90], scrub)
}

/// One generated segment: its 0x50 bytes and keyframe arrays.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedSegment {
    /// `+0x04..+0x14` (curve config, reserved, child count, children) must be
    /// zero; the writer sets them.
    pub fields: [u8; 0x50],
    /// Keyframe arrays (20-byte records) in curve-config order `sx..tz`.
    pub channels: [Vec<[u8; 20]>; 9],
}

/// A generated track graph as bytes: chains of segments (each segment the
/// single child of the one before), a root per chain, and one checkpoint
/// record per node pointing at its chain's root. See [`append_generated_track`].
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedGraph {
    pub segments: Vec<GeneratedSegment>,
    /// Checkpoint-grid node lists, one per cell (`z * sub_x + x`, header
    /// `+0xd0 × +0xd4` cells), each strictly increasing. Empty means every
    /// cell lists every node.
    pub grid: Vec<Vec<u16>>,
    /// One 0x50-byte checkpoint record per track node.
    pub checkpoints: Vec<[u8; 0x50]>,
    pub track_length: f32,
    /// Chains 1.. (chain 0 is `segments`), e.g. a tube leaf under the same
    /// path for part of the lap.
    pub extra_chains: Vec<Vec<GeneratedSegment>>,
    /// Each node's chain; empty means every node uses chain 0.
    pub node_chains: Vec<u16>,
    /// Per chain (index as `node_chains`), route chains hung as children
    /// under its last segment: a junction's `0x04000000` routes. Empty (or
    /// an empty entry) means none.
    pub routes: Vec<Vec<Vec<GeneratedSegment>>>,
    /// Per node, checkpoint records after its main one (one per route at a
    /// junction). Empty means none.
    pub extra_checkpoints: Vec<Vec<[u8; 0x50]>>,
}

/// Largest node count a signed-u16, `0xffff`-terminated grid list can index.
pub const MAX_GENERATED_NODES: usize = 0x7fff;

struct Appender {
    output: Vec<u8>,
    sites: Vec<RelocationSite>,
}

impl Appender {
    fn block(&mut self, align: usize, data: &[u8]) -> Result<usize> {
        while !self.output.len().is_multiple_of(align) {
            self.output.push(0);
        }
        let start = self.output.len();
        self.output
            .try_reserve(data.len())
            .map_err(|_| Error::Coli("generated track allocation failed".into()))?;
        self.output.extend_from_slice(data);
        Ok(start)
    }

    fn pointer(&mut self, offset: usize, target: usize) -> Result<()> {
        let target = u32::try_from(target).map_err(|_| Error::Coli("generated target does not fit u32".into()))?;
        let site = RelocationSite { offset, target };
        write_site(&mut self.output, site)?;
        self.sites.push(site);
        Ok(())
    }

    fn put(&mut self, offset: usize, value: u32) {
        self.output[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
}

/// Rung 3b: append a generated track graph and point the header at it:
/// `+0x08` node count, `+0x0c` nodes, `+0x90` track length, `+0xbc` a grid
/// table whose every cell lists all nodes. The old graph stays in place,
/// unreferenced. Bounds `+0xc0..+0xcc` are recomputed from the new
/// checkpoints. The output's relocation walk must equal the input's sites
/// outside the old track graph and grid table plus the new sites, and it must parse.
pub fn append_generated_track(bytes: &[u8], graph: &GeneratedGraph) -> Result<Vec<u8>> {
    let nodes = graph.checkpoints.len();
    if nodes == 0 || nodes > MAX_GENERATED_NODES {
        return Err(Error::Coli(format!("generated node count {nodes} is not 1..={MAX_GENERATED_NODES:#x}")));
    }
    let chains: Vec<&Vec<GeneratedSegment>> = std::iter::once(&graph.segments).chain(&graph.extra_chains).collect();
    if chains.iter().any(|chain| chain.is_empty() || chain.len() > 16) {
        return Err(Error::Coli("generated chain must have 1..=16 segments".into()));
    }
    if chains.iter().flat_map(|chain| chain.iter()).any(|segment| segment.fields[4..0x14].iter().any(|&byte| byte != 0)) {
        return Err(Error::Coli("generated segment +0x04..+0x14 must be zero".into()));
    }
    if !(graph.node_chains.is_empty() || graph.node_chains.len() == nodes)
        || graph.node_chains.iter().any(|&chain| usize::from(chain) >= chains.len())
    {
        return Err(Error::Coli(format!("node chains must be empty or one index below {} per node", chains.len())));
    }
    // The loader relocates a node's root unless it equals the previous
    // node's (text+0x13a28), so a chain used by two separate runs of nodes
    // would be relocated twice.
    let used = |chain: usize| graph.node_chains.iter().any(|&c| usize::from(c) == chain) || (chain == 0 && graph.node_chains.is_empty());
    if (0..chains.len()).any(|chain| !used(chain)) {
        return Err(Error::Coli("every generated chain must be used by a node".into()));
    }
    let mut finished = vec![false; chains.len()];
    for pair in graph.node_chains.windows(2) {
        if pair[0] != pair[1] {
            finished[usize::from(pair[0])] = true;
            if finished[usize::from(pair[1])] {
                return Err(Error::Coli("each generated chain must serve one contiguous run of nodes".into()));
            }
        }
    }
    if !graph.track_length.is_finite() || graph.track_length <= 0.0 {
        return Err(Error::Coli("generated track length must be finite and positive".into()));
    }
    if graph.routes.len() > chains.len() || graph.routes.iter().flatten().any(|route| route.is_empty() || route.len() > 16) {
        return Err(Error::Coli("route chains must hang under existing chains and hold 1..=16 segments".into()));
    }
    if !(graph.extra_checkpoints.is_empty() || graph.extra_checkpoints.len() == nodes) {
        return Err(Error::Coli("extra checkpoints must be empty or one list per node".into()));
    }
    // A chain as a single-child tree, with `under` hung below its last segment.
    fn tree(chain: &[GeneratedSegment], under: Vec<TrackSegment>) -> TrackSegment {
        let mut children = under;
        for segment in chain.iter().rev() {
            children = vec![TrackSegment { fields: segment.fields, channels: segment.channels.clone(), children, extra: None }];
        }
        children.pop().expect("chains are not empty")
    }
    let roots = chains
        .iter()
        .enumerate()
        .map(|(index, chain)| {
            let routes = graph.routes.get(index).map_or(Vec::new(), |routes| routes.iter().map(|route| tree(route, Vec::new())).collect());
            tree(chain, routes)
        })
        .collect();
    let track_nodes = (0..nodes)
        .map(|node| TrackGraphNode {
            checkpoints: std::iter::once(graph.checkpoints[node]).chain(graph.extra_checkpoints.get(node).into_iter().flatten().copied()).collect(),
            root: graph.node_chains.get(node).map_or(0, |&chain| usize::from(chain)),
        })
        .collect();
    let cells = grid_cells(bytes)?;
    let grid = if graph.grid.is_empty() { vec![Some((0..nodes as u16).collect()); cells] } else { graph.grid.iter().cloned().map(Some).collect() };
    write_track_graph(bytes, &TrackGraph { roots, nodes: track_nodes, grid, track_length: graph.track_length }, true)
}

/// A track segment and its children: the retail tree of working notes "2026-09-21-road-curve-transform-provenance"
/// (a generated chain is a tree of single children).
#[derive(Debug, Clone, PartialEq)]
pub struct TrackSegment {
    /// The 0x50 bytes with `+0x04..+0x14` (curve config, reserved, child
    /// count, children) zero; the writer sets them.
    pub fields: [u8; 0x50],
    /// Keyframe arrays (20-byte records) in curve-config order `sx..tz`.
    pub channels: [Vec<[u8; 20]>; 9],
    /// Stored as one contiguous array, in this order.
    pub children: Vec<TrackSegment>,
    /// The block `+0x08` points at, kept opaque: 64 retail segments, all
    /// with rail bits `0x1000`/`0x2000`, point at 0x34 bytes (`CourseWallFrame`:
    /// a 3×4 matrix and the width between the walls, 90–180) that the loader relocates the pointer to.
    pub extra: Option<[u8; TRACK_SEGMENT_EXTRA]>,
}

/// Size of a track segment's `+0x08` block (see [`TrackSegment::extra`]).
pub const TRACK_SEGMENT_EXTRA: usize = 0x34;

impl TrackSegment {
    pub fn flags(&self) -> u32 {
        u32::from_be_bytes([self.fields[0], self.fields[1], self.fields[2], self.fields[3]])
    }
}

/// One track node: its checkpoint records (several where the track
/// branches) and the index of its root segment tree.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackGraphNode {
    pub checkpoints: Vec<[u8; 0x50]>,
    pub root: usize,
}

/// A whole COURSE track graph, decoded exactly: root segment trees, the
/// nodes (each run of nodes shares one root), the checkpoint grid's node
/// lists and the track length. [`read_track_graph`] and
/// [`write_track_graph`] round-trip every retail course.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackGraph {
    pub roots: Vec<TrackSegment>,
    pub nodes: Vec<TrackGraphNode>,
    /// One strictly increasing node list per grid cell (`z * sub_x + x`);
    /// `None` is a null cell pointer (retail has them; the consumer skips it).
    pub grid: Vec<Option<Vec<u16>>>,
    pub track_length: f32,
}

/// Deepest segment tree read or written (retail: 7).
pub const MAX_SEGMENT_DEPTH: usize = 32;

fn grid_cells(bytes: &[u8]) -> Result<usize> {
    (word(bytes, 0xd0)? as usize)
        .checked_mul(word(bytes, 0xd4)? as usize)
        .filter(|&cells| cells > 0 && cells <= 0x10000)
        .ok_or_else(|| Error::Coli("checkpoint grid subdivisions are out of range".into()))
}

/// Decode the track graph of a decompressed COLI.
pub fn read_track_graph(bytes: &[u8]) -> Result<TrackGraph> {
    let count = word(bytes, 0x08)?;
    let nodes_at = word(bytes, 0x0c)?;
    if count == 0 || count as usize > MAX_GENERATED_NODES {
        return Err(Error::Coli(format!("track node count {count} is not 1..={MAX_GENERATED_NODES:#x}")));
    }
    let node_array = array(bytes, nodes_at, count, 12, "track node array")?;
    // Every segment is read once; a budget from the file size bounds the work.
    let mut budget = bytes.len() / 0x50;
    let mut roots = Vec::new();
    let mut root_at: Vec<u32> = Vec::new();
    let mut nodes = Vec::new();
    nodes.try_reserve(count as usize).map_err(|_| Error::Coli("track node allocation failed".into()))?;
    for index in 0..count as usize {
        let entry = node_array.start + index * 12;
        let (checkpoint_count, records, segment) = (word(bytes, entry)?, word(bytes, entry + 4)?, word(bytes, entry + 8)?);
        let block = if checkpoint_count == 0 { None } else { Some(array(bytes, records, checkpoint_count, 0x50, "checkpoint array")?) };
        let checkpoints = block.map_or(Vec::new(), |block| {
            block.step_by(0x50).map(|at| <[u8; 0x50]>::try_from(&bytes[at..at + 0x50]).expect("in the checked array")).collect()
        });
        if segment == 0 {
            return Err(Error::Coli(format!("track node {index} has no segment")));
        }
        let root = match root_at.iter().position(|&at| at == segment) {
            Some(root) => root,
            None => {
                roots.push(read_segment(bytes, segment as usize, 0, &mut budget)?);
                root_at.push(segment);
                roots.len() - 1
            }
        };
        nodes.push(TrackGraphNode { checkpoints, root });
    }
    let length_at = word(bytes, 0x90)?;
    let track_length = f32::from_bits(word(bytes, in_file(bytes, length_at as usize, 4, "track length")?.start)?);
    let cells = grid_cells(bytes)?;
    let table = word(bytes, 0xbc)?;
    if table == 0 {
        return Err(Error::Coli("the checkpoint grid table is null".into()));
    }
    let table = array(bytes, table, cells as u32, 4, "checkpoint grid table")?;
    let mut grid = Vec::with_capacity(cells);
    for cell in 0..cells {
        let mut at = word(bytes, table.start + 4 * cell)? as usize;
        if at == 0 {
            grid.push(None);
            continue;
        }
        let mut list = Vec::new();
        loop {
            let pair = in_file(bytes, at, 2, "checkpoint grid list")?;
            let node = u16::from_be_bytes([bytes[pair.start], bytes[pair.start + 1]]);
            if node == 0xffff {
                break;
            }
            if list.len() > count as usize {
                return Err(Error::Coli(format!("checkpoint grid cell {cell} lists more than every node")));
            }
            list.push(node);
            at += 2;
        }
        grid.push(Some(list));
    }
    Ok(TrackGraph { roots, nodes, grid, track_length })
}

fn read_segment(bytes: &[u8], at: usize, depth: usize, budget: &mut usize) -> Result<TrackSegment> {
    if depth > MAX_SEGMENT_DEPTH {
        return Err(Error::Coli(format!("track segment tree deeper than {MAX_SEGMENT_DEPTH}")));
    }
    *budget = budget.checked_sub(1).ok_or_else(|| Error::Coli("more track segments than the file can hold".into()))?;
    let range = in_file(bytes, at, 0x50, "track segment")?;
    let mut fields: [u8; 0x50] = bytes[range].try_into().expect("0x50 bytes");
    let (config, reserved, child_count, children_at) = (word(bytes, at + 4)?, word(bytes, at + 8)?, word(bytes, at + 0xc)? as i32, word(bytes, at + 0x10)?);
    let extra = if reserved == 0 {
        None
    } else {
        let block = in_file(bytes, reserved as usize, TRACK_SEGMENT_EXTRA, "track segment +0x08 block")?;
        Some(<[u8; TRACK_SEGMENT_EXTRA]>::try_from(&bytes[block]).expect("checked length"))
    };
    if config == 0 {
        return Err(Error::Coli(format!("track segment {at:#x} has a null curve pointer the loader dereferences")));
    }
    let config = in_file(bytes, config as usize, 0x48, "curve config")?.start;
    let mut channels: [Vec<[u8; 20]>; 9] = Default::default();
    for (index, channel) in channels.iter_mut().enumerate() {
        let (keys, keys_at) = (word(bytes, config + 4 * index)?, word(bytes, config + 0x24 + 4 * index)?);
        if keys == 0 || keys_at == 0 {
            continue;
        }
        let block = array(bytes, keys_at, keys, 20, "keyframes")?;
        channel.try_reserve(keys as usize).map_err(|_| Error::Coli("keyframe allocation failed".into()))?;
        channel.extend(block.step_by(20).map(|k| <[u8; 20]>::try_from(&bytes[k..k + 20]).expect("in the checked array")));
    }
    let mut children = Vec::new();
    if child_count > 0 {
        let block = array(bytes, children_at, child_count as u32, 0x50, "segment children")?;
        for child in block.step_by(0x50) {
            children.push(read_segment(bytes, child, depth + 1, budget)?);
        }
    }
    fields[4..0x14].fill(0);
    Ok(TrackSegment { fields, channels, children, extra })
}

/// Write `segments` as one contiguous array, each segment's children array
/// and curve data before it; the array's offset.
fn write_segments(out: &mut Appender, segments: &[TrackSegment], depth: usize) -> Result<usize> {
    if depth > MAX_SEGMENT_DEPTH {
        return Err(Error::Coli(format!("track segment tree deeper than {MAX_SEGMENT_DEPTH}")));
    }
    let mut prepared = Vec::with_capacity(segments.len());
    for segment in segments {
        if segment.fields[4..0x14].iter().any(|&byte| byte != 0) {
            return Err(Error::Coli("track segment +0x04..+0x14 must be zero".into()));
        }
        // Children first: a single-child chain then lays out leaf first,
        // exactly as the raced generated builds did.
        let children_at = if segment.children.is_empty() { None } else { Some(write_segments(out, &segment.children, depth + 1)?) };
        let mut config = [0u8; 0x48];
        let mut channel_starts = [0usize; 9];
        for (index, keys) in segment.channels.iter().enumerate() {
            if keys.is_empty() {
                continue;
            }
            let count = u32::try_from(keys.len()).map_err(|_| Error::Coli("too many keyframes".into()))?;
            config[4 * index..4 * index + 4].copy_from_slice(&count.to_be_bytes());
            channel_starts[index] = out.block(4, keys.as_flattened())?;
        }
        let config_at = out.block(4, &config)?;
        for (index, &start) in channel_starts.iter().enumerate() {
            if start != 0 {
                out.pointer(config_at + 0x24 + 4 * index, start)?;
            }
        }
        let extra_at = match &segment.extra {
            Some(block) => Some(out.block(4, block)?),
            None => None,
        };
        prepared.push((config_at, children_at, extra_at));
    }
    let fields: Vec<u8> = segments.iter().flat_map(|segment| segment.fields).collect();
    let start = out.block(4, &fields)?;
    for (index, (segment, (config_at, children_at, extra_at))) in segments.iter().zip(prepared).enumerate() {
        let at = start + index * 0x50;
        out.pointer(at + 4, config_at)?;
        if let Some(extra_at) = extra_at {
            out.pointer(at + 8, extra_at)?;
        }
        if let Some(children_at) = children_at {
            let count = u32::try_from(segment.children.len()).map_err(|_| Error::Coli("too many segment children".into()))?;
            out.put(at + 0xc, count);
            out.pointer(at + 0x10, children_at)?;
        }
    }
    Ok(start)
}

/// Append `graph` and point the header at it: `+0x08` node count, `+0x0c`
/// nodes, `+0x90` track length, `+0xbc` the grid table. The old graph and
/// grid stay in place, unreferenced. With `recompute_bounds`, header
/// `+0xc0..+0xcc` are recomputed from the new checkpoints (an exact
/// re-import keeps the retail ones). The output's relocation walk must equal
/// the input's sites outside the old graph and grid plus the new sites, and
/// it must parse.
pub fn write_track_graph(bytes: &[u8], graph: &TrackGraph, recompute_bounds: bool) -> Result<Vec<u8>> {
    write_track_graph_inner(bytes, graph, recompute_bounds, false)
}

/// [`write_track_graph`] that first drops the dead tail: when the current
/// graph, its `+0x08` blocks, grid lists and grid table are the last things in
/// the file (a previous edit appended them there), that whole run is cut and
/// the new graph takes its place, so repeated edits do not grow the file.
/// Falls back to an error (nothing written) if any relocated pointer outside
/// the run still targets it; callers then use [`write_track_graph`].
pub fn write_track_graph_compact(bytes: &[u8], graph: &TrackGraph, recompute_bounds: bool) -> Result<Vec<u8>> {
    write_track_graph_inner(bytes, graph, recompute_bounds, true)
}

/// Every byte range the current track graph owns: [`track_graph_intervals`],
/// the segments' `+0x08` blocks, the grid lists and the grid table.
fn graph_extents(bytes: &[u8]) -> Result<Vec<Range<usize>>> {
    let mut extents = track_graph_intervals(bytes)?;
    let (nodes, count) = (word(bytes, 0x0c)?, word(bytes, 0x08)?);
    if nodes == 0 {
        return Ok(extents);
    }
    let mut seen = std::collections::HashSet::new();
    let mut pending = Vec::new();
    for index in 0..count as usize {
        let segment = word(bytes, nodes as usize + index * 12 + 8)?;
        if segment != 0 {
            pending.push(segment as usize);
        }
    }
    while let Some(segment) = pending.pop() {
        if !seen.insert(segment) {
            continue;
        }
        let extra = word(bytes, segment + 8)?;
        if extra != 0 {
            extents.push(in_file(bytes, extra as usize, TRACK_SEGMENT_EXTRA, "track segment +0x08 block")?);
        }
        let (children, child_count) = (word(bytes, segment + 0x10)?, word(bytes, segment + 0xc)? as i32);
        if children != 0 && child_count > 0 {
            let block = array(bytes, children, child_count as u32, 0x50, "segment children")?;
            pending.extend(block.step_by(0x50));
        }
    }
    let cells = grid_cells(bytes)?;
    let table = word(bytes, 0xbc)?;
    if table != 0 {
        let table = array(bytes, table, cells as u32, 4, "checkpoint grid table")?;
        for cell in 0..cells {
            let mut at = word(bytes, table.start + 4 * cell)? as usize;
            if at == 0 {
                continue;
            }
            let start = at;
            loop {
                let pair = in_file(bytes, at, 2, "checkpoint grid list")?;
                at += 2;
                if bytes[pair.start] == 0xff && bytes[pair.start + 1] == 0xff {
                    break;
                }
            }
            extents.push(start..at);
        }
        extents.push(table);
    }
    Ok(extents)
}

/// Where the trailing run of graph extents starts, if the graph ends the
/// file: extents separated by fewer than [`GAP_ALIGNMENT`] zero bytes.
fn dead_tail_start(bytes: &[u8]) -> Result<Option<usize>> {
    let extents = merge(graph_extents(bytes)?);
    let Some(last) = extents.last() else { return Ok(None) };
    if last.end + 4 < bytes.len() || bytes[last.end..].iter().any(|&byte| byte != 0) {
        return Ok(None);
    }
    let mut start = last.start;
    for pair in extents.windows(2).rev() {
        let gap = pair[0].end..pair[1].start;
        if gap.len() >= GAP_ALIGNMENT || bytes[gap].iter().any(|&byte| byte != 0) {
            break;
        }
        start = pair[0].start;
    }
    Ok((start > HEADER_SIZE).then_some(start))
}

fn write_track_graph_inner(bytes: &[u8], graph: &TrackGraph, recompute_bounds: bool, compact: bool) -> Result<Vec<u8>> {
    let nodes = graph.nodes.len();
    if nodes == 0 || nodes > MAX_GENERATED_NODES {
        return Err(Error::Coli(format!("track node count {nodes} is not 1..={MAX_GENERATED_NODES:#x}")));
    }
    if graph.nodes.iter().any(|node| node.root >= graph.roots.len()) {
        return Err(Error::Coli("a track node's root is out of range".into()));
    }
    if (0..graph.roots.len()).any(|root| !graph.nodes.iter().any(|node| node.root == root)) {
        return Err(Error::Coli("every root segment tree must be used by a node".into()));
    }
    // The loader relocates a node's root unless it equals the previous
    // node's (text+0x13a28), so a root used by two separate runs of nodes
    // would be relocated twice.
    let mut finished = vec![false; graph.roots.len()];
    for pair in graph.nodes.windows(2) {
        if pair[0].root != pair[1].root {
            finished[pair[0].root] = true;
            if finished[pair[1].root] {
                return Err(Error::Coli("each root segment tree must serve one contiguous run of nodes".into()));
            }
        }
    }
    if !graph.track_length.is_finite() || graph.track_length <= 0.0 {
        return Err(Error::Coli("track length must be finite and positive".into()));
    }
    let cells = grid_cells(bytes)?;
    if graph.grid.len() != cells {
        return Err(Error::Coli(format!("the grid has {} cells, the header needs {cells}", graph.grid.len())));
    }
    for list in graph.grid.iter().flatten() {
        if list.windows(2).any(|w| w[0] >= w[1]) || list.iter().any(|&node| node as usize >= nodes) {
            return Err(Error::Coli("grid lists must be strictly increasing node indices".into()));
        }
    }
    let old_sites = relocation_sites(bytes)?;
    let mut dropped = track_graph_intervals(bytes)?;
    let grid = word(bytes, 0xbc)?;
    if grid != 0 {
        dropped.push(array(bytes, grid, cells as u32, 4, "checkpoint grid table")?);
    }
    let dropped = merge(dropped);
    let kept = old_sites.into_iter().filter(|site| {
        ![0x0c, 0x90, 0xbc].contains(&site.offset) && !dropped.iter().any(|range| range.contains(&site.offset))
    });
    let kept: Vec<RelocationSite> = kept.collect();
    let cut = if compact { dead_tail_start(bytes)? } else { None };
    if let Some(cut) = cut
        && kept.iter().any(|site| site.offset >= cut || site.target as usize >= cut)
    {
        return Err(Error::Coli("a relocated pointer outside the graph still uses the dead tail".into()));
    }
    let base = &bytes[..cut.unwrap_or(bytes.len())];

    let mut out = Appender { output: Vec::new(), sites: kept };
    let records: usize = graph.nodes.iter().map(|node| node.checkpoints.len()).sum();
    out.output
        .try_reserve(base.len() + 0x100 + records * 0x50 + nodes * (12 + 2) + cells * 4)
        .map_err(|_| Error::Coli("track graph allocation failed".into()))?;
    out.output.extend_from_slice(base);
    while !out.output.len().is_multiple_of(GAP_ALIGNMENT) {
        out.output.push(0);
    }
    let mut roots = Vec::with_capacity(graph.roots.len());
    for root in &graph.roots {
        roots.push(write_segments(&mut out, std::slice::from_ref(root), 0)?);
    }
    let all: Vec<u8> = graph.nodes.iter().flat_map(|node| node.checkpoints.iter().flatten().copied()).collect();
    let checkpoints_at = if all.is_empty() { 0 } else { out.block(4, &all)? };
    let nodes_at = out.block(4, &vec![0u8; nodes * 12])?;
    let mut next = checkpoints_at;
    for (index, node) in graph.nodes.iter().enumerate() {
        let entry = nodes_at + index * 12;
        let count = u32::try_from(node.checkpoints.len()).map_err(|_| Error::Coli("too many checkpoint records".into()))?;
        out.put(entry, count);
        if count > 0 {
            out.pointer(entry + 4, next)?;
            next += node.checkpoints.len() * 0x50;
        }
        out.pointer(entry + 8, roots[node.root])?;
    }
    let length_at = out.block(4, &graph.track_length.to_be_bytes())?;
    // Identical lists share one copy.
    let mut written: Vec<(&[u16], usize)> = Vec::new();
    let mut list_offsets = Vec::with_capacity(cells);
    for list in &graph.grid {
        let Some(list) = list else {
            list_offsets.push(None);
            continue;
        };
        let at = match written.iter().find(|(seen, _)| *seen == list.as_slice()) {
            Some(&(_, at)) => at,
            None => {
                let bytes: Vec<u8> = list.iter().copied().chain([0xffff]).flat_map(u16::to_be_bytes).collect();
                let at = out.block(4, &bytes)?;
                written.push((list, at));
                at
            }
        };
        list_offsets.push(Some(at));
    }
    let table_at = out.block(4, &vec![0u8; cells * 4])?;
    for (cell, &at) in list_offsets.iter().enumerate() {
        if let Some(at) = at {
            out.pointer(table_at + 4 * cell, at)?;
        }
    }
    while !out.output.len().is_multiple_of(4) {
        out.output.push(0);
    }
    out.put(0x08, nodes as u32);
    out.pointer(0x0c, nodes_at)?;
    out.pointer(0x90, length_at)?;
    out.pointer(0xbc, table_at)?;
    if recompute_bounds {
        crate::coli::recompute_checkpoint_bounds(&mut out.output)?;
    }

    let mut actual = relocation_sites(&out.output)?;
    let mut expected = out.sites;
    let key = |site: &RelocationSite| (site.offset, site.target);
    actual.sort_by_key(key);
    expected.sort_by_key(key);
    if actual != expected {
        return Err(Error::Coli("the written COLI does not reproduce the expected relocation inventory".into()));
    }
    ColiFile::parse(&out.output)?;
    Ok(out.output)
}

/// One keyframe of a track node's root-segment curve channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveKeyframe {
    /// File offset of the 20-byte keyframe.
    pub offset: usize,
    pub interpolation: u32,
    pub time: f32,
    pub value: f32,
    pub tangent_in: f32,
    pub tangent_out: f32,
}

/// Channels in curve-config order: scale, rotation, translation, each X/Y/Z.
pub const CURVE_CHANNELS: [&str; 9] = ["sx", "sy", "sz", "rx", "ry", "rz", "tx", "ty", "tz"];

/// Read keyframe `index` of `channel` on the root segment of track node `node`.
pub fn curve_keyframe(bytes: &[u8], node: usize, channel: usize, index: usize) -> Result<CurveKeyframe> {
    if channel >= CURVE_CHANNELS.len() {
        return Err(Error::Coli(format!("curve channel {channel} is not 0..9")));
    }
    let nodes = word(bytes, 0x0c)? as usize;
    let count = word(bytes, 0x08)? as usize;
    if node >= count {
        return Err(Error::Coli(format!("track node {node} is not below {count}")));
    }
    let segment = word(bytes, nodes + node * 12 + 8)? as usize;
    let config = word(bytes, segment + 4)? as usize;
    if segment == 0 || config == 0 {
        return Err(Error::Coli(format!("track node {node} has no curve config")));
    }
    let keyframes = word(bytes, config + 0x24 + 4 * channel)?;
    let keyframe_count = word(bytes, config + 4 * channel)? as usize;
    if keyframes == 0 || index >= keyframe_count {
        return Err(Error::Coli(format!(
            "channel {} has {keyframe_count} keyframes; {index} is out of range",
            CURVE_CHANNELS[channel]
        )));
    }
    let offset = in_file(bytes, keyframes as usize + 20 * index, 20, "keyframe")?.start;
    let float = |field: usize| word(bytes, offset + field).map(f32::from_bits);
    Ok(CurveKeyframe {
        offset,
        interpolation: word(bytes, offset)?,
        time: float(4)?,
        value: float(8)?,
        tangent_in: float(12)?,
        tangent_out: float(16)?,
    })
}

/// Replace one keyframe value in place. Pointers and length are unchanged;
/// the result must still pass the relocation walk and the parser.
pub fn set_curve_keyframe_value(
    bytes: &[u8],
    node: usize,
    channel: usize,
    index: usize,
    value: f32,
) -> Result<Vec<u8>> {
    if !value.is_finite() {
        return Err(Error::Coli("keyframe value must be finite".into()));
    }
    let keyframe = curve_keyframe(bytes, node, channel, index)?;
    let mut output = bytes.to_vec();
    output[keyframe.offset + 8..keyframe.offset + 12].copy_from_slice(&value.to_be_bytes());
    verify(&output, &relocation_sites(bytes)?)?;
    Ok(output)
}

/// One COLI dynamic object (0x40-byte records at header `+0x54`, count
/// `+0x48`): flags `+0x00`, translation `+0x0c`, and the model names of the
/// static-object record at `+0x08` (`{…, u32 count +0x04, entries +0x08}`,
/// 16-byte entries with a name pointer at `+0x04`).
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicObjectInfo {
    pub index: usize,
    pub offset: usize,
    pub flags: u32,
    /// `+0x04`, opaque: `0xffffffff` on the objects of always-drawn retail
    /// road models; `0x8000xxxx` on COURSE01's pit and pit-lane objects,
    /// whose models draw only in some cases (scenery baked into
    /// `C01_ROAD02` did not show in a race; into `C01_ROAD07` it did).
    pub field_04: u32,
    pub translation: [f32; 3],
    pub models: Vec<String>,
}

fn c_string(bytes: &[u8], at: usize) -> Result<String> {
    let tail = bytes.get(at..).ok_or_else(|| Error::Coli(format!("string at {at:#x} is outside the file")))?;
    let end = tail.iter().position(|&b| b == 0).ok_or_else(|| Error::Coli(format!("unterminated string at {at:#x}")))?;
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// List the dynamic objects with their translation and model names.
pub fn dynamic_objects(bytes: &[u8]) -> Result<Vec<DynamicObjectInfo>> {
    let (base, count) = object_array(bytes)?;
    (0..count).map(|index| object_at(bytes, base, index)).collect()
}

/// Where the dynamic objects are, and how many.
fn object_array(bytes: &[u8]) -> Result<(usize, usize)> {
    let count = word(bytes, 0x48)? as usize;
    let base = word(bytes, 0x54)? as usize;
    in_file(bytes, base, count.checked_mul(0x40).ok_or_else(|| Error::Coli("object count overflows".into()))?, "dynamic objects")?;
    Ok((base, count))
}

/// Dynamic object `index` alone: courses have up to thousands.
fn dynamic_object(bytes: &[u8], index: usize) -> Result<DynamicObjectInfo> {
    let (base, count) = object_array(bytes)?;
    if index >= count {
        return Err(Error::Coli(format!("no dynamic object {index}")));
    }
    object_at(bytes, base, index)
}

fn object_at(bytes: &[u8], base: usize, index: usize) -> Result<DynamicObjectInfo> {
    let offset = base + 0x40 * index;
    let flags = word(bytes, offset)?;
    let float = |k: usize| word(bytes, offset + 0xc + 4 * k).map(f32::from_bits);
    let translation = [float(0)?, float(1)?, float(2)?];
    let record = word(bytes, offset + 8)? as usize;
    let mut models = Vec::new();
    if record != 0 {
        let entries = word(bytes, record + 8)? as usize;
        let names = (word(bytes, record + 4)? as usize).min(64);
        for entry in 0..names {
            let name = word(bytes, entries + 16 * entry + 4)? as usize;
            models.push(if name == 0 { String::new() } else { c_string(bytes, name)? });
        }
    }
    Ok(DynamicObjectInfo { index, offset, flags, field_04: word(bytes, offset + 4)?, translation, models })
}

/// A dynamic object to add with [`append_objects`]: drawn with the stage
/// GMA model `model`, placed by `translation`, the s16 angles (`+0x18`,
/// rx/ry/rz, a turn is 65536) and `scale`.
/// One keyframe for [`ObjectAnimBlock`] (`CourseObjectAnim`).
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectAnimKey {
    pub frame: f32,
    pub pos: [f32; 3],
    pub rot_deg: [f32; 3],
    pub scale: [f32; 3],
    pub opacity: f32,
}

/// Keyframed animation block emitted as `CourseObjectAnim` (`0x124` bytes) at object `+0x30`.
/// Times here are 60 Hz frames, as the block's own start and end are; its
/// keys are in seconds. The object is written without a matrix record
/// (`+0x3c`): the game draws with that instead of what the keys say, and none
/// of the retail courses' animated objects has one.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectAnimBlock {
    pub start: f32,
    pub end: f32,
    pub no_repeat: bool,
    pub trigger_mask: u32,
    pub keyframes: Vec<ObjectAnimKey>,
}

/// A dynamic object to add with [`append_objects`]: flags, visibility mask,
/// model name, placement (`translation`, s16 Euler angles rx/ry/rz, a turn is 65536) and `scale`.
#[derive(Debug, Clone, PartialEq)]
pub struct NewObject {
    pub flags: u32,
    /// `+0x04` (see [`DynamicObjectInfo::field_04`]).
    pub field_04: u32,
    pub model: String,
    pub translation: [f32; 3],
    pub angles: [i16; 3],
    pub scale: [f32; 3],
    /// The object's `+0x34` block ([`object_block_34`]), which every retail
    /// object with flag `0x2000` has; `None` leaves the pointer null.
    pub block_34: Option<Block34>,
    /// Optional `+0x30` `CourseObjectAnim` keyframed animation block.
    pub anim: Option<ObjectAnimBlock>,
    /// A block copied from a retail object as it is, in place of `anim`.
    pub raw_anim: Option<RawObjectAnim>,
}

/// A retail object's `+0x30` block and its curves, bytes as they are: the
/// 0x1c-byte head, then per channel (scale, turn and place on x, y and z,
/// visible, see-through) its 0x10 bytes before the key count, and its keys.
#[derive(Debug, Clone, PartialEq)]
pub struct RawObjectAnim {
    pub head: [u8; 0x1c],
    pub channels: [([u8; 0x10], Vec<[u8; 20]>); 11],
    /// The object's `+0x1e` halfword (1 plays once).
    pub once: u16,
}

impl RawObjectAnim {
    /// The keys of `channel` with every value `v` made `v * times + plus`.
    pub fn map(&mut self, channel: usize, times: f32, plus: f32) {
        for key in self.channels.get_mut(channel).into_iter().flat_map(|c| &mut c.1) {
            for (at, add) in [(8, plus), (12, 0.0), (16, 0.0)] {
                let value = f32::from_be_bytes([key[at], key[at + 1], key[at + 2], key[at + 3]]);
                key[at..at + 4].copy_from_slice(&(value * times + add).to_be_bytes());
            }
        }
    }
}

/// The `+0x30` block of dynamic object `index`.
pub fn object_raw_anim(bytes: &[u8], index: usize) -> Result<Option<RawObjectAnim>> {
    let object = dynamic_object(bytes, index)?;
    let block = word(bytes, object.offset + 0x30)? as usize;
    if block == 0 {
        return Ok(None);
    }
    let whole = &bytes[in_file(bytes, block, 0x124, "object animation")?];
    let mut anim = RawObjectAnim { head: [0; 0x1c], channels: Default::default(), once: (word(bytes, object.offset + 0x1c)? & 0xffff) as u16 };
    anim.head.copy_from_slice(&whole[..0x1c]);
    for (k, (before, keys)) in anim.channels.iter_mut().enumerate() {
        let at = 0x1c + 0x18 * k;
        before.copy_from_slice(&whole[at..at + 0x10]);
        let (count, first) = (word(whole, at + 0x10)? as usize, word(whole, at + 0x14)? as usize);
        if count > 0 && first > 0 {
            let size = count.checked_mul(20).ok_or_else(|| Error::Coli("animation key count overflows".into()))?;
            *keys = bytes[in_file(bytes, first, size, "animation keys")?].as_chunks::<20>().0.to_vec();
        }
    }
    Ok(Some(anim))
}

/// Carry the motion of dynamic object `index` along with the object: every
/// key of its place moved by `delta`, of its size made `grow` times as big.
/// (In the retail courses the keys hold places in the world, not steps from
/// the object's own, and no two objects share keys.) Same length; an object
/// that stands still is left alone.
pub fn carry_object_anim(bytes: &[u8], index: usize, delta: [f32; 3], grow: [f32; 3]) -> Result<Vec<u8>> {
    if delta.iter().chain(&grow).any(|v| !v.is_finite()) {
        return Err(Error::Coli("the motion must stay finite".into()));
    }
    let mut out = bytes.to_vec();
    let object = dynamic_object(bytes, index)?;
    let Some(mut anim) = object_raw_anim(bytes, index)? else { return Ok(out) };
    for k in 0..3 {
        anim.map(k, grow[k], 0.0);
        anim.map(6 + k, 1.0, delta[k]);
    }
    let block = word(bytes, object.offset + 0x30)? as usize;
    for (k, (_, keys)) in anim.channels.iter().enumerate().filter(|(_, c)| !c.1.is_empty()) {
        let first = word(bytes, block + 0x1c + 0x18 * k + 0x14)? as usize;
        // (Reading the keys has checked that they are in the file.)
        out[first..first + 20 * keys.len()].copy_from_slice(keys.as_flattened());
    }
    Ok(out)
}

/// Object `index` as one to append elsewhere, all its fields kept but for
/// blocks that only its own course can have (`+0x38`, a skeleton).
pub fn object_as_new(bytes: &[u8], index: usize) -> Result<NewObject> {
    let object = dynamic_object(bytes, index)?;
    let turns = [word(bytes, object.offset + 0x18)?, word(bytes, object.offset + 0x1c)?];
    let scale = [0x20, 0x24, 0x28].map(|at| word(bytes, object.offset + at).map(f32::from_bits));
    let [sx, sy, sz] = scale;
    Ok(NewObject {
        flags: object.flags,
        field_04: object.field_04,
        model: object.models.first().cloned().unwrap_or_default(),
        translation: object.translation,
        angles: [(turns[0] >> 16) as i16, turns[0] as i16, (turns[1] >> 16) as i16],
        scale: [sx?, sy?, sz?],
        block_34: object_block_34(bytes, index)?,
        anim: None,
        raw_anim: object_raw_anim(bytes, index)?,
    })
}

impl NewObject {
    /// Where the object puts point `p` of its model.
    pub fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let rotation = rotation_of(self.angles);
        std::array::from_fn(|row| {
            let turned: f64 = (0..3).map(|k| rotation[row][k] * f64::from(self.scale[k]) * f64::from(p[k])).sum();
            turned as f32 + self.translation[row]
        })
    }
}

/// An object's `+0x34` block: up to four 8-byte records, each reached by one
/// of the block's first four pointers. In all 37 retail courses the block is
/// 0x30 bytes (four pointers, then zeros), its records lie right before it,
/// no two objects share one, and every object with flag `0x2000` has one
/// (5,505 of 5,505; an appended `DASH01_BOARD` with the flag and no block
/// was not drawn in a race).
pub type Block34 = [Option<[u8; 8]>; 4];

/// The `+0x34` block of dynamic object `index`, to give a new object of the
/// same kind.
pub fn object_block_34(bytes: &[u8], index: usize) -> Result<Option<Block34>> {
    let object = dynamic_object(bytes, index)?;
    let block = word(bytes, object.offset + 0x34)? as usize;
    if block == 0 {
        return Ok(None);
    }
    let rest = bytes.get(block + 0x10..block + 0x30).ok_or_else(|| Error::Coli("object +0x34 block is outside the file".into()))?;
    if rest.iter().any(|&b| b != 0) {
        return Err(Error::Coli(format!("object {index}'s +0x34 block has more than its four pointers")));
    }
    let mut records = [None; 4];
    for (k, record) in records.iter_mut().enumerate() {
        let at = word(bytes, block + 4 * k)? as usize;
        if at != 0 {
            let mut copy = [0; 8];
            copy.copy_from_slice(bytes.get(at..at + 8).ok_or_else(|| Error::Coli("object +0x34 record is outside the file".into()))?);
            *record = Some(copy);
        }
    }
    Ok(Some(records))
}

/// How fast the textures of an object with block `block` move, by texture
/// matrix: across and down, in textures a second (`background.c`: the speed
/// times the frame over 60). `flags` are the object's.
pub fn uv_speeds(flags: u32, block: Option<&Block34>) -> [[f32; 2]; 4] {
    /// Any of the bits says so for all four.
    const OBJECT_UV_SCROLL: u32 = 0x1E000;
    let Some(block) = block.filter(|_| flags & OBJECT_UV_SCROLL != 0) else { return [[0.0; 2]; 4] };
    block.map(|record| {
        let bytes = record.unwrap_or_default();
        let speed = |k: usize| f32::from_be_bytes([bytes[k], bytes[k + 1], bytes[k + 2], bytes[k + 3]]);
        [speed(0), speed(4)].map(|v| if v.is_finite() { v } else { 0.0 })
    })
}

/// Rows of `Rz·Ry·Rx` for s16 angles (retail object convention).
fn rotation_of(angles: [i16; 3]) -> [[f64; 3]; 3] {
    let angle = |k: usize| f64::from(angles[k]) / 65536.0 * std::f64::consts::TAU;
    let ((sx, cx), (sy, cy), (sz, cz)) = (angle(0).sin_cos(), angle(1).sin_cos(), angle(2).sin_cos());
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

/// Add dynamic objects, each with its own one-name model record (`{0, 1,
/// entry, 0}`, entry `{0, name, 0, 0}`, as retail's plain records) and a
/// matrix record (`+0x3c`, `Rz·Ry·Rx·diag(scale)` with the translation, as
/// every retail object keeps). The object array (header `+0x48/+0x54`) and
/// the model-record array (`+0x64/+0x68`) are copied to the end of the file
/// with the new entries after the old ones, and every relocated word that
/// points into them (header, each object's `+0x08`, the `+0x70` list) is
/// repointed; the old copies stay, unreferenced. Every existing object keeps
/// its fields, models and matrix.
pub fn append_objects(bytes: &[u8], objects: &[NewObject]) -> Result<Vec<u8>> {
    if objects.is_empty() {
        return Ok(bytes.to_vec());
    }
    for object in objects {
        let finite = object.translation.iter().chain(&object.scale).all(|v| v.is_finite());
        if !finite || object.scale.iter().any(|&v| v <= 0.0) || object.model.is_empty() || object.model.contains('\0') || !object.model.is_ascii() {
            return Err(Error::Coli(format!("new object {:?} needs a finite placement, positive scale and an ASCII model name", object.model)));
        }
    }
    let sites = relocation_sites(bytes)?;
    let before = dynamic_objects(bytes)?;
    let (oc, oa) = (word(bytes, 0x48)? as usize, word(bytes, 0x54)? as usize);
    let (rc, ra) = (word(bytes, 0x64)? as usize, word(bytes, 0x68)? as usize);
    let objects_old = in_file(bytes, oa, oc * 0x40, "dynamic objects")?;
    let records_old = in_file(bytes, ra, rc * 16, "model records")?;
    let k = objects.len();
    let offset = |v: usize| u32::try_from(v).map_err(|_| Error::Coli("COLI grows past 4 GiB".into()));
    let mut out = bytes.to_vec();
    let align = |out: &mut Vec<u8>, to: usize| out.resize(out.len().next_multiple_of(to), 0);
    align(&mut out, 32);
    let new_ra = out.len();
    out.extend_from_slice(&bytes[records_old.clone()]);
    out.resize(new_ra + 16 * (rc + k), 0);
    align(&mut out, 32);
    let new_oa = out.len();
    out.extend_from_slice(&bytes[objects_old.clone()]);
    out.resize(new_oa + 0x40 * (oc + k), 0);
    let moved = |at: usize| -> usize {
        if objects_old.contains(&at) {
            new_oa + (at - oa)
        } else if records_old.contains(&at) {
            new_ra + (at - ra)
        } else {
            at
        }
    };
    for site in &sites {
        let (at, target) = (moved(site.offset), moved(site.target as usize));
        out[at..at + 4].copy_from_slice(&offset(target)?.to_be_bytes());
    }
    let put = |out: &mut Vec<u8>, at: usize, value: u32| out[at..at + 4].copy_from_slice(&value.to_be_bytes());
    put(&mut out, 0x48, offset(oc + k)?);
    put(&mut out, 0x54, offset(new_oa)?);
    put(&mut out, 0x64, offset(rc + k)?);
    put(&mut out, 0x68, offset(new_ra)?);
    for (i, object) in objects.iter().enumerate() {
        align(&mut out, 4);
        let name = out.len();
        out.extend_from_slice(object.model.as_bytes());
        out.push(0);
        align(&mut out, 16);
        let entry = out.len();
        out.resize(entry + 16, 0);
        put(&mut out, entry + 4, offset(name)?);
        let matrix = out.len();
        let rotation = rotation_of(object.angles);
        for (row, translation) in rotation.iter().zip(object.translation) {
            for (value, scale) in row.iter().zip(object.scale) {
                out.extend_from_slice(&((value * f64::from(scale)) as f32).to_bits().to_be_bytes());
            }
            out.extend_from_slice(&translation.to_bits().to_be_bytes());
        }
        let record = new_ra + 16 * (rc + i);
        put(&mut out, record + 4, 1);
        put(&mut out, record + 8, offset(entry)?);
        let at = new_oa + 0x40 * (oc + i);
        put(&mut out, at, object.flags);
        put(&mut out, at + 4, object.field_04);
        put(&mut out, at + 8, offset(record)?);
        for (c, value) in object.translation.iter().enumerate() {
            put(&mut out, at + 0xc + 4 * c, value.to_bits());
        }
        for (c, angle) in object.angles.iter().enumerate() {
            out[at + 0x18 + 2 * c..at + 0x1a + 2 * c].copy_from_slice(&angle.to_be_bytes());
        }
        for (c, value) in object.scale.iter().enumerate() {
            put(&mut out, at + 0x20 + 4 * c, value.to_bits());
        }
        let animated = object.raw_anim.is_some() || object.anim.as_ref().is_some_and(|a| !a.keyframes.is_empty());
        put(&mut out, at + 0x3c, if animated { 0 } else { offset(matrix)? });
        if let Some(records) = &object.block_34 {
            // Records first, the block after them (retail's order).
            let first = out.len();
            for record in records.iter().flatten() {
                out.extend_from_slice(record);
            }
            let block = out.len();
            out.resize(block + 0x30, 0);
            let mut next = first;
            for (k, record) in records.iter().enumerate() {
                if record.is_some() {
                    put(&mut out, block + 4 * k, offset(next)?);
                    next += 8;
                }
            }
            put(&mut out, at + 0x34, offset(block)?);
        }
        if let Some(anim) = &object.raw_anim {
            out[at + 0x1e..at + 0x20].copy_from_slice(&anim.once.to_be_bytes());
            align(&mut out, 4);
            let first: Vec<usize> = anim.channels.iter().map(|(_, keys)| {
                let start = out.len();
                keys.iter().for_each(|key| out.extend_from_slice(key));
                start
            }).collect();
            let block = out.len();
            out.resize(block + 0x124, 0);
            out[block..block + 0x1c].copy_from_slice(&anim.head);
            for (c, ((before, keys), first)) in anim.channels.iter().zip(first).enumerate() {
                let channel = block + 0x1c + 0x18 * c;
                out[channel..channel + 0x10].copy_from_slice(before);
                if !keys.is_empty() {
                    put(&mut out, channel + 0x10, offset(keys.len())?);
                    put(&mut out, channel + 0x14, offset(first)?);
                }
            }
            put(&mut out, at + 0x30, offset(block)?);
        } else if let Some(anim) = &object.anim
            && !anim.keyframes.is_empty()
        {
            if anim.no_repeat {
                out[at + 0x1e..at + 0x20].copy_from_slice(&1u16.to_be_bytes());
            }
            let mut sorted = anim.keyframes.clone();
            sorted.sort_by(|a, b| a.frame.total_cmp(&b.frame));
            let key_count = sorted.len() as u32;
            // 20-byte BackgroundCurveKeys: type 2 (a curve through the keys; with
            // flat tangents it eases as the editor's preview does), the time in
            // seconds, the value, both tangents.
            // Track order in CourseObjectAnim (0x1C + k*0x18):
            // 0..3: scale[0..3], 3..6: rot[0..3], 6..9: pos[0..3], 9: visible (null), 10: transparency
            let mut channel_ptrs = [0u32; 11];
            let emit_channel = |out: &mut Vec<u8>, vals: Vec<(f32, f32)>| -> Result<u32> {
                out.resize(out.len().next_multiple_of(4), 0);
                let start = out.len();
                for (t, v) in vals {
                    out.extend_from_slice(&2u32.to_be_bytes());
                    out.extend_from_slice(&(t / 60.0).to_bits().to_be_bytes());
                    out.extend_from_slice(&v.to_bits().to_be_bytes());
                    out.extend_from_slice(&0f32.to_bits().to_be_bytes());
                    out.extend_from_slice(&0f32.to_bits().to_be_bytes());
                }
                offset(start)
            };
            for axis in 0..3 {
                channel_ptrs[axis] = emit_channel(&mut out, sorted.iter().map(|k| (k.frame, k.scale[axis])).collect())?;
                channel_ptrs[3 + axis] = emit_channel(&mut out, sorted.iter().map(|k| (k.frame, k.rot_deg[axis])).collect())?;
                channel_ptrs[6 + axis] = emit_channel(&mut out, sorted.iter().map(|k| (k.frame, k.pos[axis])).collect())?;
            }
            // (The game's channel is how see-through it is: 1 is not drawn.)
            if sorted.iter().any(|k| k.opacity < 1.0) {
                channel_ptrs[10] = emit_channel(&mut out, sorted.iter().map(|k| (k.frame, (1.0 - k.opacity).clamp(0.0, 1.0))).collect())?;
            }
            align(&mut out, 4);
            let anim_at = out.len();
            out.resize(anim_at + 0x124, 0);
            put(&mut out, anim_at, anim.start.to_bits());
            put(&mut out, anim_at + 4, anim.end.to_bits());
            put(&mut out, anim_at + 0x18, anim.trigger_mask);
            for (ch, &ptr) in channel_ptrs.iter().enumerate() {
                if ptr != 0 {
                    let tr = anim_at + 0x1c + ch * 0x18;
                    put(&mut out, tr + 0x10, key_count);
                    put(&mut out, tr + 0x14, ptr);
                }
            }
            put(&mut out, at + 0x30, offset(anim_at)?);
        }
    }
    align(&mut out, 32);
    // The loader's walk accepts it, and every object reads back.
    relocation_sites(&out)?;
    ColiFile::parse(&out)?;
    let after = dynamic_objects(&out)?;
    if after.len() != oc + k {
        return Err(Error::Coli("appended objects did not read back".into()));
    }
    for (old, new) in before.iter().zip(&after) {
        let same = (old.flags, old.field_04, old.translation, &old.models) == (new.flags, new.field_04, new.translation, &new.models)
            && bytes[old.offset + 0xc..old.offset + 0x30] == out[new.offset + 0xc..new.offset + 0x30]
            && dynamic_object_matrix(bytes, old.index)? == dynamic_object_matrix(&out, new.index)?;
        if !same {
            return Err(Error::Coli(format!("appending objects changed object {}", old.index)));
        }
    }
    for (object, new) in objects.iter().zip(&after[oc..]) {
        if new.models != [object.model.clone()] || new.translation != object.translation || object_block_34(&out, new.index)? != object.block_34 {
            return Err(Error::Coli(format!("appended object {} did not read back", object.model)));
        }
    }
    Ok(out)
}

/// Dynamic object `index`'s rotation (rows) from its s16 angles `+0x18`:
/// `Rz·Ry·Rx`, which equals every retail matrix record divided by the scale.
pub fn dynamic_object_rotation(bytes: &[u8], index: usize) -> Result<[[f32; 3]; 3]> {
    let object = dynamic_object(bytes, index)?;
    let at = object.offset + 0x18;
    let angle = |k: usize| f64::from(i16::from_be_bytes([bytes[at + 2 * k], bytes[at + 2 * k + 1]])) / 65536.0 * std::f64::consts::TAU;
    let (sx, cx) = angle(0).sin_cos();
    let (sy, cy) = angle(1).sin_cos();
    let (sz, cz) = angle(2).sin_cos();
    Ok([
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
    .map(|row| row.map(|v| v as f32)))
}

/// Dynamic object `index`'s transform as rows of a 3x4 matrix, read from
/// its matrix record (`+0x3c`), or `None` when it has none.
pub fn dynamic_object_matrix(bytes: &[u8], index: usize) -> Result<Option<[[f32; 4]; 3]>> {
    let object = dynamic_object(bytes, index)?;
    let matrix = word(bytes, object.offset + 0x3c)? as usize;
    if matrix == 0 {
        return Ok(None);
    }
    in_file(bytes, matrix, 0x30, "dynamic object matrix")?;
    let mut rows = [[0.0f32; 4]; 3];
    for (k, value) in rows.as_flattened_mut().iter_mut().enumerate() {
        *value = f32::from_bits(word(bytes, matrix + 4 * k)?);
    }
    Ok(Some(rows))
}

/// Place dynamic object `index`: `rotation` (rows of an orthonormal 3x3) and
/// `translation`. Writes the translation (`+0x0c`), the s16 Euler angles
/// (`+0x18`, rx/ry/rz) and, when present, the matrix record (`+0x3c`), which retail keeps
/// equal to `Rz·Ry·Rx·diag(scale +0x20)` with the translation in column 3 (all
/// 16,782 retail objects). The matrix is rebuilt from the quantized angles so
/// the two stay consistent. Same length; relocation walk and parse checked.
pub fn set_dynamic_object_transform(
    bytes: &[u8],
    index: usize,
    rotation: [[f32; 3]; 3],
    translation: [f32; 3],
) -> Result<Vec<u8>> {
    if translation.iter().chain(rotation.as_flattened()).any(|v| !v.is_finite()) {
        return Err(Error::Coli("transform must be finite".into()));
    }
    let object = dynamic_object(bytes, index)?;
    let matrix = word(bytes, object.offset + 0x3c)? as usize;
    if matrix != 0 {
        in_file(bytes, matrix, 0x30, "dynamic object matrix")?;
    }
    // R = Rz·Ry·Rx: R[2][0] = -sin(ry).
    let r = rotation.map(|row| row.map(f64::from));
    let ry = (-r[2][0]).clamp(-1.0, 1.0).asin();
    let (rx, rz) = if r[2][0].abs() < 0.999_999 {
        (r[2][1].atan2(r[2][2]), r[1][0].atan2(r[0][0]))
    } else {
        ((-r[1][2]).atan2(r[1][1]), 0.0)
    };
    let to_s16 = |angle: f64| (angle / std::f64::consts::TAU * 65536.0).round() as i64 as u16;
    let angles = [rx, ry, rz].map(to_s16);
    let quantized = angles.map(|a| f64::from(a as i16) / 65536.0 * std::f64::consts::TAU);
    let (sx, cx) = quantized[0].sin_cos();
    let (sy, cy) = quantized[1].sin_cos();
    let (sz, cz) = quantized[2].sin_cos();
    let scale: Vec<f64> = (0..3).map(|k| word(bytes, object.offset + 0x20 + 4 * k).map(|w| f64::from(f32::from_bits(w)))).collect::<Result<_>>()?;
    let rot = [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ];
    let mut output = bytes.to_vec();
    let mut put = |at: usize, value: u32| output[at..at + 4].copy_from_slice(&value.to_be_bytes());
    for (k, value) in translation.iter().enumerate() {
        put(object.offset + 0xc + 4 * k, value.to_bits());
    }
    // Objects without a matrix record are placed from translation and angles.
    if matrix != 0 {
        for (row, rot_row) in rot.iter().enumerate() {
            for (col, value) in rot_row.iter().enumerate() {
                put(matrix + 16 * row + 4 * col, ((value * scale[col]) as f32).to_bits());
            }
            put(matrix + 16 * row + 12, translation[row].to_bits());
        }
    }
    for (k, angle) in angles.iter().enumerate() {
        let at = object.offset + 0x18 + 2 * k;
        output[at..at + 2].copy_from_slice(&angle.to_be_bytes());
    }
    verify(&output, &relocation_sites(bytes)?)?;
    Ok(output)
}

/// Move dynamic object `index`: rewrite its translation (`+0x0c`) in place.
/// Length and pointers are unchanged; the result must pass the relocation
/// walk and the parser.
pub fn set_dynamic_object_translation(bytes: &[u8], index: usize, translation: [f32; 3]) -> Result<Vec<u8>> {
    if translation.iter().any(|v| !v.is_finite()) {
        return Err(Error::Coli("translation must be finite".into()));
    }
    let object = dynamic_object(bytes, index)?;
    let mut output = bytes.to_vec();
    for (k, value) in translation.iter().enumerate() {
        let at = object.offset + 0xc + 4 * k;
        output[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    verify(&output, &relocation_sites(bytes)?)?;
    Ok(output)
}

/// Static-collision surface layers (`record + 0x28 + 4 * layer`).
/// `fn_1_28660` passes the machine position to the surface test `fn_1_163BC`
/// and maps the returned `1 << layer` bits to effects: layer 1 sets
/// `+0x218 |= 0x08000000`, which `fn_1_289B4` turns into energy += rate
/// (recover); layer 3 sets `+0x218 |= 0x10000000` and flags `0x600000`
/// (dash; it also lies exactly on every COURSE01 `DASH01_BOARD` object and
/// was raced). Layer 10 is not a recover surface (raced: no energy change).
/// Layer 0 is solid road (retail courses 3, 5, 17 and 41): the road query
/// (flag bit 0) tests it beside the course's own segments.
pub const SURFACE_GROUND: usize = 0;
pub const SURFACE_RECOVER: usize = 1;
pub const SURFACE_DASH: usize = 3;
/// Layers 4–7, each raced in the surface lab
/// (working notes "2026-09-24-m5-surface-layer-survey"); `fn_1_28660`
/// sets a racer `+0x218` flag per layer.
/// Layer 4 (`0x04000000`, read by `fn_1_25480` in `coli_b.c:5665-5678`): a jump,
/// triggering when `speed > 200 km/h` (`200/216` u/f) with upward impulse
/// `1.13 * speed` that marks the machine airborne (`+0x58c |= 2`).
pub const SURFACE_JUMP: usize = 4;
/// Layer 5 (`0x80000000`, `fn_1_278B8`): slip, less grip (ice).
pub const SURFACE_SLIP: usize = 5;
/// Layer 6 (`0x20000000`): drag, slows the machine (dirt; about 16 % raced).
pub const SURFACE_DIRT: usize = 6;
/// Layer 7 (`0x02000000`, `fn_1_24A4C`): damage, drains energy.
pub const SURFACE_DAMAGE: usize = 7;
/// Surface layers per static-collision record (`fn_1_15578`: types 0..=10,
/// type 10 in four variants).
pub const SURFACE_LAYERS: usize = 14;

/// One collision polygon on a surface layer: 3 (triangle) or 4 (quad)
/// vertices, counter-clockwise seen from the side the machine drives on.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfacePolygon {
    pub layer: usize,
    pub vertices: Vec<[f32; 3]>,
}

/// Replace the static-collision surfaces (dash plates, recover strips and
/// every other layer) of the course's single static record with `polygons`.
/// New triangle and quad arrays, 16x16 grids per layer and a bounding sphere
/// are appended and the record repointed (`+0x24`, `+0x28..+0x60`, grid
/// bounds `+0x60..+0x70`, `+0x78`, `+0x7c..+0xb4`, `+0xf4`); the old data
/// stays in place, unreferenced. A machine is tested against the lists of the
/// cell its position falls in (`fn_1_15578`), so a polygon is listed in every
/// cell its padded footprint touches.
pub fn replace_static_surfaces(bytes: &[u8], polygons: &[SurfacePolygon]) -> Result<Vec<u8>> {
    replace_cell_surfaces(bytes, 0, polygons)
}

/// The same for static record `cell`: 0 is the course, any further one a
/// moving part ([`append_moving_cells`]).
fn replace_cell_surfaces(bytes: &[u8], cell: usize, polygons: &[SurfacePolygon]) -> Result<Vec<u8>> {
    use crate::collision::{BoundingSphere, QuadPolygonRecord, TrianglePolygonRecord};
    const CELLS: usize = 16;
    const MARGIN: f32 = 16.0;
    let count = word(bytes, 0x18)? as usize;
    if cell >= count.min(MAX_STATIC_CELLS) {
        return Err(Error::Coli(format!("the course has no static collision record {cell} ({count} records)")));
    }
    let record = word(bytes, 0x1c)? as usize + cell * STATIC_CELL;
    if record.checked_add(0x4b0).is_none_or(|end| end > bytes.len()) {
        return Err(Error::Coli("static collision record is outside the file".into()));
    }
    let (width, height) = (word(bytes, record + 0x70)? as usize, word(bytes, record + 0x74)? as usize);
    let old_cells = width
        .checked_mul(height)
        .filter(|&cells| cells <= 0x10000)
        .ok_or_else(|| Error::Coli("static collision grid is too large".into()))?;

    let mut triangles = Vec::new();
    let mut quads = Vec::new();
    let mut tri_layers: Vec<Vec<(usize, [f32; 4])>> = vec![Vec::new(); SURFACE_LAYERS];
    let mut quad_layers: Vec<Vec<(usize, [f32; 4])>> = vec![Vec::new(); SURFACE_LAYERS];
    let mut points = Vec::new();
    for polygon in polygons {
        if polygon.layer >= SURFACE_LAYERS {
            return Err(Error::Coli(format!("surface layer {} is not 0..{SURFACE_LAYERS}", polygon.layer)));
        }
        let v = &polygon.vertices;
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in v {
            lo = [lo[0].min(p[0]), lo[1].min(p[2])];
            hi = [hi[0].max(p[0]), hi[1].max(p[2])];
        }
        let footprint = [lo[0] - MARGIN, lo[1] - MARGIN, hi[0] + MARGIN, hi[1] + MARGIN];
        match v.len() {
            3 => {
                tri_layers[polygon.layer].push((triangles.len(), footprint));
                triangles.push(TrianglePolygonRecord::from_vertices(v[0], v[1], v[2])?);
            }
            4 => {
                quad_layers[polygon.layer].push((quads.len(), footprint));
                quads.push(QuadPolygonRecord::from_vertices(v[0], v[1], v[2], v[3])?);
            }
            n => return Err(Error::Coli(format!("surface polygon has {n} vertices, not 3 or 4"))),
        }
        points.extend_from_slice(v);
    }
    if triangles.len() > i16::MAX as usize || quads.len() > i16::MAX as usize {
        return Err(Error::Coli("too many surface polygons for s16 grid indices".into()));
    }

    // Grid covering every footprint.
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for (_, f) in tri_layers.iter().chain(&quad_layers).flatten() {
        lo = [lo[0].min(f[0]), lo[1].min(f[1])];
        hi = [hi[0].max(f[2]), hi[1].max(f[3])];
    }
    if lo[0] > hi[0] {
        (lo, hi) = ([0.0; 2], [CELLS as f32; 2]);
    }
    let step = [((hi[0] - lo[0]) / CELLS as f32).max(1.0), ((hi[1] - lo[1]) / CELLS as f32).max(1.0)];
    let cell_range = |a: f32, b: f32, axis: usize| {
        let first = ((a - lo[axis]) / step[axis]).floor().max(0.0) as usize;
        let last = ((b - lo[axis]) / step[axis]).floor().max(0.0) as usize;
        first.min(CELLS - 1)..=last.min(CELLS - 1)
    };

    // Relocation sites that stay: everything but the repointed record words
    // and the cells of the old grid tables.
    let mut dropped: Vec<Range<usize>> = vec![record + 0x24..record + 0x60, record + 0x78..record + 0xb4, record + 0xf4..record + 0xf8];
    for group in [0x28, 0x7c] {
        for layer in 0..SURFACE_LAYERS {
            let table = word(bytes, record + group + 4 * layer)?;
            if table != 0 {
                dropped.push(array(bytes, table, old_cells as u32, 4, "static collision grid table")?);
            }
        }
    }
    let kept = relocation_sites(bytes)?
        .into_iter()
        .filter(|site| !dropped.iter().any(|range| range.contains(&site.offset)));
    let mut out = Appender { output: Vec::new(), sites: kept.collect() };
    out.output
        .try_reserve(bytes.len() + 0x100 + triangles.len() * 0x58 + quads.len() * 0x70 + 2 * SURFACE_LAYERS * CELLS * CELLS * 4)
        .map_err(|_| Error::Coli("static surface allocation failed".into()))?;
    out.output.extend_from_slice(bytes);

    let tri_bytes: Vec<u8> = triangles.iter().flat_map(|t| t.to_bytes()).collect();
    let quad_bytes: Vec<u8> = quads.iter().flat_map(|q| q.to_bytes()).collect();
    // Never leave an array pointer null or dangling past the file end.
    let tri_at = out.block(32, if tri_bytes.is_empty() { &[0u8; 0x58] } else { &tri_bytes })?;
    let quad_at = out.block(32, if quad_bytes.is_empty() { &[0u8; 0x70] } else { &quad_bytes })?;
    let mut tables = [[0usize; SURFACE_LAYERS]; 2];
    let mut empty_table = None;
    for (group, layers) in [&tri_layers, &quad_layers].into_iter().enumerate() {
        for (layer, entries) in layers.iter().enumerate() {
            if entries.is_empty() {
                // One shared all-null table for every empty layer.
                tables[group][layer] = match empty_table {
                    Some(at) => at,
                    None => *empty_table.insert(out.block(4, &[0u8; CELLS * CELLS * 4])?),
                };
                continue;
            }
            let mut lists = vec![Vec::<u16>::new(); CELLS * CELLS];
            for &(index, f) in entries {
                for z in cell_range(f[1], f[3], 1) {
                    for x in cell_range(f[0], f[2], 0) {
                        lists[z * CELLS + x].push(index as u16);
                    }
                }
            }
            let mut offsets = vec![0usize; CELLS * CELLS];
            for (cell, list) in lists.iter().enumerate() {
                if !list.is_empty() {
                    let data: Vec<u8> = list.iter().copied().chain([0xffff]).flat_map(u16::to_be_bytes).collect();
                    offsets[cell] = out.block(4, &data)?;
                }
            }
            let table = out.block(4, &[0u8; CELLS * CELLS * 4])?;
            for (cell, &at) in offsets.iter().enumerate() {
                if at != 0 {
                    out.pointer(table + 4 * cell, at)?;
                }
            }
            tables[group][layer] = table;
        }
    }
    let sphere = BoundingSphere::from_points(&points);
    let sphere_at = out.block(4, &sphere.to_bytes())?;
    while !out.output.len().is_multiple_of(4) {
        out.output.push(0);
    }

    out.pointer(record + 0x24, tri_at)?;
    out.pointer(record + 0x78, quad_at)?;
    for (layer, (&tri_table, &quad_table)) in tables[0].iter().zip(&tables[1]).enumerate() {
        out.pointer(record + 0x28 + 4 * layer, tri_table)?;
        out.pointer(record + 0x7c + 4 * layer, quad_table)?;
    }
    for (index, value) in [lo[0], lo[1], step[0], step[1]].into_iter().enumerate() {
        out.put(record + 0x60 + 4 * index, value.to_bits());
    }
    out.put(record + 0x70, CELLS as u32);
    out.put(record + 0x74, CELLS as u32);
    out.pointer(record + 0xf4, sphere_at)?;

    let mut actual = relocation_sites(&out.output)?;
    let mut expected = out.sites;
    let key = |site: &RelocationSite| (site.offset, site.target);
    actual.sort_by_key(key);
    expected.sort_by_key(key);
    if actual != expected {
        return Err(Error::Coli("static surfaces do not reproduce the expected relocation inventory".into()));
    }
    ColiFile::parse(&out.output)?;
    crate::collision::StaticCollisionRecord::parse_from_coli(&out.output, record)?;
    Ok(out.output)
}

/// Bytes of a static collision record (`CourseCell`).
const STATIC_CELL: usize = 0x4b0;

/// Most static records written: the course and its moving parts. The game
/// tests a machine against every one, each frame.
pub const MAX_STATIC_CELLS: usize = 33;

/// A place on the way of a [`MovingCell`]: where it is and how it is turned
/// then (`Rz·Ry·Rx`), and how fast both change there, a second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellKey {
    pub seconds: f32,
    pub position: [f32; 3],
    pub angles_deg: [f32; 3],
    pub speed: [f32; 3],
    pub spin_deg: [f32; 3],
}

/// Ground that moves, with the model that is drawn with it.
#[derive(Debug, Clone, PartialEq)]
pub struct MovingCell {
    /// The point it turns round; `polygons` and the model are where they are
    /// while it is here.
    pub pivot: [f32; 3],
    pub polygons: Vec<SurfacePolygon>,
    /// A model of the stage's GMA.
    pub model: String,
    /// Rising in time from 0. The way begins again at the last one.
    pub keys: Vec<CellKey>,
    /// Stay at the last key instead.
    pub once: bool,
}

/// Add moving parts to a course: static records after the course's own
/// (`stcoli.c`, `CourseCell`), each with collision, one model and six curves.
/// The game moves and draws them (`stage_update_object_anims`, `StageDisp`)
/// and takes a machine's step in the part's own space
/// (`coli_world_to_object`), though none of the retail courses has one. The
/// static records, the model records (`+0x64/+0x68`) and the list of models
/// drawn by records (`+0x6c/+0x70`) are copied to the end of the file with
/// the new ones after them; the old copies stay, unreferenced.
pub fn append_moving_cells(bytes: &[u8], cells: &[MovingCell]) -> Result<Vec<u8>> {
    if cells.is_empty() {
        return Ok(bytes.to_vec());
    }
    let old = word(bytes, 0x18)? as usize;
    if old == 0 || old + cells.len() > MAX_STATIC_CELLS {
        return Err(Error::Coli(format!("a course can have {} moving parts, not {}", MAX_STATIC_CELLS - 1, (old + cells.len()).saturating_sub(1))));
    }
    for cell in cells {
        let finite = |key: &CellKey| key.position.iter().chain(&key.angles_deg).chain(&key.speed).chain(&key.spin_deg).all(|v| v.is_finite());
        let rising = cell.keys.windows(2).all(|pair| pair[0].seconds < pair[1].seconds);
        let timed = cell.keys.len() >= 2 && cell.keys[0].seconds == 0.0 && cell.keys.iter().all(|key| key.seconds.is_finite());
        if !timed || !rising || !cell.keys.iter().all(finite) || !cell.pivot.iter().all(|v| v.is_finite()) {
            return Err(Error::Coli(format!("moving part {:?} needs two keys or more, finite and rising from 0", cell.model)));
        }
        if cell.model.is_empty() || cell.model.contains('\0') || !cell.model.is_ascii() || cell.polygons.is_empty() {
            return Err(Error::Coli(format!("moving part {:?} needs ground and an ASCII model name", cell.model)));
        }
    }
    // The three arrays that grow: count, pointer, bytes of an entry.
    let grown = [(0x18usize, 0x1cusize, STATIC_CELL), (0x64, 0x68, 16), (0x6c, 0x70, 4)];
    let mut out = bytes.to_vec();
    let mut moves = Vec::new();
    let mut at_end = [(0usize, 0usize); 3];
    for (slot, (count_at, pointer_at, size)) in at_end.iter_mut().zip(grown) {
        let (count, start) = (word(bytes, count_at)? as usize, word(bytes, pointer_at)? as usize);
        let range = in_file(bytes, start, count.checked_mul(size).ok_or_else(|| Error::Coli("array size overflows".into()))?, "array of the course")?;
        out.resize(out.len().next_multiple_of(32), 0);
        let new = out.len();
        out.extend_from_slice(&bytes[range.clone()]);
        out.resize(new + (count + cells.len()) * size, 0);
        *slot = (new, count);
        moves.push((range, new));
    }
    let moved = |at: usize| moves.iter().find(|(range, _)| range.contains(&at)).map_or(at, |(range, new)| new + (at - range.start));
    let offset = |v: usize| u32::try_from(v).map_err(|_| Error::Coli("COLI grows past 4 GiB".into()));
    let put = |out: &mut Vec<u8>, at: usize, value: u32| out[at..at + 4].copy_from_slice(&value.to_be_bytes());
    for site in relocation_sites(bytes)? {
        let (at, target) = (moved(site.offset), moved(site.target as usize));
        put(&mut out, at, offset(target)?);
    }
    for ((new, count), (count_at, pointer_at, _)) in at_end.into_iter().zip(grown) {
        put(&mut out, count_at, offset(count + cells.len())?);
        put(&mut out, pointer_at, offset(new)?);
    }
    let [(records, _), (models, model_count), (drawn, drawn_count)] = at_end;
    for (i, cell) in cells.iter().enumerate() {
        // Its model: name, level of detail, model record, the list's entry.
        let name = out.len();
        out.extend_from_slice(cell.model.as_bytes());
        out.push(0);
        out.resize(out.len().next_multiple_of(16), 0);
        let level = out.len();
        out.resize(level + 16, 0);
        put(&mut out, level + 4, offset(name)?);
        let model = models + 16 * (model_count + i);
        put(&mut out, model + 4, 1);
        put(&mut out, model + 8, offset(level)?);
        put(&mut out, drawn + 4 * (drawn_count + i), offset(model)?);
        // Its curves: turns, then positions, as Hermite keys.
        let mut curves = Vec::new();
        for channel in 0..6 {
            curves.push(out.len());
            for key in &cell.keys {
                let k = channel % 3;
                let (value, slope) = if channel < 3 { (key.angles_deg[k], key.spin_deg[k]) } else { (key.position[k], key.speed[k]) };
                out.extend_from_slice(&2u32.to_be_bytes());
                for v in [key.seconds, value, slope, slope] {
                    out.extend_from_slice(&v.to_bits().to_be_bytes());
                }
            }
        }
        let anim = out.len();
        out.resize(anim + 0x30, 0);
        for (channel, keys) in curves.into_iter().enumerate() {
            put(&mut out, anim + 8 * channel, offset(cell.keys.len())?);
            put(&mut out, anim + 8 * channel + 4, offset(keys)?);
        }
        let record = records + STATIC_CELL * (old + i);
        for (k, v) in cell.pivot.iter().enumerate() {
            put(&mut out, record + 4 * k, v.to_bits());
        }
        out[record + 0x12..record + 0x14].copy_from_slice(&u16::from(cell.once).to_be_bytes());
        put(&mut out, record + 0x14, offset(anim)?);
        put(&mut out, record + 0xdc, 1);
        put(&mut out, record + 0xe0, offset(drawn + 4 * (drawn_count + i))?);
        // (Both 0 would stand for the course's own length.)
        put(&mut out, record + 0x10c, (cell.keys[cell.keys.len() - 1].seconds * 60.0).to_bits());
    }
    for (i, cell) in cells.iter().enumerate() {
        out = replace_cell_surfaces(&out, old + i, &cell.polygons)?;
    }
    ColiFile::parse(&out)?;
    Ok(out)
}

/// A retail static-collision polygon: its record (triangle `0x58` or quad
/// `0x70` bytes at `offset`), vertices, and the surface layers whose grid
/// tables list it (with the cells, `z * width + x`, that list it per layer).
#[derive(Debug, Clone, PartialEq)]
pub struct StaticPolygon {
    pub quad: bool,
    pub index: usize,
    pub offset: usize,
    pub vertices: Vec<[f32; 3]>,
    pub layers: Vec<(usize, Vec<usize>)>,
}

/// The static-collision grid of the course's own record: origin (x, z),
/// cell step (x, z) and width by height cells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaticGrid {
    pub origin: [f32; 2],
    pub step: [f32; 2],
    pub cells: [usize; 2],
}

impl StaticGrid {
    /// Cells (`z * width + x`) an x/z footprint touches, clamped to the grid
    /// as the collision lookup clamps a position.
    pub fn cells_touched(&self, vertices: &[[f32; 3]]) -> Vec<usize> {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in vertices {
            lo = [lo[0].min(v[0]), lo[1].min(v[2])];
            hi = [hi[0].max(v[0]), hi[1].max(v[2])];
        }
        let index = |value: f32, axis: usize| {
            let cell = ((value - self.origin[axis]) / self.step[axis]).floor();
            if cell.is_nan() { 0 } else { cell.clamp(0.0, (self.cells[axis] - 1) as f32) as usize }
        };
        let mut out = Vec::new();
        for z in index(lo[1], 1)..=index(hi[1], 1) {
            for x in index(lo[0], 0)..=index(hi[0], 0) {
                out.push(z * self.cells[0] + x);
            }
        }
        out
    }
}

fn static_record(bytes: &[u8]) -> Result<(usize, StaticGrid)> {
    if !(1..=MAX_STATIC_CELLS as u32).contains(&word(bytes, 0x18)?) {
        return Err(Error::Coli("expected a static collision record".into()));
    }
    let record = word(bytes, 0x1c)? as usize;
    in_file(bytes, record, 0x4b0, "static collision record")?;
    let float = |at: usize| word(bytes, record + at).map(f32::from_bits);
    let cells = [word(bytes, record + 0x70)? as usize, word(bytes, record + 0x74)? as usize];
    if cells[0].saturating_mul(cells[1]) > 0x10000 {
        return Err(Error::Coli("static collision grid size is out of range".into()));
    }
    let grid = StaticGrid { origin: [float(0x60)?, float(0x64)?], step: [float(0x68)?, float(0x6c)?], cells };
    let empty = cells[0] == 0 || cells[1] == 0;
    if !empty && (grid.origin.iter().chain(&grid.step).any(|v| !v.is_finite()) || grid.step.iter().any(|&s| s <= 0.0)) {
        return Err(Error::Coli("static collision grid bounds are not finite and positive".into()));
    }
    Ok((record, grid))
}

/// Largest polygon index a static grid list may name.
const MAX_STATIC_POLYGONS: usize = 0x8000;

/// Every static-collision polygon any surface layer lists, with its layers
/// and the grid the lists belong to.
pub fn static_polygons(bytes: &[u8]) -> Result<(StaticGrid, Vec<StaticPolygon>)> {
    let (record, grid) = static_record(bytes)?;
    let cells = grid.cells[0] * grid.cells[1];
    let mut found: Vec<StaticPolygon> = Vec::new();
    if cells == 0 {
        return Ok((grid, found));
    }
    for (quad, array_at, tables_at, size) in [(false, 0x24, 0x28, 0x58usize), (true, 0x78, 0x7c, 0x70)] {
        let base = word(bytes, record + array_at)? as usize;
        let mut polygons: std::collections::BTreeMap<usize, Vec<(usize, Vec<usize>)>> = Default::default();
        for layer in 0..SURFACE_LAYERS {
            let table = word(bytes, record + tables_at + 4 * layer)?;
            if table == 0 {
                continue;
            }
            array(bytes, table, cells as u32, 4, "static collision grid table")?;
            for cell in 0..cells {
                let list = word(bytes, table as usize + 4 * cell)? as usize;
                if list == 0 {
                    continue;
                }
                for entry in 0..=MAX_STATIC_POLYGONS {
                    let at = list + 2 * entry;
                    let value = bytes
                        .get(at..at + 2)
                        .map(|b| u16::from_be_bytes([b[0], b[1]]))
                        .ok_or_else(|| Error::Coli(format!("static grid list at {list:#x} runs past the file")))?;
                    if value == 0xffff {
                        break;
                    }
                    if entry == MAX_STATIC_POLYGONS || usize::from(value) >= MAX_STATIC_POLYGONS {
                        return Err(Error::Coli(format!("static grid list at {list:#x} is unterminated")));
                    }
                    let layers = polygons.entry(usize::from(value)).or_default();
                    match layers.iter_mut().find(|(l, _)| *l == layer) {
                        Some((_, listed)) => listed.push(cell),
                        None => layers.push((layer, vec![cell])),
                    }
                }
            }
        }
        for (index, layers) in polygons {
            let offset = base
                .checked_add(index * size)
                .ok_or_else(|| Error::Coli("static polygon offset overflows".into()))?;
            in_file(bytes, offset, size, "static collision polygon")?;
            let vertices = (0..if quad { 4 } else { 3 })
                .map(|k| -> Result<[f32; 3]> {
                    let at = offset + 0x10 + 12 * k;
                    Ok([word(bytes, at)?, word(bytes, at + 4)?, word(bytes, at + 8)?].map(f32::from_bits))
                })
                .collect::<Result<Vec<_>>>()?;
            found.push(StaticPolygon { quad, index, offset, vertices, layers });
        }
    }
    Ok((grid, found))
}

/// Why [`move_static_polygons`] could not move polygons in place.
#[derive(Debug, Clone, PartialEq)]
pub enum StaticMoveError {
    /// A moved polygon would reach grid cells that do not list it.
    LeavesItsCells { index: usize, quad: bool },
    Coli(String),
}

/// Rewrite the vertices (and the derived plane and edge vectors) of static
/// polygons in place: `moves` pairs a polygon from [`static_polygons`] with
/// its new vertices. Every grid table stays as it is, so each moved polygon
/// must still fall inside the cells that already list it; otherwise nothing
/// is written and [`StaticMoveError::LeavesItsCells`] names it. The record
/// bounding sphere (`+0xf4`) grows when a moved vertex leaves it. Same
/// length; relocation walk and parse checked.
pub fn move_static_polygons(bytes: &[u8], moves: &[(&StaticPolygon, Vec<[f32; 3]>)]) -> std::result::Result<Vec<u8>, StaticMoveError> {
    use crate::collision::{QuadPolygonRecord, TrianglePolygonRecord};
    let coli = |error: Error| StaticMoveError::Coli(error.to_string());
    let (_, grid) = static_record(bytes).map_err(coli)?;
    if grid.cells[0] == 0 || grid.cells[1] == 0 {
        return match moves {
            [] => Ok(bytes.to_vec()),
            _ => Err(StaticMoveError::Coli("the course has no static collision grid".into())),
        };
    }
    let mut out = bytes.to_vec();
    for (polygon, vertices) in moves {
        let touched = grid.cells_touched(vertices);
        if polygon.layers.iter().any(|(_, listed)| touched.iter().any(|cell| !listed.contains(cell))) {
            return Err(StaticMoveError::LeavesItsCells { index: polygon.index, quad: polygon.quad });
        }
        let record: Vec<u8> = match (polygon.quad, vertices.as_slice()) {
            (false, [a, b, c]) => TrianglePolygonRecord::from_vertices(*a, *b, *c).map_err(coli)?.to_bytes().to_vec(),
            (true, [a, b, c, d]) => QuadPolygonRecord::from_vertices(*a, *b, *c, *d).map_err(coli)?.to_bytes().to_vec(),
            _ => return Err(StaticMoveError::Coli(format!("polygon {} needs {} vertices", polygon.index, if polygon.quad { 4 } else { 3 }))),
        };
        let slot = out
            .get_mut(polygon.offset..polygon.offset + record.len())
            .ok_or_else(|| StaticMoveError::Coli("static polygon is outside the file".into()))?;
        slot.copy_from_slice(&record);
    }
    // The record's bounding sphere grows to hold every moved vertex (and is
    // left exactly as it was when they stay inside).
    let (record, _) = static_record(bytes).map_err(coli)?;
    let sphere_at = word(bytes, record + 0xf4).map_err(coli)? as usize;
    if sphere_at != 0 {
        in_file(bytes, sphere_at, 16, "static collision sphere").map_err(coli)?;
        let float = |k: usize| f32::from_bits(u32::from_be_bytes(out[sphere_at + 4 * k..sphere_at + 4 * k + 4].try_into().unwrap()));
        let (centre, radius) = ([float(0), float(1), float(2)], float(3));
        let reach = moves
            .iter()
            .flat_map(|(_, vertices)| vertices.iter())
            .map(|v| (0..3).map(|k| (v[k] - centre[k]).powi(2)).sum::<f32>().sqrt())
            .fold(radius, f32::max);
        if reach > radius {
            out[sphere_at + 12..sphere_at + 16].copy_from_slice(&(reach * 1.0001).to_be_bytes());
        }
    }
    verify(&out, &relocation_sites(bytes).map_err(coli)?).map_err(coli)?;
    Ok(out)
}

/// Read the course fall-off floor (`CourseFile.min_y`, pointed to by header `+0x24`).
/// Machines are counted as fallen off when `y < *min_y - 900.0`.
pub fn read_min_y(bytes: &[u8]) -> Result<Option<f32>> {
    let ptr = word(bytes, 0x24)? as usize;
    if ptr == 0 {
        return Ok(None);
    }
    in_file(bytes, ptr, 4, "min_y")?;
    Ok(Some(f32::from_bits(word(bytes, ptr)?)))
}

/// Which scenery is drawn from which road (a root segment's `+0x38`, matched
/// with an object's mask at `+0x04`): `areas` for each track node. Nodes that
/// share a segment tree see all that any of them does.
pub fn set_draw_areas(bytes: &[u8], areas: &[u32]) -> Result<Vec<u8>> {
    let nodes = array(bytes, word(bytes, 0x0c)?, word(bytes, 0x08)?, 12, "track node array")?;
    if nodes.len() != areas.len() * 12 {
        return Err(Error::Coli(format!("{} draw areas for {} track nodes", areas.len(), nodes.len() / 12)));
    }
    let mut seen = std::collections::BTreeMap::new();
    for (node, area) in nodes.step_by(12).zip(areas) {
        *seen.entry(word(bytes, node + 8)? as usize).or_insert(0) |= area;
    }
    let mut out = bytes.to_vec();
    for (root, area) in seen {
        let at = in_file(bytes, root, 0x50, "track segment")?.start + 0x38;
        out[at..at + 4].copy_from_slice(&u32::to_be_bytes(area));
    }
    Ok(out)
}

/// The course's zones for the computer's racers, without the record that ends
/// the list.
pub fn cpu_zones(bytes: &[u8]) -> Result<Vec<[u8; 20]>> {
    let (count, at) = (word(bytes, 0x10)?, word(bytes, 0x14)?);
    if at == 0 || count == 0 {
        return Ok(Vec::new());
    }
    let block = array(bytes, at, count, 20, "zones of the computer's racers")?;
    let zones = block.step_by(20).map(|at| <[u8; 20]>::try_from(&bytes[at..at + 20]).expect("in the checked array"));
    Ok(zones.take_while(|z| f32::from_be_bytes([z[4], z[5], z[6], z[7]]) > -1.0).collect())
}

/// Give the course other zones for the computer's racers (header `+0x10`):
/// 20-byte records, of which the last ends the list (its end is -1).
pub fn set_cpu_zones(bytes: &[u8], zones: &[[u8; 20]]) -> Result<Vec<u8>> {
    let end = |zone: &[u8; 20]| f32::from_be_bytes([zone[4], zone[5], zone[6], zone[7]]);
    if zones.last().is_none_or(|zone| end(zone) > -1.0) {
        return Err(Error::Coli("the list of zones for the computer's racers has no end".into()));
    }
    if bytes.len() < HEADER_SIZE {
        return Err(Error::Coli("the file ends inside its header".into()));
    }
    let mut out = bytes.to_vec();
    out.resize(out.len().next_multiple_of(4), 0);
    let at = u32::try_from(out.len()).map_err(|_| Error::Coli("COLI grows past 4 GiB".into()))?;
    out.extend(zones.iter().flatten());
    out.resize(out.len().next_multiple_of(32), 0);
    out[0x10..0x14].copy_from_slice(&(zones.len() as u32).to_be_bytes());
    out[0x14..0x18].copy_from_slice(&at.to_be_bytes());
    relocation_sites(&out)?;
    ColiFile::parse(&out)?;
    Ok(out)
}

/// Update the course fall-off floor (`*min_y` at header `+0x24`).
pub fn set_min_y(bytes: &[u8], min_y: f32) -> Result<Vec<u8>> {
    if !min_y.is_finite() {
        return Err(Error::Coli("min_y must be finite".into()));
    }
    let ptr = word(bytes, 0x24)? as usize;
    let mut out = bytes.to_vec();
    if ptr != 0 {
        in_file(bytes, ptr, 4, "min_y")?;
        out[ptr..ptr + 4].copy_from_slice(&min_y.to_bits().to_be_bytes());
    } else {
        out.resize(out.len().next_multiple_of(4), 0);
        let at = out.len();
        out.extend_from_slice(&min_y.to_bits().to_be_bytes());
        out.resize(out.len().next_multiple_of(32), 0);
        let off = u32::try_from(at).map_err(|_| Error::Coli("COLI grows past 4 GiB".into()))?;
        out[0x24..0x28].copy_from_slice(&off.to_be_bytes());
    }
    relocation_sites(&out)?;
    ColiFile::parse(&out)?;
    Ok(out)
}

/// Set `CourseFile.is_open` (byte `0x7D`, `1` = open point-to-point stretch, `0` = closed circuit).
pub fn set_is_open(bytes: &[u8], open: bool) -> Result<Vec<u8>> {
    if bytes.len() < HEADER_SIZE {
        return Err(Error::Coli("the file ends inside its header".into()));
    }
    let mut out = bytes.to_vec();
    out[0x7d] = u8::from(open);
    ColiFile::parse(&out)?;
    Ok(out)
}

/// Set `CourseFile.start` / `CourseFile.end` (`0x00..0x08`) default course animation range.
pub fn set_course_anim_range(bytes: &[u8], start: f32, end: f32) -> Result<Vec<u8>> {
    if !start.is_finite() || !end.is_finite() {
        return Err(Error::Coli("course animation range must be finite".into()));
    }
    if bytes.len() < HEADER_SIZE {
        return Err(Error::Coli("the file ends inside its header".into()));
    }
    let mut out = bytes.to_vec();
    out[0x00..0x04].copy_from_slice(&start.to_bits().to_be_bytes());
    out[0x04..0x08].copy_from_slice(&end.to_bits().to_be_bytes());
    ColiFile::parse(&out)?;
    Ok(out)
}

/// Build a `+0x34` UV scroll block (`CourseObjectMotion.uv_scroll[0]`) for an object with `OBJECT_UV_SCROLL`.
pub fn uv_scroll_block_34(u_speed: f32, v_speed: f32) -> Block34 {
    let mut rec = [0u8; 8];
    rec[0..4].copy_from_slice(&u_speed.to_bits().to_be_bytes());
    rec[4..8].copy_from_slice(&v_speed.to_bits().to_be_bytes());
    [Some(rec), None, None, None]
}

/// One `CourseVolume` (`0x24` bytes): effect volume (`0x94/0x98`) or trigger volume (`0x9C/0xA0`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeRecord {
    pub pos: [f32; 3],
    pub angles: [i16; 3],
    pub size: [f32; 3],
    pub flags: u32,
}

impl VolumeRecord {
    pub fn to_bytes(&self) -> [u8; 0x24] {
        let mut out = [0u8; 0x24];
        for (i, v) in self.pos.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&v.to_bits().to_be_bytes());
        }
        for (i, a) in self.angles.iter().enumerate() {
            out[0x0c + 2 * i..0x0e + 2 * i].copy_from_slice(&a.to_be_bytes());
        }
        for (i, s) in self.size.iter().enumerate() {
            out[0x14 + 4 * i..0x18 + 4 * i].copy_from_slice(&s.to_bits().to_be_bytes());
        }
        out[0x20..0x24].copy_from_slice(&self.flags.to_be_bytes());
        out
    }
}

/// One `CourseSpawn` (`0x24` bytes, `0xA4/0xA8`): smoke emitter, E-tank, or physics flag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnRecord {
    pub pos: [f32; 3],
    pub angles: [i16; 3],
    pub scale: [f32; 3],
    pub flags: u32,
}

impl SpawnRecord {
    pub fn to_bytes(&self) -> [u8; 0x24] {
        VolumeRecord { pos: self.pos, angles: self.angles, size: self.scale, flags: self.flags }.to_bytes()
    }
}

/// One `CourseGate` (`0x24` bytes, `0xAC/0xB0`): Story / sprint checkpoint gate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateRecord {
    pub pos: [f32; 3],
    pub angles: [i16; 3],
    pub width: f32,
    pub height: f32,
    pub round: u32,
}

impl GateRecord {
    pub fn to_bytes(&self) -> [u8; 0x24] {
        let mut out = [0u8; 0x24];
        for (i, v) in self.pos.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&v.to_bits().to_be_bytes());
        }
        for (i, a) in self.angles.iter().enumerate() {
            out[0x0c + 2 * i..0x0e + 2 * i].copy_from_slice(&a.to_be_bytes());
        }
        out[0x14..0x18].copy_from_slice(&self.width.to_bits().to_be_bytes());
        out[0x18..0x1c].copy_from_slice(&self.height.to_bits().to_be_bytes());
        out[0x20..0x24].copy_from_slice(&self.round.to_be_bytes());
        out
    }
}

/// Append fixed `0x24`-byte records to a flat header array (`count_at`, `ptr_at`).
fn append_flat_0x24_array(bytes: &[u8], count_at: usize, ptr_at: usize, label: &'static str, new_records: &[[u8; 0x24]]) -> Result<Vec<u8>> {
    if new_records.is_empty() {
        return Ok(bytes.to_vec());
    }
    let old_count = word(bytes, count_at)? as usize;
    let old_ptr = word(bytes, ptr_at)? as usize;
    let mut out = bytes.to_vec();
    out.resize(out.len().next_multiple_of(32), 0);
    let new_ptr = out.len();
    if old_count > 0 && old_ptr != 0 {
        let existing = in_file(bytes, old_ptr, old_count * 0x24, label)?;
        out.extend_from_slice(&bytes[existing]);
    }
    for rec in new_records {
        out.extend_from_slice(rec);
    }
    out.resize(out.len().next_multiple_of(32), 0);
    let total = u32::try_from(old_count + new_records.len()).map_err(|_| Error::Coli("record count overflow".into()))?;
    let ptr_u32 = u32::try_from(new_ptr).map_err(|_| Error::Coli("COLI grows past 4 GiB".into()))?;
    out[count_at..count_at + 4].copy_from_slice(&total.to_be_bytes());
    out[ptr_at..ptr_at + 4].copy_from_slice(&ptr_u32.to_be_bytes());
    relocation_sites(&out)?;
    ColiFile::parse(&out)?;
    Ok(out)
}

/// Append effect volumes (`0x94/0x98`) and trigger volumes (`0x9C/0xA0`) to a COLI file.
pub fn append_volumes(bytes: &[u8], effect_volumes: &[VolumeRecord], trigger_volumes: &[VolumeRecord]) -> Result<Vec<u8>> {
    let eff: Vec<[u8; 0x24]> = effect_volumes.iter().map(VolumeRecord::to_bytes).collect();
    let trg: Vec<[u8; 0x24]> = trigger_volumes.iter().map(VolumeRecord::to_bytes).collect();
    let mid = append_flat_0x24_array(bytes, 0x94, 0x98, "effect_volumes", &eff)?;
    append_flat_0x24_array(&mid, 0x9c, 0xa0, "trigger_volumes", &trg)
}

/// Append `CourseSpawn` records (`0xA4/0xA8`) to a COLI file.
pub fn append_spawns(bytes: &[u8], spawns: &[SpawnRecord]) -> Result<Vec<u8>> {
    let recs: Vec<[u8; 0x24]> = spawns.iter().map(SpawnRecord::to_bytes).collect();
    append_flat_0x24_array(bytes, 0xa4, 0xa8, "spawns", &recs)
}

/// Append `CourseGate` records (`0xAC/0xB0`) to a COLI file.
pub fn append_gates(bytes: &[u8], gates: &[GateRecord]) -> Result<Vec<u8>> {
    let recs: Vec<[u8; 0x24]> = gates.iter().map(GateRecord::to_bytes).collect();
    append_flat_0x24_array(bytes, 0xac, 0xb0, "gates", &recs)
}

/// Update `CourseFile.first_solid_object` (`0x4C`) and `CourseFile.first_trigger_object` (`0x50`).
pub fn set_object_partitions(bytes: &[u8], first_solid: u32, first_trigger: u32) -> Result<Vec<u8>> {
    let total = word(bytes, 0x48)?;
    if first_solid > first_trigger || first_trigger > total {
        return Err(Error::Coli(format!(
            "invalid object partition ({first_solid}..{first_trigger}..{total})"
        )));
    }
    let mut out = bytes.to_vec();
    out[0x4c..0x50].copy_from_slice(&first_solid.to_be_bytes());
    out[0x50..0x54].copy_from_slice(&first_trigger.to_be_bytes());
    ColiFile::parse(&out)?;
    Ok(out)
}

/// One keyframe for [`set_fog_curves`] (`CourseFile.fog_curves` at header `+0x80`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FogCurveKey {
    pub frame: f32,
    pub start: f32,
    pub end: f32,
    pub color: [u8; 3],
}

/// Write a 6-channel animated fog curve (`CourseFile.fog_curves` at `+0x80`,
/// `fog_type` at `+0x84`) into a COLI file. Each channel is an 8-byte
/// `BackgroundCurve { count, keys* }` pointing to 20-byte linear keys, their
/// times in seconds (`frame` is at 60 Hz) and colours from 0 to 1, as in the
/// retail courses; the sixth is 0 in all of them.
pub fn set_fog_curves(bytes: &[u8], fog_type: u8, keys: &[FogCurveKey]) -> Result<Vec<u8>> {
    if keys.is_empty() {
        return Ok(bytes.to_vec());
    }
    let mut sorted = keys.to_vec();
    sorted.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    // Two keys at one time would leave the game a stretch of no length to divide by.
    sorted.dedup_by_key(|k| k.frame);
    let mut out = bytes.to_vec();
    let offset = |v: usize| u32::try_from(v).map_err(|_| Error::Coli("COLI grows past 4 GiB".into()));
    let emit_ch = |out: &mut Vec<u8>, vals: Vec<(f32, f32)>| -> Result<u32> {
        out.resize(out.len().next_multiple_of(4), 0);
        let at = out.len();
        for (t, v) in vals {
            out.extend_from_slice(&1u32.to_be_bytes());
            out.extend_from_slice(&(t / 60.0).to_bits().to_be_bytes());
            out.extend_from_slice(&v.to_bits().to_be_bytes());
            out.extend_from_slice(&0f32.to_bits().to_be_bytes());
            out.extend_from_slice(&0f32.to_bits().to_be_bytes());
        }
        offset(at)
    };
    let count = sorted.len() as u32;
    let ch_ptrs = [
        emit_ch(&mut out, sorted.iter().map(|k| (k.frame, k.start)).collect())?,
        emit_ch(&mut out, sorted.iter().map(|k| (k.frame, k.end)).collect())?,
        emit_ch(&mut out, sorted.iter().map(|k| (k.frame, f32::from(k.color[0]) / 255.0)).collect())?,
        emit_ch(&mut out, sorted.iter().map(|k| (k.frame, f32::from(k.color[1]) / 255.0)).collect())?,
        emit_ch(&mut out, sorted.iter().map(|k| (k.frame, f32::from(k.color[2]) / 255.0)).collect())?,
        emit_ch(&mut out, sorted.iter().map(|k| (k.frame, 0.0)).collect())?,
    ];
    out.resize(out.len().next_multiple_of(4), 0);
    let block_at = out.len();
    for ptr in ch_ptrs {
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(&ptr.to_be_bytes());
    }
    let fog_type_at = out.len();
    out.push(fog_type);
    out.resize(out.len().next_multiple_of(32), 0);
    out[0x80..0x84].copy_from_slice(&offset(block_at)?.to_be_bytes());
    out[0x84..0x88].copy_from_slice(&offset(fog_type_at)?.to_be_bytes());
    relocation_sites(&out)?;
    ColiFile::parse(&out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_the_animation_range_go_into_the_header() {
        let Some(files) = std::env::var_os("GX_RETAIL_FILES").map(std::path::PathBuf::from) else { return };
        let bytes = crate::lz::decompress(&std::fs::read(files.join("stage/COLI_COURSE01.lz")).unwrap()).unwrap();
        assert!(set_is_open(&bytes[..0x40], true).is_err());
        let open = set_is_open(&bytes, true).unwrap();
        assert_eq!((bytes[0x7d], open[0x7d], open.len()), (0, 1, bytes.len()));
        assert_eq!(set_is_open(&open, false).unwrap(), bytes);
        let ranged = set_course_anim_range(&bytes, 1.0, 2.5).unwrap();
        assert_eq!((&ranged[..4], &ranged[4..8], &ranged[8..]), (&1.0f32.to_be_bytes()[..], &2.5f32.to_be_bytes()[..], &bytes[8..]));
        assert!(set_course_anim_range(&bytes, f32::NAN, 1.0).is_err());
    }

    #[test]
    fn draw_areas_and_cpu_zones_refuse_what_is_no_course() {
        let mut end = [0u8; 20];
        end[4..8].copy_from_slice(&(-1.0f32).to_be_bytes());
        for len in [0, 4, HEADER_SIZE, 0x200] {
            for fill in [0u8, 0xff] {
                let bytes = vec![fill; len];
                assert!(set_draw_areas(&bytes, &[1]).is_err());
                let _ = set_cpu_zones(&bytes, &[end]);
            }
        }
        assert!(set_cpu_zones(&[0; 0x200], &[]).is_err());
        assert!(set_cpu_zones(&[0; 0x200], &[[0; 20]]).unwrap_err().to_string().contains("no end"));
    }

    #[test]
    fn rejects_bad_gap_sizes_and_offsets_before_parsing() {
        let bytes = vec![0u8; 0x200];
        for (at, gap) in [(HEADER_SIZE, 0), (HEADER_SIZE, 16), (HEADER_SIZE, 33), (0, 32), (0x201, 32)] {
            let error = insert_gap(&bytes, at, gap).unwrap_err().to_string();
            assert!(error.contains("gap"), "{at:#x}/{gap}: {error}");
        }
    }

    #[test]
    fn remove_gap_rejects_nonzero_or_out_of_range_gaps() {
        let mut bytes = vec![0u8; 0x200];
        assert!(remove_gap(&bytes, 0x1f0, 32).unwrap_err().to_string().contains("past the end"));
        bytes[0x100] = 1;
        assert!(remove_gap(&bytes, 0x100, 32).unwrap_err().to_string().contains("not zero"));
    }

    #[test]
    fn generated_track_rejects_bad_graphs_before_touching_the_file() {
        let graph = GeneratedGraph {
            segments: vec![GeneratedSegment { fields: [0; 0x50], channels: Default::default() }],
            grid: Vec::new(),
            checkpoints: vec![[0; 0x50]],
            track_length: 100.0,
            extra_chains: Vec::new(),
            node_chains: Vec::new(),
            routes: Vec::new(),
            extra_checkpoints: Vec::new(),
        };
        let bytes = vec![0u8; 0x200];
        let error = |graph: &GeneratedGraph| append_generated_track(&bytes, graph).unwrap_err().to_string();
        assert!(error(&GeneratedGraph { checkpoints: vec![], ..graph.clone() }).contains("node count"));
        let mut pointer = graph.clone();
        pointer.segments[0].fields[4] = 1;
        assert!(error(&pointer).contains("+0x04..+0x14"));
        assert!(error(&GeneratedGraph { segments: vec![], ..graph.clone() }).contains("1..=16"));
        assert!(error(&GeneratedGraph { track_length: f32::NAN, ..graph.clone() }).contains("track length"));
        let two = GeneratedGraph { checkpoints: vec![[0; 0x50]; 2], extra_chains: vec![graph.segments.clone()], ..graph.clone() };
        assert!(error(&GeneratedGraph { node_chains: vec![0, 2], ..two.clone() }).contains("chain"));
        assert!(error(&GeneratedGraph { node_chains: vec![0], ..two.clone() }).contains("chain"));
        let three = GeneratedGraph { checkpoints: vec![[0; 0x50]; 3], ..two.clone() };
        assert!(error(&GeneratedGraph { node_chains: vec![0, 1, 0], ..three }).contains("contiguous"));
        assert!(error(&GeneratedGraph { extra_chains: vec![vec![]], node_chains: vec![0, 1], ..two.clone() }).contains("1..=16"));
        assert!(error(&GeneratedGraph { node_chains: vec![0, 0], ..two.clone() }).contains("used"));
        assert!(error(&GeneratedGraph { node_chains: vec![], ..two.clone() }).contains("used"));
        for len in [0, 4, HEADER_SIZE, 0x200] {
            let _ = append_generated_track(&vec![0xffu8; len], &graph);
        }
    }

    #[test]
    fn object_listing_and_moves_reject_malformed_input() {
        for len in [0, 4, HEADER_SIZE, 0x200] {
            let bytes = vec![0xffu8; len];
            assert!(dynamic_objects(&bytes).is_err());
            assert!(set_dynamic_object_translation(&bytes, 0, [0.0; 3]).is_err());
        }
        assert!(set_dynamic_object_translation(&[0u8; 0x200], 0, [f32::NAN, 0.0, 0.0]).is_err());
    }

    #[test]
    fn invalid_input_is_an_error_not_a_panic() {
        for len in [0, 4, HEADER_SIZE, 0x200] {
            let bytes = vec![0xffu8; len];
            let _ = insert_gap(&bytes, HEADER_SIZE.min(len), 32);
            let _ = remove_gap(&bytes, HEADER_SIZE.min(len), 32);
        }
    }
}
