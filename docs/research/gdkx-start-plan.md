# GDKX workstream (workstream 3): start plan

Status: opened 2026-12-02 after the handoff's "round 159 addendum a - GO for GDKX". Workstream 3 of
the four workstreams in `docs/pc-native-memory-handoff.md` (lines 1189-1219): official-oracle,
format and translation work. This plan is a research artefact: it changes no code and makes no
claim of a run. It was written read-only against the owner's fork at HEAD `8866d77`
(`feat/pc-native-memory`, one unrelated working-tree change under
`crates/victory-gpu/src/descriptor/host.rs` that belongs to the in-flight memory round).

Evidence labels: DOCUMENT-SUPPORTED (a cited section of one of the four E: analysis documents, or
of the GDKX 2026.10 material read locally), SOURCE-CONFIRMED (current repository source),
EXPERIMENTALLY-VERIFIED (a recorded, reproducible run), INFERRED, UNKNOWN. Repository facts marked
"this round" were inspected read-only while writing this plan.

Sources read for this plan (all read-only):

- `E:\GDK-2026.10-全解析与改造全集.md` section 0 (TL;DR, lines 18-44) and sections 3.1, 3.4, 3.6,
  4.A11/A12, 4.C, 4.D, 4.E, 4.I, 5.2-5.4, 6, 7.2/7.3, 8, 9.3/9.4.
- `E:\prior-work.md` section 0 (lines 15-56); `E:\public-gdk.md` section 0 (lines 9-16) and
  sections 4 (license) and 6 (integration modes); `E:\repo-surface.md` section 0 (lines 21-43),
  section 3.10 (the "reverse-engineered" list, lines 602-625), section 4.4 (lines 687-709),
  section 5 (priority table, lines 713-743) and section 6 (tests pinning ABI, lines 746-777).
- `docs/engineering-worklist.md` sections 1-6 and rounds 58-66 (lines 129-330), plus the closed
  156.x ledger (lines 996-1012) for the current round state.
- `docs/research/bcpack-oracle.md` (round 64) and `docs/research/title-shader-census.md` (round 66).
- `docs/asset-policy.md`, `AGENTS.md` (repository rules that bind every commit below).

## 1. Ground rules (binding for every item)

1. **Order.** Workstreams 1 and 2 (memory) keep the serial title slot; workstream 3 may run
   whenever an item needs no title run. Any item that needs a same-stage run queues behind the
   memory block. The exception rule from the handoff applies: a GDKX item needed to verify a
   memory decision is recorded when taken.
2. **E: is read-only source material.** Never write, move, rename, delete, extract in place, or
   build inside `E:\2026.10-GDKX-10.0.26100.9661`. Working copies already exist outside it:
   `C:\work\gdkx-extract\{gxdk,gaming-tools}` (headers, libs, oracle DLLs) and
   `C:\work\gdkx-tools\{scarlett,corpus2,out2}` (compiler and synthetic corpus). They stay
   outside the repository.
