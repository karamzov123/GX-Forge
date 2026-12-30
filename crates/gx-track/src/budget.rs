//! Retail-precedent output budgets for one course's stage files.
//!
//! The COLI loader (`main.rel` text+`0x13b98`) allocates, from one heap,
//! `round32(lz_payload + 8)` bytes for the compressed stream and
//! `round32(decompressed)` bytes for the output. The compressed buffer is freed
//! after decoding. The loader then allocates `static_records * 0xa0` for the
//! runtime collider array. GMA and TPL are decoded by separate loaders.
//!
//! No heap capacity is proven, so these limits are what retail already
//! demonstrates: every value is the maximum across all 37 retail courses (the
//! retail test recomputes them). A generated course inside them is no larger,
//! in any allocation the loader makes, than some course the game ships. The
//! target slot's ISO extent separately bounds each compressed file; `patch_iso`
//! enforces that.
//!
//! Evidence: working notes "2026-09-22-coli-relocation-inventory".

use gx_formats::coli_relocation::relocation_sites;
use thiserror::Error;

/// The largest value of each quantity across all 37 retail courses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageLimits {
    pub coli_decompressed: usize,
    pub coli_load_peak: usize,
    pub gma_decompressed: usize,
    pub tpl_decompressed: usize,
    pub stage_decompressed_total: usize,
    pub static_records: u32,
}

/// Retail maxima: COLI course 44, COLI peak course 44, GMA course 28, TPL
/// course 35, total course 35. Every retail course has exactly one static
/// collider record; more are moving parts of a made track.
pub const RETAIL_LIMITS: StageLimits = StageLimits {
    coli_decompressed: 1_192_881,
    coli_load_peak: 2_089_728,
    gma_decompressed: 4_315_520,
    tpl_decompressed: 2_390_688,
    stage_decompressed_total: 5_632_889,
    static_records: gx_formats::coli_layout::MAX_STATIC_CELLS as u32,
};

/// The loader-visible sizes of one course's stage output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageFootprint {
    pub coli_lz_payload: usize,
    pub coli_decompressed: usize,
    pub gma_decompressed: usize,
    pub tpl_decompressed: usize,
    pub static_records: u32,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum BudgetError {
    #[error("COLI_COURSE LZ header is truncated")]
    LzHeader,
    #[error("COLI_COURSE LZ header declares {declared} decompressed bytes, but the COLI is {actual}")]
    LzLength { declared: usize, actual: usize },
    #[error("COLI pointer inventory is invalid: {0}")]
    Relocation(String),
    #[error("{what} is {actual} bytes, above the retail maximum of {limit}")]
    OverLimit {
        what: &'static str,
        actual: usize,
        limit: usize,
    },
    #[error("{0} static collider records; a course has 1, and up to 32 moving parts")]
    StaticRecords(u32),
}

fn round32(value: usize) -> Option<usize> {
    value.checked_add(31).map(|value| value & !31)
}

impl StageFootprint {
    /// Measure a course from its decompressed COLI, its compressed
    /// `COLI_COURSE##.lz`, and the decompressed GMA/TPL lengths. The COLI must
    /// also pass the loader relocation walk, since an invalid pointer inventory
    /// has no meaningful footprint.
    pub fn measure(
        coli: &[u8],
        coli_lz: &[u8],
        gma_decompressed: usize,
        tpl_decompressed: usize,
    ) -> Result<Self, BudgetError> {
        let header = coli_lz.get(..8).ok_or(BudgetError::LzHeader)?;
        let payload = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let declared = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if declared != coli.len() {
            return Err(BudgetError::LzLength {
                declared,
                actual: coli.len(),
            });
        }
        relocation_sites(coli).map_err(|error| BudgetError::Relocation(error.to_string()))?;
        let static_records = coli
            .get(0x18..0x1c)
            .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
            .ok_or_else(|| BudgetError::Relocation("COLI header is truncated".into()))?;
        Ok(Self {
            coli_lz_payload: payload,
            coli_decompressed: coli.len(),
            gma_decompressed,
            tpl_decompressed,
            static_records,
        })
    }

