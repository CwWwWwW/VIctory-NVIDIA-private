# Container flag / feature-flag calibration (G3)

Status: G3 of `docs/research/gdkx-start-plan.md` (lines 219-263), done read-only on
`feat/pc-native-memory` at HEAD `a8af5c9` (other agents' working-tree changes were present and were
not touched). This file is the only write of the round: no code change, no build, no title run, no
oracle call, no compiler invocation, no commit. `E:` and `C:\work\victory-test` were read but not
written; no container bytes, ISA, `-dumpbin` text, header text or NDA document text are reproduced.
Every fact is an independently derived value, bit map, count or offset with the method stated.

Evidence labels: DOCUMENT-SUPPORTED (a cited section of one of the four E: analysis documents),
SOURCE-CONFIRMED (repository source at HEAD), EXPERIMENTALLY-VERIFIED (a saved, re-readable input
re-derived here), INFERRED (census correlation, no independent oracle), UNKNOWN (with the exact run
that would close it in section 9).

## 0. Result in one paragraph

The title container set has exactly **one real flag word**: the FSSM stage-record u32 at record
`+0x14` inside XDAT kind `0x0d`. Over all 2010 title records it decomposes exactly as
`(dword field << 16) | (wave32 bit) | (VS input-variant bits)`, with the complement zero for every
stage-specific mask (2010/2010, 0 violations). The dword field (bits 16-20) is the user-SGPR / top
root-signature-dword count: 2007/2010 records by an independent internal derivation, plus two saved
official per-stage dumps that name and confirm the field; the three exceptions are VS records with
empty root-signature tables. Bit 5 = wave32 is the already-settled meaning (CS 234/653, PS 244/785,
never VS/MS), re-confirmed here on two saved dumps and the 2026-compiler sample. The only unexplained
bits are bits 2+26 (always together, 41/2010 records, all VS): they correlate exactly, in both
directions, with the native VS program actually fetching vertex attributes (41/41 with a nonzero
VS stage-data input-element count; 151/151 with count 0); the 2026.10 compiler sets them on its
VS-with-inputs containers too (3/3), so this is not a 2020-compiler artefact. Their exact ABI meaning
stays UNKNOWN with one dump-correlation run named below. XDAT kind `0x07` is a 28-byte stripped
program stub, not a flag word (bit 31 always set, low 31 bits a program size in dwords; the layer
never reads it); XDAT kind `0x12` is a 16-byte pipeline/root-signature identity, not a flag word and
not the shader hash (802 values for 2010 containers; 309 values are shared by containers of two
different program kinds; synthetic containers whose root-signature part is byte-identical share the
value). The title build strips the compiler-option blob (`0x0a xbop`) and the shader-hash blob
(`0x10`), so a title container carries no readable option word; its compile options are only
inferable behaviourally. The saved synthetic corpus exercises stage coverage, the wave32 anomaly (a
synthetic `[WaveSize(32)]` compute keeps FSSM bit 5 clear; refined here: only 16 of the first 24
native code bytes differ, flags/length/registers identical) and `-Zi` debug parts, but it does **not**
exercise `-enable-16bit-types` or SM 6.7/6.8; the exact runs that close those rows are listed.
Nothing the layer reads is contradicted by this calibration, and no behaviour change is proposed.

## 1. Method

### 1.1 Sources read (read-only)

- E: analysis documents, container/flag sections: main doc 3.6 (lines 308-316: the compiler runs on
  PC, the container and XDAT layout, the dump fields, the option list), 5.3 (580-592: worked container
  example, XDAT kinds and the statement that the format agrees with `native.rs`), 4.C2 (440-442:
  parser-vs-dump comparison method), 4.C6 (454-455: the container API route for undecoded blobs),
  4.C9 (463: the compiler option/feature matrix), 4.C11 (467: stage coverage), 4.G4 (514: 2020-vs-2026
  compiler differences); repo-surface 4.1 (633-648: the native-program pipeline and the record/flag
  documentation), 4.4 items 1 and 6 (696-709: container-format task and the undecoded `0x0e`/`0x12`
  blobs).
- Repository source at HEAD `a8af5c9`: `crates/victory-shader/src/native.rs` (format doc 1-69,
  constants 76-140, `native_programs` 442-470, `unpack` 697-714, `programs` 768-865, tests
  984-1728), `dxbc.rs` (container parse 66-120, FourCC set 19-32), `dxil.rs` (program header 1-10,
  parse 87-121), `emit/mod.rs` (translate entry 587-604), and the consumers of
  `NativeProgram.wave64`; `crates/victory-gpu/src/pipeline.rs` (249, 260, 362),
  `pairmiss.rs:1`, `host.rs:2090`.
