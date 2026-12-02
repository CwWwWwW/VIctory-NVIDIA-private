//! Link oversized mesh output signatures against the paired pixel program.
//! Do this after translating the original exports. Their half packing and all
//! root bindings are then identical for every use of the same title shader.
use super::{
    HostShader,
    container::{self, SigElement},
    shader::Shader,
};
use crate::dxbc::u32_at;
use crate::{Container, FourCC, ShaderError};

/// Enable linking for oversized mesh shaders. On by default since design 183: the design-179
/// removal was re-investigated (`docs/research/mesh-link-investigation.md`) and the linked path had
/// never actually run in that arm - no linked PSO was created, the depth-only line was a library
/// load, and the removal matches the open world-load class. With the fix (a mesh is only linked
/// when its pixel program is present, and the created variant is logged and named) the switch-on
/// runs `linkfix-1` created the linked pair twice and stayed clean, and two default-on runs
/// (`linkdef-1/2`) confirm the default before this line was finalised. `VICTORY_MESH_LINK=0` is the
/// documented control.
pub fn mesh_link_enabled() -> bool {
    std::env::var_os("VICTORY_MESH_LINK").is_none_or(|v| v != "0")
}

/// Whether a translated mesh template needs its pixel signature before PSO creation.
pub fn mesh_requires_link(dxil: &[u8]) -> Result<bool, ShaderError> {
    let c = Container::parse(dxil)?;
    let p = c
        .part(FourCC::PSV0)
        .ok_or(ShaderError::Malformed("missing mesh PSV"))?
        .data;
    let limits = u32_at(p, 16)?;
    let bytes = |tag, limit: u32| -> Result<u64, ShaderError> {
        let Some(part) = c.part(tag) else {
            return Ok(0);
        };
        let data = part.data;
        let count = u32_at(data, 0)? as usize;
        let start = u32_at(data, 4)? as usize;
        let rows = data
            .get(start..)
            .and_then(|s| s.get(..count.checked_mul(32)?))
            .ok_or(ShaderError::Malformed("truncated mesh signature"))?;
        let scalars: u64 = rows
            .chunks_exact(32)
            .map(|r| u64::from(r[24].count_ones()))
            .sum();
        Ok(4 * scalars * u64::from(limit).next_multiple_of(32))
    };
    Ok(
        bytes(FourCC::OSG1, limits & 0xffff)? + bytes(FourCC::PSG1, limits >> 16)?
            > container::MESH_OUTPUT_LIMIT,
    )
}

/// Materialize the mesh variant for a specific translated pixel shader, or a depth-only draw.
pub fn link_mesh(source: &[u8], pixel: Option<&[u8]>) -> Result<HostShader, ShaderError> {
    let mut inputs = Vec::new();
    if let Some(pixel) = pixel {
        let c = Container::parse(pixel)?;
        if let Some(part) = c.part(FourCC::ISG1) {
            inputs = super::signature(part.data)?;
            let base = u32_at(part.data, 4)? as usize;
            for (i, input) in inputs.iter_mut().enumerate() {
                input.usage = part.data[base + i * 32 + 25] >> input.col;
            }
        }
    }
    let linked = scoped_translate(source, inputs)?;
    if mesh_requires_link(&linked.dxil)? {
        return Err(ShaderError::Unsupported {
            offset: 0,
            what: "live mesh outputs exceed the 32 KiB limit",
        });
    }
    Ok(linked)
}

// Lowering may retry with a different control-flow form. Keep the requested
// linkage across those attempts, restoring the caller's context on unwind.
thread_local! {
    static INPUTS: std::cell::RefCell<Option<Vec<SigElement>>> = const { std::cell::RefCell::new(None) };
}
fn scoped_translate(source: &[u8], inputs: Vec<SigElement>) -> Result<HostShader, ShaderError> {
    struct Restore(Option<Vec<SigElement>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            INPUTS.set(self.0.take());
        }
    }
    let _restore = Restore(INPUTS.replace(Some(inputs)));
    super::translate(source)
}

/// Remove unread generic inputs and narrow the remaining declarations to their
/// live prefix, exactly as on the producing mesh stage.
pub fn link_pixel(source: &[u8]) -> Result<HostShader, ShaderError> {
    scoped_translate(source, Vec::new())
}

