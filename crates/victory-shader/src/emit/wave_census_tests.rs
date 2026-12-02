//! The cross-lane census predicate, fixture by fixture: design 212's test plan with the
//! expected results the design-215 review supplied (docs/pc-native-memory.md, "215").
//!
//! [`crate::emit::wave_census::cross_lane_reason`] says why a PS/VS wave64 program relies on
//! a wave-size-agnostic cross-lane operation: a lane mask read or selected as data
//! (`reads_mask_as_data`/`selects_on_mask_data`, lower.rs:926-969), `v_mbcnt` with the
//! inline all-ones mask, or `v_readlane` with a computed lane. It is the reason the
//! per-program listing prints (design 216) and the dimension the census counts (design 213);
//! the R2 decision (design 217) records exactly these forms as the measured, bounded
//! documented approximation, so the predicate's edges are pinned here rather than inferred
//! from the 8-program list.
//!
//! Each fixture assembles a console wave64 program with the crate's test assembler
//! [`crate::fold::Asm`] (fold.rs:116-198, the helper family `folded_tests` encodes with),
//! ends it in `s_endpgm`, then runs the two stages the emit path runs before the predicate
//! asks: `spill::build` (spill.rs:29-30) and `structure::structure` (structure.rs:496-499),
//! the calls at emit/mod.rs:617 and :620. The programs are pure IR - no environment, no GPU,
//! no thread-global state - so a bare runner takes them.
//!
//! Two edges the review singled out are why two fixtures assert `None` where a broader
//! predicate fired: a *tracked* ballot read by `v_mbcnt` is caught by the mask-data rule
//! (wave_census.rs:101-117), not by the inline-all-ones operand check, so the register
//! fixture uses an untracked source; and a constant-lane `v_readlane` is not a per-lane
//! divergence - outside a whole-wave section it is refused, inside one it is the
//! compiler's reduction/prefix expansion, simulated (design 217's correction).

use super::wave_census::cross_lane_reason;
use crate::fold::{Asm, Src, int, sgpr, vgpr};
use crate::native::{ComputeIo, HwStage, MeshIo, NativeProgram, StageIo};
use crate::{spill, structure};

/// The scalar code of `exec_lo`, as instructions name it (`crate::ir::EXEC`, wave64's low
/// dword).
const EXEC_LO: u8 = 126;

/// `a` as a console wave64 program of `stage`, in the shape the translation receives it:
/// `stage`'s stage data (before the predicate only the pixel stage's export patches are
/// read, by [`NativeProgram::code_for_ir`]) and no root parameters, which no fixture needs.
fn native(stage: HwStage, a: Asm) -> NativeProgram {
    NativeProgram {
        stage,
        wave64: true,
        vgprs: 4,
        layout: Vec::new(),
        used: Vec::new(),
        io: match stage {
            HwStage::Ps => StageIo::Ps {
                inputs: Vec::new(),
                input_addr: 0,
                db_shader_control: 0,
                patches: Vec::new(),
            },
            HwStage::Vs => StageIo::Vs {
                inputs: Vec::new(),
                outputs: Vec::new(),
            },
            HwStage::Ms => StageIo::Ms(MeshIo {
                outputs: Vec::new(),
                clip_cntl: 0,
                threads: 32,
                max_vertices: 32,
                max_primitives: 32,
                topology: 2,
                lds_bytes: 0,
            }),
            HwStage::Cs => StageIo::Cs(ComputeIo {
                rsrc2: 0,
                threads: [32, 1, 1],
            }),
            // The other graphics stages carry the stage data `StageIo::None` stands for.
            _ => StageIo::None,
        },
        code: a.words.iter().flat_map(|word| word.to_le_bytes()).collect(),
    }
}

/// [`cross_lane_reason`] for `a` assembled as `stage`, on the IR and structure the emit path
/// builds first (spill.rs:29-30, structure.rs:496-499; emit/mod.rs:617 and :620).
fn reason(stage: HwStage, a: Asm) -> Option<&'static str> {
    let native = native(stage, a);
    let program = spill::build(&native).expect("spill::build");
    let structured = structure::structure(&program).expect("structure");
    cross_lane_reason(stage, &program, &structured)
}

/// The fixture list's mask-read body ("a ballot/`s_bcnt1` read", design 212): `s5` gets the
/// popcount of `exec_lo`, a lane mask the program tracks as lanes and reads as a number.
/// The `v_mov_b32` after it makes a vector instruction read EXEC's high dword too, so the
/// wave64 mask is a full input pair rather than a lone low dword.
fn mask_data_read() -> Asm {
    let mut a = Asm::default();
    a.sop1("s_bcnt1_i32_b32", 5, sgpr(EXEC_LO)); // s5 = popcount(exec_lo): a mask read as data
    a.vop1("v_mov_b32", 1, int(0)); // any vector instruction: EXEC's high dword becomes an input
    a.sopp("s_endpgm", 0);
    a
}

/// A pixel program that only moves a value: nothing cross-lane, so the predicate must stay
/// quiet - the flag is what the Host path admits, not "any wave64 program".
#[test]
fn a_baseline_pixel_program_is_not_cross_lane() {
    let mut a = Asm::default();
    a.vop1("v_mov_b32", 1, int(0));
    a.sopp("s_endpgm", 0);
    assert_eq!(reason(HwStage::Ps, a), None);
    // Review finding 6 (design 215): a baseline PS program is false (no cross-lane form).
}