- Saved title containers: `C:\work\victory-test\shaders-r2\` (2010 `.cdxil`, 2010 translated
  `.dxil`) and the census `shaders-r2-census.txt`.
- Saved official per-stage dumps (read-only, two containers):
  `C:\work\victory-test\shaders-audit\d3e44e75.xbox.asm.txt` (120,381 B) for
  `d3e44e754b3eb6aa.compute.cdxil`, and `C:\work\victory-test\official-4fb416369fc50b6e.txt`
  (183,849 B) for `4fb416369fc50b6e.compute.cdxil`. The second one is new to this round's evidence set;
  its name matches the container hash and every checkable field matches the record (section 3.3).
- Local 2026.10 compiler output used as a cross-generation check only:
  `C:\work\gdkx-tools\out2\u2_*.bin` (8 containers), `corpus2\*.hlsl` (9 sources),
  `corpus-summary.txt`, `flags.py`, `container_diff2.py`, and the round-65/66 records
  (`docs/engineering-worklist.md` rounds 65/66, `docs/research/title-shader-census.md`).
- Sibling record `docs/research/fssm-field-calibration.md` (G2, same round): its record-field table,
  flags decomposition, and its U1/U3 unknown lists are cross-referenced rather than restated.

### 1.2 Derivation procedure (in-memory, no file written)

One in-memory program read each `.cdxil` read-only and parsed it exactly as the layer does (DXBC
header and part table, `DXIL` part, program header, `XDAT` index at part+0x18, entries, `XBCH`/`zlib`,
`FSSM` payload, stage-slot pointer, the 0x54-byte record, the root-layout and used-resource tables,
per-stage stage data), plus the parts the layer ignores (`ISG1`, `HASH`, `PRIV`) and the raw bytes of
the `0x07`/`0x12` blobs. For every record it recorded the full flags word, the root-layout derived
user-data maximum, the stage-data IO counts and flags, and the container-level part sizes/kinds. All
cross-tabulations below are counts over the 2010 containers and over the 8 synthetic containers. No
script, JSON or intermediate file was written; the derivation is re-runnable by re-implementing the
same walk (section 11).

### 1.3 Cross-checks

- Two independent generations: 2020-era title compiler (2010 containers) and 2026.10 official
  compiler (8 containers) agree on the record layout (G2 section 3), the flag decomposition, and the
  `0x07` header field sizes.
- Two saved official per-stage dumps of real title containers name the flag fields: for
  `d3e44e75` the dump reports VGPR 43 / SGPR 49 / code 6144 / LDS 0 / layout count 39 /
  top-root-signature-dword-used 10 / wave32 0 (dump lines 35, 37, 44, 49, 1304, 1308, 1303) and the
  record reads 43 / 49 / 6144 / 0 / 39 / flags field 10 / bit 5 clear; for `4fb41636` the dump
  reports 26 / 55 / 9856 / 0 / 25 / 9 / 0 (lines 35, 37, 49, 44, 2051, 2047, 2046) and the record
  reads the same. G2 section 1.3 lists the same checks for `d3e44e75` only.
- Internal two-way checks (reproduced from G2 section 3.1 for completeness, not re-derived here):
  bits 16-20 equal the compute `COMPUTE_PGM_RSRC2` user-SGPR field 653/653, the mesh stage-data
  user-SGPR byte 380/380, and the root-layout maximum for VS/PS 2007/2010.
- The unchanged flag-word counts reproduce the round-66 census exactly (CS 14 words / PS 14 /
  VS 16 / MS 5; wave32 234/244/0/0), and the per-stage mask complement is 0 everywhere.
- Synthetic root-signature pairs: three pairs of 2026.10 containers share a byte-identical root
  signature part (`RTS0`) and share the 16-byte kind-`0x12` value while differing in shader,
  stage, debug parts, PSV and code; five distinct root signatures give five distinct values.

### 1.4 Limits of this round

- No oracle was run (no `dxc.exe -dumpbin`, no container API). The two saved dumps cover compute
  only; VS/PS/MS field naming relies on the internal derivations plus those two names.
- The title sample is one early-game capture: no GS/HS/DS/LS/ES, no library, no `0x0e` kind.
- The synthetic corpus is one default invocation per source; the compile option grid was not run
  (round 65 did not record `-enable-16bit-types` or SM 6.7/6.8 runs).
- Only relations that the saved inputs can decide are stated as facts; everything else is labelled
  UNKNOWN with its run.

### 1.5 NDA / GPL-3.0 boundary

Only independently derived numbers, bit positions, offsets, counts and field meanings are recorded,
each with its method. No container bytes or byte listing, no `-dumpbin` text, no ISA, no GDK binary
or header text/comment, no NDA document text, no PDB-derived name. Container hash names are used only
as build identities for reproducible oracle targets (allowed by `docs/asset-policy.md:19-24`); no
game content is reproduced. The synthetic HLSL sources referenced here are ours and stay outside the
repository for now.

## 2. Where a "flag word" can exist in this container set

The title containers carry exactly three XDAT kinds and the layer reads only `0x0c`/`0x0d`
(`native.rs:457`); G2 section 2.1-2.2 gives the byte layout. Flag-bearing structures by kind:

| kind | title count | where | flag word? | layer use |
|---|---|---|---|---|
| `0x0d` | 2010/2010 (one per container) | `XBCH` v3 -> zlib -> `FSSM` 0x101 -> stage record +0x14 | **yes, the only one** | bit 5 only: `native.rs:98-99,856` |
| `0x07` | 2010/2010 (one per container, 28 B) | stripped program-header stub | no bit field read; one marker bit at +0x04 bit 31 | never read (kind filter skips it) |
| `0x12` | 2010/2010 (one per container, 16 B) | fixed part offset 0x48 | no - 16-byte identity, not a bit field | never read |

SOURCE-CONFIRMED flag constants in the container code: `FLAG_WAVE32 = 1 << 5`
(`crates/victory-shader/src/native.rs:98-99`), consumed once at `native.rs:856` to compute
`NativeProgram.wave64`; the only other wave-width flag constant in the container code is
`PACKET_WAVE32 = 1 << 4` for the *different* `ACCC`/`FSPX` container (`native.rs:133,480,520`),
which no title container in this sample uses. `wave64` then feeds the IR lane model
(`spill.rs:30`, `ir.rs:137-148`, `structure.rs`) and the host wave-width handling
(`victory-gpu/src/pairmiss.rs:1`, `host.rs:2090`). Grep at HEAD finds no other reader of the
record `+0x14` word and no container-code definition or reader for bits 2/16-26 (the
`0x0400_0000` literals elsewhere in `victory-shader` are instruction/emit constants, not container
flags); the XDAT `0x07`/`0x12` blobs are skipped by the kind filter.

## 3. XDAT kind 0x0d: the FSSM record flag word at +0x14

### 3.1 Decomposition

For all 2010 title records the word equals
`(field << 16) | (0x20 if wave32) | (0x0000_0004 | 0x0400_0000 for the VS input variant)`, with the
stage-specific mask complement zero in every record (0 violations):

| stage | allowed bits (mask) | distinct observed words |
|---|---|---|
| CS | bit 5, bits 16-20 (`0x001f_0020`) | 14 distinct words |
| PS | bit 5, bits 16-20 (`0x001f_0020`) | 14 distinct words |
| VS | bits 16-20, bit 2, bit 26 (`0x041f_0004`) | 16 distinct words |
| MS | bits 16-20 only (`0x001f_0000`) | 5 distinct words |

Bits 21-25 are never set in any title or synthetic record; the field is therefore five bits wide in
this corpus. Bits 0-1, 3-4, 6-15 and 27-31 are never set anywhere. Class: EXPERIMENTALLY-VERIFIED
(corpus) for the mask; DERIVED for the field semantics (3.3) and INFERRED for bits 2+26 (3.4).

### 3.2 Bit 5 = wave32 (KNOWN, closed in round 66)

| stage | records | bit 5 set | share |
|---|---|---|---|
| CS | 653 | 234 | 35.8% |
| PS | 785 | 244 | 31.1% |
| VS | 192 | 0 | 0% |
| MS | 380 | 0 | 0% |

Independent dump confirmations: `d3e44e75.compute` flags `0xa0000` -> dump wave32 0 (line 1303);
`4fb4...compute` flags `0x90000` -> dump wave32 0 (line 2046); `006d583a371f22ec.compute` flags
`0xa0020` and `017e20bf5d2a2258.pixel` flags `0xf0020` -> round 66 recorded wave32 1 for both
(`docs/research/title-shader-census.md:43-70`). The layer reads this bit correctly
(`native.rs:856`); no change needed. The other bits do not influence the read.

### 3.3 Bits 16-20 = top root-signature dwords used / user-SGPR count (DERIVED)

Range per stage: CS 5-12, PS 9-20, VS 8-20, MS 13-17. Distribution (field value: records):
CS 5:76, 6:222, 7:162, 8:43, 9:22, 10:96, 11:20, 12:12;
PS 9:24, 10:109, 11:40, 12:51, 13:9, 14:22, 15:191, 16:19, 17:315, 20:5;
VS 8:3, 9:23, 10:106, 11:20, 12:16, 13:7, 14:3, 15:9, 20:5;
MS 13:2, 14:18, 15:8, 16:45, 17:307.

Verification:

| check | result | class |
|---|---|---|
| `d3e44e75` (CS, flags `0xa0000` -> field 10) | dump `top_root_signature_dword_used: 10` (line 1304), `root_signature_layout_count: 39` = record +0x38 39 (line 1308) | EXPERIMENTALLY-VERIFIED |
| `4fb41636` (CS, flags `0x90000` -> field 9) | dump top-dwords 9 (line 2047), layout count 25 (line 2051) = record +0x38 25 | EXPERIMENTALLY-VERIFIED |
| CS: field == `(COMPUTE_PGM_RSRC2 >> 1) & 0x1F` | 653/653 (G2 section 3.1) | DERIVED |
| MS: field == mesh stage-data user-SGPR byte | 380/380 (G2 section 3.1) | DERIVED |
| VS/PS: field == max(root-layout user-data dword + SGPRs) | 2007/2010; the 3 exceptions are the empty-table VS records of section 3.6 | DERIVED |

The field is therefore the user-SGPR count, which for these records is the top root-signature dword
used (they coincide for VS/PS/CS; for MS it is the root-signature user-data count). The name is
DOCUMENT-SUPPORTED as a dump field (main doc 3.6/312: the official dump prints per-stage option and
ABI fields; the exact field names are derived from the two saved dumps).

### 3.4 Bits 2 + 26 = VS vertex-input variant (INFERRED correlation; semantics UNKNOWN)

41/2010 records set both bits; they are always set together and never set on any CS/PS/MS record.
New correlation found this round (the decisive one): they are set **exactly** when the native VS
program's own stage-data input-element count is nonzero.

| group | records | stage-data VS input count | bits 2+26 | record +0x18 | ISG1 part content (sample decode) |
|---|---|---|---|---|---|
| VS with bits | 41 | 1-4 | set | 4 | fetched (non-system) input attributes |
| VS without bits | 151 | 0 | clear | 0 | system-value entries only (e.g. vertex/instance id) |
| CS/PS/MS | 1818 | n/a | clear | 0 | n/a |

The split is exact in both directions; the ISG1 part is non-empty in both VS groups, so the bits
track the native program's fetched inputs, not merely the presence of an input-signature part. The
2026.10 compiler reproduces the split: its 3 VS containers (`u2_vs`, `u2_vs16`, `u2_vs_dbg`; input
counts 2/1/2) all set `0x0400_0004`, while its CS/MS/PS containers clear it. The co-occurring record
word +0x18 = 4 is the correlation already recorded in G2 section 3.1 (U3). Candidate meaning: the
vertex-fetch/input-assembly variant of the vertex shader (the ABI block printed by the official dump
has `uses_fetch_shader` and fetch-shader register fields, which is the family to test); this is
INFERRED, not decided. Exact oracle run in section 9 U1.

### 3.5 Full word population (2010 records)

CS (653; 14 words): `0x60000` 166, `0x70020` 87, `0x70000` 75, `0x50000` 71, `0xa0000` 59,
`0x60020` 56, `0xa0020` 37, `0x80020` 24, `0x90000` 22, `0x80000` 19, `0xb0020` 13,
`0xc0020` 12, `0xb0000` 7, `0x50020` 5.
PS (785; 14): `0x110000` 286, `0xf0020` 180, `0xa0000` 109, `0xb0000` 35, `0xc0020` 30,
`0x110020` 29, `0x90000` 24, `0xe0000` 22, `0xc0000` 21, `0x100000` 19, `0xf0000` 11,
`0xd0000` 9, `0xb0020` 5, `0x140000` 5.
VS (192; 16): `0xa0000` 93, `0xb0000` 14, `0x40a0004` 13, `0x90000` 12, `0x4090004` 11,
`0xc0000` 9, `0xf0000` 8, `0x40c0004` 7, `0x40b0004` 6, `0xd0000` 6, `0x140000` 5,
`0xe0000` 3, `0x4080004` 2, `0x80000` 1, `0x40d0004` 1, `0x40f0004` 1.
MS (380; 5): `0x110000` 307, `0x100000` 45, `0xe0000` 18, `0xf0000` 8, `0xd0000` 2.

Bit counts: CS bit 5 234, bits 16-19 = 280/500/472/193; PS bit 5 244, bits 16-20 =
579/362/278/446/339; VS bit 2 41, bits 16-20 59/138/40/187/5, bit 26 41; MS bits 16-20 =
317/26/28/28/352. (Bit 20 is the fifth field bit, e.g. `0x110000` = field 17.)

### 3.6 The three VS exceptions

Three VS records have empty root-layout and used-resource tables (both offsets are the
`0xDEAD_BEEF_DEAD_BEEF` sentinel, both counts 0) and report field 8, while the internal derivation
gives 0:

| container | flags | field | counts (layout/used) | total SGPRs | PRIV part | code bytes | VS input count |
|---|---|---|---|---|---|---|---|
| `58c9487ae46facf1.vertex` | `0x80000` | 8 | 0 / 0 | 8 | 8 B | 256 | 0 |
| `afad629131a4d329.vertex` | `0x4080004` | 8 | 0 / 0 | 8 | 8 B | 256 | 3 |
| `be8f89e067461577.vertex` | `0x4080004` | 8 | 0 / 0 | 8 | 8 B | 256 | 1 |

All three are tiny VS programs with an empty root signature (the PRIV part is 8 B, the smallest size
seen; sections 5 and 6). UNKNOWN whether the field counts a fixed default user-data block for these
VS programs or whether the empty-table derivation is simply not the whole count. No layer code path
reads this field, so impact is nil; section 9 U2 is the exact dump that closes it.

## 4. XDAT kind 0x07: the 28-byte stripped program stub (no flag word)

One entry per title container (2010/2010), 28 bytes, last entry, at `align4(end of 0x0d)`
(1345 distinct offsets); the XDAT entry order is always `0x12, 0x0d, 0x07` (2010/2010; G2
section 2.2):

| offset | width | observed value, 2010/2010 | class |
|---|---|---|---|
| +0x00 | u32 | the DXIL part's program version: PS `0x00000066`, VS `0x00010066`, CS `0x00050066`, MS `0x000d0066` (one value each per stage, identical to the part header) | EXPERIMENTALLY-VERIFIED |
| +0x04 | u32 | bit 31 set 2010/2010; the low 31 bits read as a program-blob size in dwords (330..38567, 1479 distinct values) | EXPERIMENTALLY-VERIFIED (bit 31, range, distinct); low-bits meaning INFERRED |
| +0x08 | 4 B | ASCII `DXIL` | EXPERIMENTALLY-VERIFIED |
| +0x0C | u32 | `0x106` (DXIL version) | EXPERIMENTALLY-VERIFIED |
| +0x10 | u32 | 16 | EXPERIMENTALLY-VERIFIED |
| +0x14 | u32 | 4 | EXPERIMENTALLY-VERIFIED |
| +0x18 | 4 B | a 4-byte marker that is not LLVM bitcode; the unstripped form has bitcode here | EXPERIMENTALLY-VERIFIED |

In the 8 saved 2026.10 containers the corresponding blob is the real program: 24-byte header plus
bitcode, and `+0x04` bit 31 is **clear** with low 31 bits exactly `blob size / 4` in 8/8 containers.
The title build keeps bit 31 set and the pre-strip size in the low bits while truncating the blob to
28 bytes (the marker replaces the bitcode; the part's own bitcode offset/size point at that marker).
The retained low-bits value is larger than 28 bytes can hold in every title container, and in 19 of
2010 it is smaller than the current DXIL part (a bitcode smaller than the shipped native blob is
expected), so no contradiction is implied; but without an unstripped title-era container the exact
low-bits semantic cannot be confirmed. The layer never reads this blob or its header, so the UNKNOWN
has no behaviour impact; section 9 U3 records the only available run.

## 5. XDAT kind 0x12: 16-byte pipeline/root-signature identity (not a flag word)

One entry per container (2010/2010), 16 bytes, fixed part offset 0x48. It has no bit-field structure
(no constant byte, 802 distinct 16-byte values, per-program-kind distinct counts CS 414, PS 309,
VS 113, MS 275, union 802). It is the pipeline/root-signature identity, not the shader hash:

- 309 of the 802 values are shared by containers of two different program kinds (PS+MS 199,
  PS+VS 110); the same value appears in containers whose native programs and stage data differ.
- Within a value group every container has the same PRIV part payload (SHA-1) except one group, where
  2 PS containers and 1 VS container share the value and the VS PRIV payload differs from the PS ones
  only at byte 3 of a 12-byte payload (a stage marker, INFERRED).
- The synthetic containers confirm it positively: three pairs with a byte-identical root-signature
  part (`RTS0`) share the value while differing in shader source, stage, debug parts, PSV and code
  (VS pair, VS-debug pair, compute wave/wave32 pair); five distinct root signatures give five
  distinct values (8/8 containers).
- It is not the shader identity: the title sample has 2010 containers and only 802 values, and the
  shader hash lives in the HASH part (20 B = zero u32 + 16-byte digest; the title's `0x10` blob that
  carries the same digest in fresh compiler output is stripped). It is not MD5/SHA-1/SHA-256 of the
  PRIV/RTS0/FSSM payload, code, record, signature parts or whole container (G2 section 7 U1 plus this
  round's synthetic pairs). Class: EXPERIMENTALLY-VERIFIED for the grouping relations, INFERRED for
  the "root-signature/pipeline identity" reading, UNKNOWN for the exact hash input/algorithm.
  Oracle in section 9 U4. The layer does not read the `0x12` blob or the PRIV part (no FourCC
  constant for PRIV in `dxbc.rs:19-32`), so this is a future consistency-check opportunity only.

## 6. Corpus statistics (title sample, 2010 containers)

Stage population and flags: see sections 3.1-3.2. Additional derived statistics:

| fact | value |
|---|---|
| containers / translated | 2010 / 2010 (census; round 66) |
| program kinds | CS 653, MS 380, PS 785, VS 192 |
| program version | SM 6.6 all (`kind<<16 \| 0x66`); DXIL version `0x106` all; FSSM `0x101` all |
| parts (order) | `SFI0, ISG1, OSG1, PSV0, HASH, DXIL, PRIV` (7 parts, 2010/2010) |
| XDAT kinds | `0x12, 0x0d, 0x07` (3 entries, 2010/2010); no `0x0a`/`0x0c`/`0x0e`/`0x10` |
| kind 0x0d blob size | CS 273..70078 B, PS 311..36765, VS 261..18615, MS 1820..23044 |
| root-layout count | CS 1..308, PS 1..310, VS 0..310, MS 36..298 |
| record LDS > 0 | CS 136/653; VS/PS/MS 0 |
| CS thread-group size (product) | 64:324, 32:204, 256:53, 1:39, 128:11, 1024:9, 16:3, 8:3, 48:2, 512:2, 160:1, 25:1, 192:1 |
| MS thread-group lanes | 128 (380/380) |
| fp16 IO flags (stage data) | PS 508 fp16 of 2667 input elements (218/785 records have >=1), 460 packed-pair; VS 12 fp16 of 269 outputs (4/192), 6 packed; MS 363 fp16 of 1839 outputs (154/380), 363 packed |
| PRIV part | 107 distinct payload sizes, 8..560 B; common sizes 460 (203), 380 (171), 424 (144), 384 (96), 448 (74), 20 (66) |
| HASH part | 20 B = zero u32 + 16-byte digest; 1961 distinct among 2010 (49 duplicate pairs, e.g. one pair is the same shader saved under the layer's `-mask` name) |
| kind 0x12 | 802 distinct (section 5) |

## 7. Feature-flag matrix: title sample vs synthetic corpus2/out2

The title build strips the compiler-option blob (`0x0a xbop`), the shader-hash blob (`0x10`),
`RTS0`, `STAT` and debug parts (round-66 record and G2 section 2/4); therefore **a title container
carries no readable compile-option word** and its compile options can only be inferred behaviourally.
Fresh 2026.10 compiler output carries five XDAT kinds `0x07, 0x0a (8 B), 0x12, 0x0d, 0x10 (16 B)`
and the extra parts (`RTS0`, `STAT`, debug `ILDB`/`ILDN`); its `0x0a` payload after the ASCII
magic is a u32 that is 0 in all 8 saved containers, and its `0x10` digest equals the HASH part's last
16 bytes (8/8).

### 7.1 The saved 2026.10 synthetic corpus (round 65 invocation, re-derived this round)

Invocation recorded in round 65: `dxc.exe -T <profile> -E main -rootsig-define RS` (a root
signature is required or console precompilation refuses), plus `-Zi` for the debug variant; 9 HLSL
sources, 8 `.bin` containers, all translate (round 65). Derived container fields:

| container | prog kind/SM | parts | XDAT kinds | record flags | field 16-20 | layout | code B | VGPR/SGPR | LDS | kinds 0x10/0x12 |
|---|---|---|---|---|---|---|---|---|---|---|
| `u2_vs` | VS 6.6 | 8 | 5 | `0x40a0004` | 10 | 1 | 320 | 10/18 | 0 | hash / group A |
| `u2_vs16` | VS 6.6 | 8 | 5 | `0x40a0004` | 10 | 1 | 320 | 8/18 | 0 | hash / group A |
| `u2_vs_dbg` | VS 6.6 | 10 (`+ILDB 11316, ILDN 44`) | 5 | `0x40a0004` | 10 | 1 | 320 | 10/18 | 0 | hash / group A |
| `u2_ps` | PS 6.6 | 8 | 5 | `0xa0000` | 10 | 2 | 384 | 19/20 | 0 | hash / group B |
| `u2_ms` | MS 6.6 | 8 | 5 | `0x90000` | 9 | 1 | 704 | 6/12 | 4096 | hash / group C |
| `u2_cs_wave` | CS 6.6 | 8 | 5 | `0x50000` | 5 | 2 | 384 | 4/14 | 0 | hash / group D |
| `u2_cs_wave32` | CS 6.6 | 8 | 5 | `0x50000` | 5 | 2 | 384 | 4/14 | 0 | hash / group D |
| `u2_cs_wave64` | CS 6.6 | 8 | 5 | `0x50000` | 5 | 1 | 320 | 4/9 | 0 | hash / group E |

"group" = distinct kind-`0x12` value (5 groups for 5 root signatures; rows sharing a group share a
byte-identical `RTS0`). The record flags of every stage are inside the section-3 masks, and the
field matches the root-layout maximum in 8/8. `u2_vs`/`u2_vs16`/`u2_vs_dbg` all set bits 2+26
because every saved VS fetches inputs.

### 7.2 Wave32 anomaly, refined

The round-65/66 anomaly is reproduced and localised: `u2_cs_wave` and `u2_cs_wave32` (same source,
the second adding `[WaveSize(32)]`) have the **same** record flags `0x50000` (bit 5 clear), the same
native code length 384 B, the same VGPR/SGPR/layout, and a byte-identical `RTS0`; their kind-`0x12`
value is equal; the native code differs in 16 of its first 24 bytes (the wave-size-dependent
prologue), the PSV0 part (128 B both) differs in 5 bytes starting at +20, and STAT/HASH/DXIL differ.
`dxc -dumpbin` reported the DXIL PSV wave size 32 as requested (round 65 line 301) while the native
record flag stayed clear. So the attribute reaches DXIL/PSV and even perturbs the native prologue, but
the FSSM flag bit is not set by this 2026 invocation. All three CS variants carry `0x50000`.
CONSEQUENCE (round 66, still valid): wave32 coverage must come from real title containers until the
right invocation is found; section 9 U7 is the option grid that would find it. UNKNOWN cause.

### 7.3 Coverage rows

| feature / option | title sample | synthetic corpus2/out2 | status |
|---|---|---|---|
| SM 6.6 containers | 2010/2010, DXIL `0x106` | 8/8 SM 6.6, DXIL `0x106` | EXPERIMENTALLY-VERIFIED |
| SM 6.7 / 6.8 | none | none saved (`lib_6_3..6_6` fail: "use of undeclared identifier 'TraceRay'", 4 logs) | NOT COVERED - U6 |
| `-enable-16bit-types` | no option word; fp16 IO flags exist (section 6) | not exercised: the source named `u2_vs16` is a second float VS variant (round 65 line 298), no 16-bit type and no recorded compile log with the option | NOT COVERED - U6 |
| wave32 native flag | CS 234, PS 244 | never set (`[WaveSize(32)]` ignored by this invocation) | anomaly reproduced, cause UNKNOWN - U7 |
| `-Zi` debug | no ILDB/ILDN parts | `u2_vs_dbg`: +ILDB 11,316 B +ILDN 44 B, DXIL/FSSM/flags/0x12 unchanged | EXPERIMENTALLY-VERIFIED |
| root signature | PRIV part instead of RTS0; 802 identities | RTS0 present, required by the compiler | EXPERIMENTALLY-VERIFIED (part-set difference) |
| compiler options | `xbop` stripped -> not readable | `xbop` present, its u32 is 0 in all 8 | partial - U8 |
| stages | CS/PS/VS/MS only | CS/PS/VS/MS; `lib_6_x` fails; no GS/HS/DS compiled in round 65 | partial - U6 |
| XDAT kind `0x0e` | absent | absent | remains UNKNOWN (G2 U-list; needs compiler output that emits it) |

## 8. E: document support (per fact family)

- The container's DXIL part, XDAT prefix and native tail, and the per-stage official dump fields
  (registers, code size, LDS, wave size, options, ABI block): main doc 3.6 lines 308-316 (dump
  fields at 312, options at 315); the agreement with `native.rs`'s format doc: main doc 5.3 (588-592).
- The parser-vs-dump comparison as the calibration method: main doc 4.C2 (440-442) and G3 plan
  lines 243-256.
- The compile option/feature matrix to run: main doc 4.C9 (463) and 3.6/315 (`-T` SM 6.6-6.8, `-Zi`,
  `-noprecompile`, `-dumpbin`, `-rootsig-define`), stage coverage 4.C11 (467).
- The container API route for blobs a dump cannot name (used for the kind-`0x12` oracle): main doc
  4.C6 (454-455).
- 2020-vs-2026 compiler drift (why a synthetic container need not reproduce the shipped one): main doc
  4.G4 (514).
- The repo-side format/flag documentation: `native.rs:1-69` and repo-surface 4.1 (633-648, record
  `0x54` and flags bit 5), 4.4 items 1/6 (696-709).
- Prior records cited: `docs/research/title-shader-census.md:43-70` (bit 5 settled; 2010 census) and
  72-81 (synthetic anomaly); `docs/engineering-worklist.md` round 65 (289-313) and round 66 (315-330);
  G2 record `docs/research/fssm-field-calibration.md` sections 2-4 and 7 for the record layout,
  user-SGPR derivation and the U1/U3 unknown lists.

## 9. Remaining UNKNOWNs and the exact oracle run that closes each

No oracle was run this round; all runs below are read-only and write only outside the repository
(proposed output dir `C:\work\gdkx-tools\flmatrix\`). The per-container dump command is the one
already used in rounds 65/66: `C:\work\gdkx-tools\scarlett\dxc.exe -dumpbin <container>`.

- **U1 - bits 2+26 semantics (VS input variant).** Dump the ABI block of: 3 of the 41 bit-set VS
  (e.g. `0d007b998ee2d8b2.vertex`, `0299da0c995b17be.vertex`, `1f908c28f4c7db57.vertex`), 3 of the
  151 clear VS (`022926508d7aa8ba.vertex`, `0260409b066ffdbe.vertex`, `05cd62db489af324.vertex`),
  the 3 empty-table exceptions, and a newly compiled VS with no fetched inputs (only
  `SV_VertexID`/`SV_InstanceID`, `-T vs_6_6 -E main -rootsig-define RS`). Read the ABI booleans for
  vertex-fetch/global-table/stream-out and the fetch-shader register fields: the field that flips with
  the bits names them (candidate: the two bits are the fetch-shader use + its register setup; the bits
  are always together in this corpus, so one dump with a split would be needed to split them).
  Also record `top_root_signature_dword_used` for the exceptions (closes U2).
- **U2 - the 3 empty-table VS with field 8.** Same dump as U1: read
  `top_root_signature_dword_used` and `root_signature_layout_count`. If the dump says 8 and 0, the
  field is a compiler-assigned user-data count that does not come from the tables for VS; if it says
  0, the flags field has a different meaning on empty root signatures. Either answer updates section
  3.3/3.6; no layer impact.
- **U3 - kind 0x07 low-31-bit and bit-31 semantics.** The definitive run needs an **unstripped
  title-era** container, which does not exist here (the title's own build stripped the bitcode before
  the layer saw it), so this stays UNKNOWN. The only available probe: compile one source with and
  without `-noprecompile` and compare the `0x07` entry's bit 31 and size field across the two
  (records whether the marker is the "precompiled native" flag). No consumer exists, so no action is
  owed beyond the note.
- **U4 - kind 0x12 exact meaning/hash.** (a) Deterministic equality experiment: compile one HLSL
  source with two different root-signature definitions (expect the value to change) and the same root
  signature with two different stage/source variants (expect it not to change); record only equality
  relations. (b) Container-API route (main doc 4.C6): load `IDxcXboxContainer`, enumerate the shader,
  read its reported hash/stats fields and compare with `0x12`. (c) Title-side cross-check is a future
  code task (log the title root-signature bytes at creation and test candidate hashes against the
  container's `0x12` in a shader-save run); it needs instrumentation, so it is not part of this
  read-only calibration.
- **U5 - bits 16-20 field name for VS/PS/MS.** Two compute dumps name the field; one dump per other
  stage would extend the name: `00ae3e9b98a0ae26.pixel` (record: field 10, layout count 281),
  `005fe88ec1bdc0c7.mesh` (record: field 17), `0d007b998ee2d8b2.vertex` (record: field 10, layout
  count 1); compare the dump's top-root-signature-dword field and layout count with the record.
- **U6 - feature matrix gaps (SM 6.7/6.8, `-enable-16bit-types`, `-Gis`/`-Qstrip`/`-HV` grid).**
  Compile a small grid with `C:\work\gdkx-tools\scarlett\dxc.exe -T <profile> -E main
  -rootsig-define RS` under: SM 6.7/6.8 profiles for VS/PS/CS/MS; `-enable-16bit-types` with a source
  that actually uses `half`/`min16float`; `-HV 2016/2017/2018/2021`; `-Gis`/`-Zi`; `-Qstrip_reflect`;
  `-noprecompile`. For every output record: program version/SM, DXIL version, XDAT kind set (new
  `0x0e`?), FSSM payload +0x68/+0x70, record flags, `0x0a` word, `0x12` equality relations, and
  whether the container parses. Any new XDAT kind is captured there (main doc 4.C6 for the API).
- **U7 - wave32 native-flag invocation.** Compile `u2_cs_wave32.hlsl` across the same grid (SM
  6.6/6.7/6.8, `-HV` values, `-Gfa`/`-Gfp`, with/without `-noprecompile`) and for each output record the
  FSSM bit 5 plus the dump's wave32 field. This either finds the invocation that sets the FSSM flag
  (closing the corpus-factory gap) or records that 2026.10 output never sets it (corpus limitation
  confirmed; real-title containers stay the wave32 source).
- **U8 - `xbop` option word.** Compile the same source with different options from U6 and compare the
  u32 after the `0x0a` magic; if it varies with an option, the blob is the option word the title
  strips, and the title's compile options become unknowable from containers (only behaviourally
  inferable). If it never varies in the grid, record it as a constant.

## 10. Deterministic test plan: synthetic containers/vectors the lead can generate in-repo

All values below are hand-written literals (flag words, counts, offsets) or synthetic bytes built by
our own test builders; no GDK, corpus, title bytes, env var or build step is needed in CI. Extend the
existing test builders `fssm`/`xbch`/`part` (`native.rs:1016-1074`) and the G2-proposed title-shape
builder (G2 section 6). Run with `cargo test -p victory-shader --lib`; record the pass/fail/ignored
counts in the lead's commit message (this round ran no tests).

| id | vector | expected pin |
|---|---|---|
| T1 | record with flags `0x20` (wave32) vs `0x0` | `wave64 == false` / `true` respectively |
| T2 | record with each observed word class: `0x50000`, `0xa0020`, `0x110000`, `0x140000`, `0x40a0004`, `0x4080004`, `0x80000` | `wave64` follows bit 5 only; no parse error |
| T3 | flag-word table: the 49 corpus-observed words listed in section 3.5 with their expected `wave64` value | one table-driven test pins the whole corpus bit map without container bytes |
| T4 | mask invariant: for the same table, assert `word & !stage_mask == 0` with the section-3.1 masks | the decomposition is a checked invariant, so a future observed extra bit fails loudly |
| T5 | record with bits 16-20 set to every value 0..31 and bits 2+26 set, bit 5 clear | `wave64 == true`; the value is not consumed |
| T6 | record with all 32 bits set except bit 5 -> and one with all 32 set | `wave64` follows bit 5; parser tolerates unknown bits |
| T7 | 28-byte `0x07` entry built from the section-4 table (version, `0x8000_0000\|dwords`, `DXIL`, `0x106`, 16, 4, marker) | native parse unchanged; the blob is never read |
| T8 | 16-byte `0x12` blob = arbitrary nonzero bytes; and two containers differing only in `0x12` | parsed programs field-equal |
| T9 | XDAT index in the title order `0x12, 0x0d, 0x07` and a shuffled order | only `0x0c`/`0x0d` consumed; order-independent |
| T10 | one VS with stage-data input count 0 and one with count >0, both with a valid VS stage data block | both translate (no code path reads the VS input count for flags); pins that bits 2+26 are not consumed |
| T11 | one CS and one PS record with bit 5 set (and one VS/MS with bit 5 set although the corpus never does) | `wave64 == false` (parser is stage-agnostic today; pins current behaviour if the lead ever wants a stage check) |
| T12 (env-gated, local-only) | HLSL sources for the U6/U7 grid are ours and may live in the repo; an `#[ignore]` test gated on e.g. `GDK_DXC` may compile and assert only "container parses and its known bits are inside the mask" | CI unaffected; the grid's exact expectations are recorded in a follow-up record after the oracle runs |

