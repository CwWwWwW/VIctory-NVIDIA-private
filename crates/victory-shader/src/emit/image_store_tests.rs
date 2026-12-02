//! R8-G5 `image_store` CPU pins: `docs/research/gfx10-instruction-census.md`
//! (R8) and design 214 G5 in `docs/pc-native-memory.md`.
//!
//! The store arm of `Lower::image` (`emit/lower.rs:11989-12075`) is a deliberate
//! shortcut: a console store writes all four channels of a float view as one
//! `dx.op.textureStore.f32` (mask 0xF); a store of some channels is refused,
//! except the counter idiom - a one-channel store on a view the same program
//! image-atomic-adds to, lowered as the integer `dx.op.textureStore.i32` with
//! the value in every channel; d16 input pairs are unpacked to f32 first; mip
//! stores are refused. This file pins that contract on the pre-finish module.
//!
//! Fixture: the one-thread compute program of the wave64 LDS-tile test
//! (`emit/lds_loop_tests.rs:7-77`): the console's `s_load_dwordx8` of a view
//! table entry, `init` writing the MIMG address/data VGPRs, MIMG word pairs,
//! then `s_endpgm`. DXIL is inspected through the `INSPECT_OFFSETS` hook of
//! `emit/lower/tests.rs:1324-1430`, as the R8-G1/G3 pins use it.
//!
//! Registration (the hook is `pub(super)` in `lower::tests`, so this module must
//! be a child of `emit::lower`): in `crates/victory-shader/src/emit/lower.rs`
//! add `#[cfg(test)] #[path = "image_store_tests.rs"] mod image_store_tests;`,
//! or register it in `emit/lower/tests.rs` with
//! `#[path = "../image_store_tests.rs"]`. Registering it from `emit/mod.rs`
//! cannot see the hook and does not compile.

use crate::ShaderError;
use crate::emit::bitcode::Module;
use crate::emit::lower::tests::INSPECT_OFFSETS;
use crate::emit::lower::{Lowered, Parts, lower};
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use crate::{io, ir, resource, structure};

const S_ENDPGM: u32 = 0xBF81_0000;

/// MIMG opcodes (`gfx10/opcodes.rs:1069-1080`).
const IMAGE_STORE: u32 = 0x008;
const IMAGE_STORE_MIP: u32 = 0x009;
const IMAGE_ATOMIC_ADD: u32 = 0x011;

/// MIMG word 0: encoding 111100 in bits 31-26, opcode in bits 18-24, dmask in
/// bits 8-11, 2-D dim in bit 3, the store's unorm bit (12, as the console
/// compiles stores) and the atomic's GLC in bit 13 (`gfx10/fields.rs:360-367`).
fn word0(op: u32, dmask: u32, glc: bool) -> u32 {
    0x3C_u32 << 26 | op << 18 | dmask << 8 | 1 << 12 | 1 << 3 | u32::from(glc) << 13
}

/// MIMG word 1: the data VGPR base in bits 8-15, the 2-D coordinate base in
/// bits 0-7, SRSRC s8 in bits 16-20 (8 >> 2) and d16 in bit 31.
fn word1(data: u32, coords: u32, d16: bool) -> u32 {
    u32::from(d16) << 31 | 2_u32 << 16 | data << 8 | coords
}

/// `v_mov_b32 v<reg>, 0` (inline constant 128).
fn mov_zero(reg: u32) -> u32 {
    0x7E00_0280 | reg << 17
}

/// `v_mov_b32 v<reg>, 0.5` (inline constant 240).
fn mov_half(reg: u32) -> u32 {
    0x7E00_02F0 | reg << 17
}

/// `v_mov_b32 v<reg>, <k>` for the small inline constants (128 + k, k <= 64).
fn mov_int(reg: u32, k: u32) -> u32 {
    0x7E00_0280 | reg << 17 | k
}

/// `init` writes the address/data VGPRs, then `images` are the MIMG word
/// pairs: the wave64 LDS-tile preamble (`emit/lds_loop_tests.rs:9-11`), which
/// loads the view table's first entry as the program's UAV descriptor in
/// s8-s15 from the table base in s[0:1].
fn view_table_program(init: &[u32], images: &[[u32; 2]]) -> Vec<u32> {
    let mut words = vec![
        0xBE81_0380, // s_mov_b32 s1, 0
        0xF40C_0200,
        0xFA00_0000, // s_load_dwordx8 s[8:15], s[0:1], 0
    ];
    words.extend_from_slice(init);
    for image in images {
        words.extend_from_slice(image);
    }
    words.push(S_ENDPGM);
    words
}

/// The program's native side: the view table in the one root parameter (user
/// data dword 0), the UAV descriptor at table entry 0, one thread and eight
/// VGPRs - the wave64 LDS-tile fixture's shape (`emit/lds_loop_tests.rs:49-77`).
fn program_native(words: &[u32]) -> NativeProgram {
    NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 8,
        layout: vec![RootParam {
            root: RootType::Table,
            table_offset_dwords: 0,
            sgprs: 1,
            base_register: 0,
            user_data: 0,
            slot: 0,
        }],
        used: vec![UsedResource {
            kind: ResourceType::Uav,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 4,
            dwords: 8,
            user_data: 0,
            slot: 0,
        }],
        io: StageIo::Cs(ComputeIo {
            // 256 bytes of LDS and the table's one user SGPR, as the fixture.
            rsrc2: 1 << 15 | 1 << 1,
            threads: [1, 1, 1],
        }),
        code: words.iter().flat_map(|w| w.to_le_bytes()).collect(),
    }
}