/// The mask-read body is a host-mask pixel/vertex program that reads its lane mask as data,
/// so the predicate reports the same reason the per-program listing prints.
#[test]
fn a_mask_data_read_is_cross_lane_in_pixel_and_vertex_shaders() {
    for stage in [HwStage::Ps, HwStage::Vs] {
        assert_eq!(reason(stage, mask_data_read()), Some("mask data read"), "{stage:?}");
    }
    // Review finding 6 (design 215): PS with a ballot/s_bcnt1 read -> true; VS mask read -> true.
}

/// The stage gate is load-bearing (design 212): the data rule is a PS/VS concept, MS uses
/// `MaskData::None` (so a zero MS cross-lane count is a gate, not evidence of no cross-lane
/// operations) and CS has its own lane ladder; LS never reaches the check either.
#[test]
fn the_stage_gate_excludes_mesh_compute_and_the_other_graphics_stages() {
    for stage in [HwStage::Ms, HwStage::Cs, HwStage::Ls] {
        assert_eq!(reason(stage, mask_data_read()), None, "{stage:?}");
    }
    // Review finding 6 (design 215): MS/CS/LS with the same mask read are false - the stage gate.
}

/// A reduction reads a fixed lane of a VGPR: the lane is a constant, not a per-lane choice,
/// so the narrowed predicate deliberately does not flag it (the broad predicate over-counted
/// the one real program whose only match this was, `dc8af7c2fbf4bfa7`; design 216).
#[test]
fn a_constant_lane_v_readlane_is_not_cross_lane() {
    let mut a = Asm::default();
    a.vop1("v_mov_b32", 1, int(0)); // v1: the value read
    a.vop3("v_readlane_b32", 12, 0, &[vgpr(1), int(5)]); // s12 = v1[5]: a constant lane
    a.sopp("s_endpgm", 0);
    assert_eq!(reason(HwStage::Ps, a), None);
    // Review finding 1/6 (design 215): a constant-lane v_readlane is not the flagged computed-lane form.
}

/// A lane number computed in a register is per-lane: the Host path admits `v_readlane` only
/// with a computed lane (the operand form fold.rs:1067-1088 handles), which is the form the
/// census flags and names in its listing.
#[test]
fn a_computed_lane_v_readlane_is_cross_lane() {
    let mut a = Asm::default();
    a.vop1("v_mov_b32", 1, int(0)); // v1: the value read
    a.vop3("v_readlane_b32", 12, 0, &[vgpr(1), sgpr(0)]); // s12 = v1[s0]: a computed lane
    a.sopp("s_endpgm", 0);
    assert_eq!(reason(HwStage::Ps, a), Some("v_readlane with a computed lane"));
    // Review finding 6 (design 215): computed-lane v_readlane is a cross-lane form -> true.
}

/// The console compiler's `v_mbcnt_lo_u32_b32 v1, -1, 0`: the inline all-ones mask (the
/// operand encoded 193) makes the lane number the console's, which is the form five of the
/// eight measured programs carry (design 217).
#[test]
fn v_mbcnt_with_the_inline_all_ones_mask_is_cross_lane() {
    let mut a = Asm::default();
    a.vop3("v_mbcnt_lo_u32_b32", 1, 0, &[int(-1), int(0)]); // v1 = popcount(-1) below this lane
    a.sopp("s_endpgm", 0);
    assert_eq!(reason(HwStage::Ps, a), Some("v_mbcnt with the inline all-ones mask"));
    // Review finding 6 (design 215): v_mbcnt inline all-ones -> true (the narrowed operand form).
}

/// The narrowed `v_mbcnt` rule matches only the inline `Operand::Const(193)` - not an
/// ordinary register source, nor the same all-ones mask written as a 32-bit literal. A
/// *tracked* ballot is not this case: it is caught by the mask-data rule instead
/// (wave_census.rs:101-117; the review records the Host path as admitting "Const(193) or a
/// tracked ballot"), which is why the register here is an untracked one.
#[test]
fn v_mbcnt_with_a_register_or_literal_source_is_not_the_flagged_form() {
    let mut a = Asm::default();
    a.vop3("v_mbcnt_lo_u32_b32", 1, 0, &[sgpr(0), int(0)]); // the mask from user SGPR s0 (untracked)
    a.vop3("v_mbcnt_lo_u32_b32", 2, 0, &[Src::Lit(0xFFFF_FFFF), int(0)]); // the all-ones mask as a literal
    a.sopp("s_endpgm", 0);
    assert_eq!(reason(HwStage::Ps, a), None);
    // Review finding 1 (design 215): only the inline all-ones operand is the flagged v_mbcnt form.
}

/// `v_readfirstlane` is the separate, pre-existing R6 class: including it in this flag would
/// mark most pixel programs, so the predicate deliberately leaves it out.
#[test]
fn v_readfirstlane_is_not_cross_lane() {
    let mut a = Asm::default();
    a.vop1("v_mov_b32", 1, int(0)); // v1: the value read
    a.vop1("v_readfirstlane_b32", 18, vgpr(1)); // s18 = v1[first active lane]
    a.sopp("s_endpgm", 0);
    assert_eq!(reason(HwStage::Ps, a), None);
    // Review finding 6 (design 215): v_readfirstlane is deliberately not counted (the R6 class).
}