pub(super) fn apply(shader: &mut Shader) {
    INPUTS.with_borrow(|scope| {
        let Some(inputs) = scope else { return };
        if shader.pixel {
            let mut map = Vec::with_capacity(shader.inputs.len());
            let mut next = 0;
            shader.inputs.retain_mut(|i| {
                if i.kind == 0 {
                    i.cols = i.cols.min((8 - i.usage.leading_zeros()) as u8);
                }
                let keep = i.cols != 0;
                map.push(keep.then_some((next, i.cols)));
                next += u32::from(keep);
                keep
            });
            shader.m.link_signature_ops(&[], &[], &map);
        } else if shader.mesh.is_some() {
            link_outputs(shader, inputs);
        }
    });
}

fn link_outputs(shader: &mut Shader, inputs: &[SigElement]) {
    let prune = |outputs: &mut Vec<SigElement>| {
        let mut map = Vec::with_capacity(outputs.len());
        let mut next = 0;
        outputs.retain_mut(|o| {
            if o.kind == 0 {
                let used = inputs
                    .iter()
                    .filter(|i| {
                        i.kind == 0 && i.index == o.index && i.name.eq_ignore_ascii_case(&o.name)
                    })
                    .map(|i| i.usage)
                    .fold(0u8, |a, b| a | b);
                o.cols = o.cols.min((8 - used.leading_zeros()) as u8);
                o.usage &= ((1u16 << o.cols) - 1) as u8;
            }
            let keep = o.cols != 0;
            map.push(keep.then_some((next, o.cols)));
            next += u32::from(keep);
            keep
        });
        map
    };
    let vertex = prune(&mut shader.outputs);
    let primitive = prune(&mut shader.prims);
    shader.m.link_signature_ops(&vertex, &primitive, &[]);
}

#[cfg(test)]
mod tests {
    //! Deterministic tests for the mesh link path (docs/research/mesh-link-investigation.md
    //! section 6.2, tests 1-3 there plus the depth-only wire form its fix relies on). No title
    //! bytes, no saved corpus, no GDK, no file system and no device: the translated container is
    //! pinned from the writer's helpers (emit/container.rs build/psv/signature and the calibrated
    //! mesh_output_bytes), and the console source is a hand-written synthetic container (an
    //! XDAT index over one raw FSSM mesh record, the layout native.rs's module docs describe) so
    //! emit::translate runs the real lowering path.
    use crate::ShaderError;
    use crate::dxbc::{Container, FourCC, u32_at};
    use crate::emit::container::{
        MESH_OUTPUT_LIMIT, Psv, SigElement, mesh_output_bytes, psv, signature,
    };
    use crate::emit::shader::Mesh;
    use crate::emit::{
        HostShader, link_mesh, mesh_requires_link, signature as parse_signature, translate,
    };

    /// RECORDED (gdkx-residual-decisions.md:256-262, quoted in mesh-link-investigation.md:73-75):
    /// the one over-limit mesh program of the saved corpus has 68 components at 128 threads and
    /// 128/128 maxima - the title's genuine shape this fixture reproduces.
    const THREADS: u32 = 128;
    const MAX_VERTICES: u32 = 128;
    const MAX_PRIMITIVES: u32 = 128;

    /// One signature row as the container writer declares it.
    fn element(name: &str, index: u32, kind: u8, row: u32, cols: u8) -> SigElement {
        SigElement {
            name: name.into(),
            index,
            kind,
            comp: 9,
            interp: 0,
            row: Some(row),
            col: 0,
            cols,
            usage: 0,
            half: false,
        }
    }

    /// A pixel input row; usage names the component channels the pixel reads.
    fn pixel_input(name: &str, index: u32, row: u32, cols: u8, usage: u8) -> SigElement {
        SigElement {
            usage,
            ..element(name, index, 0, row, cols)
        }
    }

    /// DERIVED (mesh-link-investigation.md section 6.2.1): the title's over-limit shape, 22
    /// OSG1 elements and 68 components (SV_Position plus twenty 3-component and one
    /// 4-component TEXCOORD), so mesh_output_bytes is 4 * 68 * 128 = 34,816 at the maxima above.
    /// Re-read for this fixture from the saved corpus (read-only, in memory, no bytes kept): the
    /// real 72da0ba1efaec1e0.mesh carries OSG1 22 elements / 68 components and a PSV 128/128, and
    /// its emitted .dxil keeps the same 22/68 - the shape and the 34,816-byte budget are the real
    /// program's, not an invented pair of numbers. (The real rows pack 22 elements into 20
    /// registers; the fixture gives each element its own row, which the budget does not read.)
    fn title_mesh_outputs() -> Vec<SigElement> {
        let mut outputs = vec![element("SV_Position", 0, 3, 0, 4)];
        for index in 0..20 {
            outputs.push(element("TEXCOORD", index, 0, index + 1, 3));
        }
        outputs.push(element("TEXCOORD", 20, 0, 21, 4));
        outputs
    }