    /// Bytes live at once while the COLI loads: compressed plus output buffer.
    pub fn coli_load_peak(&self) -> Option<usize> {
        round32(self.coli_lz_payload.checked_add(8)?)?.checked_add(round32(self.coli_decompressed)?)
    }

    pub fn stage_decompressed_total(&self) -> Option<usize> {
        self.coli_decompressed
            .checked_add(self.gma_decompressed)?
            .checked_add(self.tpl_decompressed)
    }

    /// Reject any quantity above `limits`.
    pub fn check(&self, limits: &StageLimits) -> Result<(), BudgetError> {
        let over = |what, actual: Option<usize>, limit| match actual {
            Some(actual) if actual <= limit => Ok(()),
            actual => Err(BudgetError::OverLimit {
                what,
                actual: actual.unwrap_or(usize::MAX),
                limit,
            }),
        };
        over("decompressed COLI", Some(self.coli_decompressed), limits.coli_decompressed)?;
        over("COLI load peak", self.coli_load_peak(), limits.coli_load_peak)?;
        over("decompressed GMA", Some(self.gma_decompressed), limits.gma_decompressed)?;
        over("decompressed TPL", Some(self.tpl_decompressed), limits.tpl_decompressed)?;
        over(
            "decompressed stage total",
            self.stage_decompressed_total(),
            limits.stage_decompressed_total,
        )?;
        if !(1..=limits.static_records).contains(&self.static_records) {
            return Err(BudgetError::StaticRecords(self.static_records));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn footprint() -> StageFootprint {
        StageFootprint {
            coli_lz_payload: 1000,
            coli_decompressed: 4000,
            gma_decompressed: 10,
            tpl_decompressed: 10,
            static_records: 1,
        }
    }

    #[test]
    fn load_peak_rounds_both_buffers_to_32_bytes() {
        // round32(1008) + round32(4000) = 1024 + 4000
        assert_eq!(footprint().coli_load_peak(), Some(5024));
    }

    #[test]
    fn accepts_within_limits_and_names_the_first_excess() {
        assert_eq!(footprint().check(&RETAIL_LIMITS), Ok(()));
        let mut large = footprint();
        large.gma_decompressed = RETAIL_LIMITS.gma_decompressed + 1;
        assert!(matches!(
            large.check(&RETAIL_LIMITS),
            Err(BudgetError::OverLimit { what: "decompressed GMA", .. })
        ));
    }

    #[test]
    fn total_is_checked_even_when_each_type_fits() {
        let mut large = footprint();
        large.gma_decompressed = RETAIL_LIMITS.gma_decompressed;
        large.tpl_decompressed = RETAIL_LIMITS.tpl_decompressed;
        assert!(matches!(
            large.check(&RETAIL_LIMITS),
            Err(BudgetError::OverLimit { what: "decompressed stage total", .. })
        ));
    }

    #[test]
    fn a_course_has_its_own_static_record_and_a_few_moving_ones() {
        let mut other = footprint();
        for (count, fits) in [(0, false), (1, true), (33, true), (34, false)] {
            other.static_records = count;
            assert_eq!(other.check(&RETAIL_LIMITS), if fits { Ok(()) } else { Err(BudgetError::StaticRecords(count)) });
        }
    }

    #[test]
    fn overflowing_sizes_are_rejected_not_wrapped() {
        let mut huge = footprint();
        huge.coli_lz_payload = usize::MAX;
        huge.coli_decompressed = 1;
        assert!(huge.coli_load_peak().is_none());
        assert!(huge.check(&RETAIL_LIMITS).is_err());
    }

    #[test]
    fn measure_rejects_truncated_or_mismatched_lz_headers() {
        assert_eq!(
            StageFootprint::measure(&[0; 0xe8], &[0; 4], 0, 0),
            Err(BudgetError::LzHeader)
        );
        let mut lz = [0u8; 8];
        lz[4..8].copy_from_slice(&7u32.to_le_bytes());
        assert!(matches!(
            StageFootprint::measure(&[0; 0xe8], &lz, 0, 0),
            Err(BudgetError::LzLength { declared: 7, actual: 0xe8 })
        ));
    }
}