Acceptance criteria: literal values only, no GDK/corpus/title bytes, no `#[ignore]` except the
env-gated compiler test; `cargo test -p victory-shader --lib` passes; no behaviour change in the
landing (tests and comments only); LF endings; `cargo xtask policy` clean and no new binary/JSON/CSV.

## 11. Reproduction and artefacts

- Read-only inputs: the 2010-container corpus and census, the two saved official dumps and their
  matching containers, the 8 synthetic containers, the 9 HLSL sources and the round-65/66 records
  listed in section 1.1. Nothing under `C:\work\victory-test` or `E:\` was modified; no compiler,
  build or title run was made.
- The derivation is a one-shot read-and-count pass (section 1.2) over the same walk the layer uses.
  When the lead wants a durable re-runnable script it belongs outside the repository (e.g.
  `C:\work\gdkx-tools\abi\flag_census.py`, like the G1a parser); the in-repo artefact stays the
  table-driven test vectors of section 10.
- Container hash names in this note identify oracle targets only; they are build identities, not
  content (asset policy).

## 12. What may and may not be claimed from this calibration

May be claimed now: the flags word at record +0x14 is fully accounted for by bits 5, 16-20 and the
VS 2+26 pair over 2010/2010 title records (0 mask violations); bit 5 is wave32 (CS 35.8%, PS 31.1%;
VS/MS never), re-confirmed on two saved dumps; bits 16-20 are the user-SGPR / top-root-signature-dword
count (2 dump names + internal 653/653, 380/380, 2007/2010 checks); bits 2+26 are exactly the VS
fetched-input variant (41/41 vs 151/151, reproduced by the 2026 compiler); kind `0x07` is a 28-byte
stripped stub with bit 31 set and a retained program size; kind `0x12` is a stage-independent
pipeline/root-signature identity shared across program kinds; the title build strips the option and
hash blobs; the saved synthetic corpus covers stages, wave32 anomaly and `-Zi` but not 16-bit types
or SM 6.7/6.8.

May not be claimed yet: the exact ABI meaning of bits 2+26 (INFERRED only); the exact hash
input/algorithm of kind `0x12` (INFERRED only); the exact semantic of kind `0x07`'s bit 31/low bits
(no unstripped title-era container); that the synthetic corpus reproduces a shipped container (it does
not - round 66); that the title's compile options are known (they are stripped); that 16-bit types or
SM 6.7/6.8 are covered by any saved container; that a title container can be used as a wave32 corpus
source for anything but the saved real ones; and any statement about device removals or rates (memory
workstream territory, still open).

No behaviour change is proposed by this round: the one field the layer reads (bit 5) is confirmed, and
every other observed bit/blob field is unread by the current parser. A change that starts reading a
previously unread flag field or blob must come with its own evidence record and test.
