//! Cube samples with gradients select their level by the footprint (after
//! DexNom/VIctory 921d8d3b). The R8 batch at the end pins the other
//! image-sampling decisions (designs 214/221/222): the non-pixel sample's
//! level 0, the named-level gather's rounding and clamp, and the anisotropic
//! sampler's longer-axis level.

use super::host::{Dispatch, Host, Root, View};
use super::intersect_tests::build_compute_shader;
use crate::native::{
    ComputeIo, HwStage, NativeProgram, ResourceType, RootParam, RootType, StageIo, UsedResource,
};
use windows::Win32::Graphics::Direct3D12::*;

/// The level is the red channel on all six faces so every sample returns
/// its selected mip directly (including the fraction with trilinear filtering).
#[test]
fn guest_cube_gradient_selects_mip_by_footprint() {
    const SIZE: usize = 64;
    const MIPS: u16 = 7;
    let mut words = vec![
        0xBE81_0380,
        0xBE83_0380, // s1, s3 = 0 (upper halves of the tables)
        0xF40C_0400,
        0xFA00_0000, // cube SRV to s[16:23] from s[0:1]
        0xF408_0300,
        0xFA00_0020, // raw output UAV to s[12:15] from s[0:1]+32
        0xF408_0601,
        0xFA00_0000, // sampler to s[24:27] from s[2:3]
        0x7E1E_0280, // v15 = 0 for output byte offsets
    ];
    let cases = [
        // image_sample_d: successive XY footprints (in texels).
        (0x22, 1.0, 0.0, 0.0),
        (0x22, 2.0, 0.0, 1.0),
        (0x22, 16.0, 0.0, 4.0),
        (0x22, 0.000001, 0.0, 0.0),
        (0x22, 0.0, 0.0, 0.0),
        // image_sample_d_cl: an instruction-specified minimum level.
        (0x23, 1.0, 3.0, 3.0),
        (0x23, 16.0, 2.0, 4.0),
        (0x23, 0.0, 2.0, 2.0),
        // image_sample_l and image_sample_lz: the level is given directly.
        (0x24, 0.0, 2.0, 2.0),
        (0x27, 0.0, 0.0, 0.0),
    ];
    for (i, &(op, footprint, lod, _)) in cases.iter().enumerate() {
        let delta = footprint / SIZE as f32;
        let mut addr = Vec::new();
        if op == 0x22 || op == 0x23 {
            addr.extend([delta, 0.0, 0.0, delta]); // derivatives along the face
        }
        addr.extend([1.5f32, 1.5, 0.0]); // positive X face, center
        if op == 0x23 || op == 0x24 {
            addr.push(lod);
        }
        for (reg, value) in addr.iter().enumerate() {
            words.extend([0x7E00_02FF | ((reg as u32) << 17), value.to_bits()]);
        }
        // MIMG, CUBE, dmask:R, v0... inputs, SRV s16, sampler s24, result v10.
        words.extend([0xF000_0118 | (op << 18), 0x00C4_0A00]);
        // buffer_store_dword v10, v15, s[12:15], 0 offen offset:i*4
        words.extend([0xE070_1000 | (i as u32 * 4), 0x8003_0A0F]);
    }
    words.push(0xBF81_0000); // s_endpgm
    let table = |slot, user_data| RootParam {
        root: RootType::Table,
        table_offset_dwords: 0,
        sgprs: 1,
        base_register: 0,
        user_data,
        slot,
    };
    let range = |kind, at, words, slot, user_data| UsedResource {
        kind,
        root: RootType::Table,
        table_offset_dwords: at,
        lower_bound: 0,
        stride: 0,
        dwords: words,
        user_data,
        slot,
    };
    let native = NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs: 16,
        layout: vec![table(0, 0), table(1, 2)],
        used: vec![
            range(ResourceType::Srv, 0, 8, 0, 0),
            range(ResourceType::Uav, 8, 4, 0, 0),
            range(ResourceType::Sampler, 0, 4, 1, 2),
        ],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 3 << 1,
            threads: [1, 1, 1],
        }),
        code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
    };
    let (shader, _) = build_compute_shader(&native).unwrap();
    let texels: Vec<_> = (0..6)
        .flat_map(|_| {
            (0..MIPS).flat_map(|mip| std::iter::repeat_n([f32::from(mip); 4], (SIZE >> mip).pow(2)))
        })
        .collect();
    let sampler = D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        MaxAnisotropy: 1,
        ..Default::default()
    };
    for (name, warp) in [("WARP", true), ("hardware", false)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {name} device; skipped");
            continue;
        };
        let (root, pso) = host.compute_pipeline(&shader).unwrap();
        let out = host
            .dispatch(
                &root,
                &pso,
                &Dispatch {
                    roots: vec![(
                        0,
                        Root::Constants(vec![0; shader.user_data_dwords() as usize]),
                    )],
                    views: &[
                        View::Cube(SIZE as u32, MIPS, &texels),
                        View::RawUav(cases.len() as u32),
                    ],
                    samplers: &[sampler],
                    groups: [1, 1, 1],
                },
            )
            .unwrap();
        let levels: Vec<_> = out[0].iter().copied().map(f32::from_bits).collect();
        let expected = cases.map(|(_, _, _, mip)| mip);
        assert_eq!(levels.as_slice(), expected, "{name}");
    }
}

