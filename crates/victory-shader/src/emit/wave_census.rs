//! Per-stage wave-form census (designs 208/210, round 204 step 2a).
//!
//! What is measured: for every `emit()` of a console wave64 program, whether it translated and
//! through which structural path - for the graphics stages the host-mask path, for the compute
//! stage the translated path (the finer compute forms - exact/folded/local - are a later step).
//! This is the R2 measurement's missing half: the census of saved containers knows how many
//! wave64 programs exist per stage, but not how many of them the translator refuses, which is
//! the class a graphics-stage lowering would have to serve.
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

/// One wave64 program's emit outcome.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Translated through the ordinary path (the compute stage's forms are not split yet).
    Translated = 0,
    /// A graphics program translated through the host-mask path (PS/VS/MS).
    GraphicsHostMask = 1,
    /// `emit` returned an error.
    Refused = 2,
}

static COUNTS: [[AtomicU64; OUTCOMES]; STAGES] =
    [const { [const { AtomicU64::new(0) }; OUTCOMES] }; STAGES];

/// `VICTORY_WAVE_WHY=1` (or a test's counting override).
pub fn enabled() -> bool {
    #[cfg(test)]
    if COUNTING.load(Ordering::Relaxed) {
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
pub fn note(stage: HwStage, wave64: bool, outcome: Outcome) {
    if !wave64 || !enabled() {
        return;
    }
    COUNTS[stage_index(stage)][outcome as usize].fetch_add(1, Ordering::Relaxed);
}

/// The counters, stage-major in [`STAGE_NAMES`] order.
pub fn counts() -> [[u64; OUTCOMES]; STAGES] {
    let mut out = [[0u64; OUTCOMES]; STAGES];
    for (stage, row) in COUNTS.iter().enumerate() {
        for (outcome, cell) in row.iter().enumerate() {
            out[stage][outcome] = cell.load(Ordering::Relaxed);
        }
    }
    out
}

/// Prints the census table (the translate app calls this when the census is enabled).
pub fn print_census() {
    let counts = counts();
    println!("wave64 census (VICTORY_WAVE_WHY=1; one row per stage that saw a wave64 program):");
    for (stage, row) in counts.iter().enumerate() {
        if row.iter().all(|&n| n == 0) {
            continue;
        }
        println!(
            "  {:<2}  translated {:>5}  graphics-host-mask {:>5}  refused {:>5}",
            STAGE_NAMES[stage], row[Outcome::Translated as usize], row[Outcome::GraphicsHostMask as usize], row[Outcome::Refused as usize]
        );
    }
}

#[cfg(test)]
static COUNTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) fn counting() -> CountingGuard {
    COUNTING.store(true, Ordering::Relaxed);
    CountingGuard
}

#[cfg(test)]
pub(crate) struct CountingGuard;

#[cfg(test)]
impl Drop for CountingGuard {
    fn drop(&mut self) {
        COUNTING.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
pub(crate) fn take_counts() -> [[u64; OUTCOMES]; STAGES] {
    let mut out = [[0u64; OUTCOMES]; STAGES];
    for (stage, row) in COUNTS.iter().enumerate() {
        for (outcome, cell) in row.iter().enumerate() {
            out[stage][outcome] = cell.swap(0, Ordering::Relaxed);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The census counts a wave64 program once under its stage and outcome, ignores a wave32
    /// program and clears with `take_counts`.
    #[test]
    fn census_counts_wave64_programs_by_stage_and_outcome() {
        let _counting = counting();
        let _ = take_counts();
        note(HwStage::Ps, true, Outcome::GraphicsHostMask);
        note(HwStage::Ps, true, Outcome::Refused);
        note(HwStage::Ps, false, Outcome::Refused);
        note(HwStage::Cs, true, Outcome::Translated);
        let counts = take_counts();
        assert_eq!(counts[stage_index(HwStage::Ps)][Outcome::GraphicsHostMask as usize], 1);
        assert_eq!(counts[stage_index(HwStage::Ps)][Outcome::Refused as usize], 1);
        assert_eq!(counts[stage_index(HwStage::Cs)][Outcome::Translated as usize], 1);
        assert_eq!(counts[stage_index(HwStage::Vs)].iter().sum::<u64>(), 0);
        assert_eq!(counts.iter().map(|r| r.iter().sum::<u64>()).sum::<u64>(), 3);
    }
}