//! Pins for the image-sample census (design 223): the class predicate over every console
//! instruction name it covers - in the pixel stage and in non-pixel stages, since the pixel
//! stage is the control of the same classes - and the counter arithmetic (programs, instruction
//! sites, the D2 union) through the thread-local test override, mirroring
//! `emit/wave_census_tests.rs`.
//!
//! The class name sets are the two lowering sites the non-pixel level-0 decision changed and the
//! secondary implicit gather (`lower.rs`'s `60 if !self.s.pixel` arm: `image_sample`/`_o`/`_cl`
//! to `sampleLevel` at a literal level 0; the `61` arm: `image_sample_b`/`_b_cl` take the
//! bias as the level; `image_gather4_lz`/`_lz_o`: the implicit gather). Two near-miss names
//! are pinned as negative controls because design 223 Phase 0's exact calibration depends on
//! them not leaking into a class: `image_sample_lz` (the explicit level-zero family, which
//! already emits `sampleLevel` and must not count as the implicit level0 class) and
//! `image_gather4_l` (the named-level gather, lowered as four texture loads and not the
//! implicit-gather class).
//!
//! The counter fixtures build a small `ir::Program` directly: an `ir::Inst` carries its
//! machine instruction, and `gfx10::Instruction::new` resolves the name from the MIMG
//! encoding and opcode the way the decoder does (the opcode numbers are `gfx10/opcodes.rs`'s
//! MIMG table). The second block is a copy of the first (same machine offsets): the loop-entry
//! copies the IR adds, which the scan must not double count.

use super::sample_census::{
    CLASS_NAMES, CLASSES, Class, ClassTotal, ProgramCounts, classify, counting, enter, note,
    note_program, scan, take_counts,
};
use super::wave_census::stage_index;
use crate::gfx10::{Encoding, Fields, Instruction};
use crate::ir::{Block, Exit, Inst, Program};
use crate::native::HwStage;

/// The MIMG opcode numbers the fixtures build (`gfx10/opcodes.rs`'s MIMG table): an
/// `Instruction::new` resolves the name from the encoding and opcode, as the decoder does.
fn opcode(name: &str) -> u16 {
    match name {
        "image_load" => 0x000,
        "image_sample" => 0x020,
        "image_sample_cl" => 0x021,
        "image_sample_b" => 0x025,
        "image_sample_b_cl" => 0x026,
        "image_sample_lz" => 0x027,
        "image_sample_o" => 0x030,
        "image_gather4_l" => 0x044,
        "image_gather4_lz" => 0x047,
        "image_gather4_lz_o" => 0x057,
        other => panic!("no MIMG opcode for {other}"),
    }
}

/// An `ir::Inst` for the MIMG instruction `name` at byte offset `offset`.
fn mimg(offset: usize, name: &str) -> Inst {
    Inst {
        machine: Instruction::new(offset, Encoding::Mimg, opcode(name), vec![0, 0]),
        fields: Fields::Sopp { imm: 0 },
        reads: Vec::new(),
        writes: Vec::new(),
    }
}

/// An IR program of these blocks, each ending the program; block offsets are arbitrary (the IR
/// uses machine instruction offsets for its copies, the scan's dedupe key).
fn program(blocks: Vec<Vec<Inst>>) -> Program {
    Program {
        wave64: true,
        vgprs: 4,
        blocks: blocks
            .into_iter()
            .enumerate()
            .map(|(i, insts)| Block {
                offset: i * 0x100,
                preds: Vec::new(),
                phis: Vec::new(),
                insts,
                exit: Exit::End,
            })
            .collect(),
        inputs: Vec::new(),
    }
}