// ---------------------------------------------------------------------------
// R8 image-sampling GPU batch (designs 214/221/222).
//
// G1: a non-pixel `image_sample` reads mip 0 (the accepted divergence).
// G2: a named-level `gather4_l` rounds a fractional level to nearest and
//     clamps out-of-range coordinates to the level's texel range.
// G4: an anisotropic cube sample takes the longer axis's level and leaves
//     the minor axis unfiltered.
//
// Not expressible with the helpers today: G3 (the decisive PS `gather4_lz`
// at 2:1 minification) and the 2D-mip forms of G1/G2 need mip levels on a 2D
// view. `View::Texture` binds one mip (host.rs:1359-1363) and
// `Draw.textures` creates one-mip textures (host.rs:813-826, :900-960), so
// those are a `Host`/`View` extension, not a test change; see the task
// report.
// ---------------------------------------------------------------------------

/// The program prologue the cube test above builds: the texture's 8-dword
/// descriptor (the root table at s[0:1], entry 0), the raw output UAV's
/// 4-dword descriptor (entry 8 of the same table) and the sampler's 4-dword
/// descriptor (the second root table, at s[2:3]), loaded into s[16:23],
/// s[12:15] and s[24:27]; `v15 = 0` is the offset of the stores' `offen`
/// form.
fn r8_prologue(words: &mut Vec<u32>) {
    words.extend([
        0xBE81_0380,
        0xBE83_0380, // s1, s3 = 0 (upper halves of the tables)
        0xF40C_0400,
        0xFA00_0000, // texture SRV to s[16:23] from s[0:1]
        0xF408_0300,
        0xFA00_0020, // raw output UAV to s[12:15] from s[0:1]+32
        0xF408_0601,
        0xFA00_0000, // sampler to s[24:27] from s[2:3]
        0x7E1E_0280, // v15 = 0 for output byte offsets
    ]);
}

/// `v_mov_b32 v<reg>, <bits>`: a VGPR written with a literal.
fn r8_v_mov(reg: u32, bits: u32) -> [u32; 2] {
    [0x7E00_02FF | (reg << 17), bits]
}

/// The two MIMG words of the image instruction `op` at `dim` (1: 2D, 3:
/// CUBE), one channel (dmask R), the address VGPRs from v0, the result in
/// v10, the texture descriptor at s16 and the sampler at s24.
fn r8_mimg(op: u32, dim: u32) -> [u32; 2] {
    [0xF000_0000 | (op << 18) | (dim << 3) | 0x100, 0x00C4_0A00]
}

/// `buffer_store_dword v<reg>, v15, s[12:15], 0 offen offset:<byte>`.
fn r8_store(reg: u32, byte: u32) -> [u32; 2] {
    [0xE070_1000 | byte, 0x8003_0000 | (reg << 8) | 0x0F]
}