3. **Saved title material is read-only.** `C:\work\victory-test\shaders-r2\`,
   `shaders-r2-census.txt`, `shaders-audit\` and `bcpack-oracle\` are read-only while the
   title slot is in flight; none of their bytes may enter the tree (asset policy rule #1).
4. **NDA/GPL-3.0 boundary (per commit).** Only independently derived facts may be committed -
   constants, sizes, struct field layouts, method names/offsets, error codes, behaviour rules -
   with the verification method stated in the commit and in the record. Never commit header text,
   header comments, NDA documentation text, SDK binaries, compiler output (containers, ISA,
   disassembly), PDB-derived names, or reference data. Tests that need a real oracle take a path
   from an environment variable and skip when it is unset (the pattern of
   `victory-formats::bcpack::tests::external_packed_streams`,
   `crates/victory-formats/src/bcpack.rs:3782-3800`); CI never needs GDK.
   Rationale: main doc 7.2 (lines 754-761), 7.3 (763-769), 7.5 (777-804); public-gdk sections 0, 4.2-4.3 and 6; `docs/asset-policy.md:9-24`.
5. **No wholesale replacement without evidence.** The translator (`victory-shader`) is not
   replaced by a driver/compiler: the GDK toolchain is a corpus and oracle source only
   (main doc 4.C, 8.9; repo-surface 4.4 item 6). Tables are not reordered on header evidence
   alone: the header level and the title's compiled ABI can differ (main doc 8.1, 8.8), so a
   table change needs a title-capture cross-check.
6. **Instrument first, default off.** Behaviour changes follow a recorded defect, a deterministic
   test, and (where the title path is touched) a same-stage run with a recorded comparator. No
   incomplete items are merged.

## 2. What is already closed (do not redo)

| Closed item | Record | Evidence |
|---|---|---|
| Official 2026.10 Xbox compiler reproduces the container format; its compute container translates end to end | worklist round 58 (129-168); round 65 (289-313) | EXPERIMENTALLY-VERIFIED |
| XDAT/XBCH v3/FSSM 0x101/record/slot tables match `native.rs`'s documented format on official containers (vs/ps/cs/ms/wave/debug) | worklist rounds 58, 65; `C:\work\gdkx-tools\out2\corpus-summary.txt` | EXPERIMENTALLY-VERIFIED |
| FSSM record flag bit 5 = wave32, on 2010 saved title containers (CS 234/653, PS 244/785, VS/MS 0) | `docs/research/title-shader-census.md` lines 43-70; worklist round 66 | EXPERIMENTALLY-VERIFIED |
| `XGSuggestSwizzleMode` rules corrected to the official library's answers (flags=memory footprint, reserved layout, UAV) | worklist round 59; `crates/victory-formats/src/texture.rs:1462`; `crates/victory-hle/src/modules/xg.rs:73-124` | EXPERIMENTALLY-VERIFIED (36 formats tests, 15 hle tests) + title run |
| `xmem.h` layouts/flag map calibrated against `victory-hle::modules::xmem` | worklist round 60; `xmem.rs` `header_layouts_are_matched` | EXPERIMENTALLY-VERIFIED |
| BCPack oracle parity: the shipped decoder matches the official codec on all 37 vectors; the failing tests were the in-repo test oracle's dictionary parse | `docs/research/bcpack-oracle.md`; worklist round 64 | EXPERIMENTALLY-VERIFIED |

The handoff's workstream-3 text is the authority for the remaining list: "Open: remaining flag
bits, corpus feature flags, header calibrations, remaining translation gaps"
(`docs/pc-native-memory-handoff.md:1209-1214`).

## 3. Prioritised items

Ranking is correctness impact x evidence strength x safety, as the goal requires. G1-G6 below are
the whole planned GDKX surface for this round; each names its next concrete step.

### G1 (P0, first) - Official-header ABI calibration of victory-gpu's Xbox tables and constants

**Evidence.**
- DOCUMENT-SUPPORTED: `E:\GDK-2026.10-全解析与改造全集.md` 3.1 (lines 267-273: headers are the
  ABI authority; every parameter/field/enum/error code/size, and D3D12.X's complete method order,
  can be settled by them), 4.A12 (379-383: the D3D12.X item, "biggest return"), 4.E1-E5 (490-498),
  TL;DR item 6 (36-40); repo-surface 5 row 1 (713-720, device interface), row 3 (721), row 4
  (722), row 5 (723), row 6 (724), row 14 (732), row 19 (737); repo-surface 3.10 rows for
  device/queue/list/descriptor/root (604-622); repo-surface 6 (768-773).
- SOURCE-CONFIRMED (this round, HEAD `8866d77`): `crates/victory-gpu/src/object.rs:81-115`
  (`console_slots::{DEVICE 139, QUEUE 38, LIST 150, RESOURCE 20, HEAP 11, FENCE 13,
  DESCRIPTOR_HEAP 12, ROOT_SIGNATURE 9, PIPELINE 14, ...}` - counts with no cited source);
  `device.rs:110-116` (`CHECKED_VERSION = 0x0002_0004`); `device.rs:920-1047`
  (`FUNCTIONS: Table<160>` + `device_slots_are_where_the_console_puts_them`, 48 named slots);
  `device.rs:201-234` (the `shortcut:` newer/older list+queue layout switch keyed on the
  runtime-stub build, `NEWER_LAYOUT_BUILD = 26100.7901`); `queue.rs:1789-1854` and 1886-1910
  (`METHODS`, `newer_slot`, `queue_table`, both slot tests); `list.rs:3859-3901` and 3928+
  (`newer_slot`, `NEWER_METHODS`, `newer_list_slots_are_where_the_console_puts_them`);
  `descriptor.rs:1186-1198` (`increment = [32, 16, 128, 128]`) and 1200-1211
  (`RtvRecord` assert `<= 112`); `root.rs:28` (`CONSOLE_FLAGS = 0xff00_0000`);
  `queue.rs:867-890` (`RetailPlane` assert 72/offsets 0x18/0x20/0x28); `device.rs:253-283`
  (`VirtualMemory` assert 0x20); `console.rs:31-36`; `dxr.rs:446-447`.
- Local GDK source (read-only, outside E:): `C:\work\gdkx-extract\gxdk\Microsoft GDK\261000\
  GXDK\gameKit\Include\Scarlett\d3d12_xs.h` (2,048,248 B; the same file under `toolKit\include\
  Scarlett`) and `d3d12shader_xs.h` (28,939 B). It carries console C function tables
  (`D3D12CommandQueue_Function_Table`, `D3D12GraphicsCommandList...CommandList8_Function_Table`,
  `D3D12Device...Device11_Function_Table`, `D3D12Object/DeviceChild/Pageable`) whose nested field
  order is the console method order, plus the console constants (`D3D12_SDK_VERSION = 0x0002_0004`
  at lines 17727-17730; `D3D12XBOX_DESCRIPTOR_*_SIZE_IN_OWORDS` 2/1/7/8 = 32/16/112/128 B at
  12831-12865; `D3D12XBOX_ROOT_SIGNATURE_FLAG_FORCE_MEMORY_BASED_ABI 0x01000000` and
  `FORCE_COMPUTE_2_SPILL_AREA 0x02000000` at 16691-16696; a fifth heap type
  `D3D12XBOX_DESCRIPTOR_HEAP_TYPE_SAMPLER_UNBOUNDED` at 16585; `D3D12XBOX_PRESENT_PLANE_PARAMETERS`
  at 17593-17605; `D3D12XBOX_VIRTUAL_MEMORY_CONFIGURATION` at 13120-13176;
  `D3D12XBOX_CREATE_DEVICE_PARAMETERS/FLAGS` at 29747-29800).
- Two spot checks made this round (read-only; not yet committed): the queue function table flattens
  to exactly the layer's newer layout (IUnknown 3 + object 4 + device child 1 + 30 queue methods =
  38 slots; `InsertGpuMarker` 0x70, `InsertTimingMarker` 0x78, Signal 0x80, GetDesc 0xe0,
  `CopyPageMappingsBatchX` 0xf8, `PresentX` 0x100, `Signal2X` 0x110,
  `ExecuteCommandLists2X` 0x118, `EnableLiveDebuggingX` 0x120, `WaitX` 0x128 - identical to
  `queue.rs:1820-1847`); and the create-device `Version` field expects the header's
  `D3D12_SDK_VERSION` 0x0002_0004 - identical to `device.rs:115`. These two are the expected
  outcome shape of the whole calibration: confirmation, with names, from an authority.

**Expected correctness improvement.** The queue and command-list tables are dispatched on every
frame; a wrong slot is a crash or a silent wrong call, and the layer currently *infers* which of
two layouts a title uses from its runtime-stub build (`device.rs:231-232`, a `shortcut:`).
The header turns that inference into a stated fact for the 2026.10 level and names every slot the
layer leaves missing (today a wrong call there logs a number, not a method). It also settles
whether the two "Xbox extension" methods are where the layer puts them, and whether the console's
descriptor storage size for RTVs is 112 B (7 owords) while the layer returns a 128 B increment
(`descriptor.rs:1189` vs header 12862-12865) - a candidate defect to be settled, not silently
changed. The root-signature console flags (0xff00_0000 dropped) can be reduced to the two bits the
header defines, and their meaning (`FORCE_MEMORY_BASED_ABI` = also `RAYTRACING`) can be checked
against how the layer translates shaders.

**Deterministic test/vector method (no title run).**
1. Write a one-off parser outside the repository (proposed:
   `C:\work\gdkx-tools\abi\parse_function_tables.py`) that reads the header text and flattens
   each `*_Function_Table` struct (nested base struct first, then fields in declaration order) into
   an ordered list of `(index, method name, byte offset)`. Output: JSON under
   `C:\work\gdkx-tools\abi\derived\`, never committed.
2. Compare that list with the repository's own tables:
   `object.rs console_slots` counts; `device.rs FUNCTIONS` filled offsets;
   `queue.rs METHODS/NEWER_FUNCTIONS`; `list.rs METHODS/MORE_METHODS/NEWER_METHODS`;
   `descriptor.rs increment`; `root.rs CONSOLE_FLAGS`.
3. Record the derived facts as doc comments and extend the existing slot tests with the derived
   method names/offsets - the tests become the reproducible artefact (golden-style values in
   source, no header text). The parser stays outside the tree; the record states its path and the
   header path/version so the derivation can be re-run after a GDK update.
4. Every mismatch is filed as a numbered defect (file:line, expected/actual, impact, proposed
   minimal fix). A fix is a separate commit with a deterministic test; this calibration commit
   changes comments and tests only.
5. No title run is required for the calibration itself. If a defect changes a dispatched slot, the
   fix needs a same-stage run with the memory slot's comparator rules.

**NDA/GPL-3.0 boundary.** Committable: method names/order/counts, numeric constants, enum values
and structure sizes as independently derived facts, each with the derivation method in the record
and commit message. Not committable: header text or comments, the JSON/CSV of the parse if it
contains more than the derived table, the header itself, any GDK binary. The parser is our own
code and may live outside the tree; it is not in CI. The PR text cites only public sources
(public GDK method order is PC D3D12 documentation; the Xbox deltas are stated as derived facts).

**Verification status.** NOT STARTED as a recorded calibration (the header is extracted and its
structure is confirmed feasible; the two spot checks above are this plan's own read-only
inspection, not a recorded round). Current status of the constants: device version INFERRED in
repo-surface 3.10, now matching the header; queue layout SOURCE-CONFIRMED in comments but with no
cited header basis; descriptor RTV size CANDIDATE MISMATCH (INFERRED); root console flags INFERRED.

### G2 (P0) - FSSM/XDAT record-field calibration on the saved title container corpus

**Evidence.**
- DOCUMENT-SUPPORTED: main doc 3.6 and 5.3 (lines 308-316, 580-592: the official compiler's
  container and `-dumpbin` reference disassembly; fields observed and verified against
  `native.rs`), repo-surface 4.4 item 1 (697-699: "Layout as observed in shipped titles" -> format
  spec; undecoded XDAT kinds 0x0e/0x10/0x12), worklist rounds 58/65/66.
- SOURCE-CONFIRMED: `crates/victory-shader/src/native.rs:1-69` (the format doc: record 0x54 B with
  +0x00 code offset, +0x08 code size, +0x14 flags (only bit 5 decoded), +0x28/+0x30 tables,
  +0x38/+0x3c counts, +0x4c LDS bytes, +0x50 VGPR/SGPR bits); kinds 0x07/0x0a/0x0c/0x0d/0x10/0x12
  at lines 66-69 (`0x0e` "a table not decoded yet"; 0x10/0x12 16-byte blobs; 0x10 is the hash);
  constants at 76-140; FSSM parse at 766-800; merged-stage note at 63-64 ("merged stages keep
  their stage data in another layout (not read)").
- Saved corpus (read-only, this round): `C:\work\victory-test\shaders-r2\` - 4,020 files
  (2,010 `.cdxil` + 2,010 translated `.dxil`, 104.0 MB); census `shaders-r2-census.txt` (990 B):
  2010 containers, 0 errors, CS 653 / MS 380 / PS 785 / VS 192, XDAT kinds exactly
  `{0x07,0x0d,0x12}`, FSSM 0x101, one stage record each. No game bytes are committed.
  Oracle: `C:\work\gdkx-tools\scarlett\dxc.exe` (575,944 B) with `-dumpbin` prints
  `PipelineCompileOptions` plus per-stage named fields (num_vgprs/num_sgprs/lds_byte_size/
  code_size_in_bytes/float_mode/`dx10_clamp`/ieee_mode/...); the saved pair
  `C:\work\victory-test\shaders-audit\d3e44e75.{xbox,pc}.asm.txt` shows one such dump next to
  the translated DXIL disassembly.
- Worklist round 66 lines 70: "The other bits of the flags word (14-16 distinct words per stage)
  are still undecoded; only bit 5 is consumed today" and lines 87-89 (next targets: other flag
  bits, remaining scenes).

**Expected correctness improvement.** The record's undecoded fields are the last metadata the
translator throws away. They can carry matters that change lowering (stage/pipeline options,
resource bounds, code/precision settings). Even where they do not change output, decoding them
turns silent agreement into a checked invariant: the translator can assert that the code size,
table offsets/counts and record fields are mutually consistent, so a malformed or future container
fails with a named error instead of a wrong translation.

**Deterministic test/vector method.** Offline census over the 2,010 saved containers (scripts
outside the tree, in the style of `C:\work\victory-test\analyze-shaders2.py`): for each
undecoded record field (+0x10 u32, +0x18..+0x27, +0x40..+0x4b; and the stage-data offsets not read
for merged stages) record value sets per stage and correlations with: (a) the container's own
tables/slot offsets, (b) the official `-dumpbin` header fields for the same container, (c) the
already-decoded fields (code size/registers/LDS). A field is only called decoded when a hypothesis
predicts every value across all 2,010 containers. Committed artefact: doc comment in
`native.rs` (derived field semantics, method noted) + unit tests on hand-written synthetic record
bytes; the corpus side stays env-gated/local, never in the tree.

**NDA/GPL-3.0 boundary.** Same as G1: field offsets/semantics are facts; container bytes, ISA,
`-dumpbin` text and analysed shader dumps stay outside the repository. `native.rs` already
contains this class of derived facts (its header is the precedent).

**Verification status.** PARTIAL: record layout and kinds 0x07/0x0d verified by rounds 58/65/66;
0x0e never seen in the title corpus; +0x10/+0x18/+0x40 UNKNOWN; merged-stage layout UNREAD
(no GS/HS/DS in the 2,010-container sample).

### G3 (P1) - Remaining FSSM flag-word bits and synthetic-corpus feature-flag matrix

**Evidence.**
- DOCUMENT-SUPPORTED: main doc 3.6 (compiler options list, 315) and 4.C9 (feature/option matrix,
  463), 4.G4 (2020 vs 2026 compiler differences, 514); worklist round 65 lines 306-313 (the open
  wave32 anomaly and the "extend the corpus with feature flags" next step); title-shader-census.md
  lines 72-81 (synthetic corpus anomaly: UNKNOWN why the precompile ignores `[WaveSize(32)]`).
- SOURCE-CONFIRMED: `native.rs:98-99` (`FLAG_WAVE32 = 1 << 5`) and 856 (only consumer);
  `shaders-r2-census.txt` (this round): 14/14/16/5 distinct flag words per CS/PS/VS/MS; top
  values recorded (e.g. CS `0x60000`, `0x70020`, `0x70000`, `0x50000`, `0xa0000`);
  synthetic record words from round 65: CS `0x50000`, MS `0x90000`, PS `0xa0000`,
  VS `0x40a0004`.
- Corpus/tool artefacts: `C:\work\gdkx-tools\corpus2\*.hlsl` (9 sources) and
  `C:\work\gdkx-tools\out2\*.bin` (8 compiled containers) + `container_diff2.py`,
  `flags.py`, `corpus-summary.txt`.

**Expected correctness improvement.** Bit 5 is settled and consumed; every other bit is a blind
spot. A bit that means "stream output", "16-bit", "fast launch", "NGG pipeline" or a stage/ABI
option can change valid lowering; today the translator cannot even warn. Separately, the corpus
feature flags decide whether the official compiler can generate the variant a defect needs, and
whether the synthetic corpus reproduces shipped containers at all (round 66 showed it does not for
wave32; worklist 313 Next item 2 asks for `-enable-16bit-types`, `-Gis`, `-Qstrip_reflect`,
SM 6.7/6.8).

**Deterministic test/vector method.** Two passes, both offline:
1. *Bit map.* For each of the 2,010 saved containers, take the record flags word and the official
   `-dumpbin` header for the same container (fields such as `enable_fast_launch`,
   `disable_embedded_option_parsing`, `override_ngg_pipeline_confg`, stage, register counts).
   A bit is explained only when a Boolean/field in the dump predicts it across all containers of
   its stage; remaining bits are documented as UNKNOWN with the observed value set - an honest
   result is part of the deliverable.
2. *Feature matrix.* Compile the synthetic HLSL sources with the official Scarlett `dxc.exe` over
   a recorded option grid (`-T` stages, `-enable-16bit-types`, `-Zi`/`-Gis`, `-O0`,
   `-Qstrip_reflect`, SM 6.6/6.7/6.8, and the `-HV`/console options the help lists), then diff
   each container against `native.rs`'s format doc and record the matrix; any new XDAT kind
   (0x0e is the outstanding one) is captured there. Corpus and outputs stay in
   `C:\work\gdkx-tools\`; the committed result is the option list + the derived field map, not
   the containers.

**NDA/GPL-3.0 boundary.** HLSL sources are ours and may be committed; compiler output is not
committed. Flag semantics are derived facts. No GDK in CI.

**Verification status.** Bit 5 EXPERIMENTALLY-VERIFIED (round 66); other bits UNKNOWN; the
feature-flag matrix NOT STARTED; the synthetic wave32 anomaly UNKNOWN (corpus limitation, not a
translator defect - round 66 lines 72-81).

### G4 (P1) - xg_xs / XG layout and computer oracles (and the D3D12X layout constants they imply)

**Evidence.**
- DOCUMENT-SUPPORTED: main doc 3.4 (xg_xs.dll oracle, 290-301), 5.2 (the official suggest/size/
  alignment table, 545-578), 4.D1 (official layout byte comparison, 473), 4.D2 (suggest, done in
  round 59, 477), 4.D3 (DCC/CMask, 480), 4.A11 (376: full swizzle enum, computer objects
  `XG_RESOURCE_LAYOUT/XG_PLANE_LAYOUT/XG_MIPLEVEL_LAYOUT`, "use the oracle for all-format/all-
  swizzle comparisons"); repo-surface 5 row 10 (728); repo-surface 2.15 (303-325).
- SOURCE-CONFIRMED: `crates/victory-formats/src/texture.rs:43-55` (swizzle constants; main doc
  4.A11 notes the layer has only part of `XG_SWIZZLE_MODE`), 565 (`Layout::new`), 1402-1480
  (`layout_swizzle`/`suggest_swizzle` + rules), 1511-1520 (`shortcut:` no compression metadata
  planes - deliberate, not to be "fixed"), 1524+ (`Texture::new` produces `size/alignment/planes`);
  `crates/victory-hle/src/modules/xg.rs:1-17` (what is served vs not served: descriptor-based
  computers, buffer layouts, DCC/BVH/shuffle not served), 41-55 (`ResourceDesc` 0x38), 1091-1135
  (`XGCreateTexture{1,2,3}DComputer`, `XGComputeTexture{1,2,3}DLayout`, ...), 1374-1394 (exports).
- Local oracle (outside E:, this round): `C:\work\gdkx-extract\gxdk\...\bin\Scarlett\xg_xs.dll`
  (547,272 B, 27 exports) and `xg_xs.h` (52,886 B); the compiler set
  `C:\work\gdkx-tools\scarlett\` (dxc.exe, dxcompiler_xs.dll, dxil.dll, xbsc_xs.dll,
  newbe_xs.dll, aco_xbox.dll) is present. The main doc's 5.2 table (59 official values) is the
  first vector set.
- Saved artefacts: none needed; the oracle is callable locally (main doc 5.4 says xg_xs.dll loads;
  the layer's own XG functions are the compare side).

**Expected correctness improvement.** Titles query XG to compute sizes, mip/plane offsets and
tiling/swizzle for their textures; the layer answers from its own arithmetic
(`victory-hle::modules::xg` -> `victory-formats::texture`). Any disagreement with the console
library means the title is told the wrong size/layout and either reads or writes out of range
(misplaced tiles, corruption). This is the highest-value oracle item after the header
calibration, and it fixes a class (layout arithmetic) that no title run can localise cheaply.

**Deterministic test/vector method.** (a) Generate a grid of `(dimension, format, width, height,
depth, mips, array/samples, swizzle, flags)`; call the official `XGCreateTexture*Computer` /
`XGComputeTexture*Layout` (`XGInitializeLibrary` + `XGSetHardwareVersion(4/5)` first) and record
size/alignment/mip offsets/plane layout to a CSV under `C:\work\gdkx-tools\`; (b) call our own
`XGComputeTexture*Layout` / `Texture::new` on the same grid (the HLE functions are plain
`extern "system"` functions, so a test can call them directly) and diff; (c) commit only our own
expected values (formula-derived test vectors) and keep the oracle CSV out of the tree behind an
env var, e.g. `XG_ORACLE_DIR`, skipped when unset - the `BCPACK_EXTERNAL_DIR` pattern.
Sub-items to settle first: the "reserved resource computer uses the display mode" question
(worklist round 59, line 189), the description of `XGComputeBufferLayout` (already implemented,
lines 1178-1181), and the computer-object method slots (0x08/0x10/0x40/0x48/0x50 today, xg.rs
lines 6-9).

**NDA/GPL-3.0 boundary.** The oracle DLL and the CSV stay outside the repository and outside CI;
the official numbers are only a development-side truth to correct our own formulas. Committed:
formula-derived expected values with the derivation stated, plus the optional env-gated comparison
test. Never commit the CSV, the DLL, or disassembly of it. GPL-3.0: no Microsoft binary or its
part enters the tree (main doc 7.2 item 6, 4.I1).

**Verification status.** `XGSuggestSwizzleMode` CLOSED (round 59, EXPERIMENTALLY-VERIFIED; header
semantics now anchored at `xg_xs.h` lines 655-680); size/alignment/planes NOT STARTED as a
recorded round (the main doc's 5.2 numbers are the only vectors so far); DCC/CMask, buffer
layouts, descriptor computers and the DirectStorage shuffle remain explicitly unserved - decide
per case, do not invent.

### G5 (P1/P2) - Remaining shader-translation gaps

**Evidence.**
- DOCUMENT-SUPPORTED: main doc 4.C (C1-C12, 436-469), 4.C11 stage coverage (467), 4.C12
  validator pairing (469), 6 Phase 2 acceptance (643-651), 9.4 items 5-6 (885-886);
  repo-surface 4.3 (validation/tests, 675-685) and 4.4 (687-709); repo-surface 0 items 3-4
  (32-39); `docs/findings.md:257-262` (the 225-shader baseline).
- SOURCE-CONFIRMED (this round): `victory-shader/src/native.rs:63-69` (merged stages not read);
  `emit/lower.rs` has 35 `shortcut:` markers (grep count; repo-surface 4.1 item 8 says 42 and
  worklist conflict #1 records the drift); `emit/shader.rs:964-967` (SM 6.6 `0x66`, DXIL version
  `0x106`); `emit/container.rs` (container assembly); `emit/validator.rs:1-6` (validator from
  `VICTORY_DXIL` else Windows SDK `dxil.dll`); `emit/mod.rs:1-5, 561-570` (VS/PS/CS/MS; rect
  list via `gs_6_6`); `pipeline.rs:176-186` (VICTORY_SHADER_SAVE corpus saver);
  `crates/victory-shader/src/bvh.rs` and `crates/victory-gpu/src/dxr.rs`.
- Saved artefacts (read-only): the 2,010-container corpus + census (all 2,010 translated, 0
  "shader does not translate" lines, world reached - title-shader-census.md lines 24-34); the
  `d3e44e75.{xbox,pc}.asm.txt` pair; GDK `dxil.dll` (1,612,232 B) and `scdxil.dll` in the
  extracted toolset for the validator-pairing check.

**Expected correctness improvement.** Four separable gaps, each with its own defect/test:
(a) re-run the offline translate census to reproduce 225/198/22/5 and classify the 198 (likely
GS/HS/DS or stripped containers) - every class named is a candidate feature, and the count is the
baseline every later claim must move; (b) validate the layer's emitted DXIL with the GDK's own
`dxil.dll`/`scdxil.dll` (via `VICTORY_DXIL`) instead of only the Windows SDK validator, which
decides whether host acceptance and console-version semantics agree; (c) cross-check the layer's
computed container HASH with the official `HASH` part / `v_nop_xbox_data` preamble hash on saved
containers (main doc 5.3, 591); (d) expand the corpus to GS/HS/DS/lib/RT once the compiler
invocation question is settled (round 65 line 307: `lib_6_3` fails with "use of undeclared
identifier 'TraceRay'" - UNKNOWN whether the Scarlett compiler supports DXR libraries), and audit
the 35 shortcut markers against documented GFX10 semantics (worklist U2).

**Deterministic test/vector method.** Offline where possible: the translate census is a command
over the recorded cache, with counts and failing shader hashes recorded (hashes already appear in
crash reports, so they are acceptable identities); validator tests are gated on `VICTORY_DXIL`
being set to the GDK validator (local only); HASH cross-check needs no binaries, only the saved
containers (local, env-gated). Corpus expansion writes to `C:\work\gdkx-tools\`. A shortcut item
becomes a fix only with a focused unit test that reproduces the documented boundary.

**NDA/GPL-3.0 boundary.** No game shader bytes or tool output in the tree; HLSL sources are ours;
failing-shader hashes are identities, not content (asset policy allows build identities). The GDK
validator is a local, opt-in path, never a CI dependency.

**Verification status.** Corpus factory PARTIAL (rounds 58/65; 8 synthetic containers, all
translate; RT libs unreachable); title corpus 2,010/2,010 translated (round 66); the 225 baseline
NOT re-run (worklist conflict #2); GDK validator pairing NOT TESTED; HASH cross-check NOT DONE;
GS/HS/DS/lib coverage ABSENT; shortcut count CONFLICT (35 source vs 42 document).

### G6 (P2) - BCPack oracle: status closed, verify what remains

**Evidence.** `docs/research/bcpack-oracle.md` (the full record: calling rules, 37-vector corpus,
root cause, verification, open questions); worklist round 64; main doc 3.4 (296) and 4.D4 (482);
`crates/victory-formats/src/bcpack.rs:3364-3590` (oracle-parity tests) and 3782-3800
(`external_packed_streams`, `#[ignore]`, `BCPACK_EXTERNAL_DIR`); `BCPack.h`
(`C:\work\gdkx-extract\gxdk\...\toolKit\include\Scarlett\BCPack.h`, 2,359 B) declares only
`BCPackCompress` and `BCPackDecompress`.

