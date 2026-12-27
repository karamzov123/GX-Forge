//! Pure runtime checks over bytes read from guest memory.

use serde::Serialize;

/// COLI header size; always compared, since the header is not mutated by a race.
pub const COLI_HEADER_SIZE: usize = 0xE8;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ColiComparison {
    pub bytes: usize,
    /// Words equal to the file word plus the buffer base (loader relocation).
    pub relocated_words: usize,
    /// Other differing words; object/trigger regions mutate during a race.
    pub mismatched_words: usize,
    pub header_mismatched_words: usize,
    pub edited_bytes: usize,
    pub edited_bytes_loaded: usize,
}

impl ColiComparison {
    pub fn header_matches(&self) -> bool {
        self.bytes >= COLI_HEADER_SIZE && self.header_mismatched_words == 0
    }

    pub fn edits_loaded(&self) -> bool {
        self.edited_bytes > 0 && self.edited_bytes_loaded == self.edited_bytes
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckpointActiveStateSample {
    pub record_offset: usize,
    pub address: u32,
    pub expected: u8,
    pub actual: u8,
}

pub fn checkpoint_active_state_samples(
    actual: &[u8],
    expected: &[u8],
    base: u32,
) -> Vec<CheckpointActiveStateSample> {
    let word = |bytes: &[u8], offset: usize| -> Option<u32> {
        Some(u32::from_be_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?))
    };
    let track_count = usize::try_from(word(expected, 0x08).unwrap_or(0)).unwrap_or(0);
    let track_ptr = usize::try_from(word(expected, 0x0c).unwrap_or(0)).unwrap_or(0);
    let max_nodes = expected.len().saturating_sub(track_ptr) / 12;
    let mut samples = Vec::new();
    for node_index in 0..track_count.min(max_nodes) {
        let Some(node) = track_ptr.checked_add(node_index.saturating_mul(12)) else { break };
        let count = usize::try_from(word(expected, node).unwrap_or(0)).unwrap_or(0);
        let record_ptr = usize::try_from(word(expected, node + 4).unwrap_or(0)).unwrap_or(0);
        let max_records = expected.len().saturating_sub(record_ptr) / 0x50;
        for checkpoint_index in 0..count.min(max_records) {
            let Some(record) = record_ptr.checked_add(checkpoint_index.saturating_mul(0x50)) else { break };
            let Some(offset) = record.checked_add(0x4d) else { break };
            let (Some(&expected_value), Some(&actual_value)) = (expected.get(offset), actual.get(offset)) else { continue };
            let Some(address) = base.checked_add(u32::try_from(offset).unwrap_or(u32::MAX)) else { continue };
            samples.push(CheckpointActiveStateSample { record_offset: offset, address, expected: expected_value, actual: actual_value });
        }
    }
    samples
}

/// Compare an in-memory COLI buffer loaded at `base` with the expected file.
/// With `baseline`, also count bytes that differ between baseline and expected
/// and whether each is present as expected in memory. An edited byte inside a
/// loader-relocated word (live word = file word + `base`) counts as loaded.
pub fn compare_coli(
    actual: &[u8],
    expected: &[u8],
    base: u32,
    baseline: Option<&[u8]>,
) -> ColiComparison {
    let mut result = ColiComparison {
        bytes: actual.len().min(expected.len()),
        ..ColiComparison::default()
    };
    if actual.len() < expected.len().min(COLI_HEADER_SIZE) {
        result.header_mismatched_words = 1;
    }
    for (offset, (a, e)) in actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .enumerate()
    {
        if a == e {
            continue;
        }
        let (a, e) = (u32::from_be_bytes(*a), u32::from_be_bytes(*e));
        if e != 0 && a == e.wrapping_add(base) {
            result.relocated_words += 1;
        } else {
            result.mismatched_words += 1;
            if offset * 4 < COLI_HEADER_SIZE {
                result.header_mismatched_words += 1;
            }
        }
    }
    if let Some(baseline) = baseline {
        for (index, (e, b)) in expected.iter().zip(baseline).enumerate() {
            if e != b {
                result.edited_bytes += 1;
                let word = |bytes: &[u8]| {
                    let start = index & !3;
                    bytes.get(start..start + 4).map(|w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
                };
                let relocated = matches!((word(actual), word(expected)), (Some(a), Some(x)) if x != 0 && a == x.wrapping_add(base));
                result.edited_bytes_loaded += usize::from(actual.get(index) == Some(e) || relocated);
            }
        }
    }
    result
}

/// Guest addresses (4-byte aligned, starting at `base`) holding the big-endian
/// bytes of `value`, skipping addresses inside `exclude`.
pub fn find_f32(base: u32, memory: &[u8], value: f32, exclude: std::ops::Range<u32>) -> Vec<u32> {
    let needle = value.to_be_bytes();
    memory
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, word)| **word == needle)
        .filter_map(|(index, _)| {
            u32::try_from(index * 4)
                .ok()
                .map(|offset| base.wrapping_add(offset))
        })
        .filter(|address| !exclude.contains(address))
        .collect()
}