/// Every class name maps to its class in the pixel stage (the control) and in every non-pixel
/// stage; the two near-miss names map to nothing in either.
#[test]
fn every_class_name_maps_to_its_class_in_pixel_and_non_pixel_stages() {
    assert_eq!(CLASS_NAMES, ["level0", "bias", "gather_lz"]);
    assert_eq!(CLASS_NAMES.len(), CLASSES);
    assert_eq!(Class::Level0 as usize, 0);
    assert_eq!(Class::Bias as usize, 1);
    assert_eq!(Class::GatherLz as usize, 2);
    let cases: [(&str, Option<Class>); 9] = [
        ("image_sample", Some(Class::Level0)),
        ("image_sample_o", Some(Class::Level0)),
        ("image_sample_cl", Some(Class::Level0)),
        ("image_sample_b", Some(Class::Bias)),
        ("image_sample_b_cl", Some(Class::Bias)),
        ("image_gather4_lz", Some(Class::GatherLz)),
        ("image_gather4_lz_o", Some(Class::GatherLz)),
        // Near misses: the explicit level-zero family is not the implicit level0 class, and
        // the named-level gather is not the implicit-gather class.
        ("image_sample_lz", None),
        ("image_gather4_l", None),
    ];
    for (name, expected) in cases {
        for stage in [
            HwStage::Ps,
            HwStage::Vs,
            HwStage::Cs,
            HwStage::Ms,
            HwStage::Ls,
            HwStage::Hs,
            HwStage::Es,
            HwStage::Gs,
        ] {
            assert_eq!(classify(stage, name), expected, "{stage:?} {name}");
        }
    }
}

/// The counter records, per stage and class, the translated-program denominator, the programs
/// holding the class and its instruction sites, and the pre-registered D2 union (level0 or
/// bias); `take_counts` clears the counters for the next test.
#[test]
fn the_census_counts_programs_and_instruction_sites_by_stage_and_class() {
    let _counting = counting();
    let _ = take_counts();
    let cs = stage_index(HwStage::Cs);
    let ps = stage_index(HwStage::Ps);
    note(HwStage::Cs, true, ProgramCounts::new([2, 0, 0]));
    note(HwStage::Cs, true, ProgramCounts::new([0, 1, 0]));
    note(HwStage::Cs, true, ProgramCounts::new([0, 0, 0]));
    note(HwStage::Ps, true, ProgramCounts::new([1, 1, 0]));
    let c = take_counts();
    assert_eq!(c.translated[cs], 3);
    assert_eq!(c.translated[ps], 1);
    assert_eq!(c.programs[cs][Class::Level0 as usize], 1);
    assert_eq!(c.instructions[cs][Class::Level0 as usize], 2);
    assert_eq!(c.programs[cs][Class::Bias as usize], 1);
    assert_eq!(c.instructions[cs][Class::Bias as usize], 1);
    assert_eq!(c.programs[cs][Class::GatherLz as usize], 0);
    assert_eq!(c.level0_bias[cs], 2, "two CS programs hold level0 or bias");
    assert_eq!(c.programs[ps][Class::Level0 as usize], 1);
    assert_eq!(c.instructions[ps][Class::Level0 as usize], 1);
    assert_eq!(c.programs[ps][Class::Bias as usize], 1);
    assert_eq!(c.level0_bias[ps], 1);
    // The two summary splits: the measured non-pixel rows and the pixel control.
    assert_eq!(
        c.class_total(Class::Level0, false),
        ClassTotal {
            programs: 1,
            instructions: 2
        }
    );
    assert_eq!(
        c.class_total(Class::Bias, false),
        ClassTotal {
            programs: 1,
            instructions: 1
        }
    );
    assert_eq!(
        c.class_total(Class::GatherLz, false),
        ClassTotal {
            programs: 0,
            instructions: 0
        }
    );
    assert_eq!(
        c.class_total(Class::Level0, true),
        ClassTotal {
            programs: 1,
            instructions: 1
        }
    );
    assert_eq!(
        c.class_total(Class::Bias, true),
        ClassTotal {
            programs: 1,
            instructions: 1
        }
    );
    assert_eq!(
        c.level0_bias_total(false),
        ClassTotal {
            programs: 2,
            instructions: 3
        }
    );
    assert_eq!(
        c.level0_bias_total(true),
        ClassTotal {
            programs: 1,
            instructions: 2
        }
    );
    let cleared = take_counts();
    assert!(cleared.translated.iter().all(|&n| n == 0));
    assert!(cleared.programs.iter().flatten().all(|&n| n == 0));
    assert!(cleared.instructions.iter().flatten().all(|&n| n == 0));
    assert!(cleared.level0_bias.iter().all(|&n| n == 0));
}