    /// The same shape at any vertex-output component total: SV_Position (4) plus
    /// four-component TEXCOORD rows. Every budget is a multiple of 4 * ALIGN32(n), which is
    /// 128 bytes and, at the 128/128 maxima, 512 bytes.
    fn outputs_of_components(components: u32) -> Vec<SigElement> {
        let mut outputs = vec![element("SV_Position", 0, 3, 0, 4)];
        let mut left = components - 4;
        let mut row = 1;
        let mut index = 0;
        while left > 0 {
            let cols = left.min(4) as u8;
            outputs.push(element("TEXCOORD", index, 0, row, cols));
            left -= u32::from(cols);
            row += 1;
            index += 1;
        }
        outputs
    }

    /// SOURCE-CONFIRMED (emit/container.rs:psv, Psv.mesh): a mesh PSV0 carrying the group's
    /// thread count at runtime-info offset 36 and the declared maxima at offset 12.
    fn mesh_psv(max_vertices: u32, max_primitives: u32) -> Vec<u8> {
        psv(&Psv {
            stage: 13,
            flag: true,
            inputs: &[],
            outputs: &[],
            prims: &[],
            mesh: Some((
                Mesh {
                    max_vertices,
                    max_primitives,
                    topology: 2,
                },
                0,
            )),
            geometry: None,
            bindings: &[],
            threads: [THREADS, 1, 1],
            wave_size: None,
        })
    }

    /// The shape of a translated mesh container: the writer's OSG1/PSG1 and a mesh PSV0.
    /// mesh_requires_link reads only those parts (emit/mesh_link.rs:mesh_requires_link).
    fn translated_container(
        outputs: &[SigElement],
        prims: &[SigElement],
        max_vertices: u32,
        max_primitives: u32,
    ) -> Vec<u8> {
        let osg1 = signature(outputs, false);
        let psg1 = signature(prims, false);
        let psv0 = mesh_psv(max_vertices, max_primitives);
        crate::emit::container::build(&[
            (b"OSG1", osg1.as_slice()),
            (b"PSG1", psg1.as_slice()),
            (b"PSV0", psv0.as_slice()),
        ])
    }

    /// A translated pixel container carrying ISG1. link_mesh reads the pixel's input signature
    /// and does not translate it (emit/mesh_link.rs:link_mesh), so no pixel code is needed here.
    fn pixel_container(inputs: &[SigElement]) -> Vec<u8> {
        let isg1 = signature(inputs, true);
        crate::dxbc::build(&[(FourCC::ISG1, isg1.as_slice())])
    }