/// Lowers `words` as that compute program, running `inspect` on the module
/// before it is finished (the `lower/tests.rs` `INSPECT_OFFSETS` idiom), or
/// plainly when `inspect` is None.
fn lower_words(words: &[u32], inspect: Option<fn(&Module)>) -> Result<Lowered, ShaderError> {
    let native = program_native(words);
    let p = ir::build(&native.code, false, native.vgprs).expect("ir::build");
    let st = structure::structure(&p).expect("structure");
    let res = resource::track(&p, &native.layout, native.stage, Some(&st))?;
    let raised = io::raise(&p, &native).expect("io::raise");
    if let Some(inspect) = inspect {
        INSPECT_OFFSETS.set(Some(inspect));
    }
    let lowered = lower(&Parts {
        native: &native,
        p: &p,
        st: &st,
        io: &raised,
        res: &res,
        inputs: Vec::new(),
        outputs: Vec::new(),
        prims: Vec::new(),
        mesh_stride: 0,
    });
    if inspect.is_some() {
        INSPECT_OFFSETS.set(None);
    }
    lowered
}

/// Lowers `words` and asserts the exact refusal `what` at the image
/// instruction: `Instruction::offset` is a byte offset in the program
/// (`gfx10/mod.rs:53`), so the expected offset is four times the number of
/// words before the image pair.
fn assert_refused(words: &[u32], words_before: usize, what: &'static str) {
    let err = match lower_words(words, None) {
        Ok(_) => panic!("translated, expected the refusal {what:?}"),
        Err(e) => e,
    };
    assert_eq!(
        err,
        ShaderError::Unsupported {
            offset: 4 * words_before,
            what,
        }
    );
}

/// One `dx.op.textureStore.f32` writing all four channels (mask 0xF).
fn check_four_channel_store(m: &Module) {
    let calls: Vec<_> = m.call_args("dx.op.textureStore.f32").collect();
    assert_eq!(calls.len(), 1, "one four-channel store");
    let args = calls[0];
    // Opcode, handle, three coordinates, four channels, the write mask.
    assert_eq!(
        args.len(),
        10,
        "opcode + handle + three coordinates + four channels + mask"
    );
    assert_eq!(m.int_value(args[0]), Some(67), "textureStore.f32's opcode");
    assert_eq!(
        m.int_value(args[9]),
        Some(0xF),
        "all four channels are written"
    );
    assert_eq!(
        m.call_args("dx.op.textureStore.i32").count(),
        0,
        "the integer form belongs to the counter idiom"
    );
}

/// R8-G5 (designs 214/221): the corpus' store class (2,406 instructions, all
/// non-d16, four channels) is one `textureStore.f32` with mask 0xF - the view
/// converts by its format.
#[test]
fn a_four_channel_image_store_is_one_texture_store_f32() {
    let mut init = vec![mov_zero(0), mov_zero(1)]; // x, y
    init.extend((2u32..6).map(mov_half)); // four float channels
    let words = view_table_program(
        &init,
        &[[word0(IMAGE_STORE, 0xF, false), word1(2, 0, false)]],
    );
    lower_words(&words, Some(check_four_channel_store))
        .unwrap_or_else(|e| panic!("the four-channel store: {e}"));
}

/// R8-G5: a store of some channels (here two) is refused
/// (`emit/lower.rs:11997-11999`): the host shortcut has no partial form.
#[test]
fn a_store_of_some_channels_is_refused() {
    let init = [mov_zero(0), mov_zero(1)];
    let words = view_table_program(
        &init,
        &[[word0(IMAGE_STORE, 0x3, false), word1(2, 0, false)]],
    );
    assert_refused(&words, 3 + init.len(), "an image store of some channels");
}

/// The counter idiom is the one exception to the dmask rule
/// (`emit/lower.rs:11996`): a one-channel store with no image atomic on its
/// table entry is still refused.
#[test]
fn a_one_channel_store_without_a_counter_is_refused() {
    let init = [mov_zero(0), mov_zero(1)];
    let words = view_table_program(
        &init,
        &[[word0(IMAGE_STORE, 0x1, false), word1(2, 0, false)]],
    );
    assert_refused(&words, 3 + init.len(), "an image store of some channels");
}

/// A store to a mip level is refused (`emit/lower.rs:11990-11992`).
#[test]
fn a_store_to_a_mip_level_is_refused() {
    let init = [mov_zero(0), mov_zero(1)];
    let words = view_table_program(
        &init,
        &[[word0(IMAGE_STORE_MIP, 0xF, false), word1(2, 0, false)]],
    );
    assert_refused(&words, 3 + init.len(), "an image store to a mip level");
}

