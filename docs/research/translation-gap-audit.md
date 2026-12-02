# Shader-translation gap audit (G5)

Status: G5 of `docs/research/gdkx-start-plan.md` (lines 320-365), executed read-only on
2026-12-02 against the owner's fork `feat/pc-native-memory` at HEAD `d699d67`. This file is the
only write. No build, no title run, no binary copy, no write on `E:\` or under
`C:\work\victory-test`. The two probes below read the saved round-66 container corpus and ran a
pre-existing release binary; they wrote no files (the runtime opens a log file only when
`VICTORY_LOG_FILE` is set, `crates/victory-core/src/logging.rs:143`). Labels as in the plan:
DOCUMENT-SUPPORTED / SOURCE-CONFIRMED / EXPERIMENTALLY-VERIFIED / INFERRED / UNKNOWN. Failing
shader hashes are identities (allowed by `docs/asset-policy.md`), not bytes; no container bytes,
`-dumpbin` text, header text or GDK binary content is reproduced here.

## 0. Result

- **225 baseline:** it measured a full offline translate of the title's files into the shader cache
  (`victory shaders`), not a title run; no log/artefact of it exists in this workspace and it has
  not been re-run since the container work (worklist conflict #2). The 2,010-container corpus is a
  narrower population (shaders one scene actually translated) and cannot move it. Reproducible
  offline at HEAD -- but with `translate`, not `shaders` (the latter no longer applies
  `VICTORY_HOST_WAVE`): **P0**, first task.
- **Validator pairing:** the layer has the path (`translate --validate` + `VICTORY_DXIL`). The
  GDK toolset's `dxil.dll` loads through it and validates the emitted PC containers; the console
  `scdxil.dll` does not (no `DxcCreateInstance` export) - console-semantics comparison stays
  unreachable. The pairing probe found a **real, reproducible emitted-metadata defect**: 27 of 80
  saved title shaders' emitted containers are rejected, all "PSV0 does not match expected for
  module". Translation itself is unaffected (80/80 translated). **P1.**
- **HASH cross-check:** done offline, 2,010/2,010. The plan's comparison is ill-posed: the saved
  containers' header digest equals the layer's `container::hash` on every container, while the
  `HASH` part is the shader-hash identity (equal to the official dump's preamble data words on
  the saved `d3e44e75` pair), not the container digest. No defect; two tests can be committed.
  **P2.**
- **GS/HS/DS and `lib_6_3`:** both are untested/unsupported paths, not shown defects. No title
  container in the sample carries GS/HS/DS; the compiler still fails all `lib_6_3..6_6` attempts
  with "use of undeclared identifier 'TraceRay'"; the title's RT path uses console
  `image_bvh_intersect_ray` programs, not DXR libraries. **P2 until the census classifies the 198.**
- **Shortcut count:** 42 is correct for the document's own baseline commit `63b902fe` (that
  revision's `lower.rs` is exactly 14,004 lines with exactly 42 markers); HEAD has 35 in
  `lower.rs` and 53 crate-wide. The "conflict" is revision drift, not a code defect: 4 markers
  moved into `emit/lower/analysis.rs` and `emit/descriptor_data.rs`, 3 are gone. **P3.**
- **2,010-container census:** all 2,010 saved containers translate, but the census covers only the
  distinct shaders the title translated during one 90 s early-game run (32-lane host waves,
  4 stages, no GS/HS/DS/lib) - true but narrow.

## 1. The 225-shader baseline (`docs/findings.md:257-262`)

**What it measured.** `victory shaders` = `translate::precompile` over the configured game folder
(`apps/victory/src/main.rs:410-418` -> `:688-690` -> `apps/victory/src/translate.rs:554-617`),
which translates every distinct container found in the title's files into the shader cache and
prints "N shaders in the cache, M do not translate" plus a reason table
(`translate.rs:607-615`). Recorded result: 25,760 translated, 225 failed = 198 "a container
without a vertex, pixel, compute or mesh program" (`crates/victory-shader/src/emit/mod.rs:601-604`),
22 "no wave32 lowering for this wave64 program" (`emit/mod.rs:659`), 5 "a descriptor read only as
data" (`crates/victory-shader/src/emit/descriptor_data.rs:324`); two of the 22 compute hashes are
named. A second recorded run (`findings.md:341-347`, `VICTORY_EARLY_DEPTH=1`, RTX 5090 D) gives
25,758 / 227 (198 / 24 / 5) - the baseline itself varies with cache state and scene, so the doc
holds two DOCUMENT-SUPPORTED variants.

**Artefacts/logs.** None of the 225/227 run is saved: a read-only search of
`C:\work\victory-test` and `C:\work\victory-home2` on 2026-12-02 finds no precompile output
("shaders in the cache" absent; only title-run logs and the round-66 shader dumps). The shader
material there is the round-66 corpus (`shaders-r2\`, `shaders-r2-census.txt`) and
`shaders-audit\d3e44e75.{xbox,pc}.asm.txt`. `docs/engineering-worklist.md:49-52,78` records that
the census has no current re-run; round 66's 2,010-container census (`title-shader-census.md:24-34`)
is a different measurement.

**What the current corpus implies.** Nothing about the 225 class: all 2,010 saved containers have
exactly one CS/PS/VS/MS native program and all translated, so no 198/22/5 sample is present. The
baseline must be re-measured at HEAD before any "translation gaps closed" statement
(`gdkx-start-plan.md:502-505`).

**Offline test (no title run).** `VICTORY_HOST_WAVE=32 <release>\victory.exe translate
"D:\GTA6\GTA6.Xbox.v1.0.2.1-CYBERLEEK" --list` (`main.rs:666-687`); the game folder is present
(`C:\work\victory-test\run-arm.ps1:11`, Test-Path true). Reproducibility trap: at HEAD the
`shaders` command does not read `VICTORY_HOST_WAVE` (only `Command::Translate` does,
`main.rs:678-681`; `translate.rs:268-271` reads `VICTORY_HOST_MAX_WAVE`), so the findings'
recipe cannot reproduce the 22 class through `shaders` today. Record counts and the failing hashes
(identities); no cache is written by `translate`.

**Verdict:** UNTESTED / stale baseline, not a defect. **Priority P0** (gates every claim).
**First task:** re-run it (see section 8).

## 2. `VICTORY_DXIL` and the GDK validator pairing

**The path exists.** `emit/validator.rs:120-135` (`VICTORY_DXIL`, else newest Windows SDK
`dxil.dll`), `:137-162` load, `:166-222` validate; `translate --validate`
(`main.rs:387-392`, `:666-687`; `translate.rs:275-283`) validates every emitted container and
reports the validator's first error (`translate.rs:931-963`). The emitted artefact is a complete
PC DXBC container (signatures + PSV0 + DXIL, `emit/container.rs:1-4,167`), so the comparison is
possible without any title data. Every in-repo validator assertion skips silently when the DLL is
missing (e.g. `emit/mod.rs:2781-2791`, 15+ call sites), and there is no Windows SDK
`dxil.dll` on this machine (searched `C:\work` and the Windows Kits folders: only the two
identical GDK copies), so these assertions have been skipping here.

**Which DLL.** `C:\work\gdkx-tools\scarlett\dxil.dll` (1,612,232 B; version 101.8.2405.17,
"DirectX IL for Redistribution") exports `DxcCreateInstance` and carries the standard
`CLSID_DxcValidator`/`IDxcValidator` ids the layer uses; `dxcapi_xs.h:888,1281` declares the
same interface/class, so the layer's fixed ids are the GDK header's. The console-specific
`scdxil.dll` (XboxOne, 6,999,352 B, version 2610.2608.12522.14643) is **not** reachable: used as
`VICTORY_DXIL` the layer fails with "dxil.dll lacks DxcCreateInstance" (no such export). So the
GDK pairing tests host-validator acceptance; it does not settle console-version semantics -
UNKNOWN whether any in-scope path exists for that.

**Measured result (EXPERIMENTALLY-VERIFIED, read-only).** 80 saved `.cdxil` containers (first 20
by name per stage), pre-existing release binary `target\release\victory.exe` (108,025,157 B,
sha256 C7F9B9EF...631A8E, built 2026-12-02 16:22), `VICTORY_DXIL` = the GDK `dxil.dll`,
`translate <files> --validate --list --jobs 2`: 80/80 translated; validated CS 20/20, **VS 15/20,
PS 11/20, MS 7/20**. All 27 rejections have one message: "Container part 'Pipeline State
Validation' does not match expected for module" (PSV0, `emit/container.rs:166`). Failing hashes
(identities): 005fe88ec1bdc0c7 Ms, 00d00b004a894cbc Ps, 010f09d6bae81e1a Ps, 012a82c089afd62f Ps,
013b71326830b11b Ps, 016f74d66ac8fed1 Ms, 0260409b066ffdbe Vs, 0299da0c995b17be Vs,
02c6cf86ca283ce1 Ps, 0384efa1b7bcd540 Ms, 043dbac88f8ab0a8 Ms, 04b9be3756e8f41c Ms,
04c03f1fbca6e95a Ps, 055dd1a8f7b02013 Ps, 05cd62db489af324 Vs, 05d9b48068ff972a Ps,
05dffa358c51a83e Ps, 06411d5a37ed0cfa Vs, 0750cb2d975c7563 Ms, 090efc0cef5eb988 Ms,
093c64546c55554e Ms, 0979c5189155cf3f Ms, 09c742c58e9acb62 Ms, 0a2ea81ca59d6510 Ms,
0b15057954f1321e Ms, 0bd4d80ad23b106b Ms, 1707628854aa2241 Vs. The run was repeated after an
unrelated rebuild of the binary by another workstream and gave the same 27 and the same list; a
pre-rebuild run gave the same per-stage counts. This audit did not build anything.

**Why it matters / what it is not.** It is not a translation failure (80/80 translated) and the
title has not been shown to fail on it: host D3D12 runtime checks only the container digest
(`emit/mod.rs:2764-2776`), and the title's PS/VS/MS pipelines are created and run. It is a real
emitted-container validation rejection, latent for PIX/the D3D12 debug layer/future runtimes. The
cause is UNKNOWN: wrong emitted PSV0 field(s) vs the 1.8.2405 validator's expectation of the
layer's validator-1.6 PSV0 target (`emit/container.rs:1-4`); subset-only failures point at content
(INFERRED), not a blanket version mismatch.

**Offline test.** The command above over the full 2,010 corpus (or the full title cache) is the
recorded method; it needs no title run and writes nothing. In-repo form: an env-gated test that
calls `Validator::default_path()`/`VICTORY_DXIL` and skips when unset (never a CI dependency), so
the assertion cannot skip silently on a machine that has a validator.

**Verdict:** pairing path REAL and working; exposes a REAL emitted-metadata defect. **Priority P1.**
**First code task:** run the crate's validator-gated tests with `VICTORY_DXIL` set (they start
running), localize the PSV0 mismatch on the smallest in-repo synthetic vector that reproduces it,
fix it with a unit test; only then claim "official-validator parity".

## 3. The HASH cross-check

**What it was meant to be.** Verify the layer's computed container hash (`emit/container.rs:309-333`
writes it at bytes 4..20; `:335-368` is the custom MD5 variant) against the official `HASH` part or
the `v_nop_xbox_data` preamble hash on saved containers (`gdkx-start-plan.md:344-346`; main doc
5.3 line 591 and 4.C5 lines 451-452).

**Why it was undone and what is true.** The comparison as phrased mixes two different values, and no
test existed. Read-only analysis of all 2,010 `.cdxil` in memory (no files written) shows:
(a) every container is a 7-part DXBC with parts in order `SFI0, ISG1, OSG1, PSV0, HASH, DXIL, PRIV`;
(b) the `HASH` part is 20 B = a zero u32 then a 16-byte value; (c) the header digest at bytes 4..20
equals `container::hash(container[20..])` for **2,010/2,010** containers; (d) that 16-byte `HASH`
value is not the digest for 2,010/2,010; (e) on the saved pair `shaders-audit\d3e44e75.*`, the
`HASH` part's 16 bytes equal the two data words of the first `v_nop_xbox_data` the saved official
dump prints - i.e. the part is the shader-hash identity, exactly as main doc 5.3 describes. G2
already ruled 0x12 out against hash candidates (`fssm-field-calibration.md:331`).

**Verdict:** NO DEFECT; the intended check was ill-posed. The meaningful check passes on real title
data, and the emitted PC container's own 20-byte `HASH` part is zeros (`emit/shader.rs:1029`),
which is harmless because the host checks the header digest instead. **Priority P2.**
**Offline test / first task:** commit (i) a hand-written synthetic container digest test with
literal expected bytes for `container::hash`, and (ii) an env-gated local test over
`VICTORY_CONTAINER_DIR` (skip when unset, `BCPACK_EXTERNAL_DIR` pattern) asserting (c) and (b) for
each `.cdxil`; no code change.

## 4. GS/HS/DS and `lib_6_3` coverage

**GS/HS/DS.** The parser knows all eight stage slots and stages (`native.rs:86-95,143-153`) but
parses stage data only for PS/VS/CS/MS (`native.rs:840-853`, others `StageIo::None`); the merged
stage-data layout is explicitly unread (`native.rs:63-64`). The translator selects only VS/PS/CS/MS
(`emit/mod.rs:587-604`) and refuses anything else with the named "no vertex, pixel, compute or mesh
program" error, which is exactly one of the 225-class reasons. The 2,010 sample has none
(`title-shader-census.md:31-33`; `fssm-field-calibration.md:88`); whether the full title's 198
no-program containers are GS/HS/DS (or stripped/lib containers) is the open question
(`gdkx-start-plan.md:528`). **Verdict: UNTESTED/unsupported path, not a shown defect.**
**Offline test:** take the 198's hashes from the T1 `--list` run and parse their FSSM slot
pointers/stage records with the existing parser (stage is known even when stage data is not read) to
classify them; if any GS/HS/DS appear, promote stage support to a defect; otherwise record them as
out-of-corpus. **P2 (P1 if T1 shows the title uses them).**

**`lib_6_3`.** Saved compile logs (read-only, `C:\work\gdkx-tools\out2\u2_lib*.compile.txt`,
980/1000 B) show all four attempts (`lib_6_3,6_4,6_5,6_6`) failing identically at
`u2_lib.hlsl:10:5`: "use of undeclared identifier 'TraceRay'" (the source's `TraceRay` call is
line 10). `engineering-worklist.md:307` records UNKNOWN whether the Scarlett compiler supports DXR
libraries. The translator has no library/RT-library path (no `lib_6_`/`TraceRay`/DXR reference in
`crates/victory-shader/src`); the title's RT work is console `image_bvh_intersect_ray` emulated in
native compute programs (`crates/victory-shader/src/bvh.rs:1-11`,
`crates/victory-gpu/src/dxr.rs:1-20`), so lib containers are not needed by the title path as far
as the evidence here shows. **Verdict: toolchain/corpus gap, NOT a translator defect; UNKNOWN
whether reachable.** **Offline test:** retry `dxc` with lib-target variants (writes only under
`C:\work\gdkx-tools`), then feed any container to `shader-info`/`translate` and record the
outcome; add a translator-level test that a lib/merged-stage container is refused with the named
error (the G2 note already proposes the GS vector,
`fssm-field-calibration.md:310`). **P2/P3.**

## 5. The shortcut-count conflict (35 source vs 42 document)

**Evidence.** `E:\repo-surface.md:656-657` (4.1 item 8: `lower.rs` 14,004 lines, 42
`shortcut:` markers) and `:432-434` (crate-wide: victory-shader 55). At HEAD `d699d67`:
`lower.rs` is 14,071 lines with **35** markers; the whole `victory-shader` crate has **53**
(35 + `lower/analysis.rs` 3, `descriptor_data.rs` 2, `emit/mod.rs` 1, `emit/shader.rs` 2,
`emit/sampler.rs` 1, `emit/rect.rs` 1, `structure.rs` 1, `resource.rs` 6, `io.rs` 1).
The document's own baseline is commit `63b902fe` ("target main 63b902fe"): that revision's
`lower.rs` is exactly 14,004 lines and exactly **42** markers, and the crate-wide count there is
exactly **55**. `63b902fe` is not an ancestor of HEAD; of its 7 markers absent from HEAD's
`lower.rs`, 4 now live in `lower/analysis.rs:411,1140` and `descriptor_data.rs:184,503`, and 3
appear nowhere in the crate (`readfirstlane` of differing values; two writes in one region; a
source lane not at the instruction). Both numbers are therefore correct for their revision.

**Verdict:** document/revision drift, not a code defect. **Priority P3.** **Offline test:**
`git show 63b902fe:crates/victory-shader/src/emit/lower.rs | Select-String 'shortcut:' | Measure`
(42) vs the same over HEAD (35) - deterministic, no build. **First task:** U2 audits the 35 current
sites below (plus the 18 elsewhere); do not "correct" the E: document, record the revision in the
next GDKX note.

## 6. Do all 2,010 title containers translate, and what does the census cover?

**Yes, 2,010/2,010.** `C:\work\victory-test\shaders-r2\` holds 2,010 `.cdxil` + 2,010
non-empty `.dxil` with no container lacking its translated pair; `run-shadersave-r2.err.log` has
exactly 2,010 "shader translated" lines and 0 "does not translate"/"untranslated"; the census file
says 2,010 containers / 0 errors (`title-shader-census.md:24-34`). The saver writes `.cdxil`
before translation and `.dxil` only on success (`crates/victory-gpu/src/pipeline.rs:176-186`),
so equal counts are the strongest available statement.

**Coverage.** It is the set of distinct shaders the title actually translated in one 90 s post-world
early-game run (`title-shader-census.md:9-17`), on 32-lane host waves (run log:
"host wave lanes min=32 max=32"), stages CS 653 / MS 380 / PS 785 / VS 192, no GS/HS/DS/lib. It is
not the title's shader set: the full-folder offline scan found 25,985 distinct containers
(25,760+225), and the same run held 19,104 containers in memory but translated only 2,010 - the
rest were not used by that scene. So the census proves the used shaders translate, not that the
225 class shrank.

**Offline test.** Re-translate just the 2,010 `.cdxil` at HEAD (either `translate <dir>` after
selecting only `.cdxil`, or a file list) and compare "programs 2010 translated of 2010"; the full
title scan is the T1 census above. **Verdict:** no defect; a narrow but valid corpus. **P1 as the
corpus of record for validator/HASH tests.**

## 7. The 35 current `shortcut:` sites in `crates/victory-shader/src/emit/lower.rs`

Line -> gist of the comment (the comment itself carries the boundary):

| # | line | gist | # | line | gist |
|---|---|---|---|---|---|
| 1 | 557 | loop iteration cap cuts a genuine longer loop | 19 | 9429 | hardware reciprocal approximate (1 ULP) |
| 2 | 714 | where a count/sum goes is unchecked | 20 | 9908 | `VICTORY_FIRSTLANE_OWN` takes the host wave's own lane |
| 3 | 1666 | index past a table reads its last dword | 21 | 10434 | host conversion unless `VICTORY_F16_NEAREST` |
| 4 | 1811 | field assumed not to cross a dword | 22 | 10477 | fused f16 multiply-adds as f32 `FMad` |
| 5 | 2606 | only wave index bits 24-27 set | 23 | 10725 | no constant operand seen; high half unknown |
| 6 | 2733 | 16-bit vertex inputs not handled | 24 | 10788 | `FMad` in f32 as `v_fma_f16` |
| 7 | 2833 | triangles only (i/j on lines/points) | 25 | 11993 | stores assumed to write all 4 channels |
| 8 | 3488 | multi-dword access assumed in bounds | 26 | 12339 | such a sample reads level 0 |
| 9 | 4211 | sub-2^-12 hardware scaling approximation | 27 | 12401 | no anisotropic filtering for these |
| 10 | 4343 | "some lane of the quad is set" assumed | 28 | 12570 | level rounded to a whole one |
| 11 | 5301 | no wave size for mesh shaders in SM 6.6 | 29 | 12670 | d16 results taken as floats |
| 12 | 5348 | counts are declared maxima; each lane culls | 30 | 12703 | view taken as cube, not cube array |
| 13 | 5373 | outputs past the cap at the lane count | 31 | 12885 | console CBV descriptor assumed 16-byte |
| 14 | 5979 | LDS addresses taken dword-aligned | 32 | 13122 | typed stores assumed all 4 channels |
| 15 | 6271 | f32 denormals compared as kept | 33 | 13403 | misc vector (point size, render) not modelled |
| 16 | 6628 | float MODE register not modelled | 34 | 13862 | pixel loop past 128 iterations |
| 17 | 7723 | descriptor channel swizzle taken identity | 35 | 13937 | only with `VICTORY_STRICT_JOINS` |
| 18 | 9227 | DXIL has no fused f32 multiply-add | | | |

(Comments are grouped U2 candidates; a fix needs a focused unit test that reproduces the documented
boundary, per `gdkx-start-plan.md:355-356`.)

## 8. Recommended first task and order

**G5a (first, read-only, no code change): a recorded re-census at HEAD.** In one session over the
installed title folder: (1) `VICTORY_HOST_WAVE=32 victory translate <game folder> --list` -> counts
and failing hashes; classify all 198/22/5 against the three reason strings, and classify the 198 by
parsing their FSSM stage slots (GS/HS/DS vs stripped/lib); (2) the same run's containers through
`VICTORY_DXIL=<GDK dxil.dll> ... --validate` (or the saved 2,010 corpus for a fast, deterministic
subset) -> full validator counts and failing hashes. Record both in the worklist round; the 225
numbers become a HEAD baseline, the 198 class is answered, and the validator state is recorded.
No title run, no build, no writes beyond the doc; the shader cache is not touched by `translate`.

**Then, in order:** G5b - env-gated validator test + PSV0 triage/fix (P1, the only proven defect
found here); G5c - the two hash tests (P2, no code change); G5d - stage/lib refusal vectors and the
lib-toolchain retry (P2/P3); G5e - U2 over the 35 current shortcut sites (P3).

## 9. Reproduction of the two probes in this audit

- Validator: `VICTORY_DXIL=C:\work\gdkx-tools\scarlett\dxil.dll` +
  `<release>\victory.exe translate <first 20 .cdxil by name of each of vertex,pixel,compute,mesh>
  --validate --list --jobs 2`; binary sha256 `C7F9B9EF...631A8E` (108,025,157 B, built
  2026-12-02 16:22); result 80/80 translated, 53/80 validated, 27 PSV0 rejections (hashes in
  section 2).
- HASH: a one-shot in-memory parser (Python, no output file) read all 2,010 `.cdxil`, parsed the
  DXBC table and `XDAT`, recomputed the layer's custom digest and compared it with bytes 4..20 and
  the `HASH` part (section 3); all bytes stayed outside the repository.
