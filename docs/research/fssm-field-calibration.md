# FSSM/XDAT container field calibration (G2)

Status: G2 of `docs/research/gdkx-start-plan.md` (lines 168-217), done read-only. This file is the
only write of the round: no code change, no build, no title run, no oracle call, no commit; E: and
`C:\work\victory-test` were read but not written. The repository was read on branch
`feat/pc-native-memory` at HEAD `0e4e292` (clean working tree). Every fact below is an
independently derived constant/offset/field meaning with its method; no container bytes, no
`-dumpbin` text, no header text/comment and no NDA document text are reproduced. Records in this
tree are append-only; this note adds facts to the existing format documentation, it does not restate
it.

## 0. Result in one paragraph

The two title generations agree on the FSSM record and payload layout: a 2010-container census
(2020-era title compiler, saved by the layer) and 8 saved containers from the 2026.10 official
compiler have the same FSSM v0x101 payload: header 0xB0 bytes, one 0x54-byte record at +0xB0, then
per-stage data at fixed sizes, code, root-layout table, used-resource table and an unread trailing
section. The record's unknown areas are now pinned by corpus statistics: +0x10 is zero everywhere;
+0x18..+0x27 is zero except a u32 = 4 in a 41-record VS variant; +0x40 is a per-program-kind
constant (VS 0x20004, PS 0x20105, MS 0x20607, CS 0x20306) identical in both generations and still
undecoded semantically; +0x44 = 0xC0 everywhere and is corroborated as `float_mode` by the one
saved official shader dump; +0x48 is zero everywhere and is a candidate `scratch_size` field that
this corpus cannot confirm. The flags word at +0x14 decomposes exactly as
`(user_sgprs << 16) | (0x0400_0000 for the VS variant) | (0x20 wave32) | (0x4 for the VS variant)`:
the low 10 bits above bit 15 match an independently derived user-SGPR count in 2007/2010 records
(3 VS exceptions), and bit 5 is the already-settled wave32 flag. XDAT carries exactly three kinds in
the title sample (0x07, 0x0D, 0x12; one each per container); 0x12 remains UNKNOWN (not the HASH
digest, the container digest, nor MD5/SHA-1/SHA-256 of any tested region), and the FSSM payload's
own unknown constants (+0x68, +0x70, +0xA8 sentinel) and the trailing per-shader symbol section are
recorded with the exact oracle run that would close each. No field the layer reads today is shown
wrong: the layer reads code offset/size, flags bit 5, VGPR count, the two root tables, LDS bytes for
mesh programs and CS stage settings, and ignores the rest.

## 1. Method

### 1.1 Sources read (read-only)

- E: analysis documents (container/format sections): main doc 3.6 (lines 308-316), 5.3 (580-592),
  4.C2 (440-442), 4.C6 (454), 4.C9 (463), 4.C11 (467), 4.G4 (514), 6 Phase-2 (643-651); repo-surface
  4.1 (633-648), 4.4 items 1 and 6 (696-709); prior-work 7.5 item 3 (689-691); public-gdk rows for the
  shader compiler (152-153) and the NDA boundary line (156). Citations per fact in section 9.
- Repository source at HEAD `0e4e292`: `crates/victory-shader/src/native.rs` (format doc 1-69,
  constants 76-140, `native_programs` 442-470, `unpack` 697-714, `programs` 768-865, tests
  984-1728), `dxbc.rs` (container layout 1-11, parse 66-120), `dxil.rs` (program header 1-10,
  parse 87-121), `emit/mod.rs` (translate entry 587-604), `spill.rs`, `io.rs`, `lower.rs`,
  `resource.rs`, `structure.rs`, `crates/victory-gpu/src/pipeline.rs`.
- Saved title containers: `C:\work\victory-test\shaders-r2` (2010 `.cdxil`, 2010 translated
  `.dxil`, 104.0 MB) and the census `shaders-r2-census.txt` (990 B). Read-only; no bytes copied.
