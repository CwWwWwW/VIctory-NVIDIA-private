//! Per-stage image-sample census for the R8-G1 reconciliation (design 223, round 215).
//!
//! What is measured: for every successful `emit()` of a native program, how many
//! translated programs (the denominator) contain one of the R8-G1 implicit-sample classes, and
//! how many console instruction sites of each class they hold, per stage. The classes are the
//! two sites the non-pixel level-0 decision changed - [`Class::Level0`], the op-60 family
//! (`image_sample`/`_o`/`_cl`) lowered to `sampleLevel` at a literal level 0 outside pixel
//! shaders, and [`Class::Bias`], the op-61 family (`image_sample_b`/`_b_cl`) whose bias is
//! taken as the level there - plus the secondary implicit-gather class [`Class::GatherLz`]
//! (`image_gather4_lz`/`_lz_o`). The pixel stage is the control row: its samples take the exact
//! derivative forms, so the same console names there measure the control, not the hazard.
//!
//! This module mirrors [`super::wave_census`] (designs 208/212): the same `VICTORY_WAVE_WHY`
//! gate, the same eight stage slots and slot helpers, one atomic note per translated program,
//! and a table the translate app prints after its own tallies.
//!
//! The gate is [`super::wave_why`] on purpose: a new `VICTORY_*` name would enter the
//! translator fingerprint and the shader cache's switch-completeness test, and a
//! diagnostics-only counter must not invalidate the runtime shader cache
//! (`victory-gpu/src/shader_cache.rs`, `NOT_TRANSLATION`), so this module never reads the
//! environment itself.
//!
//! Intended call site - [`super::emit`], the chokepoint the runtime and the offline translator
//! share, in the same wrapper that notes [`super::wave_census`]:
//!
//! ```ignore
//! let _depth = sample_census::enter();
//! let result = emit_inner(c, native, p, st, io, res);
//! if result.is_ok() {
//!     sample_census::note_program(native.stage, p);
//! }
//! result
//! ```
//!
//! `Ok`-only keeps the translate app's pair retry (`translate`'s
//! `with_first_half_pairs`) from double counting, and [`enter`]'s thread-local depth
//! guard skips the folded fallback's nested `emit()`, so exactly one scan runs per console
//! program. The scan deduplicates by machine instruction offset because the IR copies
//! loop-entry blocks ([`crate::ir::Program`]); the count is console instruction *sites*,
//! which is what the design-223 Phase 0 calibration (20 CS programs / 111 instructions) counts.
//!
//! [`print_census`] is the offline table (stdout, called after
//! [`super::wave_census::print_census`] in `apps/victory/src/translate.rs`); [`eprint_census`]
//! is the one-line kill-safe variant for a title arm whose process may be force-killed before
//! the process-exit print (design 223).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use super::wave_census::{STAGE_NAMES, stage_index};
use crate::native::HwStage;

/// The stage table order used by the census output, shared with [`super::wave_census`].
pub const STAGES: usize = super::wave_census::STAGES;

/// The classes measured, in table-column order.
pub const CLASSES: usize = 3;

/// One R8-G1 class; the pixel stage is the control of the same classes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Class {
    /// The op-60 family's implicit-level sample outside pixel shaders, lowered to
    /// `sampleLevel` at a literal level 0 (`lower.rs`'s `60 if !self.s.pixel`).
    Level0 = 0,
    /// The op-61 family's bias outside pixel shaders, taken as the level
    /// (`lower.rs`'s `61` arm, non-pixel side).
    Bias = 1,
    /// `image_gather4_lz`/`image_gather4_lz_o`: the implicit `textureGather` the console's
    /// level-zero gather falls through to (secondary class; the pixel control is design 220's
    /// level-zero question).
    GatherLz = 2,
}

/// The class names in index order.
pub const CLASS_NAMES: [&str; CLASSES] = ["level0", "bias", "gather_lz"];

/// What one translated program holds, per class: console instruction sites.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ProgramCounts {
    /// Instruction sites of each class, [`CLASS_NAMES`] order.
    pub instructions: [u32; CLASSES],
}

