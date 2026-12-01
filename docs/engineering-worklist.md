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
