# Document-grounded engineering worklist (three areas, no ML)

Status: opened 2026-12-01, round 58 of the running goal (goal revision 8). This file is an
**append-only** worklist and audit for the "Next-Step Goal: Document-Grounded Engineering Agent" and
the "Additional Scope Clarification" (instruction understanding / translation / code generation and
repair). It does not replace docs/pc-native-memory.md or docs/pc-native-memory-handoff.md.

Evidence labels used here: `DOCUMENT-SUPPORTED` (a cited section of one of the four analysis
documents), `SOURCE-CONFIRMED` (the current repository source), `EXPERIMENTALLY-VERIFIED` (a recorded,
reproducible run), `INFERRED`, `UNKNOWN / BLOCKED`.

## 1. Authoritative state this audit starts from

- Branch `feat/pc-native-memory` of `CwWwWwW/VIctory-NVIDIA`; working tree clean at the audit;
  HEAD `097378b` (pushed to the owner's fork, verified with `ls-remote`). SOURCE-CONFIRMED.
- Memory-architecture rewrite: the PC-native design-of-record is docs/pc-native-memory.md sections
  1-93; the round handoff is docs/pc-native-memory-handoff.md (last entry: round 87, sections 89-93).
  The default path is stable and the `victory-gpu` library suite was 964 passed / 0 failed /
  59 ignored at `097378b`. EXPERIMENTALLY-VERIFIED.
- The four analysis documents are on `E:\`: `GDK-2026.10-全解析与改造全集.md`, `prior-work.md`,
  `public-gdk.md`, `repo-surface.md`. Their TL;DR sections (`## 0`) were read for this audit.
  The GDKX package is `E:\2026.10-GDKX-10.0.26100.9661` and is read-only source material; nothing
  in it is modified, moved or deleted (goal section C).
- GDKX working copies are made **outside** the package: `C:\work\gdkx-extract\...` (this audit
  started an administrative extraction of the small MSIs there; the payload is in the sibling
  `Installers\*.cab` files, which is why the MSIs themselves are 0.4-0.7 MB).

## 2. What is implemented and tested (memory objective, for continuity)

All items below are EXPERIMENTALLY-VERIFIED with same-stage title runs recorded in
docs/pc-native-memory.md; they are not re-verified in this audit:

- no-mirror class until a shader write is declared, with promotion (default ON), 256 KiB window grid,
  512 MB section-window cap, adaptive mirror release (card >= 90% of budget -> 30 s), pipeline and
  host-texture OOM deferral (retry, never a permanent refusal), placed-copy supersede, card-side
  copies, the Direct class, and the full refresh/send/merge/relay path.
- Known open item of the memory objective: one 8 MB `DeviceLocal` title-buffer copy whose card side
  reads zeros immediately after its send and heap-like garbage minutes later (docs sections 89-93);
  the next instrument there is a patrol that catches the writer between two recorded instants.

## 3. Conflicts and gaps found between the documents and the source

1. **Shortcut count.** `E:\repo-surface.md` section 4.1 item 8 says "42 shortcut markers" in
   `crates/victory-shader/src/emit/lower.rs`; the current source has **35** `shortcut:` markers
   (`Select-String -Pattern 'shortcut:' | Measure-Object` = 35). DOCUMENT-SUPPORTED vs SOURCE-CONFIRMED
   conflict, recorded, unresolved (the document is older than the current translation work; it says
   "42 处 shortcut 标记即「已知与硬件不完全一致」的语义点" - the list of the semantic points that are
   known not to match the hardware exactly).
2. **"225 shaders cannot be translated"** (`docs/findings.md` lines 257-261, DOCUMENT-SUPPORTED inside
   the repository: 198 with no VS/PS/CS/MS program, 22 wave64 without a wave32 downgrade, 5 with a
   descriptor only read as data) has no current re-run recorded in this workspace. It is the baseline
   for the translation area and needs a reproducible offline census (command and cache path recorded).
3. **GDKX package is not extracted anywhere on disk** (only the installer on `E:\`); the earlier GDK
   analysis' extraction products are not present. The extraction this audit started is the current
   authoring copy; the package itself is untouched.
4. The repository documentation (docs/pc-native-memory*.md, docs/findings.md) and the E: analysis
   documents are consistent on the memory architecture, but the E: documents are the only sources for
   the GDK toolchain claims (dxc targets, container layout, validator pairing); they must be treated
   as DOCUMENT-SUPPORTED until the extraction produces the same facts.

## 4. Prioritised worklist (three areas)

Ranked by correctness impact x evidence strength x verifiability, as the goal requires. "Next step"
means the smallest concrete action that produces new evidence.

### Area 1 - Instruction understanding

| # | item | evidence | affected path | expected correctness gain | test/evidence method | risks | status |
|---|---|---|---|---|---|---|---|
| U1 | Build the official-shader-toolchain corpus: use the GDK's `dxc.exe` (Xbox Series target) to compile a known HLSL to a console container, `-dumpbin` its reference disassembly, and diff the container fields against `native.rs`'s documented XDAT/XBCH/FSSM/record/root-layout/stage-data offsets | `E:\repo-surface.md` 4.4 item 1; `E:\GDK-2026.10-全解析与改造全集.md` TL;DR item 4 and section 4.3 | `crates/victory-shader/src/native.rs` (format doc + parser), `gfx10/*` | turns "layout as observed in shipped titles" into a verified format spec; finds undecoded XDAT kinds (0x0e/0x10/0x12) | extract `dxc.exe`/`dxcompiler_xs.dll` into `C:\work\gdkx-tools` (outside E:), compile one HLSL, record byte offsets | NDA: only independently derived offsets/constants may enter the repo; dxc may need console env vars | **selected for this round** (in progress) |
| U2 | Audit the 35 documented `shortcut:` points in `emit/lower.rs` against documented GFX10 semantics; classify each as (a) provably equivalent for the title's usage, (b) fixable with a test, (c) undecidable without hardware | SOURCE-CONFIRMED (35 markers), repo-surface 4.1 item 8 | `emit/lower.rs`, `emit/wave.rs`, `gfx10/*` | removes unexplained semantic divergence; each (b) is a correctness fix | per item: focused unit test reproducing the documented boundary | large scope; needs one item at a time | open |
| U3 | Decode the remaining XDAT kinds (0x0e, 0x10/0x12) once U1 produces reference containers | `native.rs:66-69` comments (unknown kinds), repo-surface 4.4 item 6 | `native.rs` | fewer unknown blobs in container parsing | reference containers from U1 + parser tests | needs U1 output | blocked on U1 |

### Area 2 - Translation

| # | item | evidence | affected path | expected correctness gain | test/evidence method | risks | status |
|---|---|---|---|---|---|---|---|
| T1 | Reproduce the 225/198/22/5 census offline (exact command, cache path, counts) | docs/findings.md:257-261 (DOCUMENT-SUPPORTED), apps/victory/src/translate.rs | `apps/victory/src/translate.rs` offline translate | baseline for every translation claim; finds the real distributions | run the offline translate over the recorded cache; record counts and the failing shader hashes | cache may be absent; must not ship game data | open |
| T2 | Wave64 without a wave32 downgrade (22 shaders) - audit whether a downgrade is semantically possible for each and implement the smallest well-grounded one | docs/findings.md; `emit/wave.rs`, `emit/wave64_tests.rs` | wave handling in emit | 22 shaders translate | add a differential test for one shader class; compare lane-mask semantics | wave64 semantics are not equal to wave32 for cross-lane ops | open (needs T1) |
| T3 | The 5 shaders whose descriptor is only read as data: resource tracking gap | docs/findings.md; `resource.rs` | `victory-shader/src/resource.rs` | 5 shaders | unit test with a recorded descriptor pattern | needs the actual shader bytes | open (needs T1) |
| T4 | Shortcut items that are actually translation errors (from U2) become fixes here | as U2 | lower/emit | per item | as U2 | as U2 | blocked on U2 |

### Area 3 - Code generation and repair

| # | item | evidence | affected path | expected correctness gain | test/evidence method | risks | status |
|---|---|---|---|---|---|---|---|
| C1 | The memory objective's remaining defect (the 8 MB copy written after its send, sections 89-93): add the patrol instrument, find the writer, fix it | docs/pc-native-memory.md 89-93 (EXPERIMENTALLY-VERIFIED evidence of the send landing and later garbage) | `upcheck`, `host/send.rs`, `replay/play.rs` | closes the last known memory-correctness divergence | patrol + a same-stage title run | could be a legitimately undefined resource | queued next for that objective |
| C2 | Implement whatever U1 finds missing in `native.rs` (undecoded kinds/fields) with parser tests | U1 | `native.rs` | format completeness | unit tests on reference containers | needs U1 | blocked on U1 |
| C3 | Implement a verified T2/T3 fix with regression tests | T2/T3 | emit/resource | as above | as above | as above | blocked on T1/T2 |

## 5. Selected item and plan (this round)

**U1 (instruction understanding): ground the container format with the official GDK shader toolchain.**
DOCUMENT-SUPPORTED by repo-surface 4.4 item 1 and the GDK document's TL;DR item 4 (the Xbox Series
`dxc.exe` precompiles HLSL into XDAT/XBCH/FSSM containers and prints reference disassembly with
`-dumpbin`). SOURCE-CONFIRMED: `native.rs` documents the format as observed in shipped titles and the
parser consumes it; the undecoded kinds are named there.

Plan:
1. Extract the GDK tools into `C:\work\gdkx-tools` (outside `E:\`; the package stays read-only):
   administrative install of the `Gaming Tools` MSI (and, if needed, `Gaming Tools Signed XVD`) into the
   workspace, then locate `dxc.exe`, `dxcompiler_xs.dll`, `dxil.dll`, `dxcapi_xs.h`.
2. Compile one small HLSL shader for the console target, then `-dumpbin` it; capture the container
   bytes and the reference disassembly. Record exact commands, tool versions and hashes.
3. Compare the produced container against `native.rs`'s documented offsets/fields (XDAT entries,
   XBCH v3 sizes, FSSM banner, record 0x54, root-layout 20 B entries, stage-data offsets). Record
   which fields match (DOCUMENT-SUPPORTED now also EXPERIMENTALLY-VERIFIED), which are absent in the
   sample, and which remain unknown (kinds 0x0e/0x10/0x12).
4. Only independently derived offsets/constants/test vectors may be committed; the tool binaries stay
   outside the repository.
5. Append the results here (append-only) and to the handoff; commit and push to the owner's fork.

Completion criteria for U1 this round: the toolchain runs from the workspace copy, one container is
produced and dumped, and the field-by-field comparison is recorded with exact commands and outputs
(or the blocker is recorded with the strongest evidence obtained).

## 6. Verification ledger (append per attempt)

- 2026-12-01 round 58: repository state audit (branch/HEAD/tree), goal revision 8 read, four E:
  documents' section 0 read, repo-surface section 4 read, `victory-shader` file inventory taken,
  `shortcut:` count = 35 (source) vs 42 (document) recorded as conflict; `cargo test -p victory-shader
  --lib` started as the shader baseline (result appended below when finished). GDKX extraction of the
  `Gaming Tools` MSI started into `C:\work\gdkx-extract\gaming-tools` (result appended).

---

# Round log (append-only)

## 2026-12-01, round 58: U1 executed - official GDKX toolchain reproduces the container format and the repository translates its output

### Steps actually run (nothing in `E:\\` was modified)

1. Located the package: `E:\2026.10-GDKX-10.0.26100.9661` (GDK.exe, Installers, SetupScripts). No extracted tree existed on disk.
2. Administrative (non-installing) extraction into the workspace, outside the package:
   - `msiexec /a "E:\2026.10-GDKX-10.0.26100.9661\Installers\Gaming Tools-x86_en-us.msi" /qn TARGETDIR=C:\work\gdkx-extract\gaming-tools` -> 617 files, including `Microsoft GDK\bin\Scarlett\pixsc\dxc.exe`, `dxcompiler_xs.dll`, `newbe_xs.dll`, `xbsc_xs.dll`, `aco_xbox.dll`.
   - `msiexec /a "E:\2026.10-GDKX-10.0.26100.9661\Installers\Microsoft GXDK x86-x86_en-us.msi" /qn TARGETDIR=C:\work\gdkx-extract\gxdk` -> 426 files, including the flat Scarlett toolchain and the headers: `Microsoft GDK\261000\GXDK\bin\Scarlett\{dxc.exe, dxcompiler_xs.dll, ...}`, `GXDK\gameKit\Include\Scarlett\{d3d12_xs.h 2.0 MB, dxcapi_xs.h 61 KB, xg_xs.h, d3d12shader_xs.h, ...}`, `gameKit\symbols`.
   - The subset copy of `pixsc` failed (silent `0x80004005`); the **flat `GXDK\bin\Scarlett`** directory works.
3. Compiler self-report: `dxc.exe --version` -> `dxcompiler_xs.dll!DxcCreateInstance: 1.8 - 2610.2608.12522.14643` ("HLSL Compiler for Scarlett", SM 6.0-6.8).
4. Compiled a compute shader (HLSL written for this test; RWTexture2D + StructuredBuffer, `[numthreads(8,8,1)]`, root signature from a #define so precompilation has one):
   `dxc.exe -T cs_6_6 -E main -rootsig-define RS -Fo u1_cs.bin u1_cs.hlsl` -> exit 0, **4136-byte container**.
   `dxc.exe -dumpbin u1_cs.bin` -> 331-line reference dump with the `XBOX SHADER COMPILER` section.
5. Fed the official container to the repository's own translator: `victory.exe translate C:\work\gdkx-tools\out\u1_cs.bin --list` -> **1 of 1 programs translated (14 IR instructions), 1 of 1 resource-tracked (2 descriptors), 1 of 1 compute DXIL emitted** (hash `~71b33670`), exit 0.
6. Baseline: `cargo test -p victory-shader --lib` at HEAD `097378b` -> **462 passed / 0 failed / 9 ignored in 397.93 s** (EXPERIMENTALLY-VERIFIED).

### Field-by-field comparison (official container vs `crates/victory-shader/src/native.rs` lines 1-69)

Container: parts `SFI0 8 B, ISG1 8 B, OSG1 8 B, PSV0 128 B, RTS0 92 B, STAT 1648 B, HASH 20 B, DXIL 2096 B` (DXBC magic, 8 parts).

DXIL part payload (all SOURCE-CONFIRMED against native.rs's documented layout):
- program version u32 `0x00050066` = kind 5 (CS), SM 6.6 (native.rs expects `kind<<16|major<<4|minor`);
- `DXIL` magic, `dxil_version = 0x106` (DXIL 1.6), bitcode offset `0x70` (112), size `0x660` (1632);
- `XDAT` at payload `+0x18` (exactly native.rs `XDAT_OFFSET`), entry count **5**, table base `0x24` (the "0x24 seen" value);
- entries (kind, offset, size): `0x07` (program header + bitcode) `0x60/0x678`, `0x0a` (`xbop`) `0x6d8/0x8`, `0x12` `0x6e0/0x10`, `0x0d` (**native**, `0x6f0/0x130`, XBCH v3 at `0x6f0`), `0x10` (`0x6f...` 16-byte blob = the shader hash);
- `-dumpbin` header: `asic: GFX10, compiler: NB, pipeline: COMPUTE, num_vgprs: 6, num_sgprs: 14, code_size_in_bytes: 256`; shader hash `c69047ad65a076cceb3ceebf4f1608ac`.
- FSSM (`0x101`) and the 0x54-byte record are inside the zlib-packed XBCH blob, not visible as ASCII in the file - the translator's successful parse of the native program (14 IR instructions, 2 descriptors) shows it unpacked and decoded them.

### What this changes

- U1 is **done for the compute container**: the official 2026.10 GDKX compiler's output is byte-compatible with the format the repository documents and is translated end-to-end by the current code, at HEAD `097378b`. That closes the "layout as observed in shipped titles" gap for this case and gives a reproducible corpus generator.
- `source index`: `native.rs:1-69` (format), `dxil.rs` (DXIL part), `dxbc.rs` (parts), `emit/mod.rs` (translate entry), `apps/victory/src/translate.rs`.
- Remaining U1 work: expand the corpus (ps/vs/ms/lib, wave64, debug PDB variants, feature flags), scripted field diff (the byte offsets above are now the expected values), and the records the shipped-title path exposes (0x0e table not seen in this sample).

### Verification ledger entry (this round)

- `msiexec /a` extractions: exit 0 for both MSIs; `E:\` package untouched (read-only use).
- `cargo test -p victory-shader --lib` (HEAD 097378b): 462 passed / 0 failed / 9 ignored, 397.93 s.
- `dxc -T cs_6_6 ...`: exit 0, 4136-byte container; `dxc -dumpbin`: exit 0, 331 lines.
- `victory translate u1_cs.bin --list`: exit 0, 1/1 programs translated, 1/1 compute DXIL emitted.

## 2026-12-01, round 59: XGSuggestSwizzleMode corrected to the official rules (code generation/repair, area 3; grounded in instruction/format understanding, area 1)

Selected item: the GDK analysis document's P0 "XGSuggestSwizzleMode correction" (its section 6, D2; evidence table in its section 5.2 from calling the GDK's own `xg_xs.dll`). Source-confirmed defect in `crates/victory-hle/src/modules/xg.rs`: the flags were not looked at (its own comment: "the flags ... are not looked at"), a reserved/tiled resource kept `SW_64KB_S`, and an unordered-access texture was treated as "other" (4 KiB standard).

Old behaviour (SOURCE-CONFIRMED at `502e333`):
- flags ignored entirely ("swizzle mode suggestion flags not looked at");
- layout `64KB_UNDEFINED_SWIZZLE` (2, reserved) and `64KB_STANDARD_SWIZZLE` (3) both `SW_64KB_S` (0x109);
- render target `SW_64KB_R_X` (0x11b), depth `SW_64KB_Z_X` (0x118), 1D `LINEAR` (0x100), else `SW_4KB_S` (0x105); a UAV texture fell into "else" (0x105).

Official rules (DOCUMENT-SUPPORTED: GDK analysis section 5.2 table, obtained by calling the official `xg_xs.dll`; header semantics SOURCE-CONFIRMED in `E:\...\GXDK\gameKit\Include\Scarlett\xg_xs.h` lines 655-680: layout=2 marks a reserved/tiled resource, flags 1/2 = performance/memory-footprint):
- 1D -> LINEAR (0x100) for every flag;
- reserved (layout 2) -> `SW_64KB_D` (0x10a);
- standard 64 KiB (layout 3) -> `SW_64KB_S` (0x109);
- depth/stencil -> `SW_64KB_Z_X` (0x118) for every flag;
- render target or unordered access -> `SW_64KB_R_X` (0x11b) for flags 0/1 (performance) and `SW_4KB_S` (0x105) for flags 2 (memory footprint);
- everything else -> `SW_4KB_S` (0x105).
A depth texture with the reserved layout has no documented suggestion and stays refused (`E_NOTIMPL`, UNKNOWN).

What changed (new invariant):
- `victory-formats::texture` gained `pub fn suggest_swizzle(dimension, layout, flags, memory_footprint)` implementing exactly the table above, plus the `ALLOW_UNORDERED_ACCESS` (4) constant; `layout_swizzle` is unchanged on purpose - it computes layout and size of the device and the computers, where a reserved resource still lays out in the standard 64 KiB tiles (the computers' size for layout 2 equals the 0x109 layout's, as the existing test asserts); whether the console's computer uses the display mode for layout 2 is UNKNOWN.
- `victory-hle::modules::xg::XGSuggestSwizzleMode` now calls `suggest_swizzle` with `memory_footprint = (flags == 2)`; flags above 2 are logged; the old shortcut comment was replaced with the implemented rules and the trace of what it used to do.
- Tests updated/added: `suggest_swizzle`'s official table as a unit test in `victory-formats` (reserved 0x10a, RT 0x11b/0x105, depth 0x118 both, UAV 0x11b/0x105, 1D 0x100, 3D 0x105, standard 0x109, depth+reserved None); `victory-hle`'s `suggestions_follow_the_use` extended with UAV and the three memory-footprint cases, and `sixty_four_kib_layouts` now expects the reserved suggestion 0x10a while its layout/size assertions are unchanged.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-formats --lib texture` -> 36 passed / 0 failed / 0 ignored.
- `cargo test -p victory-hle --lib xg::` -> 15 passed / 0 failed / 0 ignored.
- `cargo test -p victory-formats --lib` -> 81 passed / 3 failed / 7 ignored; the three failures are `bcpack::tests::oracle_parity_*`, and an A/B with the change stashed proves they fail identically at HEAD `502e333` - pre-existing, not caused by this round (they compare BCPack against an oracle that this workspace does not have; recorded, not fixed here).
- `cargo test -p victory-hle --lib` -> 423 passed / 1 failed / 5 ignored; the failure is `modules::xmem::tests::a_read_by_range_waits_only_for_a_remapping_that_meets_it`, the known load-sensitive flake - it passes alone (`1 passed`).
- Same-stage title run with the change (`C:\work\victory-test\run-arm.ps1 -Name suggest-r59 -GameplaySeconds 120`): `world_reached=True`, `failure_lines=0`, no device removals. Baseline comparison is the same harness at the same stage; this is one run, not an A/B pair.
- `cargo build --release -p victory` -> exit 0 (the exe the run used).

Observations and remaining work:
- The oracle table's rows not covered by tests: UAV+depth combined flags, reserved+UAV, multi-sample variants, and whether the computers' layout for a reserved resource should use the display mode (UNKNOWN; no crash or failure on the title run).
- The bcpack oracle-parity failures are a separate open item (needs the oracle's presence and provenance, and any mismatch triaged as defect vs captured-vector drift); recorded here for the next round.
- Next for this area: use the extracted GXDK `xg_xs.dll` as the oracle for the computers' size/alignment against `layout_swizzle` (the GDK analysis section 5.2 also records official size/alignment numbers), then the header-calibration items (d3d12_xs.h/d3d12shader_xs.h against victory-gpu, XGameErr.h against HLE literals).

## 2026-12-01, round 60: xmem.h calibrated against the HLE module (instruction/ABI understanding, area 1)

Recovered state: branch `feat/pc-native-memory` at `d90ca2d` (clean). Extracted GXDK headers from the read-only E: package (workspace copies, package untouched): `C:\work\gdkx-extract\gxdk\Microsoft GDK\261000\GXDK\gameKit\Include\{xmem.h, xg_xs.h, d3d12_xs.h, d3d12shader_xs.h, XBTC.h...}`.

Audit (SOURCE-CONFIRMED in `crates/victory-hle/src/modules/xmem.rs` vs the header, DOCUMENT-SUPPORTED by `E:\repo-surface.md` section 2 "victory-hle 逐模块清单" and the GDK analysis section 3/4 on headers as ABI authority):
- Flags: `XMEM_CPU 1 / XMEM_GRAPHICS 3 / XMEM_GRAPHICS_32BIT_ADDRESS 7 / XMEM_TOOL 0x10 / XMEM_MAPPABLE 0x20 / XMEM_2MB_ALIGN 0x40 / bandwidth bits 0x80,0x180,0x280,0x380`; the address-field values `0x1000..0x7000` = 46..40 bits, no field = 40 bits. The crate's `GRAPHICS = 3`, `ADDRESS_32BIT = 4` (bit 2, which is what separates 7 from 3), `ALIGN_2M = 0x40` and `address_range`'s `47 - field` map agree; the only divergence from the header's numbers is deliberate and documented: the top stays below the by-address directory's 37 bits (`TITLE_TOP_BITS`) so shaders can reach the memory.
- Structs: `XMEM_BASIC_INFORMATION` (xmem.h) = the host's 0x30-byte `MEMORY_BASIC_INFORMATION` with the same leading fields, then `XMemFlags` (u64), `TagCode` (u32), `TagFourCC[4]` -> 0x40 bytes; the crate's `BasicInformation` is exactly that (host struct + u64 + u32 + [u8;4]). `XMEM_WORKING_SET_STATISTICS` = 17 fields, 0x78 bytes; the crate's `WorkingSet` (12 fields, 0x50) + `WorkingSetTail` (6 fields, 0x28) is exactly that sequence (DirectStorage/frame-preserve u32s, peak, page-table u32s, two reserved words).
- API surface: the module exports all the functions the header names that this layer serves except `XMemMakeTag`, `XMemGetPhysicalMemoryLayout`, `XMemSetAllocationHooks`, `XMemGetAllocationStatistics`, `XMemResumeWriteWatch`. Whether the title imports any of them is UNKNOWN (the title runs, so if it does, the layer's loader tolerates it; the imports of the dump would answer it), and their behaviour is not documented by the header (only signatures), so no stub was written - recorded as an open question rather than invented.
- No behavioural defect was found by this calibration: nothing in the code needed changing; the round's code change is the regression test that locks the calibrated layout and constants (below), so a later edit cannot drift silently.

Code added (`victory-hle/src/modules/xmem.rs`): `header_layouts_are_matched` asserts `size_of::<BasicInformation>() == 0x40` with flags/tag_code/tag at 0x30/0x38/0x3c, `WorkingSet == 0x50`, `WorkingSetTail == 0x28`, their sum 0x78, and the flag/address-field mapping (`GRAPHICS 3`, `ADDRESS_32BIT 4`, `ALIGN_2M 0x40`, 0x7000 and 0x1000 capping at 37 bits, 3 = default 40 bits, 7 = low 4 GiB). It quotes the header values as independently derived facts only (no header text or binary committed).

Verification (EXPERIMENTALLY-VERIFIED): `cargo test -p victory-hle --lib modules::xmem::tests::header_layouts_are_matched` -> 1 passed / 0 failed. The round's earlier full-suite evidence stands: hle 423 passed / 1 known xmem load flake / 5 ignored; formats 81 passed / 3 pre-existing bcpack oracle_parity failures / 7 ignored.

Next priority (selected for the next round, correctness impact highest of the open items): the **BCPack oracle-parity failures** - they compare the crate's optimized BCPack decoder (`decode`) with its own in-repo reference oracle (`ref_oracle::decode`) and fail for BC7 and the all-formats sweep at HEAD, i.e. the two implementations disagree on real inputs. Plan: reduce the first failing assertion (`BC7 ok at 13145`, builtin tables) to one block, dump the block and both outputs, find the earliest divergent byte and the code path (BC7 mode/partition/rotation handling in the optimized decoder), fix the optimized path (or the oracle if it is the wrong one, with the document/source evidence that says which), add the reduced vector as a regression test, run the bcpack tests and the full formats suite, then a same-stage title run if the decoder is on the title path. This is a demonstrated defect (not a hypothesis) and the tests already define the oracle.

## 2026-12-01, round 61: BCPack oracle-parity failures - first minimal case found with byte-level diagnostics

Recovered state: branch `feat/pc-native-memory` at `abff30b` (clean). Selected item from round 60: the three failing `bcpack::tests::oracle_parity_*` tests, which compare the crate's optimized BCPack decoder (`decode`) with its own in-repo reference oracle (`ref_oracle::decode`) and fail at HEAD (demonstrated defect; the tests define the oracle).

Change (diagnostics only, no decoder semantics touched): the test module gained `first_mismatch`/`same` helpers, and the three failing assertions now report the first differing byte with its block index and offset inside the block, instead of a bare `assert_eq!` with no positions. This is the "determine the earliest meaningful failure before editing again" step the goal requires; the assertions still fail on any difference (nothing weakened).

Results (EXPERIMENTALLY-VERIFIED, same command): `cargo test -p victory-formats --lib bcpack::tests::oracle_parity_errors_and_noise`:
- `BC7 ok at 13145: first difference at byte 12 (block 0, +0xc); got [9c,6c,a7,b3,60,8b,00,a0,dc,34,c7,c3,80,3d,90,f6], want [9c,6c,a7,b3,60,8b,00,a0,58,f3,c1,03,80,3d,90,f6]` - the first six bytes agree, the divergence starts at byte 12 of a BC7 block.
`...oracle_parity_all_formats_and_strip_boundaries`:
- `builtin BC7 1 blocks: first difference at byte 12 (block 0, +0xc); got [...f7,d6,8c,fa], want [...f3,56,d1,fc]` - **a one-block, builtin-tables reproduction**, so the reduction is complete for further debugging: one strip, one BC7 block, its record and both outputs are reproducible from the test's seeds.
`...oracle_parity_all_bc7_modes_rotations_subsets`: fails at the same kind of place (the assertion at the end of the all-modes loop; the new helper prints the first byte when run on that path).

Diagnosis so far (INFERRED, to confirm next round): a difference at bytes 12-15 of a 16-byte BC7 block points at the **low-order index bits** (weight/index decoding) rather than the mode/partition/endpoint headers (bytes 0-11 agree in the one-block case); the one-block builtin case is the exact case to step through. Candidate code paths: the BC7 index-unpacking branch in `decode` versus `ref_oracle::decode` (2/3/4-bit indices by mode and partition), the partition tables the optimized path uses (builtin vs synthetic), and any vectorized/bit-sliced index extraction.

Next (selected): fix the divergence using the one-block case - instrument `decode` and `ref_oracle::decode` for that block (mode and partition from its ctrl7 code, indices written, bits consumed), find the first differing *semantic* step, correct the wrong side (the oracle defines the contract; if the oracle is wrong the document/spec must say so before changing it), add the one-block vector as a regression test, then re-run all three parity tests + the full formats suite + a same-stage title run (the BC7 decoder is on the title's texture path).

## 2026-12-01, round 62: the BC7 one-block divergence pinned to mode 7, ctrl 0x0, byte 12 (index bits)

Recovered state: branch `feat/pc-native-memory` at `1e05869` (clean). Continued the selected item: the BCPack BC7 divergence. Added an ignored diagnostic test `find_bc7_divergence` (run with `--ignored --nocapture`) that rebuilds exactly the record the parity tests use for the one-block case and prints the ctrl7 meta and both outputs.

**The minimal case (EXPERIMENTALLY-VERIFIED, printed by the test):**
- ctrl7 code **0x0**, **mode 7**, **subsets 2**, **columns 8**, `idx_bits [2, 0]`, `anchor_mask 0x8001`, `header_len 14`;
- record bytes: `[0a,07,04,03,8e,cf,ca,89,7e,26,d4,9b,26,22,72,1d,4a,3f,01,0c,11,11,50,ac,2d,f1,72,14,fe,35,00,00]`;
- `decode` (optimized): `80,ff,e4,19,53,85,40,c3,b3,18,b7,45,f7,d6,8c,fa`;
- `ref_oracle::decode`: `80,ff,e4,19,53,85,40,c3,b3,18,b7,45,f3,56,d1,fc`;
- **first difference at block byte 12** (index bits); bytes 0-11 (mode/partition/endpoint header and p-bits) agree.

So the divergence is confined to the **index-bit decoding of BC7 mode 7 with two subsets** (the second subset's 0-bit entries in the meta show the mode-7 index layout), not to the header, the partition tables or the endpoint interpolation (the first six output bytes agree). Note the outputs agree through byte 11 and part of byte 12 - the difference is in the low index/weight bits, which matches a bit-order/offset or anchor-bit-skip difference between the two index unpackers.

Next (selected, with the exact case in hand): compare the optimized decoder's BC7 index unpacking with `ref_oracle`'s for ctrl 0x0 mode 7 (two subsets, 2-bit indices, anchor bits at mask 0x8001): print, for both, the index values it reads and the bit position each consumes; the first step that differs is the defect. Fix the wrong side (the oracle defines the contract; if the oracle is wrong the bit-layout must be documented before changing it), keep the one-block vector as a regression test, run the three parity tests + full formats + a same-stage title run. The record and both outputs above are the fixture; nothing was changed in the decoder this round.

## 2026-12-01, round 63: the BC7 mode-7 divergence narrowed to the "second index set" convention

Recovered state: branch `feat/pc-native-memory` at `5c589c7` (clean). Continued the pinned one-block case (ctrl7 0x0, mode 7, subsets 2, `idx_bits [2,0]`, first difference at block byte 12, decoder untouched).

Source findings (SOURCE-CONFIRMED, `crates/victory-formats/src/bcpack.rs`):
- `Ctrl7Meta::idx_bits` comes from the static table `BC7_INDEX: [[u8; 2]; 8]` (line ~1277) indexed by mode: mode 0/1 = `[3,0]`, mode 2/3 = `[2,0]`, and mode 7's entry is `[2,0]` as well. The trailing 0 therefore means "the second set uses the first set's bits" (a compact convention), not "zero-bit indices" - mode 7 does have 2-bit indices for both subsets.
- The encoder path uses the convention explicitly: it decodes the second set only when `bits[1] != 0` (`decode_index_set(..., bits[1], ...)`, lines 1403-1420) and stores `dst_slot.1.bits = ix.bits`; what it writes for the second set when `bits[1] == 0` is the remaining question for the encoder.
- The failing parity tests use **random valid records** (compressed blocks in the BCPack record format) and then compare the optimized `decode` with `ref_oracle::decode`; the encoder is not in that path. The one-block record's ctrl7 0x0 is mode 7, subsets 2 - i.e. the case where the second-set convention matters.

Hypothesis (INFERRED, next round's first step): the optimized decoder and the reference oracle disagree on the convention for the second index set of 2-subset modes whose table entry is `[n,0]` (modes 2, 3, 6, 7): one side decodes/consumes 2 bits for the second set, the other treats it as "same as first" (or as zero bits). The divergence at byte 12 (index bits) with bytes 0-11 equal is exactly this shape. To confirm: print, in both decoders, the number of index bits consumed per set and the values read for this one block; whichever side contradicts the BC7 bit layout (documented in the public D3D/BC7 specification, not in the GDK headers) is the defect.

No decoder change was made this round; the next step is the instrumented comparison above with the recorded fixture, then the fix, regression test (the one-block vector), the three parity tests, the full formats suite and a same-stage title run.

## 2026-12-01, round 64: the BCPack oracle-parity failures were the in-repo test oracle's dictionary parse - the shipped decoder matches the official codec

Recovered state: branch `feat/pc-native-memory` at `6f39c24` (clean). Selected item: the three failing `bcpack::tests::oracle_parity_*` (rounds 59-63). This round's decisive move was to use the official `BCPack.dll` from the read-only extracted 2026.10 GDKX toolchain as the oracle instead of reasoning about which implementation was right. Full record: `docs/research/bcpack-oracle.md`.

Oracle method (EXPERIMENTALLY-VERIFIED; all tooling outside the repository under `C:\work\victory-test\bcpack-oracle\`, nothing on `E:\` written):
- `BCPackCompress`/`BCPackDecompress` loaded with Python ctypes. `BCPackCompress` only succeeds when the packed stream fits in `inputSize - 1` bytes: its export passes the encoder `min(outputSize, inputSize - 1)` and returns `E_FAIL` + `~0` packed size when it does not fit (SOURCE-CONFIRMED by disassembling RVA 0x52a90: checks 0x52a9a-0x52abb, capacity 0x52ac7-0x52adc, failure 0x52aec-0x52af8). So the first attempts with random blocks failed; slowly varying blocks compress. `BCPackDecompress` requires `outputSize == blocks * blockSize` exactly (a larger size made it try to decode blocks the stream does not carry and it hung).
- Corpus: 37 vectors, 189,504 raw bytes / 51,131 packed bytes: BC1/3/4/5 x 64/256/300 blocks, BC6H modes 1-14 x 256 blocks + a mixed 2048-block stream, BC7 modes 0-7 x 256 blocks + a mixed 2048-block stream; every vector's official compress->decompress roundtrip is bit-exact. Synthetic BCn blocks only, no game data; corpus not committed (asset policy).
- Decoded each official stream with `victory-formats::bcpack::decode` (`Tables::builtin()`) and `ref_oracle::decode` and compared with the original blocks: the optimized decoder matched the official codec on **all 37 vectors**. Before the fix, of the two vectors available (BC1 and BC7, 256 blocks each), `ref_oracle` matched BC1 and differed on BC7 at block 0 byte 8 (index bits); the fix is confined to the BC7 dictionary parse, the only place the two table parsers differed.

Root cause (SOURCE-CONFIRMED): `ref_oracle::RefTables::parse` (test-only, `#[cfg(test)]` at bcpack.rs:1813) read each BC7 dictionary entry as "skip one u16, then 31 i16", discarding the widths word. The table file (and Microsoft's decoder, and the optimized `Tables::parse`) have the widths word as pixel 0's index: 32 u16 words, stored indices one pixel late, last spilling into set 1 whose entries have 0 index bits - the quirk the optimized parser already documents and `bc7_dictionary_indices_line_up` locks. So the three failures were false failures in the test harness; no shipped code changed (the title path is unaffected).

Change (`crates/victory-formats/src/bcpack.rs`): the reference oracle's BC7 dictionary parse reads the 32 words like Microsoft's decoder; new ignored env-gated diagnostic `external_packed_streams` decodes the official corpus and prints whether each decoder matches the official blocks; `find_bc7_divergence` kept and annotated as superseded (its one-block record now prints `first None`, both outputs `80,ff,e4,19,53,85,40,c3,b3,18,b7,45,f7,d6,8c,fa`).

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-formats --lib`: 84 passed / 0 failed / 9 ignored (before: 81 passed / 3 failed / 7 ignored).
- `cargo test -p victory-formats --lib bcpack::`: 15 passed / 0 failed / 5 ignored, including `oracle_parity_errors_and_noise`, `oracle_parity_all_formats_and_strip_boundaries`, `oracle_parity_all_bc7_modes_rotations_subsets`, `oracle_parity_all_bc6_modes` and `bc7_dictionary_indices_line_up`.
- `external_packed_streams` with `BCPACK_EXTERNAL_DIR=C:\work\victory-test\bcpack-oracle`: 37/37 vectors `our==official: None, oracle==official: None`.
- Release build and same-stage title run: in the handoff Round 93 entry (log `C:\work\run-r240.log`).

Open questions recorded in the research note: the test-only stream encoder used to build fixtures from random records is not validated against the official codec (its streams were not decoded identically by `BCPackDecompress`; test-only, title unaffected); `BCPackCompressEx` has no header declaration (UNKNOWN).

Next, in order: (1) GDKX corpus factory for the shader path (XBCH v3 / FSSM 0x101 containers from the official dxc; the BCPack oracle now sets the pattern) and the remaining header calibrations (`d3d12_xs.h`/`d3d12shader_xs.h` vs victory-gpu tables, XG computer oracle); (2) the patrol instrument for the post-send writer of the one memory copy, then the class gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`); (3) the adaptive default under a quiet machine and a heavy world; (4) slot-eviction design for the 17.7 thousand held copies; (5) same-stage comparisons, failure counting, small revertible commits.

## 2026-12-01, round 65: the GDKX shader corpus factory, first executable slice - vertex, pixel, mesh, wave and debug containers from the official compiler all translate end to end

Recovered state: branch `feat/pc-native-memory` at `838aa4e` (clean; round 64 committed and pushed to the owner's fork). Selected item: the GDKX corpus factory for the shader path (C1/C2 of `E:\GDK-2026.10-全解析与改造全集.md`, the owner's next list item 1). The 2026.10 GDKX package on `E:\` was used read-only; the compiler runs from the existing workspace copy `C:\work\gdkx-tools\scarlett\dxc.exe` (all new files under `C:\work\gdkx-tools\corpus2` and `out2`, nothing on `E:\` written).

Method (EXPERIMENTALLY-VERIFIED): 8 synthetic HLSL sources compiled with `dxc.exe -T <profile> -E main -rootsig-define RS` (a root signature is required: console precompilation refuses a container without one), then each container fed to `C:\work\victory\target\release\victory.exe translate <bin> --list`. A scripted parser (`corpus2\container_diff2.py`, Python) then checks the container against the layout documented in `crates/victory-shader/src/native.rs:1-69`. Summary saved at `C:\work\gdkx-tools\out2\corpus-summary.txt`.

Containers and translate results (exit 0 and one program translated for every one):
- `u2_vs.bin` (vs_6_6, cbuffer + 2-input/2-output vertex): 27 IR instructions, 1/1 VS DXIL emitted, 1 built CBV root param.
- `u2_ps.bin` (ps_6_6, texture + sampler + loop, 3 descriptor table entries): 34 IR, 1/1 PS DXIL emitted, 6 descriptors loaded, 2 interpolations, exports `{"color": 1}`.
- `u2_vs16.bin` (second vertex variant, no TEXCOORD): 27 IR, 1/1 VS DXIL emitted.
- `u2_vs_dbg.bin` (same vertex shader with `-Zi`; the container grows to 16,104 B and carries `ILDB` 11,316 B + `ILDN` 44 B parts beside `DXIL`): translated identically, 27 IR, 1/1 VS DXIL emitted - the translator ignores the debug parts, as it should.
- `u2_cs_wave.bin` (cs_6_6, `WaveActiveSum`/`WaveIsFirstLane`/`WaveGetLaneCount`, SRV+UAV): 27 IR, compute DXIL emitted.
- `u2_cs_wave32.bin` (`[WaveSize(32)]`) and `u2_cs_wave64.bin` (`[WaveSize(64)]`): 27 and 24 IR, compute DXIL emitted; `dxc -dumpbin` shows the DXIL PSV `WaveSize=32`/`=64` as requested.
- `u2_ms.bin` (ms_6_6, `SetMeshOutputCounts(64, 126)`, 32-thread group): 90 IR, 60 vector instructions (5 guarded), mesh DXIL emitted. This is the first mesh container in the corpus (round 58 covered compute only).

Scripted field diff (EXPERIMENTALLY-VERIFIED, `container_diff2.py`): every container has a `DXIL` part whose header matches `dxil.rs` (program version kind<<16|major<<4|minor: VS 1, PS 0, CS 5, MS 13, SM 6.6; size in dwords; `DXIL` magic; `dxil_version 0x106`; bitcode offset 112, LLVM magic `BC C0 DE`), `XDAT` at part+0x18 with 5 entries of kinds `0x07, 0x0a, 0x12, 0x0d, 0x10`, one native blob each (`XBCH` v3, zlib packed, declared unpacked size equal to the actual one), `FSSM` version `0x101` with payload size equal to the declared one, graphics slot count 6, exactly one stage record present (the compiled stage) and the code/layout/used tables in payload bounds; CS thread-group size 64; PS input count 1; VS output count 1 (u2_vs) / 0 (u2_vs16) as the record reads. The root-layout/used-resource tables and their counts decode for every stage.

Findings and open questions (recorded, not fixed):
- RT libraries are not reachable with this toolchain: `dxc -T lib_6_3/6_4/6_5/6_6` on a raygen shader fails with "use of undeclared identifier 'TraceRay'". UNKNOWN whether the Scarlett compiler supports DXR libraries at all; the corpus cannot cover lib containers yet.
- `[WaveSize(32)]` compute: the DXIL PSV says WaveSize=32, but the FSSM record flags word (`record+0x14`) is `0x50000` for all three compute variants, i.e. bit 5 (`native.rs`'s `FLAG_WAVE32`, else wave64) stays clear. Either the FSSM flag is not the compute wave-size marker in this compiler build, or the console compute build ignores the attribute; the translator currently reads bit 5 as "clear = wave64", so a real title container compiled with a 32-lane compute wave is needed to settle which side the flag documents. UNKNOWN.
- Record-flag words observed (for later calibration; `native.rs` reads bit 5 only): CS `0x50000`, MS `0x90000`, PS `0xa0000`, VS `0x40a0004`.
- `victory translate` emits DXIL but runs no validation (`0 validated` in every summary) - same as round 58; validation of the emitted PC DXIL is not part of this command.
- The corpus files and the scripts are outside the repository (asset policy: no reference data): `C:\work\gdkx-tools\corpus2\*.hlsl`, `out2\*.bin`, `container_diff.py`, `container_diff2.py`, `flags.py`. The HLSL sources are synthetic and regenerable.

Next, in order: (1) settle the FSSM wave-size flag against a real title container (extract one shader container from the dump's streamed shader data, or run the title with the wave diagnostics and compare a wave32 program's record flags) before changing `native.rs`'s wave64 read; (2) extend the corpus with feature flags (`-enable-16bit-types`, `-Gis`/debug variants, `-Qstrip_reflect`, SM 6.7/6.8) and with the header calibrations (`d3d12_xs.h`/`d3d12shader_xs.h` vs victory-gpu tables, XG computer oracle); (3) the patrol instrument for the post-send writer of the one memory copy, then the class gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`); (4) the adaptive default under a quiet machine and a heavy world; (5) slot-eviction design for the 17.7 thousand held copies; (6) same-stage comparisons, failure counting, small revertible commits.

## 2026-12-01, round 66: the FSSM wave-size flag settled on real title containers - bit 5 really is wave32, on 36% of compute and 31% of pixel programs

Recovered state: branch `feat/pc-native-memory` at `bdef753` (clean, pushed). Selected item: the round-65 open question ("`[WaveSize(32)]` compute keeps the FSSM FLAG_WAVE32 bit clear while the DXIL PSV says 32, so a real title container is needed before changing the translator's wave64 read"). Full record: `docs/research/title-shader-census.md`.

Method (EXPERIMENTALLY-VERIFIED, no game bytes committed): one same-stage run with the runtime's own shader saver - `C:\work\victory-test\run-arm.ps1 -Name shadersave-r2 -GameplaySeconds 90 -ExtraSet @('VICTORY_SHADER_SAVE=C:\work\victory-test\shaders-r2')` (the switch is `crates/victory-gpu/src/pipeline.rs:176-186`; log `C:\work\run-r244.log`). It saves every shader the title hands the layer as the title gave it (`.cdxil`) plus its translated `.dxil`. Then out-of-repository scripts (`C:\work\victory-test\analyze-shaders2.py`, census output `shaders-r2-census.txt`) parse the FSSM records, and `C:\work\gdkx-tools\scarlett\dxc.exe -dumpbin` prints the official compiler's own view of the same containers.

Census of **2010 containers** (all 2010 translated: `.dxil` count equals `.cdxil` count, **0** "shader does not translate" lines in the error log; run world_reached=True, failure_lines=0, no device removals, no leftover process):
- program kinds: CS 653, MS 380, PS 785, VS 192; every container has exactly 1 native blob, FSSM `0x101`, and exactly 1 stage record (the compiled stage); stages seen CS/PS/VS/MS only (no GS/HS/DS/LS/ES in this early-game sample);
- XDAT kinds are exactly `{0x07, 0x0d, 0x12}` in all 2010 - the title's build strips `xbop` (0x0a) and the 0x10 blob that fresh official-dxc containers carry; kinds 0x0c/0x0e do not appear in this title sample;
- **FLAG_WAVE32 (record flags bit 5): CS 234/653 = 35.8%, PS 244/785 = 31.1%, VS 0/192, MS 0/380.** The other flag-word bits vary (14, 14, 16 and 5 distinct words per stage respectively) and remain undecoded; only bit 5 is consumed by the translator.

Flag semantics confirmed against the official compiler's own dump of the same real containers - bit 5 set goes with `enable_wave32: 1` and `WaveSize=32`, clear with `enable_wave32: 0`, `WaveSize=64` (checked on `006d583a371f22ec.compute` 0xa0020 vs `00167d58cc5a78d7.compute` 0x70000, and `017e20bf5d2a2258.pixel` 0xf0020 vs `00ae3e9b98a0ae26.pixel` 0xa0000). So `native.rs:98-99,856`'s documented flag is **real-data confirmed** and needs no change; the 2010 translations exercised the wave32 and wave64 sides of both the IR lane model and the fold path.

Round 65's synthetic anomaly stands and is now attributed to the toolchain/corpus side: a synthetic `[WaveSize(32)]` compute container gets DXIL PSV `WaveSize=32` but a native program `-dumpbin` reports as `enable_wave32: 0`, `WaveSize=64` (FSSM bit 5 clear) - the precompile invocation ignores the attribute for native code generation. UNKNOWN why (a build flag may select it); the corpus factory must take wave32 coverage from real title containers until the right invocation is found.

Next, in order: (1) the memory line resumes - the patrol instrument for the post-send writer of the divergent card-side copy (design sections 79-93 / handoff Round 87), then the class gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`); (2) decode the other FSSM flag-word bits by the same dumpbin correlation and extend the corpus with feature flags (`-enable-16bit-types`, `-Gis`, `-Qstrip_reflect`, SM 6.7/6.8) and the header calibrations (`d3d12_xs.h`/`d3d12shader_xs.h` vs victory-gpu tables, XG computer oracle); (3) the adaptive default under a quiet machine and a heavy world; (4) slot-eviction design for the 17.7 thousand held copies; (5) same-stage comparisons, failure counting, small revertible commits.

## 2026-12-01, round 67: the patrol instrument - the divergent copy's card side changes between almost every pair of at-rest looks

Recovered state: branch `feat/pc-native-memory` at `938ea87` (clean; also records the non-interactive git credential fix of this date, see the handoff's "Git access from this checkout"). Selected item: the memory line resumes - design section 93's next instrument, the patrol for the post-send writer of the divergent card-side copy.

Change (`crates/victory-gpu/src/host/upcheck.rs`, diagnostics only, off by default):
- `read_first_bytes(host, shadow)`: 64 bytes of the target's card buffer copied with a list of our own (`shared_buffer` + `run`, waited for); `readback_after_send` now uses it too.
- `patrol(host)`: with `VICTORY_UPCOPY_PATROL=1` (plus `VICTORY_UPCOPY_CHECK=1` and `VICTORY_HISTORY_START=<hex>`), every at-rest pass reads the target's first 16 bytes, takes `crate::host::submissions()` before the readback's own submission, keeps (pass, ms, submissions, id, bytes) in a ring of 8, logs `info` for unchanged passes and `warn` with the from/to observations, submission deltas and the ring for a change. `at_rest` calls it after `look_for_stale`.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo check -p victory-gpu` exit 0; `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (27.51 s) - no behavioural change when the switch is off.
- Release build exit 0; title run `run-patrol-r67` (`run-arm.ps1 -Name patrol-r67 -GameplaySeconds 120 -ExtraSet @('VICTORY_UPCOPY_CHECK=1','VICTORY_HISTORY_START=0xafa3d0000','VICTORY_UPCOPY_PATROL=1')`; log `C:\work\run-r248.log`, err log `C:\work\victory-test\run-patrol-r67.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- Patrol result: 16 observations in 214 s (the checked look is ~10 s apart in the heavy scene), **14 changes / 2 unchanged**, same copy throughout (id 3631 at `0xafa3d0000`); pass 1 right after a send reads zeros, pass 2 onward new heap-looking bytes each time; the looks are bracketed by **60-804 submissions** (e.g. 7544:7544 -> 8306:8306, 762 begun/762 finished in 10.4 s), and the unchanged passes have the same traffic. So the writer runs between almost every pair of looks, somewhere among hundreds of submissions - the aggregate counter gives the instants, not the culprit. Recorded in design section 94.

Next, in order: (1) name the writer of that copy's card side: per-submission records for the first bytes (a targeted "after each submission" read is too costly; a cheaper route is a ring of just-completed submission summaries keyed by the target being in any list's touched set) or an A/B of the candidate mechanisms - a recycled buffer/pool, a cached or stale descriptor view, a host clear/copy through a title object, or an internal pass binding the wrong copy - with the patrol's change rate as the signal; (2) then the class gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`) and the phase-4 S3/S4 completion; (3) the GDKX item after that: decode the other FSSM flag-word bits and extend the corpus (worklist round 66's next list); (4) the adaptive default under a quiet machine and a heavy world; (5) slot-eviction design for the 17.7 thousand held copies; (6) same-stage comparisons, failure counting, small revertible commits.

## 2026-12-01, round 68: the patrol's second run - the divergent copy's card side changes while title memory and the CPU side never do

Recovered state: branch `feat/pc-native-memory` at `0b04d7d` (clean; that commit records the four workstreams and their binding priority in the handoff, and goal revisions 4/5 record the same in the goal together with the context-hygiene instruction). Priority now binding: finish memory workstreams 1-2 first, GDKX line after.

Change (`crates/victory-gpu/src/host/upcheck.rs`, diagnostics only, off by default): each patrol observation now also reads the target's first 16 bytes from title memory (`read_into`, fault-safe) and from the CPU side (`Shadow::card_held`); `PatrolObs` carries `title`/`cpu`/`title_mapped`, and the change line prints `card/title/cpu from/to`, `card_changed`/`title_changed`/`cpu_changed`, the submission counters and the ring.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo check -p victory-gpu` exit 0; `cargo test -p victory-gpu --lib` = 1023 tests: 963 passed / 1 failed / 59 ignored. The failure is the documented known flake `host::card_steps::tests::places_written_after_sending_are_learned`; rerun alone: **1 passed / 0 failed**. (Last round's clean run: 964/0/59.)
- Release build exit 0; title run `run-patrol2-r68` (`run-arm.ps1 -Name patrol2-r68 -GameplaySeconds 120 -ExtraSet @('VICTORY_UPCOPY_CHECK=1','VICTORY_HISTORY_START=0xafa3d0000','VICTORY_UPCOPY_PATROL=1')`, logs `C:\work\run-r251.log` and `run-patrol2-r68.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- Result: 14 observations (11 changed / 3 unchanged), copy id 3763 at `0xafa3d0000`; **title_changed=false and cpu_changed=false in all 14**, card_changed=true in 11; title memory and the CPU side stayed all zeros; submission deltas 72-803 (median 303). So the writer is GPU-only and leaves title memory and the CPU side untouched.
- Ruled out: title CPU writes, sends from title memory/mirror, copy-backs; and the by-address store path for this copy (memory module numbers only 3 copies/6 pages; the target reports written=false changes_only=false title_sends=false and never gets `keep_stores`). Recorded in design section 95.

Next, in order (memory-only while workstreams 1-2 are open): (1) name the GPU writer: instrument the descriptor path - per submission, the root UAVs and descriptor entries whose GPU VA range overlaps the target buffer's VA, with the executing shader's hash/stage and its `stores`/`stores_by_address` classification (leading hypothesis: a root-descriptor UAV over a title buffer with a host copy, whose stores are never declared); (2) if it is a declaration gap, fix the declaration/merge path with a deterministic test and a same-stage A/B (patrol change rate = 0 is the acceptance signal); (3) then the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`) and phase 4 S3/S4, the adaptive-default review, slot eviction, and the final A/B + obsolete-path cleanup. GDKX workstream resumes only after those.

## 2026-12-01, round 69: the bind-side instruments - the target copy is never bound to a shader

Recovered state: branch `feat/pc-native-memory` at `50e40c7` (clean). Priority binding: memory workstreams 1-2 before GDKX (goal revisions 4/5). Selected item: name the GPU-only writer of the divergent card-side copy (handoff Round 97 / design section 95's leading candidate: an undeclared view/descriptor over the copy's card buffer).

Change (`crates/victory-gpu/src/host/upcheck.rs`, `src/draw.rs`; diagnostics only, off by default): `upcheck::patrol_on()` exposes the switch; with it, the two routes that can hand a carded copy's buffer to a shader log themselves once for the target: root UAVs (`root_uav`'s find closure, with `writes`) and descriptor-table buffer views (`readable`, with kind/`STORES`/`write_skip`).

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (23.19 s) - clean this time.
- Release build exit 0; title run `run-patrol3-r69` (same switches as round 68; logs `C:\work\run-r256.log`, `run-patrol3-r69.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- Patrol: 15 observations (11 changed / 4 unchanged), **title_changed=0 and cpu_changed=0** in every observation, submission deltas 56-530 - the same GPU-only signature as rounds 68/97.
- **The bind-side instruments never fired (0 hits)**: the target copy is never bound through a root UAV nor a descriptor-table buffer view in the whole run. So the section-95 lead (a title shader writing the copy through the layer's translated buffer bindings) is refuted for this title; the writer is one of the layer's own GPU/host-recorded writers (send/refresh staging, card_steps copies, an internal pass) or an uninstrumented route. Recorded in design section 96.

Next, in order (memory-only while workstreams 1-2 are open): (1) hook the remaining writers: log once for the target at every `Shadow::refresh`, every send destination, every `card_steps` copy step and every host-recorded `CopyBufferRegion` whose destination is the target, with the source of the bytes (title memory / mirror / staging / GPU), and run the same title test - whichever fires between two patrol looks names the writer; (2) fix the demonstrated defect with a deterministic test and a same-stage A/B (acceptance: patrol change rate 0); (3) the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. The GDKX line resumes only after workstreams 1-2 are done.

## 2026-12-01, round 70: the writer route is the layer's own send list - with a whole-buffer range

Recovered state: branch `feat/pc-native-memory` at `48e3dab` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: hook the remaining writers for the target copy (handoff Round 98 next step).

Change (diagnostics only, off by default, `VICTORY_UPCOPY_PATROL=1`): `upcheck::note_writer` / `note_writer_shadow` log once per route when the target copy is written; hooked at `Shadow::refresh`, `Shadow::gpu_writes`, `Shadow::shader_writes`, the sync list's per-copy send (ranges/bytes), the live-staging->card copies, `snapshot_private_ranges`/`snapshot_title_ranges` destinations, and `card_steps::record`'s writes.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (23.76 s, clean); release build exit 0.
- Title run `run-patrol4-r70` (120 s, same switches; logs `C:\work\run-r259.log`, `run-patrol4-r70.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- Patrol: 14 observations (8 changed / 6 unchanged), **title_changed=0 and cpu_changed=0** throughout.
- Writer routes: **exactly one fires** - `route="send list" detail=1 ranges, 8388608 bytes` (at 06:42:21, before the world; a whole-8 MB range). No refresh, no `gpu_writes`/`shader_writes`, no live-staging copy, no snapshot private/title destination, no `card_steps` write.

So the writer is the layer's own send path, not a title shader and not the host-recorded copy steps; the send used the packed private-snapshot path (`host.rs` `own.record` / `upq` upload slots), which these instruments do not cover, so the whole-8 MB send for a copy whose title memory/CPU side never change is now the thing to explain. Recorded in design section 97.

Next, in order (memory-only): (1) instrument `own.record`/`upq` for the target: count every send-list fire (not just the first), log the upload slot, source range and the first 16 bytes the upload holds, and whether the copy's dirty ranges are cleared after the send; (2) then explain the whole-range dirty state (why a never-written copy is dirty for 8 MB) - the two readings are a repeated send with stale upload bytes, or one correct send followed by an uninstrumented writer; fix the root cause with a deterministic test and a same-stage A/B (acceptance: patrol change rate 0); (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX line resumes only after workstreams 1-2 are done.

## 2026-12-01, round 71: the send is exonerated - it writes zeros, and the changing write is outside every recorded route

Recovered state: branch `feat/pc-native-memory` at `f49d06e` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: explain the whole-range send and the writer of the target copy's card side (handoff Round 99 next step). No code change this round - the evidence was already in the round-70 run's log (the send path's existing plan-memory trace plus the patrol).

Findings (EXPERIMENTALLY-VERIFIED, from `C:\work\victory-test\run-patrol4-r70.err.log`):
- the target copy appears in a send plan **exactly once** (`history: the send plan records a copy`, 06:42:21) with `runs=1 pairs=0` and **`plan_first=Some([0;16])`** - the plan memory holds zeros for it;
- the patrol's pass 1 (06:42:20) reads zeros on the card side; later passes read the changing heap-like values;
- `Shadow::card_data()` (the sender's source) is `Shadow::data()` on the same pre-state `card_held()` (the patrol's CPU-side read) uses, so a repeated send would still pack zeros - **the send is not the writer**;
- no other recorded layer route ever fired for the target (no refresh, no gpu_writes/shader_writes, no live-staging copy, no snapshot destination, no card_steps write) and no root-UAV/descriptor-table binding of it to a shader fired (round 98);
- the ray-tracing builder's stores are weakened as a candidate: its host pipelines need `VICTORY_BVH_BUILDER=1` (off), the memory module reports 0 build dispatches per frame (17 read-only dispatches), and the by-address raw-slot route is ruled out (target not numbered; `changes_only=false`).

So the changing write arrives through a path in none of the layer's records - the remaining families are a layer-owned GPU pass writing through a stale GPU VA, or a title command through an uncovered translation path (UNKNOWN). Recorded in design section 98.

Next, in order (memory-only): (1) GPU-address-range instrumentation: at every point where the layer sets a root UAV (our own passes and the title's) compare the VA range against the target's buffer range and log route/range on overlap - this catches stale/aliased descriptors regardless of who built them; (2) a frame-granularity patrol (one 64-byte readback per frame) to date the write and correlate with the per-frame subsystem lines; (3) fix the root cause with a deterministic test + same-stage A/B (acceptance: patrol change rate 0), then the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 72: the frame-granularity patrol - the target copy changes almost every frame

Recovered state: branch `feat/pc-native-memory` at `80095c3` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: date the changing write (handoff Round 100 next step, item 2).

Change (`crates/victory-gpu/src/host/upcheck.rs`, `src/host.rs`; diagnostics only, off by default): `patrol_frame` reads the target copy's first 16 bytes at every settled moment (once a present at most), records frame number and `host::submissions()` before the read, logs `info` every 120 unchanged looks and `warn` with frames/bytes/submission deltas on a change; hooked next to `upcheck::at_rest` at host.rs's two settled-moment sites.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (26.81 s, clean); release build exit 0.
- Title run `run-patrol5-r72` (120 s, same switches; logs `C:\work\run-r263.log`, `run-patrol5-r72.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- The patrol caught **91 changes between adjacent frames**, with **9-180 submissions between the two frames (median 30)** (e.g. frame=1193 was_frame=1190, submissions 8046:8046 -> 8095:8095, delta 49); 21 at-rest looks still reported the copy differing. The per-frame readback+wait costs frame rate in a diagnostic run (start screen 2-5 fps). So the write runs essentially every frame among a few dozen submissions - the next granularity is the submission.

Next, in order (memory-only): (1) submission-granularity patrol: append a 64-byte copy of the target to a small shared ring in each recorded submission's list (or a sampled subset), read the ring at the next settled moment and identify the submission index where the bytes changed, then correlate that index with the submission's recorded contents/name (the layer's per-submission diagnostics already name submissions); (2) fix the root cause with a deterministic test and a same-stage A/B (acceptance: at-rest differing copies for the target 0), then the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 73: the remaining write forms audited - WriteBufferImmediate, timestamps, fills and upq are not the writer

Recovered state: branch `feat/pc-native-memory` at `b5ce124` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: continue naming the target copy's writer (handoff Round 101 next step), starting with a source audit of the write forms not yet instrumented. No code change this round; the audit is source-confirmed.

Audit (SOURCE-CONFIRMED):
- `WriteBufferImmediate`: only for the layer's own indirect-budget buffer (`host.rs` `zero_card_budget`/`make_card_budget`, a `uav_pool` buffer), five zero u64s at offsets 0/4/8/12/16 - never a title copy;
- timestamp commands: console `TIMESTAMP` becomes `Late::Write(Written::GpuTimestamp|SystemTimestamp, 8)`, executed at landing as a CPU write into title memory, not a card copy; title memory stays zeros in the patrol;
- title UAV clears/fills: `ClearUnorderedAccessView*`/fills become `Step::Fill` -> `card_steps` -> `To::Buffer` -> the recorded `CopyBufferRegion` loop already instrumented (round 70 route "card step", 0 hits);
- upq (`VICTORY_UPLOAD_QUEUE`, default off): only bounces uploads on the copy queue; copies into title card buffers still go through `Own::record`'s `CopyBufferRegion` loop, which wrote zeros for the target (round 71).

So the write must come through a **GPU virtual address the layer did not intend** - a stale/aliased descriptor in one of our own passes (cached VA in a plan/view heap slot) or a title command path writing through such a VA (UNKNOWN). The next instrument is two-layered: (1) VA-range check at every root-UAV set, comparing against the target buffer range and naming the route on overlap; (2) submission-granularity patrol: a ring of 16-byte copies of the target appended after each recorded submission (one 64-byte copy per submission, read at the next settled moment), bisecting the section-99 frame-level changes to the exact submission and matching it with the layer's per-submission names. Recorded in design section 100.

Next, in order (memory-only): (1) implement the VA-range check (helper in `upcheck` + call sites at the layer's own and title root-UAV sets) and the submission-granularity ring; (2) run the title with both, name the writer, fix the root cause with a deterministic test and a same-stage A/B (acceptance: 0 differing at-rest reports for the target); (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 74: the VA-range check at the compare passes - no overlap with the target

Recovered state: branch `feat/pc-native-memory` at `9310726` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: design section 100's first instrument (VA-range check) at the layer's own compare UAV sites.

Change (`crates/victory-gpu/src/host/upcheck.rs`, `src/host.rs`; diagnostics only, off by default): `upcheck::note_uav_va(route, gpu, len)` compares a range about to be set as a root UAV with the target copy's card buffer range and logs once per route on overlap; called at the five compare-pass UAV sites (`before_gpu`, `key.before_gpu`); `patrol_frame` gains `VICTORY_UPCOPY_FRAMES=0` to keep diagnostic runs at speed.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (28.83 s, clean); release build exit 0.
- Title run `run-patrol6-r74` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r267.log`, `run-patrol6-r74.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- **VA-range check: 0 hits** - the compare passes' hash-buffer UAVs never overlap the target, so the cached before-hash VA hypothesis is refuted at those sites; at-rest patrol still caught 13 changes / 16 observations with title_changed=0. Recorded in design section 101.

Next, in order (memory-only): (1) extend the VA-range check to the remaining sites (pairs pass UAV over a copy's buffer, indirect dispatch writes, by-address raw UAV slots, draw-side root UAV, ambient/gpudetile) and add the submission-granularity ring (16-byte target copies appended after each recorded submission) to bisect the frame-level changes to one submission; (2) name and fix the writer with a deterministic test + same-stage A/B (acceptance: 0 differing at-rest reports for the target); (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 75: the VA-range check extended to the compare result buffer - still no overlap

Recovered state: branch `feat/pc-native-memory` at `990990e` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: extend the VA-range check to the remaining layer-written UAV destinations (handoff Round 103 next step).

Change (`crates/victory-gpu/src/host.rs`; diagnostics only, off by default): `upcheck::note_uav_va` calls at the five `differs_gpu` sites of the batch/plan/range compare passes, so the shared compare result buffer is range-checked against the target copy too.

Verification (EXPERIMENTALLY-VERIFIED):
- build exit 0; title run `run-patrol7-r75` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r270.log`, `run-patrol7-r75.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- **VA-range check: 0 hits** at the `differs_gpu` sites; at-rest patrol still 14 changes / 15 observations, `title_changed=0`. Together with round 74 this exonerates every UAV destination of the compare machinery (per-copy `before_gpu` and shared `differs_gpu`).
- `victory-gpu --lib` 963/1/59 with the known flake `host::card_steps::tests::places_written_after_sending_are_learned`; rerun alone passes (1/0, 1022 filtered), consistent with the documented flake (patrol is off in unit tests).

Next, in order (memory-only): (1) implement the submission-granularity ring (design section 100 second layer): a 16-byte copy of the target appended after each recorded submission into a small shared ring, read at the next settled moment, so the frame-level changes bisect to one submission and can be matched with the layer's per-submission names; (2) name and fix the writer with a deterministic test + same-stage A/B (acceptance: 0 differing at-rest reports for the target); (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.


## 2026-12-01, round 76: the view-side instrument finds a UAV descriptor over the target's whole card buffer

Recovered state: branch `feat/pc-native-memory` at `9fa87cb` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: find the binding route that the root-UAV and readable-table instruments missed (handoff Round 104 next step).

Change (`crates/victory-gpu/src/descriptor/host.rs`; diagnostics only, off by default via `VICTORY_UPCOPY_PATROL`): `buffer_uav` calls `note_writer_shadow("descriptor uav view", ...)` when the resolved host copy is the target, so the view-creation side of the descriptor path is covered.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (23.81 s, clean); release build exit 0.
- Title run `run-patrol8-r76` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r273.log`, `run-patrol8-r76.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process.
- **The instrument fired exactly once**: `route="descriptor uav view" detail=0xafa3d0000+0x800000` - a UAV descriptor over the whole 8 MB target buffer created on its card buffer; the at-rest patrol still saw 13 changes / 16 observations with title_changed=0.

So the writer is consistent with title shaders storing through that unordered-access view (the bytes live only in the card copy; UAV-written buffers are meant to keep title memory stale), and the remaining question is the write-declaration path for descriptor-table UAVs: `Shadow::shader_writes`/`written` are called only for root views (draw.rs 3049) and the readable table path (7458), so the descriptor-table UAV store declaration is the next audit (design section 103). Acceptance: the at-rest report for the target becomes consistent with its class (exempt as written, or 0 differing after declaring the writes), with a deterministic test and same-stage A/B.

Next, in order (memory-only): (1) audit `draw.rs`'s descriptor-table UAV binding and `descriptor::host` view bookkeeping for the missing store declaration; implement it (or mark the copy written at view creation where the class requires it) with tests; (2) run the same-stage A/B and confirm the target's at-rest report is consistent/0; (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 77: the UAV descriptor over the target is created but never bound through `readable`

Recovered state: branch `feat/pc-native-memory` at `84c1c26` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: audit the write-declaration path for descriptor-table UAVs (handoff Round 105 next step).

Code reading (SOURCE-CONFIRMED): `buffer_uav` (descriptor/host.rs) materialises a real D3D12 UAV over the resolved host copy's buffer; `draw.rs::readable` is the one place that refreshes a table view and declares `Shadow::shader_writes` for `ResourceType::Uav` when the stage stores (line 7458); both table-binding paths call it (`table_entry` 5612, fresh-table loops 5777/5825/5836). Change (`upcheck.rs`, `draw.rs`; diagnostics only): `upcheck::note_title_range` (a title-memory range naming the target's span, once per route) and a `readable` call for every UAV table view whose `buffer_copy` does not resolve, so both outcomes of the walk are instrumented.

Verification:
- Title run `run-patrol9-r77` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r276.log`, `run-patrol9-r77.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process; release build exit 0.
- Writer routes for the target: `descriptor uav view` (whole 8 MB, at view creation) and `send list` (whole 8 MB, the zeros send) - both pre-world. **Gap hits 0, table-view hits 0**: the UAV descriptor is never bound through `readable`'s paths (resolved or unresolved); at-rest patrol 11 changes / 16 observations, title_changed=0.
- `victory-gpu --lib` ran 962/2/59; the two failures (`host::card_steps::tests::places_written_after_sending_are_learned`, `watch::tests::a_late_fault_leaves_the_guard_taken_since`) both pass alone (1/0 each, 1022 filtered) - known-flake class, diagnostics off in tests.

So the writer's binding path is outside the per-draw table-entry walk. Next: audit the batched-draw path (`draw.rs` `batches`), dynamically made tables whose entries bypass `readable`, and root-parameter paths that reuse the materialised descriptor; then declare the writes (or mark the class) with a deterministic test + same-stage A/B. Recorded in design section 104.

Next, in order (memory-only): (1) the three binding-path audits above and the fix; (2) same-stage A/B confirming the target's at-rest report is consistent with its class; (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 78: the writer's route - the heap buffer sweep materialises the target's UAV descriptor

Recovered state: branch `feat/pc-native-memory` at `02b74fb` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: name the binding route that the per-draw table-entry walk does not cover (handoff Round 106 next step).

Change (`crates/victory-gpu/src/descriptor/host.rs`; diagnostics only, diagnostics behind `VICTORY_UPCOPY_PATROL`): at the first materialisation of the target's UAV descriptor, capture `std::backtrace::Backtrace::force_capture()` and log it once with the copy id.

Verification (EXPERIMENTALLY-VERIFIED + SOURCE-CONFIRMED):
- **Backtrace**: `buffer_uav <- make_twinned <- mirror_inner <- mirror_batched <- mirror <- mirror_for_pass <- draw.rs::heap_buffer_pass` - the descriptor is materialised by the heap buffer sweep, not by `table_entry`/fresh tables, which is why `readable` (and its `shader_writes` declaration) never ran for it.
- Source: in `heap_buffer_pass` a UAV-kind view only feeds `crate::picked::shown(unordered, all)` (draw.rs:1784,1812); the picked mechanism, not a per-draw declaration, is the design's route for dynamically indexed UAV writes - and the reason `written` stays false.
- Title run `run-patrol10-r78` (60 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r279.log`, `run-patrol10-r78.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process; release build exit 0; backtrace captured once; view hits 1; gap/table-view hits 0; at-rest patrol 8 changes / 10 observations, title_changed=0.
- `victory-gpu --lib` ran 962/2/59; both failures (`card_steps::places_written_after_sending_are_learned`, `watch::tests::a_late_fault_leaves_the_guard_taken_since`) pass alone (1/0 each) - known flakes, diagnostics off in tests.

Next: audit `crate::picked` against this copy's swept UAV ranges - does it fetch/merge them (the design's answer for dynamically indexed writes), or is the up-copy report a false positive needing a picked-class exemption? Then fix the picked path or the exemption with a deterministic test + same-stage A/B. Recorded in design section 105.

Next, in order (memory-only): (1) the picked audit and its fix; (2) same-stage A/B confirming the target's at-rest report is consistent with its class; (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 79: the divergent copy is a picked-written buffer - VICTORY_PICKED_WRITES=1 finds and declares it

Recovered state: branch `feat/pc-native-memory` at `eb8c1a8` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: audit `crate::picked` against the target's swept UAV ranges (handoff Round 107 next step).

Source audit (SOURCE-CONFIRMED): `picked.rs` documents exactly this class - buffers shaders write through heap views picked by a computed index; title memory never sees those bytes, and the mechanism (off by default, `VICTORY_PICKED_WRITES`) declares what the card's compare finds changed so refreshes stop clobbering it, and optionally lands it (`=2`).

Experiment (EXPERIMENTALLY-VERIFIED): title run `run-patrol11-r79` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0, **VICTORY_PICKED_WRITES=1**; logs `C:\work\run-r282.log`, `run-patrol11-r79.err.log`):
- the picked module names the target: `a buffer is written through views picked from the heap: 0xafa3d0000+0x800000 (first seen at +0x30000)` - declared from then on;
- per-frame scale: **345.8 MB declared for picked views per frame**, 22.9-25.6 MB looked at in turn, 582 buffers with unordered heap views, **45 found written** (target among them);
- world_reached=True, failure_lines=0, no device removals, no leftover process; at-rest patrol 10 changes / 15 observations with title_changed=0 (title memory stays stale by design in stage 1).

So the long-chased divergence is the picked class, not a defect of the copy/send/compare mainline: the checker simply does not know the class yet. Next: (1) clean same-stage A/B of the picked default (off vs 1 vs 2) with no diagnostics - world reached, failure lines, fps, memory; (2) if correct and affordable, flip the default ON per the universality rule and teach the up-copy check the picked class; (3) class gate switch + phase 4 S3/S4. Recorded in design section 106.

## 2026-12-01, round 80: the picked class is taught to the up-copy check; the last divergence is accounted for

Recovered state: branch `feat/pc-native-memory` at `45ae9d8` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: account for the picked-written class in the checker and start the picked-default A/B (handoff Round 108 next step).

Change (defaults untouched; `crates/victory-gpu/src/picked.rs`, `src/host/upcheck.rs`): `picked::written_through_picks(copy)` (whether the picked mechanism found this copy written; false while off) and `upcheck::look()` skips such copies as `written_skipped` - their writes are declared with every submission that may write them and title memory stays as it is for the class.

Verification (EXPERIMENTALLY-VERIFIED):
- `run-patrol12-r83` (90 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0, VICTORY_PICKED_WRITES=1; logs `C:\work\run-r284.log`, `run-patrol12-r83.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover process; release build exit 0.
- The picked module found the target once (`0xafa3d0000+0x800000`, first seen +0x110000, 07:50:45); the at-rest differing-copies report named the target **3 times before** that and **0 times after** (remaining 90 s) - the last unresolved divergence is now a classified, declared case; the patrol's explicit observation still sees the intended class behaviour (9 changes / 11 observations, title_changed=0).
- `victory-gpu --lib` 963/1/59 with the known card-steps flake, which passes alone (1/0).
- First picked-default A/B (three 60 s runs, no diagnostics: off / =1 / =2; logs `C:\work\ab-picked-*`): all world_reached=True, failure_lines=0, zero error lines; memory trade-off from the last placement line: CPU-mapped VRAM 5295 -> 7236 -> 10898 MB, no-CPU-side copies 386 -> 0 -> 0, DXGI local 6112 -> 6428 -> 6349 MB, staging 816 -> 793 -> 806 MB, device-local 1092 -> 1105 -> 1110 MB. fps figures unusable (concurrent cargo during run 1; short runs).

Default not flipped: the class is accounted for, but the picked default (off -> =1 -> =2) still needs a clean same-stage A/B - no concurrent load, longer steady-state window, fps median + memory - before applying the universality rule. Recorded in design section 107.

Next, in order (memory-only): (1) clean picked-default A/B (off vs =1 vs =2, sequential, no concurrent builds, 120 s gameplay each, same stage), decide and, if justified, flip the default with the evidence recorded; (2) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 81: clean picked-default A/B - =1 lost the device, =2 blew the memory

Recovered state: branch `feat/pc-native-memory` at `ded5fc6` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: clean same-stage picked-default A/B (handoff Round 109 next step). No code change this round - measurement only.

Experiment (EXPERIMENTALLY-VERIFIED): three sequential 120 s-gameplay runs, no diagnostics, nothing else running, same world stage (`C:\work\ab2-picked-*`; logs `C:\work\victory-test\run-ab2-*`):
- **off**: world_reached=True, failure_lines=0, fps median 15.8 (last 40 lines), CPU-mapped VRAM 13,295 MB, no-CPU-side copies 470, DXGI local 6,508 MB, no device loss.
- **VICTORY_PICKED_WRITES=1**: world_reached=True, **failure_lines=2 - the device was lost** (`relay: the device was lost before fence value 6903 ... device removed: 0x887A0006`), fps median 6.6, CPU-mapped VRAM 3,454 MB (last placement before the loss), no-CPU-side copies 0, DXGI local 6,157 MB.
- **VICTORY_PICKED_WRITES=2**: world_reached=True, failure_lines=0, fps median 7.3, **CPU-mapped VRAM 23,984 MB**, no-CPU-side copies 0, DXGI local 6,519 MB, no device loss.

Decision: **do not flip the picked default.** `=1` is unstable (device loss) and both stages about halve the frame rate in this stage; `=2` stays alive but promotes a CPU side for every picked copy and blows the CPU-mapped category from 13.3 GB to 24.0 GB. Per the owner's implementation-defect-first rule this is a defect of the current picked cost model, not a hardware limit: it declares the whole span of every found copy with every submission that may write it (345.8 MB/frame measured in round 79), hashes it on the card, and promotes CPU sides with no budget, no measured-headroom gate and no device-loss defence. Recorded in design section 108.

Next, in order (memory-only): (1) budget picked declarations - declare only ranges the compare found changed since the last declaration, cap declared MB per submission, keep a per-copy written state that costs nothing when unchanged; (2) add a measured-headroom adaptive gate for the class (enable only while measured VRAM/CPU-side headroom stays above a threshold, measured every frame) per the owner's defaults rule; (3) repeat the clean A/B and only then decide the default; (4) if the device loss survives a memory-safe budget, run the diagnostics build with VICTORY_D3D12_DEBUG=1 to name the hung command; (5) then class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 82: picked cost measured - ~322 MB a frame declared for rare changes

Recovered state: branch `feat/pc-native-memory` at `8f233e5` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: measure the picked cost model before rewriting it (handoff Round 110 next step 1).

Change (`crates/victory-gpu/src/picked.rs`; diagnostics only): a `CHANGED` counter incremented by `picked::found` and the per-frame line extended with `{changed} pieces found changed`.

Verification:
- `cargo test -p victory-gpu --lib` = **964 passed / 0 failed / 59 ignored** (clean); release build exit 0.
- Run `run-ab3-picked-cost-r87` (60 s; VICTORY_PICKED_WRITES=1; logs `C:\work\run-r288.log`, `run-ab3-picked-cost-r87.err.log`): world_reached=True, failure_lines=0, no device loss in 60 s (the section-108 loss was at 120 s), fps median 7.6, CPU-mapped VRAM 7,127 MB, no-CPU-side copies 0.
- Cost figures: steady **~321.8 MB declared for picked views per frame**, 21-25 MB looked at in turn, 587 unordered heap views, 44 buffers found written; after discovery the slice prints ~0.0-3.7 changed pieces/frame because found copies are declared whole every submission (their changes go through the declared-write path, not the slice).

Conclusion: the current picked implementation re-declares the whole span of every found copy every submission (~322 MB/frame) although each was found by a rare small change - the cost model is the defect. Recorded in design section 109.

Next, in order (memory-only): (1) rewrite the picked path: persistent per-copy picked-written state (`Shadow::writing` protection) + compare-and-land the found copies through the bounded per-frame slice (VICTORY_PICKED_MB, 32 MB default), landing only the ranges the compare finds changed, instead of declaring whole spans; (2) measured-headroom adaptive gate for the class (section 108); (3) repeat the clean A/B and only then decide the default; (4) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 83: the class gate as its own switch - implemented, the class stands, the run lost the device

Recovered state: branch `feat/pc-native-memory` at `5bf7a23` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: workstream 2's "class gate as its own switch" (`VICTORY_UPCOPY_NO_MIRROR=1`; handoff Round 111 next-step list after the picked cost work).

Change (`crates/victory-gpu/src/host/upcheck.rs`, `src/shadow.rs`): `upcheck::no_mirror_gate()` (`VICTORY_UPCOPY_NO_MIRROR=1`, off by default) with unit-tested pure helper `no_mirror_gate_of`; `shadow::no_mirror()` now allows the class under the check when the gate is set (`!upcheck::on() || no_mirror_gate()`), so the check compares no-CPU-side copies through its sparse adapter (design section 78) instead of forcing mirrors.

Verification (EXPERIMENTALLY-VERIFIED):
- `cargo test -p victory-gpu --lib` = **965 passed / 0 failed / 59 ignored** (clean; new gate test included); release build exit 0.
- Title run `gate-nomirror-r88` (90 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0, VICTORY_UPCOPY_NO_MIRROR=1; logs `C:\work\run-r291.log`, `run-gate-nomirror-r88.err.log`): the class stood (`VICTORY_NO_MIRROR): 446 copies 460 MB`), the at-rest report ran 7 times without the target, the target's patrol took 7 observations (5 card-side changes, title_changed=0), world_reached=True - **but failure_lines=2: the device was lost (0x887A0006, fence 4615)**, no leftover process.
- Check runs without the gate (dense mirrors, same switches) were clean at 120 s in earlier rounds, so the loss is an interaction of the class with the check - a defect to diagnose, not a reason to keep the class out of the check forever. Gate stays off by default until fixed.

Next, in order (memory-only): (1) name the hung command on this exact configuration with the diagnostics feature and `VICTORY_D3D12_DEBUG=1`, run the gate-off counterpart at the same length (expected clean), narrow the interaction (sparse adapter path / promotion under the check), fix with a deterministic test + same-stage A/B; (2) then the sparse pre-state default flip (phase 4 S3), dense-mirror deletion and by-address one-buffer rewrite (S4), adaptive-default review, slot eviction, final A/B and obsolete-path cleanup; GDKX resumes only after memory workstreams 1-2 are done.

## 2026-12-01, round 84: the debug layer is not installed; DRED is the oracle, and the class-gate loss is rare

Recovered state: branch `feat/pc-native-memory` at `9058b04` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: diagnose the class-gate device loss of round 83 (handoff Round 112 next step). No code change this round - diagnosis only.

Findings:
- **Debug layer unavailable**: a diagnostics-feature build (`cargo build --release -p victory --features diagnostics`) with `VICTORY_D3D12_DEBUG=1` logs `no D3D12 debug layer ... (0x887A002D)` (DXGI_ERROR_SDK_COMPONENT_MISSING). Installing the Graphics Tools optional feature would be an OS change, forbidden by the standing boundaries - debug-layer naming is UNKNOWN/BLOCKED on this machine.
- **DRED is the available oracle**: `VICTORY_D3D12_DRED=1` on the diagnostics build logs `crash tracing on (device-removed data) breadcrumbs=true markers=true`; a removal report names lists/commands through breadcrumbs.
- **The loss is rare, not deterministic**: the gate configuration has been run seven times - `gate-nomirror-r88` (90 s, plain release) lost the device (0x887A0006, fence 4615); `gate-nomirror-r294` (60 s), `gate-debug2-r90` (60 s) and `gate-dred-r91/r92/r93/r94` (90 s each with DRED on) were all clean (world_reached=True, failure_lines=0, no leftover processes).

Next: catch the event with DRED on and read the breadcrumbs (a repeat harness of six 90 s gate runs with `VICTORY_D3D12_DRED=1`), characterise it (first-run-after-build / host-load coupling, and a gate+check run without PATROL/FRAMES as the isolation A/B), then fix with a deterministic test + same-stage A/B. The gate stays off by default until explained. Then the sparse pre-state flip (S3), dense-mirror deletion/by-address rewrite (S4), adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2.

## 2026-12-01, round 85: the class-gate loss did not reproduce in six more runs - recorded, not blocking

Recovered state: branch `feat/pc-native-memory` at `1b2635c` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: catch and name the class-gate device loss with DRED (handoff Round 113 next step). No code change this round - measurement only.

Measurement (EXPERIMENTALLY-VERIFIED): four more gate-configuration runs - `gate-dred-r95/r96/r97/r98`, 90 s each, diagnostics build, `VICTORY_D3D12_DRED=1` (breadcrumbs+markers on), CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0, VICTORY_UPCOPY_NO_MIRROR=1 - all clean: world_reached=True, failure_lines=0, no leftover process, no device-removal report (so DRED had nothing to name).

Cumulative: the configuration has run 11 times and lost the device once (`gate-nomirror-r88`, 90 s, plain release, 0x887A0006 fence 4615); the other ten runs were clean. Observed rate ~1/11, single occurrence in the first run after a release build; no breadcrumbs, debug layer unavailable on this host (section 111). The event stays UNKNOWN.

Decision: the rare unreproduced event does not block the migration. Gate stays off by default (`VICTORY_UPCOPY_NO_MIRROR` unset) until explained; future diagnostic runs keep `VICTORY_D3D12_DRED=1` (cheap as `=faults`) to catch a recurrence. Continue with the remaining workstream-2 items: sparse pre-state default flip (phase 4 S3), dense-mirror deletion and by-address one-buffer rewrite (S4), adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. Recorded in design section 112.

## 2026-12-01, round 86: S3 sparse pre-state default flip attempted - device lost 2/2, reverted

Recovered state: branch `feat/pc-native-memory` at `bb28c36` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: phase 4 S3, the sparse pre-state default flip (handoff Round 114 next step 1).

Change attempted (`crates/victory-gpu/src/shadow.rs`): `pre_state_sparse()` defaults to sparse unless `VICTORY_PRE_STATE=full|dense`; comments updated. **Reverted in the same round** after the A/B below; the committed diff keeps only the documented comment recording the attempt and its evidence, plus the original env-only default.

Verification:
- `cargo check` exit 0; release build exit 0. Suite with the flip on: **964 passed / 1 failed / 59 ignored**, the failure the known `card_steps` flake (passes alone, 1/0).
- A/B at the same stage (120 s each, plain release): `s3-sparse-r100` (sparse default) **device lost (0x887A0006, fence 3937), world_reached=False, failure_lines=2**; `s3-sparse-r102` (sparse default) **device lost (fence 10090), failure_lines=2**; `s3-dense-r101` (`VICTORY_PRE_STATE=full`) world_reached=True, failure_lines=0.
- After revert: suite **964 passed / 1 failed / 59 ignored** with the known `watch::tests::a_late_fault_leaves_the_guard_taken_since` flake (passes alone, 1/0); release rebuilt (exit 0).

Conclusion: the sparse pre-state path has an implementation defect (reproducible 2/2, dense control clean); the default stays dense, sparse remains opt-in. Next: diagnose under `VICTORY_PRE_STATE=sparse VICTORY_D3D12_DRED=1` with a diagnostics build to capture the removal report, audit the sparse holder/promotion/send/merge paths, fix, rerun the A/B, then retry S3. Recorded in design section 113.

## 2026-12-01, round 87: the sparse pre-state defect - first DRED report (our own lists stopped at op 46)

Recovered state: branch `feat/pc-native-memory` at `7f41c93` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: diagnose the reproduced sparse pre-state defect (handoff Round 115 next step). No code change this round - diagnosis only; the default stays dense (sparse opt-in).

Diagnosis run: diagnostics build (`cargo build --release -p victory --features diagnostics`), title run `s3-sparse-dred-r103` (120 s; `VICTORY_PRE_STATE=sparse`, `VICTORY_D3D12_DRED=1`; logs `C:\work\s3-sparse-dred-r103.log`, `C:\work\victory-test\run-s3-sparse-dred-r103.err.log`): world_reached=True, failure_lines=2, device lost again (0x887A0006) - 3/3 for the sparse path (dense control clean in round 86).

DRED report (diagnostics build; debug layer unavailable on this host): last completed commands were `DispatchMesh` draws (`[mesh 8fc72d8fa74c12f0, pixel 3488a0567a9d10df]`, 10 and 6 groups); the lists in flight where the device stopped: `a list stopped at command 0 of 3 (op 46) of "victory host list 707"`, `... command 0 of 2 (op 46) of ""`, `... command 0 of 338 (op 46) of "victory ..."`.

Lead: device stopped at **op 46 in our own host lists** right behind mesh dispatches. Next: decode op 46 in `list.rs`, read the recording of "victory host list 707", and audit how sparse pre-state work (`declare_pre_state`/`promote`, sparse holder pieces filled from title memory) interacts with lists in flight (timing of promotion at refresh, lifetime/mapping of sparse piece memory across flights vs the dense mirror's single mapping); write a focused test if isolatable; fix; rerun the sparse-vs-dense A/B before retrying S3. Recorded in design section 114.

## 2026-12-01, round 88: DRED op 46 decoded (BEGIN_COMMAND_LIST) - the sparse event is a hang, not an invalid command

Recovered state: branch `feat/pc-native-memory` at `c7f94ae` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: decode op 46 from round 87's DRED report and refine the sparse defect (handoff Round 116 next step). No code change this round - source/format decoding only.

Decoding (SOURCE-CONFIRMED): the DRED report's `(op N)` is a `D3D12_AUTO_BREADCRUMB_OP` from `p.pCommandHistory` (`host.rs` formats it); in the Windows SDK enum (windows 0.62.2, `Windows/Win32/Graphics/Direct3D12/mod.rs`) **46 = `D3D12_AUTO_BREADCRUMB_OP_BEGIN_COMMAND_LIST`** (`DISPATCHMESH = 42`, `DISPATCH = 6`, `EXECUTEINDIRECT = 5`, `BARRIER = 45`, `EXECUTEEXTENSIONCOMMAND = 41`). The sparse run's entries (`a list stopped at command 0 of N (op 46) of ...`) therefore mean the device stopped at the **start of those command lists** (nothing in them completed), right after `DispatchMesh` draws, with removal code 0x887A0006 = DEVICE_HUNG (GPU no longer responds). So the sparse event is a **TDR/hang with our lists in flight**, not an invalid command at a named opcode.

Next: (1) run the same diagnostics+DRED configuration on the dense control (`VICTORY_PRE_STATE=full`) for the report baseline; (2) identify the lists in flight (report names only; read `victory host list 707`'s notes/markers and `cardmeter` per-kind times to see whether a compare/prelude list is involved); (3) inspect the sparse promotion/`declare_pre_state`/piece-fill against in-flight lists (promotion at refresh while a list is in the air, sends filling pieces, compare lists reading them - the shape that would stall); (4) re-read the full multi-line DRED report for a fault address if present. Then fix, rerun the sparse-vs-dense A/B, retry S3. Recorded in design section 115.

## 2026-12-01, round 89: source audit - the sparse path's GPU submission is unchanged; a timing-exposed lifetime race is the lead

Recovered state: branch `feat/pc-native-memory` at `e1128a5` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: audit the sparse pre-state path after section 115's hang lead (handoff Round 117 next step). No code change this round - source audit only; no title run.

Audit (SOURCE-CONFIRMED):
- `Shadow::promote` sparse path installs the sparse holder and fills only the declared ranges (`ensure_declared`); it does not install `card.staging` nor fill the not-yet-sent dirty ranges the dense `promote_with` fills. A sparse-promoted copy keeps `card.staging = None` and its sends take the `class_no_mirror` branch (`snapshot_title_ranges`, title memory) - documented class behaviour, recorded as an asymmetry but not itself a bug.
- `declare_pre_state`/`promote` failures call `crate::host::fail` (a clean failure), not a hang; the observed DEVICE_HUNG is not these paths.
- The sparse pre-state is CPU-host memory only (64 KiB pieces); it changes no GPU resource, descriptor, barrier or recorded command - so the GPU cannot be hung by sparse data. The hang is best explained as a pre-existing timing/lifetime race exposed by sparse's cheaper promotion (fewer allocations/page faults, different submission timing).
- The DRED evidence (our lists stopped at BEGIN_COMMAND_LIST with empty breadcrumbs) fits a list/allocator lifetime race: command memory reset/reused under the GPU, or an allocator reset while its list may still execute. The prelude pool (`PRELUDES`/`VICTORY_PRELUDE_POOL`, 256 kept) and every allocator reset are the places to audit.

Next: audit prelude give-back/reset conditions and list-in-flight tracking; add a diagnostics counter/assertion for "a list or allocator reset while its submission may still be in the air"; reproduce the sparse event with it on; fix the lifetime hole; rerun sparse-vs-dense A/B; then retry S3. Recorded in design section 116.

## 2026-12-01, round 90: prelude/allocator lifetime audit - guards read correct, next step is an instrument

Recovered state: branch `feat/pc-native-memory` at `55bfdbd` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: audit prelude/allocator lifetime for the section-116 timing-race lead (handoff Round 118 next step). No code change this round - source audit only; no title run.

Audit (SOURCE-CONFIRMED): `HostList::give_prelude` and `HostList::reset` carry the documented precondition "only after the list's last submission finished (every one is waited for)"; callers are `HostList::reset` and `list::recycle`, which runs only for the lists whose submission `ran` (named by the landing after the wait); the prelude reset/re-record path carries "the prelude is not executing (every submission is waited for)"; every `allocator.Reset` in the host's list paths sits at a reset/re-record point with the same condition. No violation visible in the guards.

Next: add a cheap diagnostic assertion/counter for that invariant - a list, its prelude or its allocator reset while a submission naming it may still be in the air (flag set at submit, cleared only by the landing/recycle for that list; checked in `reset`, `give_prelude` and every `allocator.Reset`) - and run the sparse configuration with it on. It either trips (lifetime hole named exactly) or not (move to list/allocator creation under contention, or a GPU-side stall DRED cannot name). Then the fix, the sparse-vs-dense A/B and S3. Recorded in design section 117.

## 2026-12-01, round 91: dense control under diagnostics+DRED clean - sparse 3/3 vs dense 2/2

Recovered state: branch `feat/pc-native-memory` at `3f2c2e9` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: complete the A/B baseline for the sparse defect (design section 115 next step item 1; handoff Round 119 side item). No code change this round - measurement only.

Run: `s3-dense-dred-r104` (120 s; diagnostics build `cargo build --release -p victory --features diagnostics`, `VICTORY_PRE_STATE=full`, `VICTORY_D3D12_DRED=1`; logs `C:\work\s3-dense-dred-r104.log`, `C:\work\victory-test\run-s3-dense-dred-r104.err.log`): **world_reached=True, failure_lines=0** - clean, so neither the diagnostics build nor DRED is the trigger.

Cumulative A/B: sparse `s3-sparse-r100` / `s3-sparse-r102` / `s3-sparse-dred-r103` = **3/3 device lost** (0x887A0006); dense `s3-dense-r101` (plain) / `s3-dense-dred-r104` (diagnostics+DRED) = **2/2 clean**. The sparse hang is real and reproducible in both builds with a clean control each time.

Next (unchanged): implement the in-flight reset instrument of design section 117 (list/prelude/allocator reset while a submission naming it may still be in the air; flag set at submit, cleared by the landing/recycle, checked in `reset`, `give_prelude` and every `allocator.Reset`), run it on the sparse configuration; it either names a lifetime hole (fix it) or moves the lead to a GPU-side stall. Then rerun the sparse-vs-dense A/B, retry S3; then S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. Recorded in design section 118.

## 2026-12-01, round 92: the in-flight reset instrument needs a per-list submission fence first

Recovered state: branch `feat/pc-native-memory` at `3970fea` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: implement the in-flight reset instrument (design section 117; handoff Round 120 next step). No code change this round - the audit found the structural prerequisite; the session's context ran out before the change.

Audit (SOURCE-CONFIRMED): `HostList` (host.rs 1891) has no field recording the fence of the last submission that named it (fields audited: allocator, list, deferred, scratch/shared_scratch, states, twins, alias_tracker, has_prelude_uploads/has_twins, prelude, pipelines, indirects, budget, card_budget, indirect_args, batch_args, coming, epoch, title_calls, indirect_run, holding, has_placed, upscale, hudless, left_open, mesh flag). The landing machinery knows the fences (`Late::Run(flight)` + handoff `fence`, `FINISHED` the last landed), and `list::recycle`/`HostList::reset` run only for the lists whose submission `ran`, but nothing on the list itself can be checked at reset/give_prelude.

Exact next change (specified in design section 119): (1) add `submitted_upto: AtomicU64` to `HostList`, set to the handoff fence when the list is added to the flight at submission; (2) in `HostList::reset`, `give_prelude` and every allocator reset point for a list, compare against `FINISHED` and warn once with list number/fence values/call path if `submitted_upto > FINISHED`; (3) run the sparse configuration with it on - trips (lifetime hole named) or moves the lead to list/allocator creation under contention or a GPU-side stall. Then fix, sparse-vs-dense A/B, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 2026-12-01, round 93: the in-flight reset check built on submission numbers - sparse 151k checks, none found; the send source is the next bisect

Recovered state: branch `feat/pc-native-memory` at `cbec5fd` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: implement the in-flight reset instrument (design section 117/119; handoff Round 121 next step). Code changed, tested and run.

Correction before building (SOURCE-CONFIRMED): section 119 said "set to the handoff's fence value" and compare against `FINISHED`; `FINISHED` holds a **submission number** (`flight.number` at the landings 8151/8792, `this_submission` in the synchronous path 9401), and the host fence advances more than once per submission (card fetch 8312, timing groups 9349), so fence values and numbers are not comparable. The check stores the submission number instead; the hypothesis and call sites are unchanged. Recorded in design section 120, section 119 left as written.

Implemented (SOURCE-CONFIRMED): `HostList.submitted_upto` + `mark_submitted` (set in `Host::send_late` for every detached list and in `Host::execute_own` for the present's list; the steps list is excluded because it goes back to its pool inside the landing before `FINISHED` moves); `HostList::check_in_flight` with the pure `in_the_air(submitted, finished)`, called at `reset`, `give_prelude` and the prelude's re-recording, counting checks/violations, warning once, and printing the counts on every `memory placement:` line; `VICTORY_IN_FLIGHT_CHECK=0` turns it off, default on. Deterministic test `host::a_list_is_in_the_air_until_a_landing_reaches_its_submission`. `cargo test -p victory-gpu --lib` = 966 passed / 0 failed / 59 ignored (GNU toolchain).

Runs (EXPERIMENTALLY-VERIFIED, one plain release build, same binary): `s4-sparse-check-r105` (20:43-20:45, `VICTORY_PRE_STATE=sparse`): **device lost** 0x887A0006 fence 6474, 48 s after world; **151,035 in-flight checks, 0 findings**. `s4-dense-check-r107` (20:48-20:50, `VICTORY_PRE_STATE=full`): **clean**, failure_lines=0, full 60 s gameplay; **432,840 checks, 0 findings**. `s4-sparse-check-r108` (20:50-20:52, sparse): **device lost** 0x887A0006 fence 4353, 18 s after world; **64,046 checks, 0 findings**. `s4-dense-check-r106` (started ~20 s after r105's TDR) also lost the device with three driver resets in a row - recorded, not a control (the driver was still recovering). Sparse now 5/5 device-lost; dense 3 clean runs overall with this caveat.

Conclusion: the section-116/117 lifetime lead (a list, its prelude or its allocator reset while its submission may still be in the air) is **refuted** for the three instrumented paths. The next lead is the other GPU-visible difference: the class copy's send source (staging resource when dense, title memory through a snapshot upload buffer when sparse).

Next: (1) build the send-source bisect (design section 120's next lead): a diagnostic `VICTORY_SEND_TITLE=1` that makes `card_record` take the title-memory branch for class copies even with a dense holder, then run dense+`VICTORY_SEND_TITLE=1` (failing names the send source; clean names the sparse holder/merge side); (2) audit the named side (the sparse pre-state's `fill`/`write`/`bytes_mut` and refill-after-landing paths, up-copy check as the oracle); (3) fix, rerun sparse-vs-dense A/B, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup. Recorded in design section 120.

## 2026-12-01, round 94: the send-source bisect - forcing title-memory sends does not reproduce the sparse hang

Recovered state: branch `feat/pc-native-memory` at `ce4c689` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: the send-source bisect (design section 120 next lead). Code changed, tested and run.

Source audit (SOURCE-CONFIRMED): the send source is chosen in the packed send path, `send::take` (host/send.rs 350) via `shadow.title_sends()`, not in `card_record`'s `snapshot_title_ranges` branch (host.rs 7251, the fallback when `send::own` cannot take the copies). Design section 116's wording holds only of the fallback; corrected in design section 121.

Rejected placement (trace kept): the switch was first put in the fallback only; runs `s5-send-title-r110`/`r111` were clean but the counter read **0 forced sends, 0 MB** - uninformative, recorded as such in design section 121. Corrected placement in `send::take` with a counter (`FORCED_TITLE_SENDS`) printed on the memory line; `send_from_title` test added; `cargo test -p victory-gpu --lib` = **967 passed / 0 failed / 59 ignored**.

Runs (same binary): `s5-send-title-r109` dense control, clean; `s5-send-title-r112` dense + `VICTORY_SEND_TITLE=1` with **19,855 forced title-memory sends / 5,023 MB**: **clean** (world_reached=True, failure_lines=0, full 60 s gameplay). So the class copy's send source is **not** the sparse defect.

Next: (1) build the sparse-against-dense verifier of design section 121: at sparse promotion install a dense shadow mirror and compare the sparse holder's bytes against it at every `fill`/`write`/`bytes_mut`/`ptr` touch, warning once with copy/offset/bytes/call site; run sparse with it - divergence names the semantic defect directly; (2) no divergence then leaves the missing staging resource (population/timing) as the difference, attacked through the compare/`before` path and submission timing; (3) fix, rerun sparse-vs-dense A/B, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 2026-12-01, round 95: the up-copy check under sparse ran with the class off; the gated configuration crashes the title

Recovered state: branch `feat/pc-native-memory` at `298f1a4` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: the up-copy check as the sparse oracle (design section 121's oracle option). No code change this round - measurement and one source correction.

Runs (one plain release build): `s5-sparse-upcheck-r113` (sparse+`VICTORY_UPCOPY_CHECK=1`) clean with 30 up-copy events / 644,665 words; `s5-dense-upcheck-r114` (dense+check) clean with 38 events / 909,044 words - the same divergence class, so not sparse-specific.

Source correction (SOURCE-CONFIRMED): `no_mirror()` is false while the up-copy check is on unless `VICTORY_UPCOPY_NO_MIRROR=1` (shadow.rs 608-618); r113/r114 both report `pre-state holders: 0` - the sparse path never engaged. The pair is degenerate: it measured the class-off configuration and its baseline divergences, not the sparse defect.

`s5-sparse-gate-r115` (sparse+check+`VICTORY_UPCOPY_NO_MIRROR=1`): **did not reach the world**; the title crashed on the start screen with unhandled `0xc0000005 at ucrtbase.dll+0xeda30 (read 0x0)`. A CPU-side crash in the class-gate+check combination (opt-in, not mainline) that blocks the check as the sparse oracle until diagnosed; likely a null CPU side in the upcheck's sparse adapter (upcheck.rs 535-640).

Next: (1) diagnose the r115 crash source-first (upcheck.rs sparse-adapter no-CPU-side paths vs `no_mirror()`/`pre_state_bytes`), then rerun the gated sparse configuration under the check; (2) the dense-shadow verifier of design 121 stays the mainline lead for the sparse TDR; (3) fix, rerun sparse-vs-dense A/B, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 2026-12-01, round 96: the r115 crash is sparse-specific under the up-copy check; the dense pre-state with the same check and gate is clean

Recovered state: branch `feat/pc-native-memory` at `08513e1` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: bisect the r115 crash (design section 122 next step). No code change this round - one run and the records.

Run `s5-dense-gate-r116` (21:21-21:22; `VICTORY_PRE_STATE=full` + `VICTORY_UPCOPY_CHECK=1` + `VICTORY_UPCOPY_NO_MIRROR=1`, the same check/gate as r115, dense pre-state): **clean** - world_reached=True, failure_lines=0, full 60 s gameplay. r115 (sparse + same check/gate) crashed on the start screen (`0xc0000005 at ucrtbase.dll+0xeda30`, read 0x0, before world). So the crash is specific to the sparse pre-state under the check, not the check+gate combination (EXPERIMENTALLY-VERIFIED for the pair).

Candidate loci (SOURCE-CONFIRMED reading, not confirmed): upcheck.rs 609-635 (sparse adapter scratch fill) and 650-671 (dispatch binding); shadow.rs 7525/8098/8145 upcheck-gated note paths that materialise a CPU-side slice. The title's crash dump went to the transient `T:` and is gone, so the next reproduce must keep the dump or add bounds logging that names the copy/offset.

Next: (1) reproduce r115 with the crash kept (first-chance handler or a kept dump), adding per-copy bounds logging/asserts to the sparse adapter (id, span len, sparse spans, scratch mapping) so the faulting copy is named; (2) once the check survives, use the gated sparse configuration as the TDR oracle + sparse-vs-dense A/B; (3) the dense-shadow verifier (design 121) stays the mainline lead for the sparse TDR; (4) fix, rerun A/B, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 2026-12-01, round 97: the up-copy check's sparse adapter is guarded and cleared - the crash persists without its copies

Recovered state: branch `feat/pc-native-memory` at `71cefdc` (clean). Priority: memory workstreams 1-2 before GDKX. Selected item: guard/log the sparse adapter, then rerun the gated sparse configuration (design section 123 next step). Code changed, tested, run.

Change (upcheck.rs 609-660): a scratch mapped at null or a sparse span outside its copy is now counted, named once and left out instead of copied; a summary warning reports counts. `cargo test -p victory-gpu --lib` = 967/0/59 (first run hit the tree's known flake, rerun passed); release build ok.

Run `s5-sparse-gate-r117` (13:26; sparse + `VICTORY_UPCOPY_CHECK=1` + `VICTORY_UPCOPY_NO_MIRROR=1`): **world_reached=False**, same unhandled `0xc0000005 at ucrtbase.dll+0xeda30 (read 0x0)`, and **no guard fired** - the adapter's own CPU copies are cleared. Last up-copy line before the crash: the at-rest look (824 copies, 79 MB, 0 differing words, frame 999). The faulting copy lies elsewhere in the class-gate+check+sparse combination (submission-side looks, upcheck_info, or a shadow note path).

Next: (1) bracket `upcheck::order`/`upcheck::reads`/the at-rest tail/`shadow::upcheck_info` with markers or run under a first-chance handler that records the caller, then fix; (2) then the gated sparse configuration as the TDR oracle + sparse-vs-dense A/B; (3) the dense-shadow verifier (design 121) stays the mainline lead; (4) fix, rerun A/B, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 99 (2026-12-01): the crash recorder names the faulting instruction, and the crash signatures vary

Recovered state: branch `feat/pc-native-memory` at `5e66ca5` (clean). Priority: memory workstreams 1-2. Selected item: replace design section 124's guesswork with a fault recorder, then rerun the gated sparse configuration (its next step (1)).

Code (victory-gpu): new `host/crashnote.rs` - a first-chance vectored handler keeps a table by faulting instruction (last data address, page state/protection, count) and a ring of the last eight access violations with stacks; a last-chance handler (First=0, before the title's crash reporter) writes the table, the ring and the unhandled exception to `VICTORY_CRASH_NOTE`. `upcheck::mark(site, copy)`/`where_now()` site marks at 12 places (record, order, reads, at-rest, readback, look, `Shadow::take`/`copy`/`merge_under_writes`, note, declared, fetched); the check's `on()` arms the recorder. Two tests. Release build ok.

Runs: `s5-sparse-gate-r118` (sparse+check+gate+note): world_reached=False; the last fault was an AV at our own `descriptor.rs:2118` - `record`'s direct `write_unaligned` at a title descriptor handle, called from `create_placed_srv` (`descriptor.rs:2251`) after `heap_hooks::write` returned false; the same instruction had faulted 3,426 times and each earlier fault was fixed by the layer's write watch, the last was unhandled. `s5-sparse-gate-r119`, same command: world_reached=False with a **different** unhandled exception (`0xe06d7363`, a C++ exception). Dense+check+gate (r116) stays clean. So the check's own look code is not the crash site in these runs, and the configuration's crash varies between runs - a state-corruption/lifetime race is now the leading hypothesis. Labels: SOURCE-CONFIRMED for the instruction and caller, EXPERIMENTALLY-VERIFIED for the run results, UNKNOWN for the cause.

Next: (1) repeat `s5-sparse-gate` at this commit for variability, and run the same check+gate with `VICTORY_NO_MIRROR=0` as the class control; (2) audit the descriptor direct-write lifetime hole (`descriptor::record`, `heap_hooks::touches`/`pieces`, the write watch's page bookkeeping); (3) gated sparse as the TDR oracle plus the sparse-vs-dense A/B; (4) the dense-shadow verifier (design 121) stays the mainline lead; (5) fix, retune, retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 100 (2026-12-01): the gated sparse start-screen crash is found and fixed - a sparse holder has no base pointer

Recovered state: branch `feat/pc-native-memory` at `503243a` (clean). Priority: memory workstreams 1-2. Selected item: trace the null read the crash account named (design section 125 next step 2).

Runs: `s5-sparse-gate-r120` (sparse+check+gate, no crash account - arming is now opt-in by `VICTORY_CRASH_NOTE`) gave the classic r115/r117 unhandled `0xc0000005 at ucrtbase.dll+0xeda30` (read 0). `s5-sparse-gate-r121`/`r122` with the account reproduced it; the account gave data address 0, a read, page state MEM_FREE, and (r122, module-resolved frames) the stack `ucrtbase` <- `equal_same_length<u8,u8>` <- `look_for_stale` (upcheck.rs) <- `submit` <- `execute_parts` <- a closure in `queue/behind.rs:747` <- thread start: the behind-queue worker running the check's at-rest pass.

Root cause (SOURCE-CONFIRMED): `shadow::stale_pages` skips copies with no holder (`shadow.no_mirror()`), then took the CPU side from `shadow.data()` = `pre_state.base()`. A no-mirror-class copy with a **sparse** pre-state has a holder but no base pointer, so `data()` is null and `from_raw_parts(null, len)` + `held == title` reads address 0. Dense holders have a base (r116 clean); without the gate no such copies exist (r113/r114 clean).

Fix (shadow.rs, `stale_pages`): compare through the pre-state accessor `shadow.pre_state_bytes(lo - start, hi - lo)` - dense holder bytes, a sparse piece's bytes, or None for a page in no piece (skipped and not counted). Releases build ok; `cargo test -p victory-gpu --lib` = 969 passed / 0 failed / 59 ignored.

Run `s5-sparse-gate-r123` (same command as r122): **world_reached=True** - the start-screen crash is gone (no unhandled AV; the account's only last-chance entry is `0x40010006`, the harness terminating the process), 30 at-rest looks made. The run then failed later with the known sparse device loss (`0x887A0006`, fence 3392) - the gated configuration now reaches the world and is the TDR oracle it was wanted as.

Next: (1) A/B the gated sparse device loss against the dense+check+gate control (r116) at the same stage, with memory figures; (2) the dense-shadow verifier (design 121) stays the mainline lead for the sparse TDR; (3) then retry S3, then S4; (4) adaptive defaults, slot eviction, final A/B and obsolete-path cleanup. Labels: fix and root cause SOURCE-CONFIRMED, run results EXPERIMENTALLY-VERIFIED, r118's descriptor-site fault remains UNKNOWN.

## Round 101 (2026-12-01): the gated sparse configuration is clean with the holder engaged; the default sparse device loss is intermittent (2/3)

Recovered state: branch `feat/pc-native-memory` at `ddb25b2` (clean). Priority: memory workstreams 1-2. Selected item: the A/B the handoff asked for (design section 126 next step 1), at the fix commit, without the crash account.

Runs: `s5-dense-gate-r124` (dense+check+gate) **clean**, failure_lines=0; `s5-sparse-gate-r125` (sparse+check+gate) **clean**, failure_lines=0, with **pre-state holders 3,318 pieces / 207 MB in 350 copies, 0 misses** - the sparse holder now runs through the world and gameplay under the check (impossible before design 126's fix); `s5-sparse-base-r126/r127/r128` (default sparse, no check/gate): **2 of 3 device-lost** (`0x887A0006`, fences 7229 and 7192), one clean. r123's loss (gated, with the crash account armed) is attributed to the instrumentation (r125 = same command without it, clean), or to the same intermittency.

What it settles: the sparse pre-state + no-mirror class works end to end (3,318 pieces, 0 misses, clean); the sparse device loss is **not** caused by the class gate or the check, it reproduces in the plain sparse configuration at about 2/3 (vs 5/5 pre-fix - variance, since the fix's paths only run with the check on); so the gated configuration is not a TDR oracle (the check's settling masks the loss) and the oracle has to be the default sparse configuration under DRED (diagnostics build).

Watch item (SOURCE-CONFIRMED): round 18's site marks (`upcheck::mark` in `Shadow::take`/`copy`/`merge_under_writes` and the look paths) store an atomic even when the check is off, i.e. they run in the default configuration's hot paths and must be made no-ops before the next faithful failure counting. Done in this round: `upcheck::mark_if_on` (the check's own paths keep `mark`, the three shadow sites use the gated form); release build ok, tests 969/0/59. The counting runs at this build are the next step.

Next: (1) gate the site marks on the check, then repeat the sparse-vs-dense counting at that build; (2) default sparse under the diagnostics build with DRED to name the hanging command list and its last completed operation; (3) pursue the loss as a fill/timing race (the check's settles hide it) or as the sparse holder's missing-staging population path, per DRED; (4) the dense-shadow verifier (design 121) as the other mainline lead; (5) then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 102 (2026-12-01): hardware taken-up measured - the GPU is idle most of the run; 4 sparse failures in 6 runs

Recovered state: branch at `a878a2b` (clean, site marks now gated on the check). Owner's instruction this round: watch the hardware's taken-up (GPU low and unstable looks like the problem), all data of all hardware, plus CPU, memory and SSD; keep watching it.

Instruments written in the harness directory: `gpuwatch.ps1` (every adapter and every engine type of the GPU, whole and for victory.exe; adapter memory; nvidia-smi utilization/VRAM/clocks/temperature/power; CSV per run) and `hwwatch.ps1` (all of that plus CPU total and per-process, system and process memory, and the SSD's throughput, read/write and queue; CSV per run).

Measurements: `s5-sparse-base-gpu-r131` (default sparse, clean), paired with gpuwatch at 400 ms: 91 samples, victory GPU mean 13.5 %, median 7.8 %, max 89.9 %, 3 zero samples - the GPU is idle most of the run and bursts. Frame lines from the logs: sparse r129 median 33.3 ms / max 911.8 ms; r130 median 330.3 / max 2892.9; gated sparse r125 median 2257.8 / max 8003; gated dense r124 median 1140.9 / max 6439.9. So long CPU-side stalls dominate and the GPU idles behind them; whether the CPU stalls first or the GPU hangs first is the next question.

Counting at the faithful build: default sparse r129 device-lost (fence 5840), r130 failed with a new signature (`0x887A0004` host GPU failure, 21 submissions sent ahead of 228 lists, no breadcrumbs; then `0x887A0006`), r131 clean. With r126/r127/r128: **4 failures in 6 default sparse runs** (3 device-lost, 1 unsupported-then-removed; 2 clean). Sparse remains broken and intermittent.

Next: (1) pair the failing default sparse configuration with `hwwatch.ps1` and keep the trace, plus a dense clean run of the same stage for comparison; (2) align the hw trace with the layer's frame lines (preparing / on the GPU / copying back) and fence waits to decide which side stalls first; (3) look into r130's `0x887A0004` path; (4) diagnostics build + DRED for the hanging list; (5) the dense-shadow verifier (design 121) as the other lead.

## Round 103 (2026-12-01): pipeline bisect - the sparse device loss rises as the late/relay waits narrow

Recovered state: branch at `f36485d` (clean). Priority: memory workstreams 1-2. Selected item: the which-side-stalls-first / memory-peak questions of design 128, answered this round by bisecting the submission pipeline.

DRED (diagnostics build + `VICTORY_D3D12_DRED=1`, `s5-sparse-dred-r134`): device lost at fence 6226; the device-removed report printed 602 breadcrumb entries, **336 with done < count**, list names None and no stopped-op/page-fault section - so the report cannot name the hanging list yet.

Bisect (all `VICTORY_PRE_STATE=sparse`, release): `VICTORY_RELAY=0` (relay and late off) **clean 2/2** (r135, r136); `VICTORY_LATE_WAIT=1` (settle waits for everything) **clean 2/2** (r137, r142); `VICTORY_LATE_WAIT=2` (exact waits) **2 failures in 3** (r140 fence 6148, r141 fence 11274, r138 clean); default stage 3 **6 failures in 8** (r126, r128, r129, r133, r134 device lost; r139 the `0x887A0004` signature; r127, r131 clean). `VICTORY_RELAY_COPY=0` at default stage (r139) also failed. So the loss needs the late/relay pipeline and its rate rises as the waits narrow: a race the extra waiting masks, exposed by the sparse pre-state (INFERRED, small samples, intermittent). Memory pressure is present in clean and failing runs alike (private 14.9-15.0 GB, 1-2 GB commit headroom).

Signature defect noted: r130/r139 report `0x887A0004` (DXGI_ERROR_UNSUPPORTED) as the removed reason where others report `0x887A0006` - a reporting defect to fix.

Next: (1) audit the sparse refresh (`Sparse::fill_from_title` via `Shadow::take`/`copy`) against the declared/not-landed ranges of flights - the wait the stages remove is exactly protection for those ranges; (2) mirror-budget A/B (`VICTORY_MIRROR_FILE_MB=0`) for the memory input; (3) DRED report last-op/stopped-list; (4) fix the removed-reason reporting; (5) dense-shadow verifier (design 121); then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 104 (2026-12-01): the DRED report does name the stopped list - an indirect draw at list 1038 command 110/154

Recovered state: branch at `fd29963` (clean; normal release rebuilt after the diagnostics build). Priority: memory workstreams 1-2. Selected item: design 129 next step 3 (the DRED report's stopped-list fields).

Found: the report code already prints `a list stopped at command ...` lines (`host.rs::removal_data`: `pCommandHistory`, `indirects_around`, `in_flight`); the previous round had only read the head of the report. From `s5-sparse-dred-r134` (diagnostics + `VICTORY_D3D12_DRED=1`, device lost fence 6226): **list "victory host list 1038" stopped at command 110 of 154 (op 5 = EXECUTEINDIRECT)**, with the indirect at command 106: kind 1, MaxCommandCount 1, argument buffer **0xd103e94**, pipelines vertex `b3ba0ef9ee352720` + pixel `7115e46a79c78f98`, targets three 1280x720 float targets (f27, f28, f34), depth 0x2d81a0b2fb0 (1280x720 f19), depth/stencil state; several lists never started (0 of 2/3/16, op 46) with mesh+pixel pipelines. So the hang is at/after an indirect draw, not a copy or barrier.

Also started the memory-pressure A/B (default sparse + `VICTORY_MIRROR_FILE_MB=0`, r143-r145); its counts are finished next round.

Next: (1) repeat the DRED run for repeatability of the stopped list/command; (2) decode 0xd103e94 (copy it lies in, holder kind, sent/merged state, last decoded indirect arguments) and the two pipelines' inputs; (3) test the two candidate defects: the argument bytes were not what produced them (send/merge gap in the sparse path) or the hang is in the shaders' inputs behind the same gap; (4) mirror-budget counts; (5) dense-shadow verifier (design 121); then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 105 (2026-12-01): the pre-loss seconds - memory collapse to 528 MB free, SSD page-ins, ten-core CPU burst

Recovered state: branch at `e9329e6` (clean). Priority: memory workstreams 1-2. Selected item: design 130 next step 2 in its widest form - what the hardware trace says in the seconds before a device loss.

`hw-paired-r133.csv` (default sparse, device lost at fence 2689) read sample by sample: available memory 3853 -> 1090 -> 528 MB, title private 8.99 -> 14.15 GB, SSD read 222 / 182 / 174 MB/s page-ins, CPU 998 % (ten cores at one sample) - and free memory back to 2.7 GB after the removal. EXPERIMENTALLY-VERIFIED state, not yet attributed to an allocation class. The mirror-file A/B needed a correction: `VICTORY_MIRROR_FILE_MB=0` changes placement (CPU-mapped VRAM 2433 MB vs 62 MB, DXGI local 5662 vs 3733 MB), so its clean 3/3 is placement as much as backing; live mirrors are only 266-343 MB, so the 14 GB is not the mirrors.

Also started the alternating A/B repeats (3 runs per arm).

Next: (1) A/B counts; (2) failure-time memory/placement dump in `host.rs`'s removal path so a failing run names the dominant class; (3) choose between an adaptive mirror/placement policy and the S4 one-buffer rewrite; (4) DRED indirect decode; (5) dense-shadow verifier; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 106 (2026-12-01): alternating mirror A/B gives no separation; pressure magnitude ruled out; merge page-vs-piece refuted

Recovered state: branch at `9ba557c` (clean). Priority: memory workstreams 1-2. Selected item: the alternating A/B repeats of design 131 next step 1, plus two source/log checks.

Alternating A/B (3 runs per arm, default sparse, interleaved): file-backed arm **1 failure in 3** (s5-sparse-file-b1; b2, b3 clean); `VICTORY_MIRROR_FILE_MB=0` arm **0 in 3**. With round 22/23's earlier counts (file 6/8, no-file 3/3) the direction survives only in the aggregate; this sample shows no separation, and the loss's base rate varies by session. Memory magnitude is not the discriminator: clean runs' last `memory now:` lines were the highest (15,851 / 15,735 MB committed vs failing 14,024 / 14,170 MB). `merge_under_writes`' page-vs-piece assumption is sound (`PIECE` = `PAGE` = 64 KiB, both absolute) - refuted.

Next: (1) unconditional failure-time placement/memory dump in `log_removal_context`; (2) instrument `merge_under_writes` (sparse holder pages left Unread) and run stage-2 sparse; (3) `VICTORY_REFRESH_CHECK=1` at stage 2; (4) repeat DRED for the stopped list and decode 0xd103e94; (5) dense-shadow verifier; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 107 (2026-12-01): removal-time memory dump built; failing runs show card ~90 % full with 4-6 GB of CPU-mapped VRAM; stage-2/3 merge refuted

Recovered state: branch at `d38273a` (clean). Priority: memory workstreams 1-2. Selected item: design 132 next steps 1 and 2 (failure-time dump + under-write counters).

Code (built, unit tests 969/0/59, release ok): `residency::placement_text`/`placement_at_removal` split; `host::log_removal_context` now logs once at a removal - process committed, card used/budget, shared-with-card, then the whole placement line, unconditionally; `shadow::under_writes_line()` counts the stage-2/3 merge's pages, bytes and pages left unread (no piece), shown in the placement line when nonzero.

Runs: stage-2 batch `a`/`b`/`c` = **2 failures in 3** (a, b device-lost, c clean; same rate as round 21) and a default-stage(3) run failed. Removal dumps: process committed 14.5-15.6 GB; card's own 6,292-6,321 MB of 6,952-7,010 MB (**~90-91 %**); CPU-mapped VRAM **3,947-6,229 MB** (3,293-5,011 resources); CPU-visible 1,597-2,572 MB; system-memory copies 752-972 MB. Clean run of the batch ended at CPU-mapped VRAM 2,244 MB / CPU-visible 1,059 MB / card 6,028 of 6,854 MB. Under-write merges: 2,666 and 3,779 pages, 4 and 7 MB merged, **0 pages unread** - the stage-2/3 merge drops nothing, so that hypothesis is refuted.

Next: (1) log the peak (max over the run) of the mapped-VRAM and CPU-visible populations and compare arms; (2) if implicated, audit `host::mapped_card_buffer`'s users (shadow mapped-readonly, send path) for BAR write-vs-in-air-read hazards and bound the population adaptively (`placement::decide` is still unwired - its rules 2/4 are the design's answer); (3) repeat DRED at stage 2 to check the stopped indirect draw repeats; (4) dense-shadow verifier; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 108 (2026-12-01): mapped card-memory class ruled out by its review switch; the failure rate's window dependence made explicit

Recovered state: branch at `77f9424` (clean). Priority: memory workstreams 1-2. Selected item: design 133 next step 2 (test whether the CPU-mapped VRAM population is necessary).

Code: `Host::mapped_card_memory` now asks `crate::toggled!("VICTORY_MAPPED_CARD")` first - `=0` disables the `D3D12_HEAP_TYPE_GPU_UPLOAD` class, every caller falls back; default on (design/review switch only). Release ok; tests 969/0/59.

Runs: default sparse + `VICTORY_MAPPED_CARD=0` = clean, **device lost**, clean (1/3; the failing run's log confirms `supported=false`). Its removal dump: CPU-mapped VRAM 0, process committed 14,366 MB, card 5,639/6,842 MB (82 %), shared-with-card 3,083 MB, staging 2,307 MB, CPU-visible 1,419 MB, system-memory copies 1,351 MB, file mirrors 289 MB, pre-state 0 misses. The loss happens without the mapped class -> **refuted**. DRED repeat attempt: two diagnostics+DRED runs at the default stage both clean, so section 130's stopped list could not be re-checked.

The failure rate varies strongly between windows (6/8 -> 0/2 -> 1/3 -> 2/3 -> 0/2), which explains the conflicting small samples. Next: (1) rebuild the normal release (diagnostics build is in target/release); (2) a paired, interleaved counting block in one window (default sparse / dense / sparse+relay-off, 2-3 each) with `hwwatch.ps1` on every run to record GPU temperature/clocks/power; (3) if DRED-armed failure occurs, compare its stop with r134; (4) dense-shadow verifier; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 109 (2026-12-01): one-window paired counting block with hardware traces - sparse 1/2, dense 0/2, relay-off 0/2; the failing run was the coolest of the window

Recovered state: branch at `581a556` (clean, normal release). Priority: memory workstreams 1-2. Selected item: design 134 next step 2 (paired in-window counting with hardware traces).

Block: six interleaved runs, each paired with `hwwatch.ps1` at 900 ms: `pair-a1-sparse` **device lost**; `pair-b1-dense` clean; `pair-c1-norelay` clean; `pair-a2-sparse` clean; `pair-b2-dense` clean; `pair-c2-norelay` clean. Verdicts by `failure_lines`/`world_reached`, hardware by temp/SM clock/power/util/free memory/SSD read (table in design section 135).

Findings: the arm contrast holds in-window (the failure sits in the sparse arm, the dense and relay-off runs around it clean; sparse 1/2 vs 0/2 and 0/2, small N); **thermal/clock clustering is refuted for this window** - the failing run was the coolest (60 C avg), lowest-power (12.8 W) and least GPU-busy (7.7 %) of the six, while the hottest (78.8 C / 64 W) was clean; GPU utilization was low everywhere (7.7-19.1 %), confirming the GPU idles behind the CPU stalls; free memory and SSD read did not separate verdicts.

Next: (1) grow to 4-6 runs per arm in one window for a rate with error bars; (2) re-arm DRED on the sparse arm in the same block so the first failure repeats section 130's stopped list; (3) keep the removal dump on every failure; (4) then dense-shadow verifier (design 121), then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 110 (2026-12-01): DRED repeatability - two failures stop at the same indirect compute dispatch (command 33/46, pipeline 4fb416369fc50b6e) on its first-bind frame

Recovered state: branch at `8dad60f` (clean; normal release rebuilt this round after the DRED block). Priority: memory workstreams 1-2. Selected item: design 135 next step 2 (re-arm DRED on the sparse arm in one window).

Diagnostics build + `VICTORY_D3D12_DRED=1`, four default-sparse runs: `dred3-a` clean, `dred3-b` **device lost**, `dred3-c` clean, `dred3-d` **device lost** (2/4). Both failures stop at **command 33 of 46 (op 5 = EXECUTEINDIRECT), indirect kind 2 (dispatch), compute pipeline `4fb416369fc50b6e`, MaxCommandCount 1**, with per-frame argument addresses (0x19e37080 / 0x23c19680) and the same table shape (`Srv s0+0` a 5200x1 / 6048x1 work list at args+0x80, s0+8 288x1, s0+16 524288x1, s0+24 512x256 f41, sampler s10); root `u4` per-frame, `u5=0`, `u6=0x10`. In both runs the pipeline's `first bind ... stage="compute" size=3856 hash=4fb416369fc50b6e` is logged at frame 847 / 932 - **the failure comes on the first frame this pipeline is used**. The earlier r134 stop (graphics indirect kind 1, command 110/154) differs in list/kind, but its last recorded op was EXECUTEINDIRECT too: across three failures the last op is an indirect execution.

Failure-time memory (section-133 dump): committed 15,372 / 16,365 MB; card 6,104 / 6,351 MB of 6,867 / 7,041 MB (89/90 %); shared 1,805 / 2,395 MB.

Next: (1) capture the 128-byte indirect argument block for the watched pipeline (env-gated, last few values with frame/list/pipeline) to see whether the dispatch's counts are the title's or garbage; (2) map the argument address to its copy/holder at the removal and check whether it is sparse/title-sent; (3) read the shader's translated code for unbounded loops as the alternative; (4) dense-shadow verifier, then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 111 (2026-12-01): indirect-dispatch watch instrument; the failing frame's argument records are zeros on the title side and not pending

Recovered state: branch at `e696713` (clean, normal release). Priority: memory workstreams 1-2. Selected item: design 136 next step 1 (capture the indirect argument block).

Code: `Shadow::pending_covers` + `State::watch_indirect` (`VICTORY_INDIRECT_WATCH=1`): for every kind-2 max-1 indirect dispatch, logs frame, address/offset, stride, title-memory 16 bytes, copy-side bytes and pending, capped at 4,000 lines. Build ok; tests 969/0/59.

Run `iw-a` (default sparse + watch): device lost; pipeline `4fb416369fc50b6e` first bind at frame 945, removal 23 s later; the last watched records are all frame 945 and all show title 16 zeros, copy None, pending false at several argument addresses. So the executed arguments are not in title memory or in the pre-state - they are the card side's bytes written by earlier dispatches of the same frame and read by the clamp pass on the GPU; the CPU-side watch cannot see them and the stale-title-bytes variant is ruled out for these records.

Next: (a) settlement experiment `VICTORY_INDIRECT_SETTLE=1` (land flights before preparing a single-record indirect dispatch) - if clean, implement the precise ordering fix and re-run the paired block; (b) GPU-side readback ring before the indirect execution; then the dense-shadow verifier, S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 112 (2026-12-01): the precise indirect-argument wait implemented and exercised - 3 of 4 clean, so not the fix; the write-range bookkeeping is the gap

Recovered state: branch at `1ff6395` (remote in sync). Priority: memory workstreams 1-2. Selected item: design 137 next step (a) - replace the blanket settle with a precise wait.

Code: `host::wait_for_argument_writes(address, len)` (mirrors `land_before_remap`: checks `line.settling`/`touches(&line.written, ...)`, then `relay_wait(WHY_SYNC, ...)` or `settle_now`); called from `State::execute_indirect` for kind-2 max-1 dispatches behind `crate::toggled!("VICTORY_INDIRECT_WAIT")` - **on by default**; first eight waits log address/relay. Build ok; tests 969/0/59 (first two runs hit the known flake, third passed). Blanket settle kept as `VICTORY_INDIRECT_SETTLE=1` review experiment.

Runs (default sparse, one window): `pw-a`, `pw-b`, `pw-c` clean; `pw-d` **device lost** (3/4 clean). Each run logged its eight waits (`relay=true`), so the path fires; the arm's recent in-window failure rates are 1/2-2/3, so 1/4 is lower but the loss is not gone. `pw-d` fails at a different moment (frame 1072 with fresh pixel/mesh pipelines vs the compute pipeline's first-bind frame 945 in section 136): the loss is not one dispatch, and the range wait does not cover it.

Gap to audit next: a blanket settle lands every flight; the range wait only sees flights recorded in `line.written`. A flight that wrote the argument block but is missing from the declared write ranges would be missed - that is the write-range bookkeeping (`crate::shadow::declare_shader_writes`, `HostList` declared ranges, `Host::send_late` line bookkeeping), the next target.

Next: (1) diagnostic: for a watched producer pipeline print its declared ranges and whether a later consumer's argument range is covered; (2) fix the bookkeeping or extend the wait to the copy's declared ranges; (3) paired in-window counting block (fix vs `VICTORY_INDIRECT_WAIT=0`); (4) dense-shadow verifier, then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 113 (2026-12-01): copy-wide wait tested and reverted - the waits are not the fix; the indirect batching machinery is the next bisect

Recovered state: branch at `1d8de34` (remote in sync), normal release. Priority: memory workstreams 1-2. Selected item: design 138's next step (2) - extend the wait to the copy that holds the argument block.

Code: in `State::execute_indirect`, after `find_any` the wait now covers the whole host copy (`wait_for_argument_writes(start, len)`), built, tests 969/0/59. Paired block (5 runs, one window): fix arm `cw-fix-1` clean, `cw-fix-2` and `cw-fix-3` **device lost** (1/3 clean); baseline arm `VICTORY_INDIRECT_WAIT=0` both **clean** (2/2). So the waits are not the fix; the widening was reverted (`git checkout`, release rebuilt) and the 12-byte wait of section 138 remains as a semantically-correct but not curative wait.

Turnaround: the section-137 blanket-settle 3/3 is most plausibly window luck or an effect other than waiting - settling empties the line and ends the indirect **batches** (`crate::indirect::batch`), whose rule is to skip our waits between executions until a point where arguments may change. If a writing dispatch does not end a batch, a later execution reads a stale clamped record from the batch's scratch buffer (card-side only, as the section-136/137 evidence found).

Next: paired block default vs `VICTORY_INDIRECT_BATCH=0` (started this round: `ib-base-1/2` vs `ib-batch0-1/2`); if `=0` clean while default fails, fix the batch's argument-change points; if both fail, the `=2`/`=3` variants and the clamp pass's ordering with the producer submissions. Then the dense-shadow verifier, S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 114 (2026-12-01): title-send source bisected out - dense and sparse both send from title memory by default; only the pre-state holder differs

Recovered state: branch at `6fe9ffe` (remote in sync, normal release, tree clean). Priority: memory workstreams 1-2. Selected item: design 139 candidate (a), the send source.

One-window block: `ts-dense-base` clean; `ts-dense-title-1` and `ts-dense-title-2` (dense + explicit `VICTORY_SEND_TITLE=1`) both clean; `ts-sparse-ctrl` **device lost**. Detail: `VICTORY_SEND_TITLE` is `toggled!` = on unless 0, and the dense baseline's own counter line already reads `title-memory sends forced ... 2433 sends` - the dense configuration sends promoted class copies from title memory anyway. So the send source is not the differentiator; with both configurations on title sends, the only structural difference left is the pre-state holder (dense mirror vs sparse declared pieces) and its readers/merges.

Next: build the sparse-against-dense verifier (design 121, narrowed): a dense verification mirror alongside the sparse holder at promotion, maintained by the same writes, compared at every piece read in the merges/refresh, reporting copy/offset/values/call site and a coverage count (pages the mirror has and the pieces do not). Behind a review switch (off by default). Then run the sparse arm and fix what it names. Then the dense-shadow verifier's remaining coverage question; S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 115 (2026-12-01): card steps ruled out; private-piece sparse runs are 2/2 clean where the arena-view baseline is 3/3 failing

Recovered state: branch at `f0fe8c9` (remote in sync, normal release). Priority: memory workstreams 1-2. Selected item: handoff 143's narrowed verifier question, taken first to the pieces' storage mechanism.

Card steps (negative): `cs-base-1/2` (default `VICTORY_CARD_STEPS=2`) both device lost; `cs-off-1` lost, `cs-off-2` clean with `=0` - no separation, not the cause.

PrePiece audit + experiment: sparse pieces are 64 KiB views of the shared mirror-file arena (one `MapViewOfFile` per piece, thousands per run, immediate first-fit reuse, no coalescing); dense mirrors take one view per copy. Review switch `VICTORY_SPARSE_PRIVATE=1` puts pieces in private `VirtualAlloc` pages instead (off by default), build ok (tests 968/1 first run = known flake). Same window: `pp-priv-1`, `pp-priv-2` **clean (2/2)**; `pp-base-1` **device lost**; with the preceding window's `cs-base-1/2` losses that is 2/2 clean vs 3/3 failing. First positive separation in this line - INFERRED, small samples.

Next: (1) paired 3+3 interleaved repeat; (2) audit the arena lifecycle for double-give/stale-view races and for pieces reusing a live dense mirror's range; (3) fix (private pieces or one mapping per copy) with memory/performance figures; then the paired counting block, S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 116 (2026-12-01): private-piece sparse 2/3 clean vs arena 1/3 in one window, dense 2/2 - piece memory is a contributing factor, not the cure

Recovered state: branch at `f96679a` (remote in sync, normal release, tests 969/0/59 on rerun). Priority: memory workstreams 1-2. Selected item: handoff 144 steps 1-2 (paired repeat + arena audit).

3+3 interleaved in one window plus a dense control: sparse-private `pf-priv-1/2/3` **2/3 clean** (priv-3 lost); sparse-arena baseline `pf-base-1/2/3` **1/3 clean** (base-3 clean); dense control `dn-ctl-1/2` **2/2 clean**. Combined with section 141: private 4 clean in 5, arena 2 in 6. Direction survives, loss not removed; same-window dense clean excludes a bad window. Default unchanged (`VICTORY_SPARSE_PRIVATE` stays a review switch, off).

Arena audit: take/give serialized by one mutex, no double-give found; raw slices from `bytes_mut`/`ptr` outlive the pieces mutex, clearing only via `demote_to_dense`/`PreState` drop - no proven race (UNKNOWN, not observed).

Next: (1) latency analysis - frame-line distributions (preparing ms, frame ms) of failing sparse vs clean sparse vs dense from this window; does the failure follow a stall? (2) if yes, reduce holder cost (pooled pieces, one mapping per copy, fewer `copy_mapped` per fill) and re-run the paired block; (3) if not, implement the design-121 dense-shadow verifier for the coverage question; (4) S3 stays blocked until sparse is clean; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## Round 117 (2026-12-01): coverage experiment negative (all-pieces 1/2 vs baseline 1/2); decision record - S3/S4 stay blocked while sparse is opt-in

Recovered state: branch at `cec44b6` (remote in sync, tests 969/0/59). Priority: memory workstreams 1-2. Selected item: handoff 145's coverage question, implemented as `VICTORY_SPARSE_ALL_PIECES=1`.

Code: in `Shadow::promote`'s sparse branch the declared ranges are replaced by the whole copy when the switch is set, so pieces are ensured and filled for every page (a sparse holder that covers its copy like a dense mirror); review switch, off by default. Paired block: all-pieces `ap-all-1` clean / `ap-all-2` **device lost** (1/2); declared-pieces baseline `ap-base-1` **device lost** / `ap-base-2` clean (1/2) - **no separation**, coverage ruled out.

Evidence table now covers relay/late detail, send source, argument waits, batching, card steps, mapped VRAM, mirror backing, memory magnitude, thermal, latency, piece memory and coverage - all refuted; the uncontradicted fact is dense clean / sparse intermittent device loss with DRED's last operation an indirect execution. Also audited `card.staging`'s readers: only the let-go diagnostics and `card_sides()`, so its absence under sparse has no production reader (negative).

Decision record (design section 143): S3 (sparse default flip) stays **blocked**; default remains dense pre-state; S4 (dense-mirror deletion) is **blocked by the same failure** because it would make a sparse-like path mandatory; sparse stays opt-in with all switches and measurements kept. Remaining options, in order: (a) the true dense-shadow verifier (values); (b) GPU-side capture of the clamp's executed argument bytes; (c) the compute shader `4fb416369fc50b6e` translation audit; (d) clean-room review of sparse holder locking vs the landing thread; (e) hardware/driver state.

## 2026-12-02, round 118: the stopped dispatch's shader is loop-free; a dispatch group cap and its first numbers

Recovered state: branch `feat/pc-native-memory` at `8157612` (clean), release built; the four E: analysis documents and the design/handoff read. Selected item: handoff 146's option (c) - the translation audit of the compute shader the DRED failures stop at.

- Audited `4fb416369fc50b6e` in both forms with the GDK's dxc -dumpbin: the translated DXIL (212 blocks, 211 branches, no back edge, no barrier, 2 rets) and the title's Xbox container (1,938 ISA instructions, 43 labels, 57 branches, no back edge, 2 s_endpgm). The shader is loop-free on both sides, so the loss cannot be unbounded shader control flow (design section 144).
- Added review switch `VICTORY_INDIRECT_GROUP_CAP=<n>` (off by default) in both clamp passes, plus two diagnostic words in the list's budget notes (largest groups a dispatch record asked for before any bound; records the cap cut), read at list end and printed per frame (design section 145). Build ok; tests 969/0/59 after the known flake (first run 968/1: `host::card_steps::tests::places_written_after_sending_are_learned`).
- First run with cap 65,536 (`cap65-2`, sparse): device lost (failure_lines=2, 0x887A0006) at frame ~1,309, after the pipeline's first bind at frame 1080; completed frames' dispatch asks 20,000-24,544 groups, 0.00 records cut. One sample; the fatal list's own notes are not printed (the list never ends).
- Next: cap 8,192/1,024 to rule the executed grid in or out; DRED with the cap; if the grid is out, the sparse holder race (design 142 option d) and resource lifetime/aliasing.


## 2026-12-02, round 119: the cap is not the mechanism; the failing list's clamp notes become readable at the removal

Recovered state: branch `feat/pc-native-memory` at `679e510` (clean). Owner direction: stop knob-turning, pin the root cause.

- `VICTORY_INDIRECT_GROUP_CAP=8192` (sparse): `cap8k-1` clean, `cap8k-2` lost, so a small group cap does not remove the loss (design 146).
- Built the removal-time read of the failing list's clamp notes: with `VICTORY_INDIRECT_CARD_BUDGET=0` the budget words are in the CPU's mapping, a registry of mapped budget slots lets `Host::fail` print, after the device is gone, the largest groups a dispatch record asked for, the cap cuts, the threads charged and the largest cost of every live list (`budget_words_now`, `budget_notes_now`, `BUDGET_SLOTS`). Build 0, tests 969/0/59 after the known flake.
- `bn-1`/`bn-2` (sparse, card budget mapped): both clean - a weak lead only; the built release has the `fail` line and no run has produced it yet.
- Next: `bn-3`/`bn-4` until a loss, read the clamp-notes line, then follow the interpretation in design 146.


## 2026-12-02, round 120: bn-3 clean - the mapped-budget configuration is 3/3, no measurement line yet

- `bn-3` (sparse, `VICTORY_INDIRECT_CARD_BUDGET=0`, the release with the `fail` clamp-notes line): clean. With bn-1/bn-2 that is 3/3 clean; no loss, so the removal line has not fired. A lead, not a fix (design 147).
- Next session: keep running `bn` until a loss and read the clamp-notes line, or run the paired block mapped budget vs card budget (3+3) to test the lead.

## 2026-12-02, round 121: the declaration-over-in-flight-writes audit - a real sparse defect, fixed precisely and measured rare; root cause still open

Recovered: branch at `abc2858` (clean). Selected item: handoff round 132's never-audited lead (sparse refresh/declaration against declared-not-landed ranges), per the owner's stop-the-counting direction.

- `bn-4` (leftover from the previous round) was killed by that session's close 14 s in; not a data point (files kept). `bn-4b`/ `decl-1` were launched with `powershell -File ... -ExtraSet @(...)` and the ARGS line shows only the first element: **PowerShell `-File` binding drops the second array element**. They therefore ran plain sparse, not the mapped-budget/check configurations; the mapped-budget arm remains 3/3 (bn-1..3), and plain sparse was clean in bn-4b, decl-1, decl-2, decl-3 in this window. The correct launch is `& .\run-arm.ps1 -ExtraSet @('A=1','B=2')` directly (verified on decl-2/decl-3).
- Source finding: `Shadow::update_ranges` (dense refresh) excludes ranges with declared-not-landed GPU writes; `Shadow::declare_pre_state` -> `ensure_declared` (sparse) filled every existing piece covered by a declared range from title memory with no `pending` check, and filled whole 64 KiB pieces even where the declared range covered part. That replaces the merge reference of a flight in the air (handoff round 132's lead).
- Fix: `ensure_declared` leaves a piece alone only when it lies in an **earlier** flight's declared-not-landed range (this submission's own ranges are subtracted; ordinary declarations still refill, because the send puts those bytes on the card). New `Sparse::has`/`PreState::has_bytes`. Control arm `VICTORY_SPARSE_DECL_REFILL=1` (pre-fix behavior). Instrument `VICTORY_SPARSE_DECL_CHECK=1` counts declaration passes, pieces already present, pieces in an earlier flight's range, how many of those differed from title memory, bytes, and declarations under flights; printed on the memory line.
- Tests: new `shadow::no_mirror_tests::a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against` (passes); full lib suite 969 passed / 1 failed / 59 ignored, the documented `host::card_steps` load-sensitive flake (passes alone). Release built (GNU toolchain + winlibs).
- Runs (60 s worlds, sparse, check on): `decl-2` clean (polluted first counter version: 2,406 pieces / 262 MB would have differed, including the submission's own correct refills); `decl-3` clean, refined counts over the run **67,878 declaration passes, 1,167,961 pieces already present, 349 in an earlier flight's range, 1 of them (292 bytes) differed from title memory**. The defect fires for real but rarely, and the run was clean: it is a latent correctness fix, NOT a demonstrated cause of the device removals. Root cause remains open (design 148).
- Next: (1) paired A/B of `VICTORY_SPARSE_DECL_REFILL=1` (control) vs unset (3+3 interleaved, sparse), count failures; (2) the GPU-side capture of the executed clamp record (design 143 option b) - the instrument that names what the failing GPU command actually executed; (3) sparse-holder locking clean-room review (option d); S3/S4 stay blocked.

## 2026-12-02, round 122: landing-echo hypothesis tested - dense with the echo off lost the device in-window, the echo was implemented for sparse, and the fixed arm still failed 2 of 3 (echo NOT the root cause)

Recovered: branch at `8157612`-lineage tip `7156952` (clean). Selected item: design 149's R4 experiment (same-window dense default vs dense + `VICTORY_LAND_ECHO=0`), after the round-121 audits named the landing echo as the only systematic GPU command-stream difference.

- Four read-only audits this round (docs invariants, merge/lifetime races, GPU-visible differences, saved-log forensics) narrowed the remaining candidates and produced the decisive hypothesis: sparse's `take`/`take_landed` short-circuit on `title_sends()` into `copy()`, marking whole refreshed pages dirty and sending them from title memory; dense uses the landing echo (off = whole-page send). Log forensics: the device dies on the oldest uncompleted submission with 13-27 newer ones queued; 3 of 4 DRED stops are EXECUTEINDIRECT; argument blocks are card-side only; no periodic memory/allocator/pre-state signal separates failures from clean runs.
- **The same-window three-arm experiment** (60 s worlds, alternating): dense default **clean 2/2**; dense + `VICTORY_LAND_ECHO=0` **device lost 1/2** (`dn-echo0-a`, 0x887A0006, fence 5731); sparse pre-fix binary **device lost 1/2** (`sp-old-b`, during loading, fence 3346). First-ever dense device removal, and exactly when dense takes sparse's send behavior: the failure follows the missing echo, not the holder.
- Fix implemented: `Shadow::take` lets a `title_sends()` copy enter `take_landed` when the echo conditions hold; `take_landed` compares refreshed 4 KiB pages against the copy's reference through `pre_state.bytes_mut` (sparse piece or dense mirror), copies title bytes into the reference only where they differ and marks exactly those runs dirty, leaves equal pages unsent (existing `ECHO` counters); pages with no reference still go up whole. Dense default behavior unchanged.
- Section-148 addendum: `ranges_held_before` uses the relay's per-range flight counts (`Flights`) plus the pending-minus-own fallback, so a range an earlier flight holds and this submission declares **again** is treated as earlier-held (the pending dedup hid it); unit test covers exact repeats/partial overlaps. Tests pass (`cargo test -p victory-gpu --lib` 969/1 known `host::card_steps` flake/59, flake passes alone); release built 03:23 (GNU + winlibs).
- Validation (same window, fixed build of 03:23): sparse + echo `sp-echo-a` **removed** (fence 5547), `sp-echo-b` clean, `sp-echo-c` **removed** during loading (fence 3421) = **2 removals in 3**, against the pre-fix sparse arm's 1 in 2 (`sp-old-a/b`) and a clean dense regression (`dn-reg-a`). **The echo fix is not curative**; the one dense removal with `VICTORY_LAND_ECHO=0` (`dn-echo0-a`) remains recorded but unreproduced (`dn-echo0-b` clean), so the missing echo is a contributing exposure at most and the root cause stays open (design 150 result paragraph; handoff round-122 addendum).
- The fix and the Flights-based declaration completion stay as opt-in sparse-path correctness/traffic improvements; S3/S4 stay blocked; no default changed.
- Next: (1) instrument whether the sparse echo path engages at all and with what counts (compared / left-unsent / sent / no-piece pages) so the negative is not an inert-path artifact; (2) sparse + `VICTORY_SPARSE_ALL_PIECES=1` + echo in-window (last send-marking difference); (3) the GPU-side capture of the executed indirect record/clamp input (design 143 option b); (4) R3 piece-epoch assertion + merging-lock question; (5) repeat dense-echo0 3+3 to separate signal from window noise; (6) R1 settle-on-unread hardening; then S3/S4; GDKX only after memory workstreams complete. Re-export the private mirror after the records commit, non-interactively.
## 2026-12-02, round 123: device-removal ROOT CAUSE found and fixed - impossible indirect dispatch records were run as the maximum legal grid (design 151)

Recovered: branch `feat/pc-native-memory` at `4676ec2` + round-3 agent WIP; no title/cargo processes. Selected item: design 143/146/150's capture-the-executed-record task, now with the DRED oldest-flight correlation and the batch clamp watch built in earlier rounds.

- **Instruments completed and committed**: clamp ring stage 2 (batch clamp watch, one ring entry per job, default-off; `daf6a7f` 8ac7212-lineage), clamp-source counters (`VICTORY_CLAMP_SRC_CHECK=1`), flight-list identification (`HostList.number`, flights line with `N@0xaddr`, DRED stopped-list -> oldest-flight matching; `a0aa87e`), ring per-list/faulting-list report (`98af57e`), diagnostics op/root-arg dump around the stop (`5ddbed6`), and the empty-absurd clamp rule (`3d95f21`, default flipped in `45964cd`).
- **Decisive capture (corr3-3)**: the loss is blamed on oldest uncompleted flight #6063, whose only host list is 1088 @0x1ce5f8d22d0; DRED: stopped at **command 33 of 46, op 5 EXECUTEINDIRECT**, pipeline **4fb416369fc50b6e** (the documented classic shape); ring: args 0xb7d9080, kind 2/12-byte, **source [0x4dfa5a80, 1, 1] -> clamped [0xffff, 1, 1], eff 1**. An impossible 1,307,762,304-group request was turned into a 65,535-group dispatch and executed; the device was lost (0x887A0006, no page fault, Event 153, no TDR).
- **Root cause**: the clamp's policy for an above-maximum group count ('run the maximum legal grid') is an implementation defect - such a record cannot be intended work, and emptying it is the only safe reading. **Fix**: both clamp sources (one-record and batch) run it empty, counted in the review-cut word; default ON with `VICTORY_INDIRECT_EMPTY_ABSURD=0` as the old-behaviour control; WARP tests for both arms and for a legitimate x in (65,535, WIDEST].
- **Same-stage verification**: EA block control 2/2 removals vs arm 0/2 clean; EC block control 1/3 removed vs arm 0/3 valid clean (one arm run invalid = pre-existing 'host command list did not close' class, not a removal); V1 default-on block: dense clean, default-on 0/2 removed vs opt-out 2/2 removed. Aggregate: **old behaviour 5 removals in 7 runs, new default 0 removals in 7 valid runs** across three windows. Design 151 records the full evidence.
- **Open upstream questions kept**: why the card-side record held 0x4dfa5a80 (unfilled slot vs stale send/wrong page - the section 149/150 family); the corr-2 second shape (faulting list stopped after a title DISPATCH) did not recur post-fix and stays on record; the ring/journal/clamp-source/DRED instruments stay default-off for future device-loss work.
- **Consequence for the workstreams**: the device-removal blocker is closed; workstream 2 items resume - S3 sparse pre-state default flip retry (now on a device-stable base), then S4 dense-mirror deletion/one-buffer rewrite, adaptive defaults, cleanup. Subagent use returns to normal frequency (aggressive parallel only for a future investigation).
- Next: (1) read the V2 extra default-on runs and append them to design 151's verification aggregate; (2) re-run the release test suite and record the counts (including the new clamp tests); (3) start S3: sparse pre-state default flip retry (paired A/B, sparse default vs dense default in the same window, plus the memory/performance figures), with the device-removal fix in place; (4) continue S4 planning (dense-mirror deletion, by-address one-buffer rewrite) and the cleanup of investigation-only switches; (5) never re-open the private mirror with an interactive credential prompt.
### Round 127 (2026-12-02) - the sparse pre-state default is validated and ON; the sanity-rule residual is closed

- **Workstream 2, phase 4 S3 - done and default-ON.** `5a64a2c` flipped the unset `VICTORY_PRE_STATE` to sparse in title builds (`full|dense|0` opt-out; tests keep dense via `cfg!(test)`). Validation `5a64a2c` release 108,571,200 B at 09:32:19: S3V block `s3v-sparse-N` (default) vs `s3v-dense-N` (`=full`), 3 interleaved pairs, 60 s worlds -> **sparse-default 0/3 removals, dense 0/3, all world reached**. Memory: sparse pre-state holders 3,485-3,569 pieces **217-223 MB** in 399-417 copies, mirror file-backed **302-303 MB** vs dense `0 pieces` and file-backed **347 MB** (same promoted/no-CPU-side population); preparing time higher in the sparse arms, frame/GPU times window-noisy -> perf follow-up recorded in design 154. Tests: `cargo test -p victory-gpu --lib` **995 passed / 0 failed / 59 ignored**.
- **Workstream 2 residual (sanity rules) - closed with limits.** Fixed sparse with all three rules on: **0 removals in 12 valid runs** (WC 0/3, RB 0/3, W2 0/2, S3V 0/3) vs old-behaviour control (`VICTORY_INDIRECT_EMPTY_ABSURD=0`) **3/7 removals** in the WC/RB windows. Three classes were captured, decoded and emptied by rule, each with WARP tests: dispatch count (corr3-3, design 151), draw instance count (res5-1) and draw per-record work (res7-1) (design 153 + round-126/127 amendments). Kept on record: W2's second window was cool/inconclusive, and the upstream question (why unfilled argument pages carried garbage - section 149/150 send path) stays open.
- **Next mainline: S4.** Dense-mirror deletion for the copies the sparse holder covers; the by-address arenas' one-buffer rewrite; the one divergent card-side copy; the class gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`); then the adaptive-default review, held-copy slot eviction if still needed, final A/B/failure counting, cleanup of investigation-only switches, and only then the GDKX workstream.
### Rounds 129-130 (2026-12-02) - S4 underway: the by-address arenas are one host buffer, default-ON and confirmed; the dense-mirror deletion (S4.2) follows

- **S4.1 done**, workstream 2: the by-address arenas (including the directory arena) now keep **one host-visible buffer** - `GPU_UPLOAD` mapped when the BAR/card room/arena budget allow, else a shared system buffer - whose CPU mapping is memory.rs's `ours`; the dense `CardCpu` side, `Card`, `changes_only`, send/`resend`, the low `upload::reserve`, the write-watch tells and the refresh are gone on this path; directory entries are written with one 8-byte store so a concurrently reading shader sees a whole (number, offset) pair. Implemented `2761c4e` (switch `VICTORY_ARENA_ONE`), A/B `s41-*` on release 108,600,142 B: two-sided control 0/2 removals, one-buffer 0/2, all world reached; the one-buffer arena showed in the mapped class of the 'title memory by address' line (6 pages, 80 MB of 4096, 0 MB shared, 5-6 pages looked at, 0.1-0.3 KB changed) with the BAR-read bring-up figure small in this scene. Default flipped house-style in `1a0e36e` (unset/other = ON, `VICTORY_ARENA_ONE=0` = the two-sided path), release 108,598,978 B at 10:29:13, suite **998/0/59**; confirmation `c41-*` (defaults 0/2, two-sided 0/1) clean. Design section 155 records the decision, the audit map and the confirmation.
- **In flight: S4.2**, the dense-mirror deletion for the copies the sparse holder covers: eager dense mirror and `Sides::Two` out of the carded path, title-only sends (`send_from_title` gone), `Shadow::data()` null for carded copies, `take_landed`/`card_late_windows`/the dense `take`/`copy` branches gone, `land_card`'s held pointer from the pre-state, **lazy dense stock H4 fallback** allocated only when a sparse pre-state cannot be created (counted fell-back-whole; no fetched byte without a pre-state), diagnostics re-derived, tests moved to the shipping sparse shape (with deterministic tests for the null-data send and the lazy fallback). The stage's acceptance is behavioural, not a byte win: design 154 already banked the ~44-45 MB; S4.2's value is deleting the alternative paths and the code that assumes them.
- **Next after S4.2:** same-stage confirmation (parent release 108,598,978 B vs new, 2+2 then 3+3 interleaved 60 s worlds: 0 removals/world reached, pre-state pieces unchanged, dense-mirror figure 0, frame line not worse; a removal or stale/undo warning re-opens with a diagnostics capture), then **S4.3** (names/diagnostics/cleanup: stale comment shadow.rs:665-680, `MIRROR_*` -> `PRE_STATE_*` with the old env alias, mirror_line -> pre_state_line, class-gate/upcheck couplings retired, investigation-only switches cleaned per the decision record), then the adaptive-default review under a quiet machine and a heavy world, the held-copy slot-eviction decision, the final A/B/failure counting, and only then the GDKX workstream.
### Rounds 131-134 (2026-12-02) - S4.2 implemented, then put on trial by the paired A/B; S4.3 inventory prepared; the non-record class is the remaining stability item

- **S4.2 implemented and committed (`e2ba312`)**: the eager dense per-copy mirror is out of the carded path (`Sides` Card/One only, carded copies made with null data), sends are title-only (`send_from_title` and the staging CopyBufferRegion gone; title ranges recorded, private ranges only for the by-address arena), `Shadow::data()` is null for carded copies, and a sparse pre-state that cannot be created falls back **lazily** to a dense stock side (allocated at that moment, filled whole, counted 'fell back whole'; no fetched byte without a pre-state). Deleted with records kept: `VICTORY_NO_MIRROR` and the class, `VICTORY_CARD_ALL`, `VICTORY_WINDOWS_OWN`, `VICTORY_CARD_WINDOWS_LATE`/`card_late_windows`, `VICTORY_SEND_TITLE`, `VICTORY_SEND_CHANGED`, `take_landed`/`land_echo`. Tests moved to the shipping sparse shape; cargo check both features green; **suite 997 passed / 0 failed / 59 ignored**; release **108,399,866 B at 10:59:53** next to the parent S4.1 release (108,598,978 B).
- **S4.2 acceptance is under trial.** Hash-verified paired A/B with saved binaries: `s42b` parent 1/2 vs new 1/2 (parent removed in the window, not attributable); `s42c` parent **0/2 clean** vs new **1/2** (new-2 removed at fence 4542 with a healthy pre-state 3406 pieces/340 copies; normal build, no DRED) -> a defect signal under the recorded acceptance rule. Capture attempts: `res8-1` on the S4.2 diagnostics build stopped at an ordinary **31x1x1 compute dispatch of d3e44e754b3eb6aa** on list 695 command 77/187 (op 6), with no clamp-ring record for that list -> the **pre-existing non-record/shader/binding class** (design 136-145 / round-124 class c), which the parent S4.1 build also exhibits (`s42b-parent-1` removed); `res9` (3 runs) was clean when the window cooled and was stopped. The decisive rate block `s42d-*` (6 hash-verified pairs / 12 runs, abort on unverified copy, new binary restored with retry+verify) is running with decision rules recorded in handoff round-133 addendum c: (a) new not above parent -> S4.2 accepted as no demonstrated regression, start S4.3; (b) new removes where parent is repeatedly clean -> fix/revert; (c) similar rates -> the open item is the pre-existing class itself.
- **S4.3 inventory prepared (design 155, round 134)**: rename `MIRROR_*` -> pre-state family with one-release env aliases (MIRROR_FILE_MB/DIR -> PRE_STATE_FILE_MB/DIR, mirror_take/give, mirror_budget, mirror_line -> pre_state_line), `NO_MIRROR_*` -> `PRE_STATE_NONE_*`, `Card::staging` -> `dense_side` (documented as fallback + two-sided arena storage only), retire the unused `upcheck::no_mirror_gate` pair with its record, remove the dead echo diagnostics/index consts, keep the diagnostics instruments later work needs and delete the perturbation switches whose mechanisms left, rename the tests and add a counter/line census test; exit = cargo check both features, suite 0 failed, one confirmation run whose lines match modulo names. **Non-record class plan** (the remaining stability item): `VICTORY_D3D12_DEBUG=1` command naming on the diagnostics build, DRED breadcrumbs around list 695/command 77, a shader-container save of `d3e44e754b3eb6aa` with the section-144-style translation audit, and a resource-lifetime audit of the capture's bindings; the class is pre-existing and blocks any 'device-removal closed' claim.

### Rounds 141-150 (2026-12-02) - 156.1 adaptive-default review ledger: rows 1-4 keep their defaults, the three cap rows are in flight, heavy world next

- **Review method (design 156.1; handoff rounds 142-150; DOCUMENT-SUPPORTED plan with EXPERIMENTALLY-VERIFIED runs).** Per host-measured default: two same-shape runs per arm (current default vs one alternative switch), quiet machine first and then the same A/B in the heavy populated world; read the harness's own artefacts (`summary-*` placement/frame lines, `perfinfo-before/after-*`, `mirror-alloc-*.csv`) and the layer's placement/pre-state/frame lines; a default is kept or changed only when the alternative moves a measured resource (MB/ms/drops) in the intended direction in both conditions, with no rise in device removals and no frame-line regression; the alternative's switch stays as the documented control. Runs on the hash-verified fixed release `AC2B15...` (`AC2B15BC6920`), same run shape, one title run at a time.
- **Quiet baseline (EXPERIMENTALLY-VERIFIED, rounds 145-146).** Default arms `q156-base-1/3` clean: pre-state `218 MB` file-backed of `12,288 MB` offered in `374/382` copies, 0 misses; read-only mapped class `191 MB of 4,096`; process commit `15,656/15,699 MB`; world frame 80.9 ms at 4,572 draws (the 170.1 ms sample is a loading-phase sample). `q156-base-2` excluded: loader stall, `world_reached=False`, no removal.
- **Row 1 - pre-state file budget: KEEP 12,288 MB file-backed (EXPERIMENTALLY-VERIFIED, round 146).** `VICTORY_PRE_STATE_FILE_MB=0` (stock D3D12 CPU sides) `q156-fs0-1/2`: file-backed 0 MB, commit `13,083 -> 24,997` and `12,859 -> 21,419 MB` (+11,914/+8,560), physical available `2,681/5,318 MB` after, frames 310.8/313.8 ms against the default's 80.9 ms; `q156-fs0-1` device removal `0x887A0006` at fence 3651 (not captured, not attributed). The commit/physical/frame movement decides the row; `=0` stays the documented control.
- **Row 2 - allocator trim: KEEP 5 s small-host default (EXPERIMENTALLY-VERIFIED, round 147).** `VICTORY_ALLOCATOR_TRIM=0` `q156-trim0-1/2`: `allocators taken anew 0+0` (switch active), layer process commit `15,179/15,150 MB` against the default arms' `15,656/15,699 MB` - inside the run-to-run spread, no separation; system commit and frames loading-phase-noisy (306.8/290.2 ms). No measured resource moves in the intended direction, so the default stands; the row is revisited in the heavy-world pass. SOURCE-CONFIRMED table correction: the read-only mapped cap is `VICTORY_MAPPED_READONLY_MB` 4,096 (not 3,072); 3,072 is the separate mapped-window cap `VICTORY_WINDOWS_BAR_MB` whose unset default on THIS host is 4,096 MB (the `shared_is_small()` branch shadows the 3,072 small-host branch; SOURCE-CONFIRMED in `shadow.rs::window_mapped_most`), reviewed as its own row.
- **Row 3 - upload pool: KEEP 128 MB (EXPERIMENTALLY-VERIFIED, round 148).** `VICTORY_UPLOAD_POOL_MB=0` `q156-up0-1/2`: process commit `15,936/15,544 MB` against the defaults' `15,656/15,699` (no memory saving), staging `680/766 MB` (defaults ~700-800, same class), pre-state unchanged (`3,473/3,365` pieces `217/210 MB`, 0 misses); `q156-up0-1` clean, `q156-up0-2` device removal `0x887A0006` at fence 5495 (15,437 MB committed at the loss, stalled 362.1 ms sample). The removal followed row 1's removal in the same period, so the window - not necessarily the switch - carries the pre-existing class; the row turns on the absent memory benefit. `=0` stays the documented control.
- **Row 4 - buffer pool: KEEP off on the small host (EXPERIMENTALLY-VERIFIED, round 150).** `VICTORY_BUFFER_POOL=1` `q156-buf1-1/2` both clean, but process commit `16,751/16,802 MB` against the defaults' `15,656/15,699`, shared-with-card `2,975/2,989 MB` against `1,979/2,055`, `allocators taken anew 1,717+203 / 1,603+171` against the defaults' `154+7` (the 64 MiB L0 blocks pin, as `pool.rs::buffers_on`'s comment predicts); staging/readback/pre-state unchanged, frames noisy (429.7/86.5 ms). Default stands: off on `small_host_ram`, on for a larger host (the default follows the host's own measured figures). `=1` stays the documented alternative.
- **Cap rows in flight (round 150; one run per arm).** `q156-mro2-1` (`VICTORY_MAPPED_READONLY_MB=2048`), `q156-win0-1` (`VICTORY_WINDOWS_BAR_MB=0`), `q156-arena1g-1` (`VICTORY_MEMORY_CARD_MB=1024`); one run each because the baseline shows these classes mostly unused (read-only mapped `191-196 MB of 4,096` offered, arena ~80 MB), so each row is judged by whether the class/allocation-room/refused figures bind, not by a rate difference; if nothing binds, the defaults stand with the numbers recorded.
- **Remaining, in order.** (1) Heavy-world pass: repeat the kept defaults (pre-state budget, allocator trim, upload pool, buffer pool) and any cap that binds in the populated world; (2) 156.2 superseded-idle target-copy eviction (`VICTORY_TEXTURE_SUPERSEDED_MS`, switch-off-first) and its heavy-world A/B on `targets_census`/placement/frame lines; (3) final A/B and failure counting; (4) the descriptor-heap/non-record class capture before any "device-removal closed" claim (the old-S4.2-vs-fixed hot-window discrimination retry stays owed/opportunistic: 16 clean fixed runs, historical old-S4.2 3/7); (5) GDKX last. Append-only, instruments default-off, one title run at a time.

### Rounds 151-156 (2026-12-02) - caps closed, heavy rows closed, 156.2 turned evidence-first, census + tests landed, quiet block

- **Round 151 (156.1 caps):** the three cap arms do not bind - mapped read-only 191 MB of 2,048 offered (0 refused), windows bar 0 moved the mapped-window class off the card (CPU-mapped VRAM 4,659 vs 5,197 MB, shared 3,255 vs 2,052 MB), arena 80 MB of 1,024 with the cap applied; every default kept.
- **Round 152 (heavy rows + audits):** all four heavy arms clean (baseline 16,104/15,664 MB in-run; fs0 15,142; trim0 15,570; up0 15,663; buf1 16,116 with shared +450 MB) - rows 2/3 show no separation, row 4 keeps off, row 1's `=0` heavy arm did not reproduce the quiet removal (counter-observation); two independent audits (S4 residual F1 + test invariants) and the descriptor audit/corrections recorded; F1 fixed later (design 159).
- **Round 153-155 (F1, probe, 156.2):** F1 title-window fix built (`BD680FF3...`) and title-validated (`q156-f1-1` clean, windows=3); descriptor probe built (`78383ABA...`) and **refuted** by its A/B (probe arm removed at fence 4501 while stock stayed clean); 156.2 design landed and the decision moved to a diagnostics-only 1 s candidate census because the saved diagnostics runs show 0 evictable copies under the 30 s predicate (supersedes the older 17.7k/30 s text above).
- **Round 156 (census + tests):** 1 s census committed (`targets_census` 18 fields), test refactors 1-4 landed with the subagent's H2 model fix; suite **1000/0/59**; binaries `victory-census.exe` `8C6AF953...`, `victory-diag-census.exe` `69EB2424...`; quiet block P-Q1 started on the shipping census binary. **The 'Remaining, in order' list above is superseded by the round-156 handoff addendum:** next is the diagnostics 1 s census run, then the hot-window blocks from `docs/research/final-ab-plan.md`, then the remaining cleanup, then GDKX.

### Rounds 166-185 (2026-12-02) - GDKX workstream: ABI, container, PSV0, XG oracle, mesh link, U1/U4

This section indexes the GDKX-phase records; the detail is in `docs/pc-native-memory.md` sections 166-185, `docs/research/*.md` and the round handoff. Workstreams 1-2 remain GO (final verification record, design 166); workstream 3 ran under that GO.

- **166-168 - GO and cleanup:** final verification record (R1-R20 adjudicated), S4 cleanup `04e9071`, probe removal validated, workstream completion audit GO; post-cleanup/post-probe binaries validated by clean runs.
- **172 - ABI D1/D8 fixed:** `descriptor.rs::increment` is `[32, 16, 112, 128]` (console RTV storage, guest ABI value), `barrier` returns u64 in `list.rs`/`list/thin.rs`; T6/placement/typed-binding pins; suite and `d1fix-1` validated on `C7F9B9EF...`.
- **173 - G3 container flag calibration (`docs/research/container-flag-calibration.md`):** one real flag word (FSSM +0x14): bit5 wave32 (KNOWN), bits16-20 user-SGPR (DERIVED, later widened to 16-25), bits2/26 VS fetch-shader (settled in 184); kind 0x07/0x12 semantics with oracle next steps.
- **174 - G5 translation gap audit:** the 225-shader baseline is stale (now 26,180/26,180 translated offline, 0 failures); the `VICTORY_DXIL` official-validator pairing exposed a real PSV0 defect; HASH cross-check passes 2,010/2,010.
- **175 - PSV0 fix:** the semantic-name table appends per element (no dedup), matching the official writer; same 80 containers go 80/80 validated (27 PSV0 rejections before), the full 2,010-container pass has 0 PSV0 rejections and only the labelled 72da0ba1 32 KiB rule; `psv0-1` clean.
- **177/180 - XG oracle (`docs/research/xg-oracle-grid-results.md`, `docs/research/xg-layout-oracle-audit.md`):** out-of-tree ctypes grid over `xg_xs.dll` (258 cases), E: fixture reproduced 12/12; defects numbered D1-D13; G4b landed D1 buffer layout, D3 plane-relative offsets, D5 2-D tail positions, D7 suggestion rows, D8 optimal rows plus 11 tests; title validated (`xgfix-1` clean).
- **178/183/184 - residual decisions and mesh link:** D2 heap type 4 supported and measured (title uses none in 60 s); the mesh 32 KiB case is the title's genuine size; the design-179 default-off premise was corrected (the linked path had never run), the link path fixed (link only with a pixel stage, created variant logged/named), defaulted ON, and validated by four clean same-stage runs incl. a cold-cache DRED capture; deterministic mesh-link tests landed (boundary/pruning/refusal/wire-form).
- **184 - U1/U4 settled with the official Xbox dxc:** bit 2 = `uses_fetch_shader`; bit 26 = fetch-shader register-setup marker (ABI counterpart UNKNOWN); empty-layout exceptions = compiler-assigned user-SGPR 8; kind 0x12 depends on the canonical root signature + compute/graphics class, not a shader hash (algorithm UNKNOWN).
- **181/182/185 - title-use censuses:** D2 heap type 4 (0 uses in 60 s); XGSetHardwareVersion (0 calls, default v4 = 8 pipes/4 packers is correct); XG surface use (only `XGSuggestSwizzleMode`, `XGCreateTextureComputer`, `Computer::layout`), which re-ranks D2/D4 above D9/D10/D11.
- **Open next:** D2/D4 audit (in flight), G5e shortcut-site audit (in flight), the remaining G4 decisions, memory-line owed hot-window blocks (R5/R6/R8b), and remote publication (BLOCKED: public remotes DMCA-taken-down, private mirror needs owner credentials).