- Saved official reference dump: `C:\work\victory-test\shaders-audit\d3e44e75.xbox.asm.txt`
  (120,381 B; the official compiler's per-stage dump of one of the 2010 containers) and the matching
  `.pc.asm.txt`. Read-only; only field names/values were compared, nothing is quoted.
- Local 2026.10 official compiler output used as a **cross-generation check only**:
  `C:\work\gdkx-tools\out2\u2_*.bin` (8 containers: CS, CS-wave32, CS-wave64, MS, PS, VS, VS-16bit,
  VS-debug) and `corpus-summary.txt`. These are compiler output, stay outside the repository, and
  only their derived field values are used here.

### 1.2 Derivation procedure (one-shot, in-memory, no file written)

A single in-memory program read each `.cdxil` read-only and parsed it exactly as the layer does:
DXBC header/part table (`dxbc.rs:66-115`), the `DXIL` part, its `XDAT` index at part+0x18, each
entry's `(kind, offset, size)`, the `XBCH` header and zlib stream, the `FSSM` header and payload,
the payload's stage-slot pointers, and the one 0x54-byte record at the recorded stage slot. For every
record the program recorded: all record bytes/full word values, the tables' offsets/counts and their
arithmetic relation to the payload size, the container's own independent values (program kind and
shader model from the DXIL part header, the compute program's `COMPUTE_PGM_RSRC2` from the CS stage
data, the mesh stage data's user-SGPR byte, the root-layout entries), and the XDAT kinds/sizes. All
cross-tabulations in this note are counts over the 2010 containers (plus, where stated, the 8 saved
official containers). No dump file or JSON was produced because this round was restricted to writing
this document.

### 1.3 Cross-checks performed

- Two independent generation: the 8 official 2026.10 compiler containers reproduce the payload header
  constants, the record-at-0xB0 placement, the record +0x10/+0x18/+0x40/+0x44/+0x48 values and the
  per-stage stage-data sizes seen in the 2010 title containers (section 2.4/3).
- One official per-stage dump (`d3e44e75`, compute): its reported code size 6144, VGPR 43, SGPR 49,
  LDS 0, float mode 192, root-layout count 39, used-resource count 6 and wave size 64 equal the
  record's +0x08, +0x50 bits 0-9/20-27, +0x4C, +0x44, +0x38, +0x3C and flags bit 5 (clear).
- Internal two-way checks inside each container: flags bits 16-25 against an independent user-SGPR
  value (compute RSRC2, mesh stage data, root-layout entries); record LDS bytes against the compute
  RSRC2 LDS granule; the tables' offsets against code end and each other; `XBCH` packed/unpacked
  sizes against the blob sizes; `XDAT` offsets against 4-byte alignment and part end.
- Prior recorded rounds: worklist rounds 58/65 (official compiler reproduces the container format)
  and round 66 (`docs/research/title-shader-census.md:43-70`, flags bit 5 settled on title data).

### 1.4 Limits of this round

- The title sample is one early-game capture and contains no GS/HS/DS/LS/ES program; the merged-stage
  stage-data layout stays unread (section 7, U8). It also carries no XDAT kind 0x0A/0x0C/0x0E/0x10.
- No oracle was called. The one saved official shader dump is compute only, so fields that need a
  per-stage dump (U2-U6) are listed with their exact run, not decided.
- The 8 synthetic containers are compiler output of known HLSL inputs, not shipped titles; they are
  used only to separate "compiler-generation artefact" from "format constant".

### 1.5 NDA / GPL-3.0 boundary compliance

Only independently derived facts are recorded: offsets, sizes, counts, numeric constants, field
meanings and the derivation method, all with the verification method stated. No container bytes or
byte listing, no `-dumpbin` text, no ISA, no GDK binary/library, no PDB-derived name, no header text
or comment, and no title data (the trailing symbol section holds title shader names; those contents
are deliberately not recorded here). The corpus and compiler outputs stay outside the repository;
tests proposed below carry hand-written literal values only.

## 2. The container as the corpus has it

### 2.1 DXBC and the DXIL part

- Every one of the 2010 `.cdxil` files is a DXBC container (`dxbc.rs:1-11`): version u16 pair
  (1,0), exactly 7 parts in the same order `SFI0, ISG1, OSG1, PSV0, HASH, DXIL, PRIV` (2010/2010).
  The `HASH` part's data is 20 bytes: a zero u32 then a 16-byte value (2010/2010).
- The `DXIL` part (data start = part header + 8) is: 0x18-byte program header, then the `XDAT`
  index and its blobs. Program header facts (2010/2010): version u32 = kind<<16 | 0x66 with program
  kinds PS 0 (785), VS 1 (192), CS 5 (653), MS 13 (380); size field = part data bytes / 4; ASCII
  `DXIL` magic at +0x08; dxil version 0x106 at +0x0C; bitcode offset at +0x10 and size 4 at +0x14.
  The bitcode offset, relative to the `DXIL` magic, points at the 4-byte stripped-bitcode sentinel
  inside the 0x07 blob (below) in 2010/2010. The layer's `DxilProgram::parse` (`dxil.rs:87-121`)
  would reject these containers (the "bitcode" is not LLVM bitcode); it is exported but not called
  on the title path, which goes through `native_programs` only (`emit/mod.rs:587-604`).

### 2.2 XDAT index

At DXIL-part +0x18 (2010/2010): ASCII `XDAT`, u32 entry count = 3, u32 entry-table offset = 0x24
(part-relative), then three 12-byte entries `(u32 kind, u32 offset, u32 size)`. The entry table
starts at 0x24 and ends at 0x48; the three title entries are always in this order:

| kind | offset | size | the layer reads it? |
|---|---|---|---|
| 0x12 | 0x48 (fixed) | 16 | no (skipped by the kind filter) |
| 0x0D | 0x58 (fixed) | 261..70,078, variable | yes (the native FSSM blob, XBCH-wrapped) |
| 0x07 | 4-byte aligned after 0x0D | 28 (fixed) | no (skipped) |

The 0x07 blob starts at align4(previous end) and the DXIL part ends exactly at its end (padding 0-3
bytes in 2010/2010). Its structure is a 0x18-byte program-header copy plus 4 bytes: version u32 at
+0x00 (equal to the part's program version), u32 at +0x04, ASCII `DXIL` at +0x08, 0x106 at +0x0C,
0x10 at +0x10, 4 at +0x14, and the 4-byte sentinel at +0x18. In the 8 containers whose bitcode
is present (official compiler output) the u32 at +0x04 has bit 31 set and its low 31 bits equal the
blob's own size/4 (8/8); in 2010/2010 title containers bit 31 is also set and the value is larger
than the 28-byte blob can hold, so the field reads as a program size in dwords with a flag bit that
is retained when the bitcode is stripped, while the blob itself is truncated to 28 bytes. The layer
never reads the 0x07 blob or this header.

### 2.3 XBCH and the FSSM header

The 0x0D blob is (2010/2010): ASCII `XBCH`; u32 version 3; packed size u64; unpacked size u64;
zlib stream from +0x18. Invariants reproduced 2010/2010: entry size = 0x18 + packed size; and the
unpacked size equals the complete FSSM blob size (0x10 + payload). The layer's `unpack`
(`native.rs:697-714`) checks magic/version, both u64 sizes and inflates exactly to the stated size.

The unpacked blob is ASCII `FSSM`; u32 version 0x101 (2010/2010); u64 payload size = actual
payload bytes (0x10 excluded; 2010/2010); payload follows at +0x10. The layer's `programs`
(`native.rs:768-865`) checks the magic, version, payload size and the payload's graphics slot count.

### 2.4 FSSM payload header, record and section order

Payload bytes (derived positions; identical in the 8 official-compiler containers, see 3):

| payload offset | width | value observed (2010 title + 8 official) | layer reads? |
|---|---|---|---|
| +0x00 | u64 | 6 (graphics slot count) | yes, must equal 6 (`GRAPHICS_SLOT_COUNT`) |
| +0x08..+0x60 | 12 x u64 | stage slot pointers, 8-byte stride; see below | yes, only the 8 slots named in `SLOTS` |
| +0x68 | u32 | 2 for VS/PS; 0x20002 for MS; 0x30002 for CS | no |
| +0x6C | u32 | 0 | no |
| +0x70 | u32 | 0x44 for VS/PS/CS; 0x45 for MS | no |
| +0x74..+0xA4 | - | zero in every container | no |
| +0xA8 | u64 | 0xDEAD_BEEF_DEAD_BEEF sentinel | no |
| +0xB0 | - | the stage record begins here (2010/2010 and 8/8) | yes (through the slot pointer) |

Slot pointers present in the title sample: +0x28 VS (192), +0x30 PS (785), +0x48 MS (380), +0x60 CS
(653); every other slot (+0x08 LS, +0x10 HS, +0x18 ES, +0x20 GS, +0x38, +0x40, +0x50, +0x58) is the
0xDEAD_BEEF_DEAD_BEEF sentinel in all 2010 containers. Every present pointer equals 0xB0. This is the
exact mapping `native.rs:86-95` documents; the doc names LS/HS/ES/GS at +0x08..+0x20, leaving
+0x38/+0x40/+0x50/+0x58 with no observed producer.

Section order after the record (2010/2010): record (0x54) at +0xB0, then stage data at +0x104 with a
fixed size per stage, then code, then the root-layout table, then the used-resource table, then a
trailing unread section:

| stage | stage-data bytes at +0x104 | first code offset | record +0x38/+0x3C in the audited dump |
|---|---|---|---|
| CS | 60 (0x3C) | 0x140 | root-layout count 39, used count 6 |
| VS | 500 (0x1F4) | 0x2F8 | (per-container, from tables) |
| MS | 1116 (0x45C) | 0x560 | (per-container, from tables) |
| PS | 3572 (0xDF4) | 0xEF8 | (per-container, from tables) |

Section-arithmetic invariants reproduced over all 2010 records: record +0x00 (code offset) equals
0xB0 + 0x54 + the stage-data size above; record +0x08 (code size) ends exactly at the root-layout
table offset; used-table offset = layout offset + 20 x layout count; payload ends after the used
table + trailing section. When a table count is 0, that table's offset field is the
0xDEAD_BEEF_DEAD_BEEF sentinel instead of 0 (layout: 3 records, used: 69 records; both zero in the
same 3), and the layer's `table()` helper (`native.rs:796-803`) returns empty before reading the
offset, so it tolerates this.

## 3. The 0x54-byte stage record: calibration table

One record per container in the title sample; all offsets are record-relative. "2018" below = the
2010 title containers + the 8 official-compiler containers. Classes: KNOWN = established by a prior
recorded verification and reproduced here; DERIVED = supported by this census but not yet
cross-checked against an independent oracle; UNKNOWN = semantics not determined (oracle in section 7).

| off | width | observed value / relation | class | layer use (file:symbol) |
|---|---|---|---|---|
| +0x00 | u64 | code offset in the payload; = 0xB0 + 0x54 + stage-data size (constant per stage) | KNOWN (doc 1-61, rounds 58/65) | read: `native.rs:790` `programs` |
| +0x08 | u64 | code bytes; code end = root-layout table offset | KNOWN | read: `native.rs:790` |
| +0x10 | u32 | 0 in all 2018; no other value seen | UNKNOWN (reserved/zero) | not read |
| +0x14 | u32 | flags word, decomposed in 3.1 | bit 5 KNOWN; rest DERIVED | bit 5: `native.rs:856` |
| +0x18 | u32 | 0 in 1969; 4 in 41 (all VS; exactly when flags bits 2 and 26 are set; the 3 VS among the 8 official containers also have 4) | DERIVED correlation; semantics UNKNOWN | not read |
| +0x1C..+0x27 | 12 B | 0 in all 2018 | UNKNOWN | not read |
| +0x28 | u64 | root-layout table offset; sentinel when +0x38 = 0 | DERIVED invariant | read: `native.rs:804` |
| +0x30 | u64 | used-resource table offset; sentinel when +0x3C = 0 | DERIVED invariant | read: `native.rs:817` |
| +0x38 | u32 | root-layout entry count; audited dump's root-signature layout count = 39 = this value; 20 x this + table offset = used-table offset | DERIVED (+ one-dump corroboration) | read: `native.rs:804`, `817` |
| +0x3C | u32 | used-resource entry count; audited dump's used-resource count = 6 = this value | DERIVED (+ one-dump corroboration) | read: `native.rs:817` |
| +0x40 | u32 | per-program-kind constant: VS 0x00020004 (192), PS 0x00020105 (785), MS 0x00020607 (380), CS 0x00020306 (653); identical in the 8 official containers. High u16 = 2; low u16 = 0x0004/0x0105/0x0607/0x0306 for VS/PS/MS/CS (low 3 bits 4/5/7/6). Semantics unknown. | DERIVED | not read |
| +0x44 | u32 | 0x000000C0 in all 2018; the audited compute dump reports float mode 192 = 0xC0 | DERIVED (+ one-dump corroboration) | not read |
| +0x48 | u32 | 0 in all 2018; the audited compute dump reports scratch size 0 (not discriminating) | UNKNOWN (`scratch_size` candidate) | not read |
| +0x4C | u32 | LDS bytes. VS/PS/MS 0 in the title sample (official MS sample: 0x1000); CS exact bytes: 0 in 517, 50 further distinct values (4..32768) in the rest; compute RSRC2 granule = 0 when this is 0 else max(512, round-up(v,512)), 653/653. Audited compute: 0 = dump's LDS byte size 0. | KNOWN (doc line 60) + DERIVED exact-vs-granule relation | mesh only: `native.rs:851`; compute uses RSRC2 instead |
| +0x50 | u32 | bits 0-9 = VGPRs used (observed max 200), bits 20-27 = SGPRs used (observed max 107), bits 10-19 and 28-31 zero in all 2010; audited compute 43 and 49 = dump VGPR/SGPR 43/49 | KNOWN (doc line 22) + corroborated | VGPR only: `native.rs:792`; SGPRs not read |
| +0x54 | - | end of record; stage data follows | KNOWN | - |

### 3.1 The flags word (+0x14), decomposed

All 2010 flags words fit exactly `(user_sgprs << 16) | (0x0400_0000 VS variant) | (0x20 wave32) |
(0x4 VS variant)`; the complement of that mask is zero for every record. Counts:

| bit(s) | value / check | class |
|---|---|---|
| bit 5 (0x20) | wave32: CS 234/653, PS 244/785, VS 0, MS 0. Already settled against the official dump in round 66 (`title-shader-census.md:43-70`); the audited compute record has bit 5 clear and the dump reports wave size 64. | KNOWN |
| bits 16-25 | user-SGPR count. CS: equals `(COMPUTE_PGM_RSRC2 >> 1) & 0x1F` 653/653 (audited: 10). MS: equals the user-SGPR byte of the mesh stage data 380/380. VS/PS: equals max(user-data dword + SGPRs) over the root-layout entries 2007/2010; the 3 exceptions are VS records with empty layout and used tables and 8 total SGPRs (`58c9487ae46facf1`, `afad629131a4d329`, `be8f89e067461577`). Ranges: CS 5-12, MS 13-17, PS 9-20, VS 8-20. | DERIVED |
| bits 2 + 26 (0x4, 0x0400_0000) | set together in exactly 41/2010 records, all VS; never set in CS/MS/PS/VS otherwise. Exactly co-occurs with +0x18 = 4. The 8 default-compiled official containers set them only for VS (3 of 3 VS), so it is not a 2020-compiler artefact. Meaning UNKNOWN (plausible family: a VS compiled for use with another stage - the module doc's "two programs, for use with and without a geometry shader", `native.rs:4-5`; not proven). | DERIVED correlation / UNKNOWN semantics |

## 4. XDAT kinds and program-kind feature flags (counts)

XDAT kind counts, title sample (2010 containers, one native blob each): kind 0x07 = 2010, 0x0D = 2010,
0x12 = 2010; kind 0x0A/0x0C/0x0E/0x10 = 0. The 8 saved official containers carry five kinds per
container: 0x07, 0x0A (`xbop`, 8 bytes), 0x12 (16 bytes), 0x0D and 0x10 (16 bytes). The title build
strips 0x0A and 0x10 (0x10 is the shader hash: `native.rs:66-69`; reproduced here as the official
containers' 0x10 blob being byte-identical to the last 16 bytes of that container's 20-byte HASH
part, 8/8). 0x12 is present in both generations and UNKNOWN (section 7, U1).

Per-stage flag-word population (2010 records; "distinct" = number of distinct u32 values):

| stage | records | distinct words | bit 5 wave32 | bits 16-25 range | flag bits 2+26 |
|---|---|---|---|---|---|
| CS | 653 | 14 | 234 | 5-12 | 0 |
| PS | 785 | 14 | 244 | 9-20 | 0 |
| VS | 192 | 16 | 0 | 8-20 | 41 |
| MS | 380 | 5 | 0 | 13-17 | 0 |

Program kinds (DXIL program version, 2010/2010): PS 785, VS 192, CS 653, MS 380; shader model 6.6
all; DXIL version 0x106 all. No other kind/version occurs in the title sample; the layer's
`ShaderKind` table is untouched by this census.

## 5. What the layer reads today (file:symbol)

- `native.rs:442-470` `native_programs`: XDAT at +0x18; count; iterates entries at the **hardcoded**
  +0x24 (the entry-table-offset field at part+0x20 is never read; it is 0x24 in all 2010 title and
  8/8 official containers); keeps kinds 0x0C/0x0D only, skipping 0x07/0x0A/0x0E/0x10/0x12.
- `native.rs:697-714` `unpack` and `719-766` `inflate_zlib_exact`: XBCH magic/version/sizes.
- `native.rs:768-865` `programs`: FSSM magic/version/payload size/slot count; the 8 documented slot
  pointers (`SLOTS`, lines 86-95); record code offset/size; flags bit 5; VGPR bits 0-9; layout table
  (+0x28/+0x38) and used table (+0x30/+0x3C); stage data at record+0x54, of which it reads CS
  RSRC2/threads (+0x24/+0x28) and the PS/VS/MS IO tables (`ps_io` 877-923, `vs_io` 940-954,
  `ms_io` 956-971); record +0x4C LDS bytes for MS only.
- Consumption of the decoded values: word size `wave64` feeds the IR lane model everywhere
  (`spill.rs:30` `ir::build`; `structure.rs`; `resource.rs`; `emit/lower.rs:1275` `1459`);
  VGPR bound `vgprs` feeds register renaming (`spill.rs:30`, `ir.rs:1636`); `layout`/`used`
  feed resource tracking (`emit/mod.rs:612` `resource::track`) and root-data ABI
  (`resource.rs:601-602` `HwStage::user_sgpr`); `StageIo` feeds IO raising (`io.rs:197`
  `raise`) and lowering (`lower.rs:1255-1257` CS LDS, `1453-1461` MS LDS); `pipeline.rs:276-291`
  reads CS threads and the used list to build the host pipeline.
- Never read (so their semantic unknowns are currently harmless): record +0x10, +0x18..+0x27,
  +0x40..+0x4B, the SGPR half of +0x50; the payload's +0x68/+0x70 and trailing section; the DXIL
  program header and the 0x07/0x12 blobs; the HASH part (the layer computes its own hash in
  `emit/container.rs`); the PRIV part. The XDAT entry-table-offset field at part+0x20 is the one
  unread field whose value the parser tacitly assumes.
- The translate entry (`emit/mod.rs:587-604`) parses the container, calls `native_programs`, and
  takes the first program whose stage is VS/PS/CS/MS; a container with only merged stages
  (LS/HS/ES/GS) would parse but be refused with "a container without a vertex, pixel, compute or
  mesh program". `pipeline.rs:283-289` applies the same filter.

## 6. Deterministic test plan: in-repo synthetic containers

All vectors below are hand-written bytes the lead can generate inside the repository (extend the
existing builders `fssm`/`xbch`/`part` at `native.rs:1016-1074` with one builder that reproduces the
title shape). No GDK, no corpus, no title bytes enter the tests.

Proposed builder: `title_like_part(programs: &[(HwStage, &[u8])])` = DXBC container with a `DXIL`
part whose payload is: 0x18-byte program header (kind<<16|0x66, part size/4, `DXIL`, 0x106, bitcode
offset/size pointing at a 4-byte sentinel); XDAT count 3 + offset 0x24 + entries 0x12(16 B),
0x0D(XBCH of an FSSM blob), 0x07(0x18-byte header copy + 4-byte sentinel, size 28); FSSM v0x101 with
payload = header 0xB0 (count 6 at +0, slot pointers at +0x28/+0x30/+0x48/+0x60 = 0xB0 for the
programs built, sentinel elsewhere, 0x68/0x70 constants, 0xA8 sentinel), record(s) at 0xB0 with a
fixed per-stage stage-data size, code, layout/used tables (or sentinel offsets when count 0), and an
arbitrary trailing section.

| id | vector | expected (pins) |
|---|---|---|
| V1 | builder above with one CS program | parses; program field-equal to the CS expected record; proves the whole title shape is accepted |
| V2 | as V1 but the XDAT entry-table-offset field at part+0x20 = 0x2C (entries still at 0x24) | still parses: the field is ignored today. Deliberate pin; if the parser is later hardened to check it, this test changes with the change |
| V3 | as V1 but entry order 0x0D before 0x12, and an extra unknown kind 0xEE between them | parses; only 0x0D consumed; unknown kinds ignored |
| V4 | 0x12 blob = 16 arbitrary nonzero bytes | parses; no visible effect |
| V5 | 0x07 blob header fields all wrong (e.g. version 0, size 0) and its size 28; and a variant with no 0x07 entry at all | parses; native program unchanged (the 0x07 blob is never read) |
| V6 | record +0x10 = 0xFFFF_FFFF, +0x18..+0x27 = pattern, +0x40 = 0xDEAD_5A5A, +0x48 = 7 | parses; program identical to V1 (the bytes are unread) |
| V7 | payload +0x68 = 0xFFFFFFFF, +0x70 = 0, +0xA8 arbitrary | parses; program identical to V1 |
| V8 | flags: set bit 5 (wave32) -> `wave64 == false`; separately set bits 16-25/2/26 with bit 5 clear -> `wave64 == true` (only bit 5 read); +0x50 = bits 10-19/28-31 set plus VGPR 43 -> `vgprs == 43` (mask) |
| V9 | CS: record +0x4C = 0x1000 but stage-data RSRC2 LDS granule 0 -> `ComputeIo.lds_bytes() == 0` (record not used); MS: record +0x4C = 0x800 once the mesh IO is valid -> `MeshIo.lds_bytes == 0x800` (record used) |
| V10 | tables: count 0 + offset sentinel -> parses with empty tables; count 1 + offset sentinel -> `Malformed("FSSM root table out of bounds")` (or the named error the lead chooses) |
| V11 | XBCH: packed size = entry size - 0x18 and unpacked = FSSM size (round-trip); one-byte-too-small packed header -> error; unpacked one less/more -> error (existing tests cover the inflate side; add the header-relation assertions) |
| V12 | program header / 0x07 header deliberately inconsistent (bitcode offset 0, size 0, sentinel changed) | native parse unaffected (never read on this path); the test records that the path does not depend on the program header |
| V13 | payload trailing section = arbitrary bytes (e.g. 64 B) | parses; no `NativeProgram` field exposes them (structural pin: the struct has no such field) |
| V14 | one-record FSSM whose +0x20 GS slot points at a valid 0x54 record with code bytes | `native_programs` returns a `HwStage::Gs` program with `StageIo::None`; `emit::translate` refuses the container with the VS/PS/CS/MS selection error. Pins today's merged-stage boundary: record read, stage data unread |

Acceptance criteria:
1. The vectors are hand-written literal values, no GDK/corpus/title bytes, no env var, no `#[ignore]`;
   the tests run on a bare CI runner.
2. `cargo test -p victory-shader --lib` passes; record the before/after pass/fail/ignored counts in the
   commit message (the workspace baseline at HEAD `0e4e292` is the round-58/66 figure the lead quotes;
   this task did not run tests).
3. The tests pin every "unread/ignored" claim in section 5 that a future parser change could break;
   each is named after the field it pins.
4. If the lead also updates `native.rs`'s format document (lines 8-61) with the facts here, the added
   text is derived-values-only, states the method, and does not copy this record's prose verbatim.
5. `cargo xtask policy --staged` passes; LF; no new binary/JSON/CSV; no file above the policy size.
6. No behaviour change in this landing: the vectors are new tests (and comments only). A change that
   starts reading a previously unread field is a separate commit with its own evidence.

## 7. Remaining unknowns and the exact oracle run that closes each

No oracle was run this round. Each item names one run the lead can make read-only, with all writes
outside the repository.

- U1 — 0x12's meaning (16-byte value, present in both generations). Not the HASH-part value, not the
  DXBC digest, and not MD5/SHA-1/SHA-256 of the native FSSM blob, payload, code, stage data, record,
  0x07 blob, whole container, digest-zeroed container, PSV0, PRIV or the signature parts (all tested,
  0 matches). Oracle: compile one HLSL source with two variants that differ only in something a hash
  could cover (e.g. add an unused function / change debug info), run
  `dxc.exe -dumpbin` on both and compare 0x12; or use the official container API route of main doc
  4.C6 (load the compiler DLL, load the container, read the shader/stats interfaces) and compare the
  reported hash fields. A hit names it; otherwise record it as a compiler-private digest.
- U2 — record +0x10 (zero everywhere). Oracle: the same container API / `-dumpbin` field list on one
  container per stage; if no printed field equals 0 and no option changes it, it is reserved-zero.
- U3 — record +0x18 = 4 correlation with flags bits 2/26 (41 title VS, all 3 default 2026 VS). Oracle:
  dump a plain title VS without the bits, one of the 41, and one official VS; compare the dump's
  abi block (stage/fetch/streamout/global-table booleans and any per-part size). A field that flips
  with the flag names it; then re-run the same comparison on a GS/HS container (U8).
- U4 — record +0x40's per-stage constant. Oracle: one `-dumpbin` on a saved container per stage
  (CS is already audited; VS/PS/MS are needed) and a diff of every printed field against the record
  bytes; the field name that matches is the semantic. If none matches, it is a format-only constant.
- U5 — record +0x44 = 0xC0 = float mode (single compute corroboration). Oracle: VS/PS/MS dumps (as U4);
  if every stage reports the same float-mode value, the constant is explained; if a stage differs,
  +0x44 is stage-specific and the constant is not a float mode.
- U6 — record +0x48 (zero everywhere; `scratch_size` candidate). Oracle: compile a shader that needs
  scratch (e.g. a large local array or recursion-free spill-heavy loop), dump it, and compare the
  reported scratch size with the record word; a nonzero match closes it.
- U7 — payload +0x68 (2 / 0x20002 / 0x30002) and +0x70 (0x44 / 0x45). Oracle: dump containers from
  the option/stage matrix of G3 (including `lib_6_x`, RT and amplification if the compiler emits
  them) and observe which printed pipeline/stage field tracks these two words; a container that
  changes one word without the other gives the split.
- U8 — merged-stage stage-data layout (LS/HS/ES/GS), the only record field still called out as unread
  in the module doc (`native.rs:63-64`). Oracle: compile a vertex+geometry or hull/domain HLSL pair
  with the official compiler (`-T gs_6_6` / `-T hs_6_6` / `-T ds_6_6`, writes outside the repo),
  run `-dumpbin`, and parse the FSSM payload: the slot pointer, the record and the stage data can
  then be compared with the dump's abi block (fetch-shader, streamout, LS/ES/GS part-size fields);
  or wait for a title scene that produces a GS/HS container.
- U9 — the trailing section after the used-resource table (unread; 45-1693 B in the 1941 records with a
  used table, 44-70 B in the 66 without; it contains the per-shader symbol name, which the official
  dump prints as its "symbol info" block; title names must never be committed). Oracle: compile one
  source with and without debug info (`-Zi`/`-Qembed_debug` vs `-Qstrip_debug`) and diff the section;
  compare with the dump's symbol-info block (entry count, allocation size, per-entry code offset,
  name offset, size, registers, scratch and indirect-call fields). Layout is then derivable from two
  known cases.
- U10 — whether the XDAT entry-table-offset field (part+0x20) can ever differ from 0x24. It is 0x24 in
  all 2018 containers. Oracle: run the official compiler over the G3 option matrix and check the field
  on every output; if it is invariant, add a named error/comment at the hardcoded entry computation
  (test V2 then pins the choice). No behaviour change is proposed before that.

## 8. Classification summary

KNOWN (recorded+reproduced): DXBC part layout and the title part set; DXIL program version/kind/SM/
DXIL version; XDAT kind set and sizes/order in the title sample; XBCH v3 header and size invariants;
FSSM v0x101 header/payload-size/graphics-slot-count; record code offset/size, flags bit 5, layout/used
table offsets+counts and their sentinel rule, LDS bytes (doc), VGPR/SGPR fields; the payload header
layout (12 slot pointers, record at 0xB0).
DERIVED (this census, no independent oracle yet): flattening of the flags word to
`user_sgprs<<16 | VS-variant bits | wave32` (2007/2010 + 380/380 MS + 653/653 CS, 3 VS exceptions);
the +0x18 = 4 correlation; the per-kind +0x40 constants; +0x44 = 0xC0 (one-dump corroborated);
the payload +0x68/+0x70 constants; the 0x07 header's size-with-flag-bit field; the table/section
arithmetic invariants; the per-stage stage-data sizes. UNKNOWN: +0x10; +0x18..+0x27 semantics;
+0x40/+0x48 semantics; +0x4C's relation to MS/VS/PS (values zero in this sample); the two payload
header constants' names; the trailing symbol section layout; the merged-stage stage-data layout;
0x12's meaning; whether the XDAT offset field can vary.

## 9. E: document support (container/format sections)

- Main doc `E:\GDK-2026.10-全解析与改造全集.md` 3.6 (308-316): the official Scarlett compiler runs on
  PC, precompiles by default, and produces the DXBC container with a DXIL part that has the XDAT
  prefix and the native tail; the official dump prints per-stage register/code/option fields; the
  embedded hash equals the dump's shader hash. 5.3 (580-592): a worked byte-level container example,
  and the statement that XDAT entry format, XBCH v3, FSSM 0x101, slot table and record layout agree
  with `native.rs`, so official output can be fed to the layer's parser. 4.C2 (440-442): the planned
  parser-consistency comparison. 4.C6 (454): the container API route and the still-undecoded
  0x0E/0x12 blobs. 4.C9 (463) option matrix; 4.C11 (467) stage coverage (GS/DS/HS absent); 4.G4 (514)
  2020-vs-2026 dump comparison. 6 Phase-2 (643-651): local-corpus 100% parse acceptance.
- Repo-surface `E:\repo-surface.md` 4.1 (633-648): the layer's container/native-program pipeline and
  the format documentation `native.rs:1-137`. 4.4 item 1 (696-699): container-format comparison as
  the top GDK-shader task, explicitly "record 0x54, root-layout/used-resource 20-byte entries, stage
  data offsets". 4.4 item 6 (707-709): 0x0E needs compiler output or real samples.
- Prior-work `E:\prior-work.md` 7.5 item 3 (689-691): the Xbox DXC/console shader compile and
  container are a "potential value, never done, research item" - this round is that item for G2.
- Public-gdk `E:\public-gdk.md` rows for the shader compiler (152-153) and the NDA boundary line
  (156) fix what may be used and what must stay local.
- Repository evidence records cited: `docs/research/title-shader-census.md:24-41` (census),
  `43-70` (bit 5 settled against the official dump), `72-81` (synthetic wave32 anomaly),
  `83-91` (next targets); `docs/engineering-worklist.md` round 58 (line 129), round 65 (line 289),
  round 66 (line 315); `docs/research/gdkx-start-plan.md:168-217` (G2 scope/status).

## 10. Reproduction and artefacts

- Read-only inputs: the 2010 containers + census as in 1.1, the one saved official dump pair, and the
  8 official-compiler containers. None was modified; nothing was written to `C:\work\victory-test`
  or E:.
- The derivation is a one-shot read-and-count pass (1.2); re-running it means re-implementing the same
  10-line container walk over `.cdxil` and counting the fields listed in sections 2-4. No script or
  intermediate file was written this round. When the lead wants a durable script, it belongs outside
  the repository (e.g. `C:\work\gdkx-tools\abi\fssm_census.py`) like the G1a parser; the in-repo
  artefact stays the discrete test vectors of section 6.
- Nothing in this note depends on a build, a title run, a GDK path at test time, or a compiler call;
  the proposed tests are GDK-free.