/// Course length stored in a COLI file: the big-endian f32 at the offset held
/// by header word 0x90. `None` unless it is in bounds, finite, and positive.
pub fn coli_track_length(coli: &[u8]) -> Option<f32> {
    let word = |at: usize| -> Option<[u8; 4]> { coli.get(at..at.checked_add(4)?)?.try_into().ok() };
    let offset = usize::try_from(u32::from_be_bytes(word(0x90)?)).ok()?;
    let length = f32::from_be_bytes(word(offset)?);
    (length.is_finite() && length > 0.0).then_some(length)
}

/// Sum of |dx| + |dz| per racer over consecutive position samples.
pub fn planar_travel(samples: &[Vec<[f32; 3]>]) -> Vec<f32> {
    let racers = samples.first().map_or(0, Vec::len);
    let mut travel = vec![0.0; racers];
    for pair in samples.windows(2) {
        for (racer, total) in travel.iter_mut().enumerate() {
            let (Some(a), Some(b)) = (pair[0].get(racer), pair[1].get(racer)) else {
                continue;
            };
            *total += (b[0] - a[0]).abs() + (b[2] - a[2]).abs();
        }
    }
    travel
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[u32]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }

    #[test]
    fn relocated_pointer_words_are_not_mismatches() {
        let mut expected = vec![0u8; COLI_HEADER_SIZE + 8];
        expected[4..8].copy_from_slice(&0x100u32.to_be_bytes());
        let mut actual = expected.clone();
        actual[4..8].copy_from_slice(&0x8070_0100u32.to_be_bytes());
        let comparison = compare_coli(&actual, &expected, 0x8070_0000, None);
        assert_eq!(comparison.relocated_words, 1);
        assert_eq!(comparison.mismatched_words, 0);
        assert!(comparison.header_matches());
    }

    #[test]
    fn header_mismatch_is_reported_separately_from_body_mutation() {
        let expected = vec![0u8; COLI_HEADER_SIZE + 8];
        let mut actual = expected.clone();
        actual[COLI_HEADER_SIZE + 4] = 9;
        let body = compare_coli(&actual, &expected, 0x8070_0000, None);
        assert_eq!(
            (body.mismatched_words, body.header_mismatched_words),
            (1, 0)
        );
        assert!(body.header_matches());
        actual[0] = 1;
        let header = compare_coli(&actual, &expected, 0x8070_0000, None);
        assert_eq!(header.header_mismatched_words, 1);
        assert!(!header.header_matches());
    }

    #[test]
    fn active_state_samples_follow_checked_record_offsets() {
        let track_ptr = COLI_HEADER_SIZE;
        let record_ptr = track_ptr + 12;
        let mut expected = vec![0; record_ptr + 0x50];
        expected[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        expected[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        expected[track_ptr..track_ptr + 4].copy_from_slice(&1u32.to_be_bytes());
        expected[track_ptr + 4..track_ptr + 8]
            .copy_from_slice(&(record_ptr as u32).to_be_bytes());
        expected[record_ptr + 0x4d] = 1;
        let actual = expected.clone();
        let samples = super::checkpoint_active_state_samples(&actual, &expected, 0x806e_f2a0);
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].record_offset, record_ptr + 0x4d);
        assert_eq!(samples[0].expected, 1);
        assert_eq!(samples[0].actual, 1);
    }

    #[test]
    fn edited_bytes_must_all_be_present() {
        let baseline = words(&[0; 80]);
        let mut expected = baseline.clone();
        expected[0x100] = 0x47;
        expected[0x101] = 0x48;
        let mut actual = expected.clone();
        let loaded = compare_coli(&actual, &expected, 0x8070_0000, Some(&baseline));
        assert_eq!((loaded.edited_bytes, loaded.edited_bytes_loaded), (2, 2));
        assert!(loaded.edits_loaded());
        actual[0x101] = 0;
        let partial = compare_coli(&actual, &expected, 0x8070_0000, Some(&baseline));
        assert_eq!(partial.edited_bytes_loaded, 1);
        assert!(!partial.edits_loaded());
        let none = compare_coli(&baseline, &baseline, 0x8070_0000, Some(&baseline));
        assert!(!none.edits_loaded(), "no edits proves nothing");
        // A repointed (relocated) word counts as loaded when live = file + base.
        let mut expected = baseline.clone();
        expected[0x0c..0x10].copy_from_slice(&0x0002_abfcu32.to_be_bytes());
        let mut actual = expected.clone();
        actual[0x0c..0x10].copy_from_slice(&0x8072_abfcu32.to_be_bytes());
        let relocated = compare_coli(&actual, &expected, 0x8070_0000, Some(&baseline));
        assert_eq!((relocated.edited_bytes, relocated.edited_bytes_loaded), (3, 3));
    }

    #[test]
    fn short_actual_buffer_counts_as_header_mismatch() {
        let expected = vec![0u8; COLI_HEADER_SIZE];
        let comparison = compare_coli(&expected[..8], &expected, 0x8070_0000, None);
        assert!(!comparison.header_matches());
    }

    #[test]
    fn planar_travel_ignores_height() {
        let samples = vec![
            vec![[0.0, 0.0, 0.0], [1.0, 5.0, 1.0]],
            vec![[3.0, 100.0, -4.0], [1.0, -5.0, 1.0]],
            vec![[3.0, 0.0, -2.0], [1.0, 5.0, 1.0]],
        ];
        assert_eq!(planar_travel(&samples), [9.0, 0.0]);
        assert!(planar_travel(&[]).is_empty());
    }

    #[test]
    fn finds_aligned_f32_copies_outside_the_excluded_range() {
        let mut memory = vec![0u8; 64];
        let value = 7777.25f32.to_be_bytes();
        memory[8..12].copy_from_slice(&value); // in the excluded COLI buffer
        memory[20..24].copy_from_slice(&value);
        memory[41..45].copy_from_slice(&value); // misaligned
        memory[48..52].copy_from_slice(&value);
        assert_eq!(
            find_f32(0x8000_0000, &memory, 7777.25, 0x8000_0000..0x8000_0010),
            [0x8000_0014, 0x8000_0030]
        );
        assert!(find_f32(0x8000_0000, &memory, 1.0, 0..0).is_empty());
    }

    #[test]
    fn reads_course_length_through_header_0x90() {
        let mut coli = vec![0u8; 0x100];
        coli[0x90..0x94].copy_from_slice(&0xF0u32.to_be_bytes());
        coli[0xF0..0xF4].copy_from_slice(&7958.5f32.to_be_bytes());
        assert_eq!(coli_track_length(&coli), Some(7958.5));
        coli[0x90..0x94].copy_from_slice(&0xFEu32.to_be_bytes());
        assert_eq!(coli_track_length(&coli), None, "out of bounds");
        coli[0x90..0x94].copy_from_slice(&0xF0u32.to_be_bytes());
        coli[0xF0..0xF4].copy_from_slice(&(-1.0f32).to_be_bytes());
        assert_eq!(coli_track_length(&coli), None, "not positive");
        coli[0xF0..0xF4].copy_from_slice(&f32::NAN.to_be_bytes());
        assert_eq!(coli_track_length(&coli), None, "not finite");
        assert_eq!(coli_track_length(&coli[..0x80]), None, "short header");
    }
}
