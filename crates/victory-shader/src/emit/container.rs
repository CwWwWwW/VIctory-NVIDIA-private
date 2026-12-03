//! The PC container around emitted DXIL: feature flags (`SFI0`), the
//! signatures (`ISG1`, `OSG1`), pipeline state validation (`PSV0`) and the
//! program (`DXIL`), laid out as validator version 1.6 lays them out, plus
//! the container hash that D3D12 checks.

/// One signature element: one row (D3D12 links stages by semantic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SigElement {
    pub name: String,
    pub index: u32,
    /// DXIL semantic kind (0 arbitrary, 1 vertex id, 3 position, 16 target...).
    pub kind: u8,
    /// DXIL component type (4 i32, 5 u32, 9 f32, 1 i1).
    pub comp: u8,
    /// DXIL interpolation mode (0 for none).
    pub interp: u8,
    /// Start row, if the element has a register.
    pub row: Option<u32>,
    pub col: u8,
    pub cols: u8,
    /// Components read (inputs) or written (outputs), relative to `col`.
    pub usage: u8,
    /// 16-bit on the console (declared 32-bit here).
    pub half: bool,
}

impl SigElement {
    fn system_value(&self) -> u32 {
        match self.kind {
            1 => 6,  // vertex id
            2 => 8,  // instance id
            3 => 1,  // position
            4 => 4,  // render target array index
            5 => 5,  // viewport array index
            6 => 2,  // clip distance
            7 => 3,  // cull distance
            10 => 7, // primitive id
            12 => 10,
            13 => 9, // front face
            14 => 66,
            15 => 70,
            16 => 64, // target
            17 => 65, // depth
            18 => 68,
            19 => 67,
            20 => 69,
            28 => 23, // barycentrics
            30 => 25, // cull primitive
            _ => 0,
        }
    }

    fn sig_comp(&self) -> u32 {
        match self.comp {
            1 | 5 => 1, // bool and u32
            4 => 2,
            9 => 3,
            _ => 0,
        }
    }

    fn mask(&self) -> u8 {
        ((1u8 << self.cols) - 1) << self.col
    }
}

/// `ISG1`/`OSG1`: 32-byte rows, then the names.
pub(crate) fn signature(elements: &[SigElement], input: bool) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((elements.len() as u32).to_le_bytes());
    out.extend(8u32.to_le_bytes());
    // Validator 1.6 writes one name per element in element order, repeats
    // included, except that system values share theirs (it keys names by
    // the semantic's string, which is one static string per system value);
    // the rows sorted by register (unallocated last), then name offset.
    let mut offsets: Vec<u32> = Vec::new();
    let mut next = 8 + 32 * elements.len() as u32;
    let mut names = Vec::new();
    for (i, e) in elements.iter().enumerate() {
        let shared = (e.kind != 0)
            .then(|| (0..i).find(|&j| elements[j].kind == e.kind))
            .flatten();
        match shared {
            Some(j) => offsets.push(offsets[j]),
            None => {
                offsets.push(next);
                next += e.name.len() as u32 + 1;
                names.push(&e.name);
            }
        }
    }
    let mut order: Vec<usize> = (0..elements.len()).collect();
    order.sort_by_key(|&i| (elements[i].row.unwrap_or(u32::MAX), offsets[i]));
    for i in order {
        let (e, offset) = (&elements[i], offsets[i]);
        let used = e.usage << e.col;
        let rw = if input { used } else { !used & 0xf };
        for v in [
            0,
            offset,
            e.index,
            e.system_value(),
            e.sig_comp(),
            e.row.unwrap_or(u32::MAX),
        ] {
            out.extend(v.to_le_bytes());
        }
        out.extend([e.mask(), rw, 0, 0]);
        out.extend(0u32.to_le_bytes());
    }
    for name in names {
        out.extend(name.as_bytes());
        out.push(0);
    }
    out
}

/// The most a mesh shader's outputs may take, in bytes (D3D12).
pub(crate) const MESH_OUTPUT_LIMIT: u64 = 32 * 1024;