/// The one-thread `NativeProgram` the R8 tests share: the cube test's two
/// root tables and used ranges, with `words` as the code.
fn r8_native(words: Vec<u32>, vgprs: u16) -> NativeProgram {
    let table = |slot, user_data| RootParam {
        root: RootType::Table,
        table_offset_dwords: 0,
        sgprs: 1,
        base_register: 0,
        user_data,
        slot,
    };
    let range = |kind, at, words, slot, user_data| UsedResource {
        kind,
        root: RootType::Table,
        table_offset_dwords: at,
        lower_bound: 0,
        stride: 0,
        dwords: words,
        user_data,
        slot,
    };
    NativeProgram {
        stage: HwStage::Cs,
        wave64: false,
        vgprs,
        layout: vec![table(0, 0), table(1, 2)],
        used: vec![
            range(ResourceType::Srv, 0, 8, 0, 0),
            range(ResourceType::Uav, 8, 4, 0, 0),
            range(ResourceType::Sampler, 0, 4, 1, 2),
        ],
        io: StageIo::Cs(ComputeIo {
            rsrc2: 3 << 1,
            threads: [1, 1, 1],
        }),
        code: words.into_iter().flat_map(u32::to_le_bytes).collect(),
    }
}

/// A trilinear, clamped sampler (`MaxLOD` open) as the cube test uses.
fn r8_linear_sampler() -> D3D12_SAMPLER_DESC {
    D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        MaxAnisotropy: 1,
        ..Default::default()
    }
}

/// A trilinear sampler whose addresses **wrap**: the named-level gather's
/// G2 pin uses it on purpose - the four texel reads must not consult it (the
/// lowering clamps the coordinates to the level's range itself), so a gather
/// that respected the sampler would return different texels.
fn r8_wrap_sampler() -> D3D12_SAMPLER_DESC {
    D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_WRAP,
        MaxLOD: f32::MAX,
        MaxAnisotropy: 1,
        ..Default::default()
    }
}

/// An 8-tap anisotropic, clamped sampler: the spec the title's samplers can
/// carry (`sampler::StaticSampler::max_anisotropy`), with `MaxLOD` open so
/// the emitted level is not clamped.
fn r8_anisotropic_sampler() -> D3D12_SAMPLER_DESC {
    D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_ANISOTROPIC,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: f32::MAX,
        MaxAnisotropy: 8,
        ..Default::default()
    }
}

/// Runs the one-thread program on WARP and on the hardware device (the cube
/// test's order) and returns each device's name with the first UAV's dwords.
/// A device that is not there is skipped, as the cube test does. The other
/// GPU test groups serialise their dispatches (`valu_tests::ONE_AT_A_TIME`:
/// parallel hardware+WARP runs in one process sometimes died of an access
/// violation); this batch does the same.
fn r8_run(
    words: Vec<u32>,
    vgprs: u16,
    views: &[View],
    samplers: &[D3D12_SAMPLER_DESC],
) -> Vec<(&'static str, Vec<u32>)> {
    let (shader, _) = build_compute_shader(&r8_native(words, vgprs)).expect("build the R8 program");
    let _one = super::valu_tests::ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for (name, warp) in [("WARP", true), ("hardware", false)] {
        let Ok(host) = Host::new(warp) else {
            eprintln!("no SM 6.6 {name} device; skipped");
            continue;
        };
        let (root, pso) = host.compute_pipeline(&shader).unwrap();
        let uavs = host
            .dispatch(
                &root,
                &pso,
                &Dispatch {
                    roots: vec![(
                        0,
                        Root::Constants(vec![0; shader.user_data_dwords() as usize]),
                    )],
                    views,
                    samplers,
                    groups: [1, 1, 1],
                },
            )
            .unwrap();
        out.push((name, uavs[0].clone()));
    }
    out
}