**Verification done this round (read-only, no run).** The external corpus is intact:
`C:\work\victory-test\bcpack-oracle\official_*\` - 37 `.packed` + 37 `.raw` files, totals
51,131 packed B / 189,504 raw B, exactly the note's figures. The two remaining open questions in
the note are re-confirmed as open: (i) the test-only fixture encoder is not validated against the
official codec (UNKNOWN which side; test-only, title unaffected); (ii) `BCPackCompressEx` exists
as a DLL export but has no declaration in `BCPack.h` (signature/purpose UNKNOWN) - the header
read confirms the note.

**Expected correctness improvement.** None on the title path - this is a closed item and stays
closed. The only value left is keeping the oracle usable: the corpus is regenerable, the test is
skipped without the env var, and no production code changes.

**Deterministic test/vector method.** No new work. If the oracle-parity fixtures are ever
re-anchored, use official-compressor streams (the corpus) rather than the unvalidated in-repo
encoder - the note's section 8 already says so.

**NDA/GPL-3.0 boundary.** The corpus stays out of the tree (asset policy); the pre-existing
`bcpack-tables.bin` exception is unrelated and must not be extended.

**Verification status.** CLOSED, EXPERIMENTALLY-VERIFIED (round 64: 84/0/9 formats suite; 37/37
vectors). Nothing in this plan reopens it.

## 4. Recommended first implementation task

**G1a - Calibrate and lock the console command-queue and graphics-command-list layouts from
`d3d12_xs.h`, and record the device-version and descriptor-size constants in the same note.**

Scope (one reviewable commit): the two layout-sensitive tables the layer itself marks as inferred
(`device.rs:201-234` newer/older switch; `queue.rs:1820-1834` "First inferred from the title's
calls, now as the console's ID3D12CommandQueue has it"; `list.rs:3859-3868` likewise), plus the
constants that need no behaviour change to record (device SDK version, console slot counts,
descriptor storage sizes, root-signature console flag bits). The device 160-slot table is only
*asserted*, not reordered (main doc 6 P1f: "do not start with the 160-slot table"; 8.8).

Why it ranks first on the three axes:
- **Correctness impact:** queue and command-list method slots are dispatched every frame; the
  older/newer layout choice is currently a `shortcut:` keyed on the runtime-stub build. The header
  is the only authority that can state the method order for the 2026.10 level, and the two
  spot-checks above already show it confirms the layer's newer layout exactly. It also names every
  slot the layer leaves missing, which turns a numeric log into a named method.
- **Evidence strength:** the strongest in the whole workstream - a document, not a correlation:
  DOCUMENT-SUPPORTED by main doc 3.1/4.A12/4.E5 and repo-surface 5 rows 1/5 and 3.10/6; the local
  header is present and its structure was confirmed feasible this round. Everything else in G1-G6
  builds on the same harness and record format.
- **Safety:** read-only in effect (comments and tests; no dispatch changes), no title run, no
  build, no oracle call, no E: write, nothing that can disturb the in-flight memory round. The
  files touched are disjoint from the dirty `descriptor/host.rs`.

Exact files/paths:
- New record: `docs/research/d3d12x-abi-calibration.md` - derived method tables/constants, the
  numbered defects, the derivation method and the local paths (header path is stated by GDK
  version, not by content).
- `crates/victory-gpu/src/queue.rs` - extend `queue_tables_cover_every_console_slot` and the
  newer-table test with the derived names/offsets (`InsertGpuMarker` 0x70, `InsertTimingMarker`
  0x78, Signal 0x80, `GetDesc` 0xe0, `CopyPageMappingsBatchX` 0xf8, `PresentX` 0x100,
  `Signal2X` 0x110, `ExecuteCommandLists2X` 0x118, `EnableLiveDebuggingX` 0x120, `WaitX`
  0x128; the older table's 0x70..0x128 positions); cite the header-derived layout in the comments
  at 1820-1834.
- `crates/victory-gpu/src/list.rs` - extend `newer_list_slots_are_where_the_console_puts_them` with
  the derived clear-to-ExecuteIndirect shift and the `NEWER_METHODS` offsets; cite the derivation
  at 3859-3868.
- `crates/victory-gpu/src/object.rs` - name the interface level each `console_slots` count comes
  from (device 11 / queue / command list 8 / ...) and the derivation in the module doc.
- `crates/victory-gpu/src/device.rs` - note at `CHECKED_VERSION` that the header's
  `D3D12_SDK_VERSION` is 0x0002_0004 (the create-device `Version` field expects it); extend
  `device_slots_are_where_the_console_puts_them` with derived names for the filled X slots only.
- `crates/victory-gpu/src/descriptor.rs` - record the header's console storage sizes
  (32/16/112/128 B from 2/1/7/8 owords) next to `increment` (1186-1198); if the RTV 112 B vs
  returned 128 B stays a candidate, file it as defect G1-D-descriptor with the impact and the
  decision left open - do not change the returned increment in this commit.
- `crates/victory-gpu/src/root.rs` - record that the header defines console bits 24/25
  (`FORCE_MEMORY_BASED_ABI`/`FORCE_COMPUTE_2_SPILL_AREA`) and that the layer drops bits 24-31;
  open question recorded for the shader side (does FORCE_MEMORY_BASED_ABI imply anything the
  translator relies on?).
- `docs/engineering-worklist.md` and `docs/pc-native-memory-handoff.md` - append the round entry
  (lead, per the append-only convention).
- Out of tree (not committed): `C:\work\gdkx-tools\abi\parse_function_tables.py` and
  `C:\work\gdkx-tools\abi\derived\*.json`; the record names them.

Acceptance criteria:
1. The record `docs/research/d3d12x-abi-calibration.md` exists and contains, per object
   (device 11, command queue, graphics command list 8, descriptor heap, root signature, fence,
   resource, heap): derived slot count, every slot the layer fills with its derived name/offset,
   and the derivation method (parser path, header file by GDK version, date).
2. The parser reruns from the recorded path against the same extracted header and reproduces the
   record's tables byte-for-byte (JSON diff), with the header untouched on E: and in the workspace
   copy.
3. The four slot tests named above include the derived names/offsets and pass:
   `cargo test -p victory-gpu --lib` (record exact counts; the round-156 baseline is
   1000 passed / 0 failed / 59 ignored); `cargo check -p victory-gpu` clean.
4. No dispatch slot, returned constant or table length changes in this commit (comments and tests
   only) unless a mismatch is proven; every mismatch becomes a numbered defect with file:line,
   expected/actual, impact and a minimal proposed fix, listed in the record.
5. `cargo xtask policy --staged` passes; no new files above the policy size limits; no binary,
   log, JSON/CSV or header text added; LF endings.
6. The commit message states the verification method and that the facts are independently derived
   from the GDK 2026.10 headers (no NDA text quoted); the lead commits, not a subagent.
7. No title run is made for this task; if criterion 4 grows a dispatch change, it moves to a
   separate task with a same-stage run and the memory round's comparator rules.

## 5. What must NOT be done

1. **No NDA material in the repository.** No `d3d12_xs.h`/`xg_xs.h`/any GDK header text,
   comments or enum blocks; no NDA documentation text; no PDB-derived names; no GDK binary, lib,
   container, ISA listing, `-dumpbin` output, screenshot or reference-data file - in the tree,
   in a commit message, in a PR/issue, or in `docs/`. Only independently derived facts with the
   method noted (main doc 7.2 items 1-4; public-gdk 4.4; asset policy).
2. **No writes on E:.** Nothing created, moved, renamed, deleted or extracted in place under
   `E:\2026.10-GDKX-10.0.26100.9661\`; all working copies stay under `C:\work\`. The saved
   title material (`shaders-*`, `bcpack-oracle`) is read-only too.
3. **No GDK in the build or CI.** No `build.rs`/test/CI step may require a GDK path, the
   compiler, an oracle DLL or a corpus; such tests are `#[ignore]` and env-gated, and CI passes
   on a bare runner (AGENTS.md testing rules; main doc 7.2 item 3; 4.I3).