impl ProgramCounts {
    /// Counts in [`CLASS_NAMES`] order.
    pub fn new(instructions: [u32; CLASSES]) -> Self {
        Self { instructions }
    }

    /// The instruction-site count of one class.
    pub fn get(&self, class: Class) -> u32 {
        self.instructions[class as usize]
    }

    fn has(&self, class: Class) -> bool {
        self.get(class) != 0
    }
}

impl Default for ProgramCounts {
    fn default() -> Self {
        Self {
            instructions: [0; CLASSES],
        }
    }
}

/// The class of a console instruction name, if it is one of the measured classes.
///
/// The name sets are the lowering sites design 223 names: the op-60 family (`level0`), the
/// op-61 family (`bias`) and the secondary implicit gather (`gather_lz`). The stage
/// does not change the name map - the pixel programs are the control and land in the pixel row
/// of the same classes - so the parameter is kept for a future stage-specific form, not used
/// to gate today's sets.
pub fn classify(stage: HwStage, name: &str) -> Option<Class> {
    let class = match name {
        "image_sample" | "image_sample_o" | "image_sample_cl" => Class::Level0,
        "image_sample_b" | "image_sample_b_cl" => Class::Bias,
        "image_gather4_lz" | "image_gather4_lz_o" => Class::GatherLz,
        _ => return None,
    };
    let _ = stage;
    Some(class)
}

/// Scans a program's IR for the class instruction sites, each machine instruction counted once.
///
/// The IR copies the blocks that give a loop a second entry (`ir::Program::blocks`'s copies
/// share the machine instruction offset), and the console program has each instruction once:
/// deduplicating by [`crate::gfx10::Instruction::offset`] reports the instruction sites
/// design 223's calibration counts (the corpus' per-container instruction totals).
pub fn scan(stage: HwStage, program: &crate::ir::Program) -> ProgramCounts {
    let mut counts = ProgramCounts::default();
    let mut seen = HashSet::new();
    for inst in program.blocks.iter().flat_map(|b| b.insts.iter()) {
        if !seen.insert(inst.machine.offset) {
            continue;
        }
        let Some(class) = classify(stage, inst.name()) else {
            continue;
        };
        counts.instructions[class as usize] = counts.instructions[class as usize].saturating_add(1);
    }
    counts
}

/// `VICTORY_WAVE_WHY=1` (or a test's counting override).
pub fn enabled() -> bool {
    #[cfg(test)]
    if COUNTING.with(|c| c.get()) {
        return true;
    }
    super::wave_why()
}