/// R8-G1 (designs 214/219/221): a non-pixel `image_sample` carries no
/// derivative operands, and the host lowers it to `sampleLevel` with a
/// literal level 0 (lower.rs:12343-12347) - the accepted divergence from the
/// console's per-lane derivatives. The test above pins the derivative form:
/// 2 texels of the 64-texel face map to mip 1. This test moves the same face
/// coordinates and pins mip 0.
///
/// Design 221 asks for a 2D fixture with the mip-colour trick. The host's 2D
/// view (`View::Texture`) binds one mip only (host.rs:1359-1363); the
/// shortcut is chosen before the dimension is consulted, so the cube fixture
/// carries the same level decision. A 2D mip chain needs a `View`
/// extension (see the task report).
#[test]
fn guest_compute_sample_reads_mip_zero() {
    const SIZE: usize = 64;
    const MIPS: u16 = 7;
    // Face coordinates are [1, 2) (`cube_direction`) and the face is [0, 6).
    const CASES: [(f32, f32, f32); 3] = [(1.5, 1.5, 0.0), (1.25, 1.75, 2.0), (1.75, 1.25, 5.0)];
    let mut words = Vec::new();
    r8_prologue(&mut words);
    for (i, &(s, t, face)) in CASES.iter().enumerate() {
        for (reg, value) in [s, t, face].iter().enumerate() {
            words.extend(r8_v_mov(reg as u32, value.to_bits()));
        }
        words.extend(r8_mimg(0x20, 3)); // image_sample, dim CUBE
        words.extend(r8_store(10, i as u32 * 4));
    }
    words.push(0xBF81_0000); // s_endpgm
    let texels: Vec<_> = (0..6)
        .flat_map(|_| {
            (0..MIPS).flat_map(|mip| std::iter::repeat_n([f32::from(mip); 4], (SIZE >> mip).pow(2)))
        })
        .collect();
    let results = r8_run(
        words,
        16,
        &[
            View::Cube(SIZE as u32, MIPS, &texels),
            View::RawUav(CASES.len() as u32),
        ],
        &[r8_linear_sampler()],
    );
    if results.is_empty() {
        eprintln!("no SM 6.6 WARP or hardware device; R8-G1 skipped");
        return;
    }
    for (name, out) in results {
        let levels: Vec<_> = out.iter().copied().map(f32::from_bits).collect();
        assert_eq!(
            levels,
            vec![0.0f32; CASES.len()],
            "{name}: R8-G1: a non-pixel image_sample must read mip 0 (the accepted \
             divergence). The texture's red channel is the mip number, so a level \
             derived like the derivative form (a 2-texel footprint is mip 1 in the \
             test above) would show a nonzero colour"
        );
    }
}

/// R8-G2 (design 214): a `gather4_l` at a named level is four
/// `textureLoad`s at that level (lower.rs:12552-12621), each texel index
/// `clamp(floor(coord * size - 0.5) + k, 0, size - 1)` - the sampler's
/// address mode is not consulted. The four texels come back in the gather's
/// order: (u0,v1) (u1,v1) (u1,v0) (u0,v0), u0/u1 and v0/v1 the clamped
/// lower/upper corners. The 4x4 level-0 texture names each texel by its red
/// channel (x + 4y); the sampler's addresses are **WRAP**, so a gather that
/// consulted the sampler would wrap the out-of-range coordinates to other
/// texels, while an unclamped read would return zero.
#[test]
fn guest_named_gather_clamps_out_of_range_coordinates() {
    const SIZE: u32 = 4;
    // (u, v): the centre, past the right edge, and past the left/top edges.
    const CASES: [(f32, f32); 3] = [(0.5, 0.5), (1.25, 0.5), (-0.25, 1.25)];
    // Derived from the formula above (SOURCE-CONFIRMED behaviour, pinned
    // here; no GPU-run value was assumed beyond the texture data).
    const EXPECTED: [[f32; 4]; 3] = [
        [9.0, 10.0, 6.0, 5.0],
        [11.0, 11.0, 7.0, 7.0],
        [12.0, 12.0, 12.0, 12.0],
    ];
    let mut words = Vec::new();
    r8_prologue(&mut words);
    for (i, &(u, v)) in CASES.iter().enumerate() {
        for (reg, value) in [u, v, 0.0].iter().enumerate() {
            words.extend(r8_v_mov(reg as u32, value.to_bits()));
        }
        words.extend(r8_mimg(0x44, 1)); // image_gather4_l, dim 2D
        for k in 0..4u32 {
            words.extend(r8_store(10 + k, i as u32 * 16 + k * 4));
        }
    }
    words.push(0xBF81_0000); // s_endpgm
    let texels: Vec<_> = (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = (i % SIZE, i / SIZE);
            [x as f32 + 4.0 * y as f32, 0.0, 0.0, 0.0]
        })
        .collect();
    let results = r8_run(
        words,
        16,
        &[
            View::Texture(SIZE, SIZE, &texels),
            View::RawUav(CASES.len() as u32 * 4),
        ],
        &[r8_wrap_sampler()],
    );
    if results.is_empty() {
        eprintln!("no SM 6.6 WARP or hardware device; R8-G2 clamp pin skipped");
        return;
    }
    for (name, out) in results {
        let measured: Vec<_> = out.iter().copied().map(f32::from_bits).collect();
        for (i, expected) in EXPECTED.iter().enumerate() {
            assert_eq!(
                &measured[i * 4..i * 4 + 4],
                expected.as_slice(),
                "{name}: R8-G2 case {i} (u, v = {:?}): the four gathered texels must be \
                 the level's clamped corners in gather order",
                CASES[i]
            );
        }
    }
}