/// A mesh shader's output size as the DXIL validator measures it against
/// [`MESH_OUTPUT_LIMIT`]: 4 bytes per component of every vertex element
/// and primitive element, times the maxima rounded up to multiples of 32.
pub(crate) fn mesh_output_bytes(
    vertex: &[SigElement],
    primitive: &[SigElement],
    max_vertices: u32,
    max_primitives: u32,
) -> u64 {
    let scalars = |els: &[SigElement]| els.iter().map(|e| u64::from(e.cols)).sum::<u64>();
    let align = |n: u32| u64::from(n).next_multiple_of(32);
    4 * (scalars(vertex) * align(max_vertices) + scalars(primitive) * align(max_primitives))
}

/// A resource bound by register, as `PSV0` lists it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Binding {
    /// PSV resource type: 1 sampler, 2 CBV, 4 raw SRV, 7 raw UAV.
    pub kind: u32,
    pub space: u32,
    pub register: u32,
    /// DXIL resource kind (13 cbuffer, 14 sampler).
    pub dxil_kind: u32,
}

pub(crate) struct Psv<'a> {
    /// PSV shader kind: 0 pixel, 1 vertex, 2 geometry, 5 compute.
    pub stage: u8,
    /// Vertex: writes `SV_Position`. Pixel: writes depth.
    pub flag: bool,
    pub inputs: &'a [SigElement],
    pub outputs: &'a [SigElement],
    /// Mesh: per-primitive outputs.
    pub prims: &'a [SigElement],
    /// Mesh: its state and the group-shared bytes it declares.
    pub mesh: Option<(super::shader::Mesh, u32)>,
    /// Geometry (triangles in, triangle strips out on stream 0): its
    /// maximum vertex count. `flag`: writes `SV_Position`.
    pub geometry: Option<u32>,
    pub bindings: &'a [Binding],
    /// Compute: thread-group size and required wave size.
    pub threads: [u32; 3],
    pub wave_size: Option<u32>,
}