    /// A console mesh container: an XDAT index over one raw (kind 0x0c) FSSM blob, as
    /// native.rs's module docs lay it out (FSSM magic/version/payload size; payload = u64 slot
    /// count then u64 slot record offsets, then a 0x54-byte record with the payload-relative code
    /// offset/size, flags at +0x14 and VGPRs at +0x50; the mesh stage data follows and holds the
    /// thread count and maxima at +0x448). The offsets were re-checked against the saved corpus
    /// (read-only, in memory, no bytes kept): 72da0ba1efaec1e0.mesh has XDAT at +0x18 with the
    /// 0x24 marker, a kind-0x0d XBCH entry over an FSSM whose mesh record sits at a payload-relative
    /// offset, and stage data holding 128/128/128 at +0x448. The code is hand-written GFX10 with the
    /// same shape as emit::tests::triangle_mesh_to: v4..v7 = 1.0, v9 = triangle (0, 1, 2), exp prim,
    /// exp pos0, s_endpgm.
    fn console_mesh_container(
        outputs: &[SigElement],
        max_vertices: u32,
        max_primitives: u32,
    ) -> Vec<u8> {
        const ABSENT: u64 = 0xDEAD_BEEF_DEAD_BEEF;
        const RECORD: usize = 0x54;
        // Stage data through the mesh limits word at +0x448.
        const STAGE: usize = 0x450;
        let prim = (1u32 << 10) | (2u32 << 20);
        let words = [
            0x7E08_02F2u32, // v_mov_b32 v4, 1.0
            0x7E0A_02F2,    // v_mov_b32 v5, 1.0
            0x7E0C_02F2,    // v_mov_b32 v6, 1.0
            0x7E0E_02F2,    // v_mov_b32 v7, 1.0
            0x7E12_02FF,    // v_mov_b32 v9, prim
            prim,
            0xF800_0941, // exp prim v9, off, off, off done
            0x0000_0009,
            0xF800_08CF, // exp pos0 v4, v5, v6, v7 done
            0x0706_0504,
            0xBF81_0000, // s_endpgm
        ];
        let code: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        // The payload slot table: u64 graphics slot count, then the record offsets (LS, HS, ES,
        // GS, VS, PS at 0x08..0x30, mesh at 0x48, compute at 0x60; absent = 0xDEADBEEF...).
        let record_at = 0x68usize;
        let stage_at = record_at + RECORD;
        let code_at = stage_at + STAGE;
        let mut payload = vec![0u8; record_at];
        payload[0..8].copy_from_slice(&6u64.to_le_bytes());
        for slot in [0x08usize, 0x10, 0x18, 0x20, 0x28, 0x30, 0x60] {
            payload[slot..slot + 8].copy_from_slice(&ABSENT.to_le_bytes());
        }
        payload[0x48..0x50].copy_from_slice(&(record_at as u64).to_le_bytes());
        payload.resize(record_at + RECORD, 0);
        payload[record_at..record_at + 8].copy_from_slice(&(code_at as u64).to_le_bytes());
        payload[record_at + 8..record_at + 16]
            .copy_from_slice(&(code.len() as u64).to_le_bytes());
        // Record flags: bit 5 wave32 (else wave64).
        payload[record_at + 0x14..record_at + 0x18].copy_from_slice(&(1u32 << 5).to_le_bytes());
        payload[record_at + 0x50..record_at + 0x54].copy_from_slice(&16u32.to_le_bytes());
        payload.resize(stage_at + STAGE, 0);
        let info = stage_at + 0x448;
        payload[info..info + 2].copy_from_slice(&(THREADS as u16).to_le_bytes());
        payload[info + 2..info + 4].copy_from_slice(&(max_vertices as u16).to_le_bytes());
        payload[info + 4..info + 6].copy_from_slice(&(max_primitives as u16).to_le_bytes());
        payload[info + 7] = 2; // output topology: triangles
        payload.extend_from_slice(&code);
        let mut fssm = b"FSSM".to_vec();
        fssm.extend_from_slice(&0x101u32.to_le_bytes());
        fssm.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        fssm.extend_from_slice(&payload);
        // XDAT: magic at +0x18, u32 entry count, u32 0x24, then per entry kind/offset/size; the
        // one 12-byte entry puts the blob at +0x30.
        let mut native = vec![0u8; 0x18];
        native.extend_from_slice(b"XDAT");
        native.extend_from_slice(&1u32.to_le_bytes());
        native.extend_from_slice(&0x24u32.to_le_bytes());
        native.extend_from_slice(&0x0cu32.to_le_bytes());
        native.extend_from_slice(&0x30u32.to_le_bytes());
        native.extend_from_slice(&(fssm.len() as u32).to_le_bytes());
        native.extend_from_slice(&fssm);
        let osg1 = signature(outputs, false);
        let psv0 = mesh_psv(max_vertices, max_primitives);
        crate::dxbc::build(&[
            (FourCC::DXIL, native.as_slice()),
            (FourCC::OSG1, osg1.as_slice()),
            (FourCC::PSV0, psv0.as_slice()),
        ])
    }