/// R8-G2 (design 214) fractional levels: the named level is `max(level, 0)`
/// rounded to nearest, then cast to the level index (lower.rs:12573-12579),
/// so 0.6 and 1.4 both become level 1. This fixture has one mip: what an
/// absent level reads is the driver's answer, recorded below and not pinned
/// (expected value UNKNOWN until the first GPU run). What the fixture can
/// still decide is the rounding direction: a lowering that truncated the
/// level would read the mip-0 quadrant for 0.6 (and 0.6 and 1.4 would
/// differ). The decisive colour pin (level 1's colour) needs a 2D mip chain,
/// which `View::Texture` cannot bind (host.rs:1359-1363).
#[test]
fn guest_named_gather_rounds_fractional_levels() {
    const SIZE: u32 = 4;
    // (u, v, level): -0.5 is clamped to 0 and 0.4 rounds down (both mip 0);
    // 0.6 and 1.4 both round to mip 1.
    const CASES: [(f32, f32, f32); 5] = [
        (0.5, 0.5, 0.0),
        (0.5, 0.5, -0.5),
        (0.5, 0.5, 0.4),
        (0.5, 0.5, 0.6),
        (0.5, 0.5, 1.4),
    ];
    // The mip-0 quadrant at (0.5, 0.5) of the level-0 texture below.
    let quad = [9.0f32, 10.0, 6.0, 5.0];
    let mut words = Vec::new();
    r8_prologue(&mut words);
    for (i, &(u, v, level)) in CASES.iter().enumerate() {
        for (reg, value) in [u, v, level].iter().enumerate() {
            words.extend(r8_v_mov(reg as u32, value.to_bits()));
        }
        words.extend(r8_mimg(0x44, 1)); // image_gather4_l, dim 2D
        for k in 0..4u32 {
            words.extend(r8_store(10 + k, i as u32 * 16 + k * 4));
        }
    }
    words.push(0xBF81_0000); // s_endpgm
    let texels: Vec<_> = (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = (i % SIZE, i / SIZE);
            [x as f32 + 4.0 * y as f32, 0.0, 0.0, 0.0]
        })
        .collect();
    let results = r8_run(
        words,
        16,
        &[
            View::Texture(SIZE, SIZE, &texels),
            View::RawUav(CASES.len() as u32 * 4),
        ],
        &[r8_wrap_sampler()],
    );
    if results.is_empty() {
        eprintln!("no SM 6.6 WARP or hardware device; R8-G2 fractional-level pin skipped");
        return;
    }
    for (name, out) in results {
        let measured: Vec<_> = out.iter().copied().map(f32::from_bits).collect();
        let zero_level = &measured[0..4]; // level 0.0
        let negative = &measured[4..8]; // level -0.5, clamped to 0
        let rounded_down = &measured[8..12]; // level 0.4 rounds to 0
        let six = &measured[12..16]; // level 0.6 rounds to 1 (absent)
        let fourteen = &measured[16..20]; // level 1.4 rounds to 1 (absent)
        assert_eq!(
            zero_level,
            quad.as_slice(),
            "{name}: R8-G2: level 0.0 must read the mip-0 quadrant"
        );
        assert_eq!(
            negative,
            quad.as_slice(),
            "{name}: R8-G2: level -0.5 must be clamped to level 0 (max(level, 0))"
        );
        assert_eq!(
            rounded_down,
            quad.as_slice(),
            "{name}: R8-G2: level 0.4 must round down to mip 0 in this one-mip fixture"
        );
        eprintln!(
            "{name}: R8-G2 fractional levels: measured 0.6 -> {:?}, 1.4 -> {:?} \
             (mip 1 is absent in this one-mip fixture)",
            six, fourteen
        );
        assert_eq!(
            six, fourteen,
            "{name}: R8-G2: 0.6 and 1.4 must round to the same level (1); different \
             four-texel results mean the level was not rounded the same way"
        );
        assert_ne!(
            six,
            quad.as_slice(),
            "{name}: R8-G2: level 0.6 must round up to the absent mip 1; reading the \
             mip-0 quadrant would mean the level was truncated or ignored"
        );
    }
}