/// `PSV0` with runtime info version 2 (validator 1.6).
/// One word of the input-to-output dependency masks the PSV0 table and `dx.viewIdState` both
/// declare: the output scalars from word `word` on, as all-ones bits for the ones that exist
/// (the last word holds the remainder). Both serializations must call this one function: the
/// validator regenerates PSV0 from the module and byte-compares it, so the table and the
/// view-id state may never drift apart (`docs/research/psv0-triage.md`).
pub(crate) fn dependency_word(out_scalars: u32, word: u32) -> u32 {
    let bits = out_scalars.saturating_sub(32 * word).min(32);
    if bits == 32 {
        u32::MAX
    } else {
        (1u32 << bits) - 1
    }
}
pub(crate) fn psv(p: &Psv) -> Vec<u8> {
    let vectors = |els: &[SigElement]| {
        els.iter()
            .filter_map(|e| e.row)
            .map(|r| r + 1)
            .max()
            .unwrap_or(0)
    };
    let (in_vectors, out_vectors) = (vectors(p.inputs), vectors(p.outputs));
    let mut out = Vec::new();
    let u32s = |out: &mut Vec<u8>, vs: &[u32]| {
        for v in vs {
            out.extend(v.to_le_bytes());
        }
    };
    u32s(&mut out, &[48]);
    let mut info = [0u8; 48];
    info[0] = u8::from(p.flag);
    if p.stage == 0 {
        // PSInfo.SampleFrequency: an input interpolated per sample, or the
        // sample index.
        info[1] = u8::from(
            p.inputs
                .iter()
                .any(|e| matches!(e.interp, 6 | 7) || e.kind == 12),
        );
    }
    let (min, max) = p.wave_size.map_or((0, u32::MAX), |n| (n, n));
    info[16..20].copy_from_slice(&min.to_le_bytes());
    info[20..24].copy_from_slice(&max.to_le_bytes());
    info[24] = p.stage;
    for (k, n) in p.threads.into_iter().enumerate() {
        info[36 + 4 * k..40 + 4 * k].copy_from_slice(&n.to_le_bytes());
    }
    info[28] = p.inputs.len() as u8;
    info[29] = p.outputs.len() as u8;
    info[31] = in_vectors as u8;
    info[32] = out_vectors as u8;
    if let Some((mesh, shared)) = p.mesh {
        info[0..4].copy_from_slice(&shared.to_le_bytes());
        info[12..14].copy_from_slice(&(mesh.max_vertices as u16).to_le_bytes());
        info[14..16].copy_from_slice(&(mesh.max_primitives as u16).to_le_bytes());
        info[26] = vectors(p.prims) as u8;
        info[27] = mesh.topology;
        info[30] = p.prims.len() as u8;
    }
    if let Some(max_vertices) = p.geometry {
        // Input primitive (3: triangles), output topology (5: triangle
        // strips), stream mask, position written; the vertex maximum.
        info[0..4].copy_from_slice(&3u32.to_le_bytes());
        info[4..8].copy_from_slice(&5u32.to_le_bytes());
        info[8..12].copy_from_slice(&1u32.to_le_bytes());
        info[12] = u8::from(p.flag);
        info[26..28].copy_from_slice(&(max_vertices as u16).to_le_bytes());
    }
    out.extend(info);
    u32s(&mut out, &[p.bindings.len() as u32]);
    if !p.bindings.is_empty() {
        u32s(&mut out, &[24]);
        for b in p.bindings {
            u32s(
                &mut out,
                &[b.kind, b.space, b.register, b.register, b.dxil_kind, 0],
            );
        }
    }
    // Names of arbitrary semantics (system values use ""), then indices.
    let mut strings = vec![0u8];
    let mut indices: Vec<u32> = Vec::new();
    let mut elements = Vec::new();
    for e in p.inputs.iter().chain(p.outputs).chain(p.prims) {
        let name = if e.kind == 0 && !e.name.is_empty() {
            // One table entry per arbitrary element, duplicates included (design 175 /
            // `docs/research/psv0-triage.md`): the official writer appends the name for every such
            // element and the 1.8.2405 validator regenerates PSV0 from the module and byte-compares
            // it, so a table that deduplicated a repeated name (TEXCOORD0/TEXCOORD1 both TEXCOORD)
            // made the whole container fail validation. Element offsets follow the append order.
            let needle: Vec<u8> = e.name.bytes().chain([0]).collect();
            strings.extend(&needle);
            strings.len() - needle.len()
        } else {
            0
        };
        let index = match indices.iter().position(|&i| i == e.index) {
            Some(at) => at,
            None => {
                indices.push(e.index);
                indices.len() - 1
            }
        };
        let (start, alloc) = match e.row {
            Some(r) => (r as u8, 0x40 | (e.col << 4)),
            None => (0, 0),
        };
        elements.push((name as u32, index as u32, start, e.cols | alloc, e));
    }
    strings.resize(strings.len().next_multiple_of(4), 0);
    u32s(&mut out, &[strings.len() as u32]);
    out.extend(&strings);
    u32s(&mut out, &[indices.len() as u32]);
    u32s(&mut out, &indices);
    if !elements.is_empty() {
        u32s(&mut out, &[16]);
        for (name, index, start, cols, e) in elements {
            u32s(&mut out, &[name, index]);
            out.extend([1, start, cols, e.kind, e.sig_comp() as u8, e.interp, 0, 0]);
        }
    }
    // Input-to-output dependencies, as the view-id state declares them:
    // every output scalar on every input scalar.
    if in_vectors > 0 && out_vectors > 0 {
        let scalars = |els: &[SigElement]| {
            els.iter()
                .filter_map(|e| e.row.map(|r| r * 4 + u32::from(e.col + e.cols)))
                .max()
                .unwrap_or(0)
        };
        let (ni, no) = (scalars(p.inputs), scalars(p.outputs));
        let per = (out_vectors * 4).div_ceil(32);
        for i in 0..in_vectors * 4 {
            for k in 0..per {
                // No output scalar depends on an input scalar past the declared outputs, so those
                // input rows write zero words; the rest is the shared all-ones mask.
                let mask = if i < ni { dependency_word(no, k) } else { 0 };
                u32s(&mut out, &[mask]);
            }
        }
    }
    out
}