    /// The calibrated budget formula (emit/container.rs:mesh_output_bytes) against the 32 KiB
    /// host limit (emit/container.rs:MESH_OUTPUT_LIMIT): the title's 34,816-byte mesh needs
    /// linking, the corpus's 31,744-byte next-largest does not, and exactly the limit is not over.
    #[test]
    fn the_mesh_output_budget_pins_the_32_kib_boundary() {
        // PINNED: the D3D12 mesh output limit the model is measured against.
        let limit = MESH_OUTPUT_LIMIT;
        assert_eq!(limit, 32 * 1024);
        let title = title_mesh_outputs();
        assert_eq!(title.len(), 22);
        let components: u32 = title.iter().map(|e| u32::from(e.cols)).sum();
        assert_eq!(components, 68);
        assert_eq!(
            mesh_output_bytes(&title, &[], MAX_VERTICES, MAX_PRIMITIVES),
            34_816
        );
        assert!(
            mesh_requires_link(&translated_container(
                &title,
                &[],
                MAX_VERTICES,
                MAX_PRIMITIVES
            ))
            .unwrap()
        );

        // RECORDED (gdkx-residual-decisions.md:256-262): the next-largest mesh program of the
        // saved corpus is 31,744 bytes, below the limit.
        let next = outputs_of_components(62);
        assert_eq!(
            mesh_output_bytes(&next, &[], MAX_VERTICES, MAX_PRIMITIVES),
            31_744
        );
        assert!(
            !mesh_requires_link(&translated_container(
                &next,
                &[],
                MAX_VERTICES,
                MAX_PRIMITIVES
            ))
            .unwrap()
        );

        // The check is strictly greater-than (emit/mesh_link.rs:mesh_requires_link), so a budget
        // of exactly the limit is not over it. Every budget is 4 * scalars * ALIGN32(n), a multiple
        // of 128 bytes, so 32,769 cannot be a budget at all: the pair pinning the boundary is
        // 32,768 (fits) and, at the 128/128 maxima, the next step of 512 bytes, 33,280 (over).
        let at_limit = outputs_of_components(64);
        assert_eq!(
            mesh_output_bytes(&at_limit, &[], MAX_VERTICES, MAX_PRIMITIVES),
            32_768
        );
        assert!(
            !mesh_requires_link(&translated_container(
                &at_limit,
                &[],
                MAX_VERTICES,
                MAX_PRIMITIVES
            ))
            .unwrap()
        );
        let over = outputs_of_components(65);
        assert_eq!(
            mesh_output_bytes(&over, &[], MAX_VERTICES, MAX_PRIMITIVES),
            33_280
        );
        assert!(
            mesh_requires_link(&translated_container(
                &over,
                &[],
                MAX_VERTICES,
                MAX_PRIMITIVES
            ))
            .unwrap()
        );
    }

    /// mesh-link-investigation.md section 6.2.2: the depth-only link of the translated
    /// 34,816-byte mesh drops every generic output (emit/mesh_link.rs:link_outputs), keeps
    /// SV_Position and the declared 128/128 maxima, and is then under the limit.
    #[test]
    fn the_depth_only_link_prunes_every_generic_output_and_keeps_the_limits() {
        let source = console_mesh_container(&title_mesh_outputs(), MAX_VERTICES, MAX_PRIMITIVES);
        let unlinked = translate(&source).expect("the over-limit mesh template translates");
        assert!(mesh_requires_link(&unlinked.dxil).unwrap());
        let unlinked_container = Container::parse(&unlinked.dxil).unwrap();
        let unlinked_outputs =
            parse_signature(unlinked_container.part(FourCC::OSG1).unwrap().data).unwrap();
        assert_eq!(unlinked_outputs.len(), 22);
        assert_eq!(
            unlinked_outputs
                .iter()
                .map(|e| u32::from(e.cols))
                .sum::<u32>(),
            68
        );
        assert_eq!(
            mesh_output_bytes(&unlinked_outputs, &[], MAX_VERTICES, MAX_PRIMITIVES),
            34_816
        );

        let linked = link_mesh(&source, None).expect("a depth-only link");
        assert!(!mesh_requires_link(&linked.dxil).unwrap());
        let linked_container = Container::parse(&linked.dxil).unwrap();
        let osg1 = parse_signature(linked_container.part(FourCC::OSG1).unwrap().data).unwrap();
        assert_eq!(osg1.len(), 1, "no generic output remains: {osg1:?}");
        assert_eq!(osg1[0].name.as_str(), "SV_Position");
        assert_eq!((osg1[0].kind, osg1[0].cols), (3, 4));
        assert_eq!(
            mesh_output_bytes(&osg1, &[], MAX_VERTICES, MAX_PRIMITIVES),
            2_048
        );
        let psg1 = parse_signature(linked_container.part(FourCC::PSG1).unwrap().data).unwrap();
        assert!(psg1.is_empty());
        // The link prunes outputs only: the group shape the PSV declares is untouched.
        let psv0 = linked_container.part(FourCC::PSV0).unwrap().data;
        assert_eq!(
            u32_at(psv0, 16).unwrap(),
            MAX_VERTICES | (MAX_PRIMITIVES << 16)
        );
    }