/// The counter idiom: the one-channel store plus an integer image atomic on the
/// same view are the integer `textureStore.i32`, value in every channel
/// (`emit/lower.rs:12008-12035`).
fn check_counter_store(m: &Module) {
    let stores: Vec<_> = m.call_args("dx.op.textureStore.i32").collect();
    assert_eq!(stores.len(), 1, "one counter store");
    let args = stores[0];
    // Opcode, handle, three coordinates, four channels, the write mask.
    assert_eq!(
        args.len(),
        10,
        "opcode + handle + three coordinates + four channels + mask"
    );
    assert_eq!(m.int_value(args[0]), Some(67), "textureStore.i32's opcode");
    assert_eq!(
        m.int_value(args[9]),
        Some(0xF),
        "all four channels are written"
    );
    assert_eq!(
        m.call_args("dx.op.textureStore.f32").count(),
        0,
        "the counter is not the float form"
    );
    let atomics: Vec<_> = m.call_args("dx.op.atomicBinOp.i32").collect();
    assert_eq!(atomics.len(), 1, "the view's image atomic");
    assert_eq!(
        m.int_value(atomics[0][0]),
        Some(78),
        "atomicBinOp.i32's opcode"
    );
}

/// R8-G5 (design 214 G5): the upscaler's counter store - the
/// `size_tests.rs` `a_counter_texture_is_set_by_a_store_of_one_channel`
/// words - lowers as the integer form, classified by its own view's image
/// atomic; the value written is the integer 9.
#[test]
fn a_counter_texture_store_is_the_integer_form() {
    // v0, v1 the coordinates; v2 the atomic's operand (its result with GLC);
    // v3 the value the store writes.
    let init = [mov_zero(0), mov_zero(1), mov_int(2, 3), mov_int(3, 9)];
    let images = [
        [word0(IMAGE_ATOMIC_ADD, 0x1, true), word1(2, 0, false)],
        [word0(IMAGE_STORE, 0x1, false), word1(3, 0, false)],
    ];
    let words = view_table_program(&init, &images);
    lower_words(&words, Some(check_counter_store))
        .unwrap_or_else(|e| panic!("the counter store: {e}"));
}

/// d16 in the counter store: the value is an integer stretched to four
/// channels, not converted, so there is no `legacyF16ToF32`
/// (`emit/lower.rs:12008-12035`).
fn check_d16_counter_store(m: &Module) {
    assert_eq!(
        m.call_args("dx.op.textureStore.i32").count(),
        1,
        "one counter store"
    );
    assert_eq!(
        m.call_args("dx.op.textureStore.f32").count(),
        0,
        "the counter is not the float form"
    );
    assert_eq!(
        m.call_args("dx.op.legacyF16ToF32").count(),
        0,
        "the counter's d16 value is an integer"
    );
}

/// The size test's d16 counter variant (`size_tests.rs:328`): the one-channel
/// store 16 bits wide is still the integer form.
#[test]
fn a_sixteen_bit_counter_store_stays_integer() {
    let init = [mov_zero(0), mov_zero(1), mov_int(2, 3), mov_int(3, 9)];
    let images = [
        [word0(IMAGE_ATOMIC_ADD, 0x1, true), word1(2, 0, false)],
        [word0(IMAGE_STORE, 0x1, false), word1(3, 0, true)],
    ];
    let words = view_table_program(&init, &images);
    lower_words(&words, Some(check_d16_counter_store))
        .unwrap_or_else(|e| panic!("the d16 counter store: {e}"));
}

/// A four-channel d16 store: the four f16 channels are unpacked from the two
/// data VGPRs with one `legacyF16ToF32` each, then the same four-channel f32
/// store is emitted (`emit/lower.rs:12036-12074`).
fn check_d16_store(m: &Module) {
    let stores: Vec<_> = m.call_args("dx.op.textureStore.f32").collect();
    assert_eq!(stores.len(), 1, "one four-channel store");
    assert_eq!(
        stores[0].len(),
        10,
        "opcode + handle + three coordinates + four channels + mask"
    );
    assert_eq!(m.int_value(stores[0][9]), Some(0xF), "all channels");
    assert_eq!(
        m.call_args("dx.op.legacyF16ToF32").count(),
        4,
        "one conversion per channel"
    );
    assert_eq!(
        m.call_args("dx.op.textureStore.i32").count(),
        0,
        "the integer form belongs to the counter idiom"
    );
}

/// R8-G5: a 16-bit four-channel store is unpacked to the float form (the
/// console view's format still converts: "d16 unpacked",
/// `emit/lower.rs:12038-12052`).
#[test]
fn a_sixteen_bit_store_is_unpacked_to_the_float_form() {
    let init = [
        mov_zero(0),
        mov_zero(1), // x, y
        mov_zero(2),
        mov_zero(3), // two VGPRs of packed f16 pairs
    ];
    let words = view_table_program(
        &init,
        &[[word0(IMAGE_STORE, 0xF, false), word1(2, 0, true)]],
    );
    lower_words(&words, Some(check_d16_store))
        .unwrap_or_else(|e| panic!("the d16 store: {e}"));
}
