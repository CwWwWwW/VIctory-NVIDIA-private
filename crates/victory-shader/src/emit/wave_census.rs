//! Per-stage wave-form census (designs 208/210/212, rounds 204-206).
//!
//! What is measured: for every `emit()` of a console wave64 program, whether it translated and
//! through which structural path - for the graphics stages the host-mask path, for the compute
//! stage the translated path (the finer compute forms - exact/folded/local - are a later step) -
//! and (step 2b) whether a translated PS/VS program relies on wave-size-agnostic cross-lane
//! operations, i.e. where a 32-lane half answer can differ from the console's 64-lane answer.
//!
//! The counters are gated on the existing `VICTORY_WAVE_WHY` switch (never a new `VICTORY_*`
//! name: a new literal would enter the translator fingerprint and the shader cache's
//! switch-completeness test). Notes are one atomic increment per program; the translate app
//! prints the table after its own tallies.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::native::HwStage;

/// The stage table order used by the census output.
pub const STAGES: usize = 8;
/// Outcomes measured so far.
pub const OUTCOMES: usize = 3;
/// The cross-lane dimension: not cross-lane, cross-lane.
pub const CROSS: usize = 2;

/// One wave64 program's emit outcome.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Translated through the ordinary path (the compute stage's forms are not split yet).
    Translated = 0,
    /// A graphics program translated through the host-mask path (PS/VS; MS is counted here but
    /// its cross-lane flag is always false - MS uses `MaskData::None`, so a zero MS cross-lane
    /// count is a gate, not evidence of no cross-lane operations).
    GraphicsHostMask = 1,
    /// `emit` returned an error.
    Refused = 2,
}

static COUNTS: [[[AtomicU64; OUTCOMES]; CROSS]; STAGES] =
    [const { [const { [const { AtomicU64::new(0) }; OUTCOMES] }; CROSS] }; STAGES];

/// `VICTORY_WAVE_WHY=1` (or a test's counting override).
pub fn enabled() -> bool {
    #[cfg(test)]
    if COUNTING.with(|c| c.get()) {
        return true;
    }
    crate::emit::wave_why()
}

/// The census's stage-slot index.
pub fn stage_index(stage: HwStage) -> usize {
    match stage {
        HwStage::Ls => 0,
        HwStage::Hs => 1,
        HwStage::Es => 2,
        HwStage::Gs => 3,
        HwStage::Vs => 4,
        HwStage::Ps => 5,
        HwStage::Ms => 6,
        HwStage::Cs => 7,
    }
}

/// The stage names in slot order.
pub const STAGE_NAMES: [&str; STAGES] = ["LS", "HS", "ES", "GS", "VS", "PS", "MS", "CS"];

/// The outcome names in index order.
pub const OUTCOME_NAMES: [&str; OUTCOMES] = ["translated", "graphics-host-mask", "refused"];

/// Records one wave64 program's emit outcome (no-op unless the census is enabled).
pub fn note(stage: HwStage, wave64: bool, cross_lane: bool, outcome: Outcome) {
    if !wave64 || !enabled() {
        return;
    }
    COUNTS[stage_index(stage)][usize::from(cross_lane)][outcome as usize]
        .fetch_add(1, Ordering::Relaxed);
}

/// Whether a translated graphics program (PS/VS only - MS cannot reach the host-mask data rule
/// and CS uses its own ladder) relies on a cross-lane use that is allowed only because it is
/// wave-size-agnostic. This is an **upper bound** by construction: it flags the opcode presence
/// that the Host path admits (mask-as-data reads/selects, `v_mbcnt` with the inline all-ones
/// mask, computed-lane `v_readlane`), not proof that the program's result depends on the
/// console's lanes 32..63. The precise mask-data predicate can be refined later; the separate
/// `v_readfirstlane` class (R6) is deliberately not counted.
pub fn cross_lane_reason(
    stage: HwStage,
    p: &crate::ir::Program,
    st: &crate::structure::Structured,
) -> Option<&'static str> {
    if !matches!(stage, HwStage::Ps | HwStage::Vs) {
        return None;
    }
    for i in p.blocks.iter().flat_map(|b| b.insts.iter()) {
        if super::lower::reads_mask_as_data(st, i) {
            return Some("mask data read");
        }
        if super::lower::selects_on_mask_data(st, i) {
            return Some("mask data select");
        }
        // The Host path admits `v_mbcnt` only with the inline all-ones mask (a ballot mask is
        // handled through the mask-data rules above), and `v_readlane` only with a computed
        // lane: a constant lane is either simulated inside a whole-wave section (the compiler's
        // reduction/prefix expansion, emit/wave.rs decision 0003) or refused outside compute -
        // in both cases it is not a per-lane divergence, so it is not flagged.
        if let crate::gfx10::Fields::Valu(v) = &i.fields {
            if i.name().starts_with("v_mbcnt")
                && matches!(v.src.first(), Some(crate::gfx10::Operand::Const(193)))
            {
                return Some("v_mbcnt with the inline all-ones mask");
            }
            if i.name() == "v_readlane_b32"
                && !matches!(v.src.get(1), Some(crate::gfx10::Operand::Const(_)))
            {
                return Some("v_readlane with a computed lane");
            }
        }
    }
    None
}

