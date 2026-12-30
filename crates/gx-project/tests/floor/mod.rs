//! The piece that machines hover over, in tests of more than one kind.

use gx_formats::coli_layout::TrackSegment;

/// Take the piece that machines hover over (its heights are −1) out of a
/// node's tree; whether there was one.
pub fn take_floor(segment: &mut TrackSegment) -> bool {
    let before = segment.children.len();
    segment.children.retain(|child| child.fields[0x3c..0x40] != (-1.0f32).to_be_bytes());
    let here = segment.children.len() < before;
    segment.children.iter_mut().fold(here, |found, child| take_floor(child) | found)
}