4. **No NDA binary in the VIctory runtime.** Do not link, load or ship `xmem.dll`,
   `d3d12_xs.dll`, `dxcompiler_xs.dll`, `xg_xs.dll`, `BCPack.dll` or any GDK console
   component. `xmem.dll`/`d3d12_xs.dll` do not load on PC (main doc 5.4) and the license/NDA
   path is closed (main doc 4.I1, 7.2 item 6, public-gdk section 6 mode C).
5. **No wholesale translator replacement.** Do not replace `victory-shader` with the official
   compiler, a driver, or a decompiler; the toolchain is a corpus/oracle source only
   (main doc 4.C, 8.9; repo-surface 4.4 item 6). Do not "fix" the deliberate `shortcut:` items
   (e.g. `texture.rs` compression-metadata planes, `emit/lower.rs` semantic shortcuts) without
   a documented defect and a focused test.
6. **No table reorder on header evidence alone.** The header is the 2026.10 ABI; the title was
   built with an older GDK (main doc 8.1, 4.G4) and conditional-compilation variants exist
   (8.2). A method-order change to a *dispatched* table needs a title capture or a same-stage
   cross-check, not just a header read (main doc 8.8; repo-surface 5 risk column).
7. **No unverified "closed" claims.** The 225-shader translation baseline must be re-run before
   any "remaining translation gaps closed" statement; a device-removal/rate statement stays out
   of a GDKX note (that class is memory-workstream territory and is still OPEN per handoff round
   159 addendum a).