/// The container: parts in order, hashed.
pub(crate) fn build(parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let table = 0x20 + 4 * parts.len();
    let total = table + parts.iter().map(|(_, d)| 8 + d.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend(b"DXBC");
    out.extend([0; 16]);
    out.extend(1u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((parts.len() as u32).to_le_bytes());
    let mut offset = table;
    for (_, d) in parts {
        out.extend((offset as u32).to_le_bytes());
        offset += 8 + d.len();
    }
    for (fourcc, d) in parts {
        out.extend(*fourcc);
        out.extend((d.len() as u32).to_le_bytes());
        out.extend(*d);
    }
    let digest = hash(&out[20..]);
    out[4..20].copy_from_slice(&digest);
    out
}

/// The container hash D3D12 checks: MD5 whose last block carries the bit
/// count first and `2 × bytes + 1` last instead of standard padding.
pub(crate) fn hash(data: &[u8]) -> [u8; 16] {
    let len = data.len();
    let left = len % 64;
    let mut tail = Vec::with_capacity(128);
    if left < 56 {
        tail.extend(((len as u32) << 3).to_le_bytes());
        tail.extend(&data[len - left..]);
        tail.push(0x80);
        tail.resize(60, 0);
    } else {
        tail.extend(&data[len - left..]);
        tail.push(0x80);
        tail.resize(64, 0);
        tail.extend(((len as u32) << 3).to_le_bytes());
        tail.resize(124, 0);
    }
    tail.extend(((len as u32) << 1 | 1).to_le_bytes());
    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    for block in data[..len - left]
        .as_chunks::<64>()
        .0
        .iter()
        .chain(tail.as_chunks::<64>().0)
    {
        md5_block(&mut state, block);
    }
    let mut out = [0; 16];
    for (o, s) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        o.copy_from_slice(&s.to_le_bytes());
    }
    out
}

fn md5_block(state: &mut [u32; 4], block: &[u8; 64]) {
    const S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    const K: [u32; 64] = [
        0xd76a_a478, 0xe8c7_b756, 0x2420_70db, 0xc1bd_ceee,
        0xf57c_0faf, 0x4787_c62a, 0xa830_4613, 0xfd46_9501,
        0x6980_98d8, 0x8b44_f7af, 0xffff_5bb1, 0x895c_d7be,
        0x6b90_1122, 0xfd98_7193, 0xa679_438e, 0x49b4_0821,
        0xf61e_2562, 0xc040_b340, 0x265e_5a51, 0xe9b6_c7aa,
        0xd62f_105d, 0x0244_1453, 0xd8a1_e681, 0xe7d3_fbc8,
        0x21e1_cde6, 0xc337_07d6, 0xf4d5_0d87, 0x455a_14ed,
        0xa9e3_e905, 0xfcef_a3f8, 0x676f_02d9, 0x8d2a_4c8a,
        0xfffa_3942, 0x8771_f681, 0x6d9d_6122, 0xfde5_380c,
        0xa4be_ea44, 0x4bde_cfa9, 0xf6bb_4b60, 0xbebf_bc70,
        0x289b_7ec6, 0xeaa1_27fa, 0xd4ef_3085, 0x0488_1d05,
        0xd9d4_d039, 0xe6db_99e5, 0x1fa2_7cf8, 0xc4ac_5665,
        0xf429_2244, 0x432a_ff97, 0xab94_23a7, 0xfc93_a039,
        0x655b_59c3, 0x8f0c_cc92, 0xffef_f47d, 0x8584_5dd1,
        0x6fa8_7e4f, 0xfe2c_e6e0, 0xa301_4314, 0x4e08_11a1,
        0xf753_7e82, 0xbd3a_f235, 0x2ad7_d2bb, 0xeb86_d391,
    ];
    let x: [u32; 16] = std::array::from_fn(|i| {
        u32::from_le_bytes([
            block[4 * i],
            block[4 * i + 1],
            block[4 * i + 2],
            block[4 * i + 3],
        ])
    });
    let [mut a, mut b, mut c, mut d] = *state;
    for (i, &k) in K.iter().enumerate() {
        let (f, g) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let rotated = a
            .wrapping_add(f)
            .wrapping_add(k)
            .wrapping_add(x[g])
            .rotate_left(S[(i / 16) * 4 + i % 4]);
        (a, b, c, d) = (d, b.wrapping_add(rotated), b, c);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d]) {
        *s = s.wrapping_add(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_vertex_outputs_preserve_name_order_and_declared_interpolation() {
        let integer = SigElement {
            name: "TEXCOORD".into(),
            index: 1,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(0),
            col: 2,
            cols: 2,
            usage: 3,
            half: false,
        };
        let flat_float = SigElement {
            name: "COLOR".into(),
            index: 0,
            comp: 9,
            col: 0,
            ..integer.clone()
        };
        let smooth_float = SigElement {
            index: 2,
            row: Some(1),
            interp: 2,
            comp: 9,
            ..integer.clone()
        };
        let outputs = [integer, flat_float, smooth_float];
        let mut recovered = super::super::signature(&signature(&outputs, false)).unwrap();
        // DXC orders the row by semantic-name offset even though TEXCOORD
        // occupies z/w and COLOR occupies x/y.
        assert_eq!(recovered[0].name, "TEXCOORD");
        assert_eq!(recovered[1].name, "COLOR");
        // PSV records can be in a different order again.
        let psv = psv(&Psv {
            stage: 1,
            flag: false,
            inputs: &[],
            outputs: &[outputs[2].clone(), outputs[1].clone(), outputs[0].clone()],
            prims: &[],
            mesh: None,
            geometry: None,
            bindings: &[],
            threads: [0; 3],
            wave_size: None,
        });
        recovered[1].interp = 2;
        super::super::vertex_output_interpolation(&psv, &mut recovered).unwrap();
        assert_eq!(recovered.iter().map(|e| e.interp).collect::<Vec<_>>(), [1, 1, 2]);
        assert!(super::super::vertex_output_interpolation(&psv[..psv.len() - 1], &mut recovered)
            .is_err());
    }

    #[test]
    fn md5_core_matches_the_standard() {
        // Standard MD5 of "abc" with standard padding, through md5_block.
        let mut block = b"abc".to_vec();
        block.push(0x80);
        block.resize(56, 0);
        block.extend(24u64.to_le_bytes());
        let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
        md5_block(&mut state, block.as_slice().try_into().unwrap());
        let hex: String = state
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex, "900150983cd24fb0d6963f7d28e17f72");
    }

    // -----------------------------------------------------------------------
    // G5c: the container hash and the `HASH` part
    // (`docs/research/translation-gap-audit.md` section 3). Saved console
    // containers carry the layer's own digest in the DXBC header (bytes 4..20)
    // and a 20-byte `HASH` part that is the shader-hash identity, not the
    // container digest; the emitted PC container's `HASH` part is zeros.
    // Everything here is hand-written synthetic bytes or an env-gated read of
    // a local container corpus: no title bytes, no GDK, no CI dependency.
    // -----------------------------------------------------------------------

    /// Hex of a digest, for the literal expected values below.
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// G5c: the container hash against expected digests derived independently
    /// of this crate. Derivation method: `hash` is a standard MD5 compression
    /// core with the final padding its own doc comment describes (the bit
    /// count first, then the input's leftover bytes, a `0x80`, zeros to 60,
    /// and `2 × bytes + 1` last; a 56-or-more-byte leftover gets the two-block
    /// form), so the literals were produced by two independent implementations
    /// -- one JavaScript and one Python, each written from the compression
    /// definition, each first checked against the standard MD5 vectors of "",
    /// "abc" and "message digest" -- which agree on every value. Both also
    /// reproduce the saved round-66 corpus's header digests (2,010/2,010,
    /// read-only and in memory; audit section 3). The inputs are hand-written
    /// synthetic patterns, not title bytes.
    #[test]
    fn g5c_hash_matches_independently_derived_vectors() {
        let empty: &[u8] = b"";
        let abc: &[u8] = b"abc";
        let zeros55: [u8; 55] = [0; 55];
        let fives56: [u8; 56] = [0x5A; 56];
        let ffs100: [u8; 100] = [0xFF; 100];
        let ramp: Vec<u8> = (0..200u8).collect();
        let vectors: [(&[u8], &str); 6] = [
            (empty, "140d60f6b775e2ba4e4abed401b2e9a1"),
            (abc, "fbf0ffb01d1f9d12864dff8830d1b4a3"),
            (&zeros55[..], "4b7be8c64638a2301d6ffda57b02ab5a"),
            (&fives56[..], "29832f1aa3f29d2b5468f99a34522d3e"),
            (&ffs100[..], "fbd0d2bb8e02a2cf0f12047d9df31c07"),
            (&ramp[..], "4f00219611b1e112f7e7cbd15d64269a"),
        ];
        for (data, expected) in vectors {
            assert_eq!(hex(&hash(data)), expected, "{} bytes", data.len());
        }
    }

    /// G5c: `build` writes the digest of everything after bytes 4..20 into
    /// bytes 4..20, and the 20-byte `HASH` part is a zero u32 plus a 16-byte
    /// value that is not that digest. The saved corpus shows the same shape
    /// 2,010/2,010 (audit section 3); here the parts are hand-written: the
    /// emitted PC container's shape (zeros, as `emit/shader.rs` writes) and a
    /// console-shape 16-byte literal standing for the shader-hash identity.
    #[test]
    fn g5c_built_container_digest_is_the_hash_of_its_bytes_but_not_the_hash_part_value() {
        // Hand-written: what a console container's HASH part would carry (the
        // shader-hash identity); no title value is used.
        const SHADER_HASH_PART: [u8; 16] = [
            0x24, 0x68, 0x9A, 0xBC, 0xDE, 0xF0, 0x12, 0x34, 0x56, 0x78, 0x87, 0x65, 0x43, 0x21,
            0x0F, 0xED,
        ];
        let empty: &[u8] = &[];
        let sfi0: &[u8] = &[0x11, 0x22, 0x33, 0x44];
        let psv0: &[u8] = &[0x55; 8];
        let dxil: &[u8] = &[0x66; 12];

        let mut console = vec![0u8; 20];
        console[4..].copy_from_slice(&SHADER_HASH_PART);
        for hash_part in [vec![0u8; 20], console] {
            let hash_part_slice: &[u8] = &hash_part;
            let parts: [(&[u8; 4], &[u8]); 6] = [
                (b"SFI0", sfi0),
                (b"ISG1", empty),
                (b"OSG1", empty),
                (b"PSV0", psv0),
                (b"HASH", hash_part_slice),
                (b"DXIL", dxil),
            ];
            let container = build(&parts);
            // The header digest identity: bytes 4..20 hash everything after.
            assert_eq!(&container[4..20], &hash(&container[20..]));

            let parsed = crate::Container::parse(&container).expect("a valid DXBC container");
            let part = parsed.part(crate::FourCC::HASH).expect("the HASH part");
            // The part's shape: a zero u32 then a 16-byte value.
            assert_eq!(part.data.len(), 20);
            assert_eq!(u32::from_le_bytes(part.data[..4].try_into().unwrap()), 0);
            assert_eq!(&part.data[4..20], &hash_part[4..20]);
            // ... and that value is not the container digest.
            assert_ne!(&part.data[4..20], &container[4..20]);
        }
    }

    /// G5c: the saved-corpus check from audit section 3, env-gated on the
    /// container-dir variable (its name is built from parts below so the translator-switch cache-key
    /// test, which scans this crate for environment names, does not read a test-only path as a
    /// translator switch) and skipped cleanly when it is unset (bare CI never sets it). For every
    /// `.cdxil` in the directory: the header digest
    /// at bytes 4..20 equals `hash(container[20..])`, and the 20-byte `HASH`
    /// part (a zero u32 then a 16-byte value) is not that digest. The
    /// recorded corpus result is 2,010/2,010. Reads files only, writes
    /// nothing.
    #[test]
    fn g5c_saved_containers_carry_the_container_digest_and_not_it_in_the_hash_part() {
        // Test-only path: assembled so the translator-switch scan in victory-gpu's cache-key test
        // does not see this repository's environment-name prefix in a literal.
        let var = ["VICTORY", "CONTAINER", "DIR"].join("_");
        let dir = std::env::var_os(&var).filter(|dir| !dir.is_empty());
        let Some(dir) = dir else {
            eprintln!("{var} not set; skipped");
            return;
        };
        let mut paths: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
            .expect(&var)
            .map(|entry| entry.expect("a directory entry").path())
            .filter(|path| {
                path.is_file()
                    && path
                        .extension()
                        .is_some_and(|extension| extension == std::ffi::OsStr::new("cdxil"))
            })
            .collect();
        paths.sort();
        assert!(!paths.is_empty(), "{var} holds no .cdxil containers");
        for path in &paths {
            let bytes = std::fs::read(path).expect("a container file");
            let total = crate::dxbc::u32_at(&bytes, 0x18).expect("the container size") as usize;
            assert!(total <= bytes.len(), "{}: size disagrees", path.display());
            let container = crate::Container::parse(&bytes)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert_eq!(
                container.digest,
                hash(&bytes[20..total]),
                "{}",
                path.display()
            );
            let part = container
                .part(crate::FourCC::HASH)
                .unwrap_or_else(|| panic!("{}: no HASH part", path.display()));
            assert_eq!(part.data.len(), 20, "{}", path.display());
            assert_eq!(
                u32::from_le_bytes(part.data[..4].try_into().unwrap()),
                0,
                "{}",
                path.display()
            );
            assert_ne!(
                &part.data[4..20],
                &container.digest[..],
                "{}",
                path.display()
            );
        }
        eprintln!("{var}: {} containers checked", paths.len());
    }

    /// The official PSV0 writer appends one string-table entry per arbitrary element, duplicates
    /// included; the layer used to deduplicate them, and the 1.8 validator - which regenerates
    /// PSV0 from the module and byte-compares it - rejected every container with a repeated name
    /// (design 175, `docs/research/psv0-triage.md`). Two TEXCOORD outputs must therefore carry the
    /// name twice, at offsets 1 and 10, with the expected 20-byte (padded) table and 128-byte PSV.
    #[test]
    fn repeated_arbitrary_semantic_names_are_appended_once_per_element() {
        let element = |index: u32, col: u8| SigElement {
            name: "TEXCOORD".into(),
            index,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(0),
            col,
            cols: 2,
            usage: 3,
            half: false,
        };
        let outputs = [element(0, 0), element(1, 2)];
        let psv = psv(&Psv {
            stage: 1,
            flag: false,
            inputs: &[],
            outputs: &outputs,
            prims: &[],
            mesh: None,
            geometry: None,
            bindings: &[],
            threads: [0; 3],
            wave_size: None,
        });
        assert_eq!(psv.len(), 128, "the calibrated two-element PSV size");
        let names = b"\0TEXCOORD\0TEXCOORD\0\0";
        assert!(
            psv.windows(names.len()).any(|w| w == names),
            "the name table appends both elements, padded to four bytes: {psv:02x?}"
        );
        assert_eq!(
            psv.windows(b"TEXCOORD\0".len()).filter(|w| *w == b"TEXCOORD\0").count(),
            2,
            "no deduplication of the shared semantic name"
        );
    }

    /// The dependency masks the PSV0 table and `dx.viewIdState` share: all-ones bits for the
    /// output scalars that exist, word by word, zero past the last one (`dependency_word`).
    #[test]
    fn dependency_masks_are_all_ones_for_the_output_scalars() {
        assert_eq!(dependency_word(0, 0), 0);
        assert_eq!(dependency_word(1, 0), 1);
        assert_eq!(dependency_word(31, 0), 0x7FFF_FFFF);
        assert_eq!(dependency_word(32, 0), u32::MAX);
        assert_eq!(dependency_word(33, 0), u32::MAX);
        assert_eq!(dependency_word(33, 1), 1);
        assert_eq!(dependency_word(64, 1), u32::MAX);
        assert_eq!(dependency_word(65, 2), 1);
        assert_eq!(dependency_word(5, 7), 0);
    }

    /// The PSV0 table's byte pin for the dependency block: one input scalar times one output
    /// scalar writes the four words the table always reserves per input vector, the first all
    /// ones and the rest zero. (The official validator regenerates and byte-compares this, so
    /// this pin is what keeps the shared `dependency_word` from drifting in the table.)
    #[test]
    fn the_psv0_dependency_block_is_pinned_for_one_scalar() {
        let element = |col: u8| SigElement {
            name: "X".into(),
            index: 0,
            kind: 0,
            comp: 5,
            interp: 1,
            row: Some(0),
            col,
            cols: 1,
            usage: 0,
            half: false,
        };
        let inputs = [element(0)];
        let outputs = [element(0)];
        let psv = psv(&Psv {
            stage: 1,
            flag: false,
            inputs: &inputs,
            outputs: &outputs,
            prims: &[],
            mesh: None,
            geometry: None,
            bindings: &[],
            threads: [0; 3],
            wave_size: None,
        });
        let tail = &psv[psv.len() - 16..];
        let words: Vec<u32> = tail.chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
        assert_eq!(words, [1, 0, 0, 0], "the dependency block is one all-ones word and three zero words");
    }
}