/// R8-G4 (design 214): a cube sample with explicit gradients takes its level
/// from the longer screen axis alone (lower.rs:12395-12435: the two footprint
/// lengths, their maximum, `log2(longer * width)`, one `sampleLevel`; no
/// anisotropic taps). With an 8-tap anisotropic sampler and a 4:1 footprint
/// the longer axis is 4 texels, so the emitted level is log2(4) = 2 while
/// the 1-texel minor axis is filtered at mip 2 instead of mip 0 - the
/// documented unfiltered minor axis. The red channel is the mip number and
/// every level is a power of two, so the read value names the level exactly
/// (the trilinear weight is 0 at an integral level).
#[test]
fn guest_anisotropic_cube_sample_takes_the_longer_axis() {
    const SIZE: usize = 64;
    const MIPS: u16 = 7;
    // (d(face s)/dx, d(face t)/dx, d(face s)/dy, d(face t)/dy) in face units,
    // and the longer axis's level in texels: 4 -> 2, 8 -> 3, 16 -> 4.
    const CASES: [(f32, f32, f32, f32); 4] = [
        // 4:1 along the s axis: 4 texels long, 1 texel tall.
        (0.0625, 0.0, 0.0, 0.015625),
        // 4:1 along the t axis.
        (0.015625, 0.0, 0.0, 0.0625),
        // 8:2 along the s axis: 8 texels long, 2 texels tall.
        (0.125, 0.0, 0.0, 0.03125),
        // 1:1, 16 texels: the isotropic control (the test above reads mip 4).
        (0.25, 0.0, 0.0, 0.25),
    ];
    const EXPECTED: [f32; 4] = [2.0, 2.0, 3.0, 4.0];
    let mut words = Vec::new();
    r8_prologue(&mut words);
    for (i, &(d00, d01, d10, d11)) in CASES.iter().enumerate() {
        for (reg, value) in [d00, d01, d10, d11, 1.5, 1.5, 0.0].iter().enumerate() {
            words.extend(r8_v_mov(reg as u32, value.to_bits()));
        }
        words.extend(r8_mimg(0x22, 3)); // image_sample_d, dim CUBE
        words.extend(r8_store(10, i as u32 * 4));
    }
    words.push(0xBF81_0000); // s_endpgm
    let texels: Vec<_> = (0..6)
        .flat_map(|_| {
            (0..MIPS).flat_map(|mip| std::iter::repeat_n([f32::from(mip); 4], (SIZE >> mip).pow(2)))
        })
        .collect();
    let results = r8_run(
        words,
        16,
        &[
            View::Cube(SIZE as u32, MIPS, &texels),
            View::RawUav(CASES.len() as u32),
        ],
        &[r8_anisotropic_sampler()],
    );
    if results.is_empty() {
        eprintln!("no SM 6.6 WARP or hardware device; R8-G4 skipped");
        return;
    }
    for (name, out) in results {
        let levels: Vec<_> = out.iter().copied().map(f32::from_bits).collect();
        assert_eq!(
            levels,
            EXPECTED.to_vec(),
            "{name}: R8-G4: the longer axis must decide the level (MaxAnisotropy 8, \
             4:1 and 8:2 footprints). A minor-axis mip (1 or 2 here) would mean the \
             sampler's anisotropy was replaced by per-axis levels; no anisotropic taps \
             are emitted, so the 1-2 texel minor axis is filtered at the longer axis's \
             level"
        );
    }
}