8. **No process overreach.** Owner fork only; never touch upstream trustno1-coder/VIctory-NVIDIA;
   never push; the lead commits; subagents do not run builds or title runs; one title run at a
   time in the serial slot; the in-flight `descriptor/host.rs` change is not touched, stashed or
   reverted by a GDKX task.

## 6. Prerequisites, sequencing and open questions

Prerequisites for G1a: tree clean (or the memory round's `descriptor/host.rs` change committed);
the extracted header path above present and read-only; `C:\work\gdkx-tools\abi\` created.
Then, in order and independent of title runs: G2 (corpus field census) -> G3 (bit map + feature
matrix, same harness) -> G4 (XG oracle grid) -> G5 (translate re-census, validator pairing, corpus
stages) -> G6 (no action). G4's oracle calls and G5's re-census can overlap, but the serial title
slot is not to be used by GDKX without a recorded exception.

Open questions to carry into the records (do not guess in code):
- Does the 2026.10 header's method order match the title's 2020-era runtime for the *older* layout,
  and is `NEWER_LAYOUT_BUILD = 26100.7901` exactly the boundary (device.rs:211-234)?
- Is the console RTV descriptor increment 112 B (7 owords) or 128 B, and does any title path read
  the increment back to place views?
- What are `FORCE_MEMORY_BASED_ABI` / `FORCE_COMPUTE_2_SPILL_AREA` expected to mean for a host
  translation, and can the layer prove they are safe to drop (root.rs:28)?
- Which XDAT kind 0x0e is, and under which compiler option the official compiler emits it.
- Which of the 198 "no program" containers carry GS/HS/DS programs, and does the title ever use
  them (the 2,010-container early-game sample has none).
- Does the Scarlett compiler support `lib_6_x` DXR containers at all, or must RT libraries be
  treated as unsupported on this toolchain (round 65 line 307)?
- What does `BCPackCompressEx` do (undeclared in BCPack.h; only relevant if a title path is ever
  found to need it).

## 7. Artefact inventory verified read-only for this plan

| Path | Size / count (this round) | Use |
|---|---|---|
| `C:\work\victory-test\shaders-r2\` | 4,020 files (2,010 `.cdxil` + 2,010 `.dxil`), 104.0 MB | G2/G3/G5 title-container corpus |
| `C:\work\victory-test\shaders-r2-census.txt` | 990 B | the 2,010-container census |
| `C:\work\victory-test\shaders-audit\d3e44e75.{xbox,pc}.asm.txt` | 120,381 / 154,279 B | one container's official vs translated disassembly |
| `C:\work\victory-test\bcpack-oracle\official_*` | 74 files, 51,131 packed B / 189,504 raw B | G6 closed corpus |
| `C:\work\gdkx-tools\corpus2\` / `out2\` | 9 HLSL + 8 containers + scripts + summary | G3/G5 synthetic corpus |
| `C:\work\gdkx-extract\gxdk\...\Include\Scarlett\d3d12_xs.h` | 2,048,248 B | G1 authority |
| `...\Include\Scarlett\d3d12shader_xs.h` | 28,939 B | G5 container/reflection helpers |
| `...\Include\Scarlett\xg_xs.h` / `bin\Scarlett\xg_xs.dll` | 52,886 B / 547,272 B | G4 oracle |
| `...\toolKit\include\Scarlett\BCPack.h` / `bin\Scarlett\BCPack.dll` | 2,359 B / 534,048 B | G6 verification |
| `...\bin\Scarlett\xdxrofflinebvh.dll` | 21,211,192 B | G5 RT/BVH (future) |
| `C:\work\gdkx-tools\scarlett\` | dxc.exe 575,944; dxcompiler_xs.dll 18,594,616; dxil.dll 1,612,232; xbsc_xs.dll 16,802,144; newbe_xs.dll 26,851,168; aco_xbox.dll 20,589,880 | G2/G3/G5 compiler and validator |

No E: file was written or modified while producing this plan; all GDK/workspace paths above were
inspected read-only.