/// A scan counts every class instruction site once - the IR's loop-entry block copies share a
/// machine offset and must not double count - and ignores names outside the three classes. The
/// name map is stage-independent: the pixel row is the control of the same classes.
#[test]
fn a_scan_counts_class_sites_once_and_keeps_loop_entry_copies_out() {
    let sample = mimg(0, "image_sample");
    let load = mimg(4, "image_load");
    let bias = mimg(8, "image_sample_b");
    let gather = mimg(12, "image_gather4_lz");
    let gather_o = mimg(16, "image_gather4_lz_o");
    let sample_2 = mimg(20, "image_sample");
    // Block 1 is the copy of the loop entry's code: the same machine offsets, the IR's block
    // copies for a loop with a second entry.
    let copy = vec![sample.clone(), load.clone(), gather.clone()];
    let program = program(vec![
        vec![sample, load, bias, gather],
        copy,
        vec![gather_o, sample_2],
    ]);
    let counts = scan(HwStage::Cs, &program);
    assert_eq!(
        counts.get(Class::Level0),
        2,
        "offsets 0 and 20; the copy's 0 does not count"
    );
    assert_eq!(counts.get(Class::Bias), 1);
    assert_eq!(
        counts.get(Class::GatherLz),
        2,
        "offsets 12 and 16; the copy's 12 does not count"
    );
    assert_eq!(
        scan(HwStage::Ps, &program),
        counts,
        "the class map is stage-independent: the pixel stage is the control of the same classes"
    );
}

/// `note_program` is the exact hook call: it scans the translated program and records the
/// denominator, the classes and the D2 union in one call.
#[test]
fn note_program_scans_and_counts_a_translated_program() {
    let _counting = counting();
    let _ = take_counts();
    let cs = stage_index(HwStage::Cs);
    let scanned = program(vec![vec![
        mimg(0, "image_sample"),
        mimg(4, "image_gather4_lz"),
    ]]);
    note_program(HwStage::Cs, &scanned);
    let c = take_counts();
    assert_eq!(c.translated[cs], 1);
    assert_eq!(c.instructions[cs][Class::Level0 as usize], 1);
    assert_eq!(c.instructions[cs][Class::GatherLz as usize], 1);
    assert_eq!(c.programs[cs][Class::Bias as usize], 0);
    assert_eq!(c.level0_bias[cs], 1);
}

/// The folded fallback re-enters `emit()`: only the outermost `enter()`-guarded emit is
/// noted, so one console program is never counted twice.
#[test]
fn the_emit_depth_guard_skips_the_nested_folded_emit() {
    let _counting = counting();
    let _ = take_counts();
    let cs = stage_index(HwStage::Cs);
    {
        let _outer = enter();
        note(HwStage::Cs, true, ProgramCounts::new([1, 0, 0]));
        {
            let _inner = enter();
            note(HwStage::Cs, true, ProgramCounts::new([5, 5, 5]));
        }
        note(HwStage::Cs, true, ProgramCounts::new([1, 0, 0]));
    }
    let c = take_counts();
    assert_eq!(c.translated[cs], 2);
    assert_eq!(c.instructions[cs][Class::Level0 as usize], 2);
    assert_eq!(
        c.instructions[cs][Class::Bias as usize],
        0,
        "the nested scan was skipped"
    );
    assert_eq!(
        c.instructions[cs][Class::GatherLz as usize],
        0,
        "the nested scan was skipped"
    );
    assert_eq!(c.level0_bias[cs], 2);
}