/// [`cross_lane_reason`] as a boolean (kept for the counter side and the tests).
pub fn program_cross_lane(
    stage: HwStage,
    p: &crate::ir::Program,
    st: &crate::structure::Structured,
) -> bool {
    cross_lane_reason(stage, p, st).is_some()
}

/// The counters, stage-major in [`STAGE_NAMES`] order.
pub fn counts() -> [[[u64; OUTCOMES]; CROSS]; STAGES] {
    let mut out = [[[0u64; OUTCOMES]; CROSS]; STAGES];
    for (stage, rows) in COUNTS.iter().enumerate() {
        for (cross, row) in rows.iter().enumerate() {
            for (outcome, cell) in row.iter().enumerate() {
                out[stage][cross][outcome] = cell.load(Ordering::Relaxed);
            }
        }
    }
    out
}

/// Prints the census table (the translate app calls this when the census is enabled).
pub fn print_census() {
    let counts = counts();
    println!("wave64 census (VICTORY_WAVE_WHY=1; one row per stage that saw a wave64 program):");
    for (stage, rows) in counts.iter().enumerate() {
        if rows.iter().all(|row| row.iter().all(|&n| n == 0)) {
            continue;
        }
        let sum = |outcome: Outcome| -> u64 {
            rows.iter().map(|row| row[outcome as usize]).sum()
        };
        // Cross-lane is a subset of the graphics-host-mask outcomes by construction (the flag is
        // only noted for a successful PS/VS emit); assert that rather than silently dropping a
        // future stage/outcome combination from the printed column.
        debug_assert_eq!(rows[1][Outcome::Translated as usize], 0);
        debug_assert_eq!(rows[1][Outcome::Refused as usize], 0);
        println!(
            "  {:<2}  translated {:>5}  graphics-host-mask {:>5}  cross-lane {:>5}  refused {:>5}",
            STAGE_NAMES[stage],
            sum(Outcome::Translated),
            sum(Outcome::GraphicsHostMask),
            rows[1].iter().sum::<u64>(),
            sum(Outcome::Refused)
        );
    }
}

#[cfg(test)]
thread_local! {
    /// Thread-local so a parallel test that emits a wave64 program cannot pollute another
    /// test's exact assertions (the review of design 213, finding 5).
    static COUNTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn counting() -> CountingGuard {
    COUNTING.with(|c| c.set(true));
    CountingGuard
}

#[cfg(test)]
pub(crate) struct CountingGuard;

#[cfg(test)]
impl Drop for CountingGuard {
    fn drop(&mut self) {
        COUNTING.with(|c| c.set(false));
    }
}

#[cfg(test)]
pub(crate) fn take_counts() -> [[[u64; OUTCOMES]; CROSS]; STAGES] {
    let mut out = [[[0u64; OUTCOMES]; CROSS]; STAGES];
    for (stage, rows) in COUNTS.iter().enumerate() {
        for (cross, row) in rows.iter().enumerate() {
            for (outcome, cell) in row.iter().enumerate() {
                out[stage][cross][outcome] = cell.swap(0, Ordering::Relaxed);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The census counts a wave64 program once under its stage, cross-lane flag and outcome,
    /// ignores a wave32 program and clears with `take_counts`.
    #[test]
    fn census_counts_wave64_programs_by_stage_crossing_and_outcome() {
        let _counting = counting();
        let _ = take_counts();
        note(HwStage::Ps, true, true, Outcome::GraphicsHostMask);
        note(HwStage::Ps, true, true, Outcome::GraphicsHostMask);
        note(HwStage::Ps, true, false, Outcome::GraphicsHostMask);
        note(HwStage::Ps, true, true, Outcome::Refused);
        note(HwStage::Ps, false, true, Outcome::Refused);
        note(HwStage::Cs, true, false, Outcome::Translated);
        let counts = take_counts();
        let ps = stage_index(HwStage::Ps);
        let cs = stage_index(HwStage::Cs);
        assert_eq!(counts[ps][1][Outcome::GraphicsHostMask as usize], 2);
        assert_eq!(counts[ps][0][Outcome::GraphicsHostMask as usize], 1);
        assert_eq!(counts[ps][1][Outcome::Refused as usize], 1);
        assert_eq!(counts[cs][0][Outcome::Translated as usize], 1);
        assert_eq!(counts.iter().flatten().flatten().sum::<u64>(), 5);
    }
}