thread_local! {
    /// [`enter`] guard depth on this thread: greater than 1 inside the folded fallback's
    /// nested `emit()`, whose scan must not be counted (design 223).
    static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Marks one [`super::emit`] call on this thread; hold the guard across the nested stages
/// and drop it when the emit returns. [`note`] skips scans entered deeper than the outermost
/// call, so the folded fallback's nested `emit()` is not double counted.
pub(crate) struct Entered;

/// `let _depth = sample_census::enter();` around `emit_inner`, before the `Ok` check
/// (see the module notes).
pub(crate) fn enter() -> Entered {
    DEPTH.with(|d| d.set(d.get() + 1));
    Entered
}

impl Drop for Entered {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

fn depth() -> u32 {
    DEPTH.with(|d| d.get())
}

static TRANSLATED: [AtomicU64; STAGES] = [const { AtomicU64::new(0) }; STAGES];
static PROGRAMS: [[AtomicU64; CLASSES]; STAGES] =
    [const { [const { AtomicU64::new(0) }; CLASSES] }; STAGES];
static INSTRUCTIONS: [[AtomicU64; CLASSES]; STAGES] =
    [const { [const { AtomicU64::new(0) }; CLASSES] }; STAGES];
/// The pre-registered D2 union: programs holding a level0 *or* bias instruction site.
static LEVEL0_BIAS: [AtomicU64; STAGES] = [const { AtomicU64::new(0) }; STAGES];

/// Records one `emit()`'s census: the translated-program denominator (`program`) and the
/// scanned class occurrences ([`scan`]). No-op unless the census is enabled and this is the
/// outermost `emit()` on the thread.
pub fn note(stage: HwStage, program: bool, counts: ProgramCounts) {
    if !enabled() || depth() > 1 {
        return;
    }
    let stage = stage_index(stage);
    if program {
        TRANSLATED[stage].fetch_add(1, Ordering::Relaxed);
    }
    for class in 0..CLASSES {
        let n = counts.instructions[class];
        if n == 0 {
            continue;
        }
        INSTRUCTIONS[stage][class].fetch_add(u64::from(n), Ordering::Relaxed);
        PROGRAMS[stage][class].fetch_add(1, Ordering::Relaxed);
    }
    if counts.has(Class::Level0) || counts.has(Class::Bias) {
        LEVEL0_BIAS[stage].fetch_add(1, Ordering::Relaxed);
    }
}

/// [`scan`] plus [`note`] with the translated-program denominator: the one call the emit
/// hook makes for a successful translation.
pub fn note_program(stage: HwStage, program: &crate::ir::Program) {
    if !enabled() || depth() > 1 {
        return;
    }
    note(stage, true, scan(stage, program));
}

/// Totals of one class (or class union): translated programs holding it, and its sites.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClassTotal {
    pub programs: u64,
    pub instructions: u64,
}

/// The census table, stage-major in [`STAGE_NAMES`] order.
pub struct Counts {
    /// Programs whose `emit()` returned `Ok` (the denominator).
    pub translated: [u64; STAGES],
    /// Translated programs holding at least one instruction site of the class.
    pub programs: [[u64; CLASSES]; STAGES],
    /// Instruction sites of the class.
    pub instructions: [[u64; CLASSES]; STAGES],
    /// Translated programs holding a level0 or bias site: the pre-registered D2 union.
    pub level0_bias: [u64; STAGES],
}

impl Counts {
    fn zero() -> Self {
        Self {
            translated: [0; STAGES],
            programs: [[0; CLASSES]; STAGES],
            instructions: [[0; CLASSES]; STAGES],
            level0_bias: [0; STAGES],
        }
    }

    /// [`ClassTotal`] of `class` over the pixel stage (`control`) or over every
    /// other (non-pixel) stage - the measured rows.
    pub fn class_total(&self, class: Class, control: bool) -> ClassTotal {
        let pixel = stage_index(HwStage::Ps);
        let mut total = ClassTotal::default();
        for stage in 0..STAGES {
            if (stage == pixel) != control {
                continue;
            }
            total.programs += self.programs[stage][class as usize];
            total.instructions += self.instructions[stage][class as usize];
        }
        total
    }

    /// The pre-registered D2 union (level0 or bias): programs hold the union, instructions are
    /// the level0 plus bias sites.
    pub fn level0_bias_total(&self, control: bool) -> ClassTotal {
        let pixel = stage_index(HwStage::Ps);
        let mut total = ClassTotal::default();
        for stage in 0..STAGES {
            if (stage == pixel) != control {
                continue;
            }
            total.programs += self.level0_bias[stage];
            total.instructions += self.instructions[stage][Class::Level0 as usize]
                + self.instructions[stage][Class::Bias as usize];
        }
        total
    }
}

/// The counters, stage-major in [`STAGE_NAMES`] order.
pub fn counts() -> Counts {
    let mut out = Counts::zero();
    for stage in 0..STAGES {
        out.translated[stage] = TRANSLATED[stage].load(Ordering::Relaxed);
        out.level0_bias[stage] = LEVEL0_BIAS[stage].load(Ordering::Relaxed);
        for class in 0..CLASSES {
            out.programs[stage][class] = PROGRAMS[stage][class].load(Ordering::Relaxed);
            out.instructions[stage][class] = INSTRUCTIONS[stage][class].load(Ordering::Relaxed);
        }
    }
    out
}

/// Prints the census table (the translate app calls this after its wave census, when the
/// switch is on; see `apps/victory/src/translate.rs`).
pub fn print_census() {
    let c = counts();
    println!(
        "image-sample census (VICTORY_WAVE_WHY=1; one row per stage that translated a program):"
    );
    for stage in 0..STAGES {
        let any = c.translated[stage] != 0
            || c.programs[stage].iter().any(|&n| n != 0)
            || c.instructions[stage].iter().any(|&n| n != 0);
        if !any {
            continue;
        }
        print!(
            "  {:<2}  translated {:>5}",
            STAGE_NAMES[stage], c.translated[stage]
        );
        for (class, name) in CLASS_NAMES.iter().enumerate() {
            print!(
                "  {name} {:>4}p/{:>6}i",
                c.programs[stage][class], c.instructions[stage][class]
            );
        }
        println!();
    }
    let d1 = c.class_total(Class::Level0, false);
    let bias = c.class_total(Class::Bias, false);
    let d2 = c.level0_bias_total(false);
    let gather = c.class_total(Class::GatherLz, false);
    println!(
        "  measured non-pixel: D1 level0 {}p/{}i, bias {}p/{}i, D2 level0+bias {}p/{}i, \
         gather_lz {}p/{}i",
        d1.programs,
        d1.instructions,
        bias.programs,
        bias.instructions,
        d2.programs,
        d2.instructions,
        gather.programs,
        gather.instructions,
    );
    let level0 = c.class_total(Class::Level0, true);
    let bias = c.class_total(Class::Bias, true);
    let gather = c.class_total(Class::GatherLz, true);
    println!(
        "  pixel control     : level0 {}p/{}i, bias {}p/{}i, gather_lz {}p/{}i",
        level0.programs,
        level0.instructions,
        bias.programs,
        bias.instructions,
        gather.programs,
        gather.instructions,
    );
}

/// One cumulative census line on stderr: the kill-safe variant for a title arm whose process
/// may be force-killed before [`print_census`] runs (design 223). The emit hook calls it
/// after a successful translation when the census is enabled.
pub fn eprint_census() {
    let c = counts();
    let d1 = c.class_total(Class::Level0, false);
    let bias = c.class_total(Class::Bias, false);
    let d2 = c.level0_bias_total(false);
    let pixel = c.class_total(Class::Level0, true);
    let cs = stage_index(HwStage::Cs);
    eprintln!(
        "sample-census: non-pixel D1 level0 {}p/{}i, bias {}p/{}i, D2 {}p/{}i; \
         CS level0 {}p/{}i, D2 {}p/{}i; pixel level0 {}p/{}i, bias {}p/{}i",
        d1.programs,
        d1.instructions,
        bias.programs,
        bias.instructions,
        d2.programs,
        d2.instructions,
        c.programs[cs][Class::Level0 as usize],
        c.instructions[cs][Class::Level0 as usize],
        c.level0_bias[cs],
        c.instructions[cs][Class::Level0 as usize] + c.instructions[cs][Class::Bias as usize],
        pixel.programs,
        pixel.instructions,
        c.class_total(Class::Bias, true).programs,
        c.class_total(Class::Bias, true).instructions,
    );
}

#[cfg(test)]
thread_local! {
    /// Thread-local so a parallel test that emits a program cannot pollute another test's exact
    /// assertions (mirrors [`super::wave_census`]).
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
pub(crate) fn take_counts() -> Counts {
    let mut out = Counts::zero();
    for stage in 0..STAGES {
        out.translated[stage] = TRANSLATED[stage].swap(0, Ordering::Relaxed);
        out.level0_bias[stage] = LEVEL0_BIAS[stage].swap(0, Ordering::Relaxed);
        for class in 0..CLASSES {
            out.programs[stage][class] = PROGRAMS[stage][class].swap(0, Ordering::Relaxed);
            out.instructions[stage][class] = INSTRUCTIONS[stage][class].swap(0, Ordering::Relaxed);
        }
    }
    out
}