    /// mesh-link-investigation.md section 6.2.3: a pixel that reads TEXCOORD0.xyz and
    /// TEXCOORD1.xy narrows the linked mesh to those live components plus SV_Position; a pixel
    /// that reads every component leaves the form over the limit and the recorded refusal fires
    /// (the D3 pin, emit/mesh_link.rs:link_mesh).
    #[test]
    fn the_pixel_link_keeps_only_the_read_components_and_a_full_read_is_refused() {
        let source = console_mesh_container(&title_mesh_outputs(), MAX_VERTICES, MAX_PRIMITIVES);
        let pixel = pixel_container(&[
            pixel_input("TEXCOORD", 0, 0, 3, 0b101),
            pixel_input("TEXCOORD", 1, 1, 2, 0b11),
        ]);
        let linked = link_mesh(&source, Some(pixel.as_slice())).expect("a pixel-paired link");
        assert!(!mesh_requires_link(&linked.dxil).unwrap());
        let linked_container = Container::parse(&linked.dxil).unwrap();
        let osg1 = parse_signature(linked_container.part(FourCC::OSG1).unwrap().data).unwrap();
        assert_eq!(osg1.len(), 3, "{osg1:?}");
        let position = osg1.iter().find(|e| e.kind == 3).expect("SV_Position");
        assert_eq!((position.name.as_str(), position.cols), ("SV_Position", 4));
        let texcoord0 = osg1
            .iter()
            .find(|e| e.kind == 0 && e.index == 0)
            .expect("TEXCOORD0");
        assert_eq!((texcoord0.name.as_str(), texcoord0.cols), ("TEXCOORD", 3));
        let texcoord1 = osg1
            .iter()
            .find(|e| e.kind == 0 && e.index == 1)
            .expect("TEXCOORD1");
        assert_eq!(texcoord1.cols, 2);
        let components: u32 = osg1.iter().map(|e| u32::from(e.cols)).sum();
        assert_eq!(components, 9, "4 + 3 + 2 live components");
        assert_eq!(
            mesh_output_bytes(&osg1, &[], MAX_VERTICES, MAX_PRIMITIVES),
            4_608
        );
        let psv0 = linked_container.part(FourCC::PSV0).unwrap().data;
        assert_eq!(
            u32_at(psv0, 16).unwrap(),
            MAX_VERTICES | (MAX_PRIMITIVES << 16)
        );

        // A pixel reading every generic component cannot narrow anything: all 68 components
        // survive, the linked form is still over 32 KiB, and the link must refuse with the
        // recorded message.
        let all: Vec<SigElement> = title_mesh_outputs()
            .into_iter()
            .filter(|e| e.kind == 0)
            .map(|mut e| {
                e.usage = (1u8 << e.cols) - 1;
                e
            })
            .collect();
        let pixel = pixel_container(&all);
        match link_mesh(&source, Some(pixel.as_slice())).unwrap_err() {
            ShaderError::Unsupported { what, .. } => {
                assert_eq!(what, "live mesh outputs exceed the 32 KiB limit")
            }
            other => panic!("the full-read pixel must be refused, got {other:?}"),
        }
    }

    /// The GPU pipeline hands link_mesh an optional linked pixel
    /// (victory-gpu/src/shader_cache.rs:340) and the offline check calls it with None
    /// (apps/victory/src/translate.rs:881). Pin that public wire shape and that the depth-only
    /// form takes no pixel part: with no pixel container and with a pixel container that
    /// declares no ISG1, the result is the same.
    #[test]
    fn the_depth_only_wire_form_takes_no_pixel_part() {
        let wire: fn(&[u8], Option<&[u8]>) -> Result<HostShader, ShaderError> = link_mesh;
        let source = console_mesh_container(&title_mesh_outputs(), MAX_VERTICES, MAX_PRIMITIVES);
        let depth_only = wire(&source, None).expect("no pixel container is needed");
        assert!(!mesh_requires_link(&depth_only.dxil).unwrap());
        let empty_pixel = pixel_container(&[]);
        let with_empty_pixel =
            link_mesh(&source, Some(empty_pixel.as_slice())).expect("a pixel signature with no inputs");
        assert_eq!(depth_only.dxil, with_empty_pixel.dxil);
        let parsed = Container::parse(&with_empty_pixel.dxil).unwrap();
        let osg1 = parse_signature(parsed.part(FourCC::OSG1).unwrap().data).unwrap();
        assert!(
            osg1.iter().all(|e| e.kind != 0),
            "no generic outputs: {osg1:?}"
        );
    }
}
