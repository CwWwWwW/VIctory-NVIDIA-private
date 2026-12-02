# Shortcut-site audit (G5e): the 53 `shortcut:` markers in victory-shader

Status: G5e of `docs/research/translation-gap-audit.md` section 8, executed read-only on the owner's
fork `feat/pc-native-memory` at HEAD **325e81c** (the audit started at e1c034f; the lead's
docs-only commit 325e81c landed mid-audit and changes no file read here — `git diff e1c034f..325e81c`
is `docs/engineering-worklist.md` +15 lines). This file is the only write. No build, no cargo, no
title run, no binary copy, no write on `E:\` or `C:\work\victory-test`. Labels: DOCUMENT-SUPPORTED /
SOURCE-CONFIRMED / EXPERIMENTALLY-VERIFIED / INFERRED / UNKNOWN. NDA/GPL-3.0 boundary: no header
text, NDA document text, container bytes, ISA, `-dumpbin` output or GDK binary content is
reproduced; the E: documents are cited by section/line only, and the saved artefacts were read,
not copied.

## 0. Result

- **Count re-verified, independently.** HEAD has **35** `shortcut:` markers in
  `crates/victory-shader/src/emit/lower.rs` and **53** in the whole crate. The G5 audit's d699d67
  counts are identical — there is no drift in the sites themselves. The document's **42** and
  **55** reproduce exactly at the revision the document names, **63b902fe** (`git show` lower.rs:
  42 markers, 14,004 lines; `git grep`: 55 crate-wide). The 35-vs-42 "conflict" is revision drift,
  not a code defect; both numbers are correct for their revision.
- **One correction to the audit's section 5.** Of the 7 markers removed from baseline `lower.rs`,
  **five survive** in `emit/lower/analysis.rs` (411, 625, 1140) and `emit/descriptor_data.rs` (184,
  503) and **two appear nowhere**; the audit says 4 and 3. The marker it lists as vanished
  ("`v_readfirstlane` of a value that differs between lanes") is `analysis.rs:625` today. See §1.
- **Classification of all 53 sites** (table in §3): **(a) 1 evidence-backed defect, (b) 26 deliberate
  conservative shortcuts, (c) 26 harmless/unreachable.**
- The one (a) site is the **mesh 32 KiB over-declaration** (`lower.rs:5373`): the emitted container is
  rejected by the official validator on a pipeline the title actually binds. It is already the
  subject of `gdkx-residual-decisions.md` §3 (recommendation: NARROW, staged, via the in-tree mesh
  link). No other marker has evidence of a wrong result on the title path; every other (b) item is a
  ranked *verification*, not a known bug.
- Highest-value remaining verification, in order: the per-stage **loop caps** (`lower.rs:13862`), the
  **local-wave approximation** (`lower.rs:714` + `analysis.rs:625`), the **non-pixel sample level**
  (`lower.rs:12339`), the **gather level rounding** (`lower.rs:12570`), the silent assumptions around
  barycentrics, descriptor swizzles, code tables and root-view bounds. A 10-item shortlist is §5.
- No code change is proposed. Every pin below is a test. Where an exact arm already exists
  (`VICTORY_F16_NEAREST`, `VICTORY_RDNA_FLOAT`, `VICTORY_MESH_LINK`, `VICTORY_STRICT_JOINS`) the
  record says it is opt-in or "untried in a game run"; flipping a default needs a same-stage run,
  which this read-only audit did not make.

## 1. The count, independently reverified

| revision | lower.rs lines | lower.rs markers | crate markers | source of truth |
|---|---|---|---|---|
| 63b902fe (the E: document's baseline) | 14,004 | **42** | **55** | `git show 63b902fe:...lower.rs` + `git grep -n 'shortcut:' 63b902fe -- crates/victory-shader/src` (this round) |
| d699d67 (the G5 audit's baseline) | 14,071 | **35** | **53** | `translation-gap-audit.md` §5 |
| HEAD 325e81c (this audit) | 14,071 | **35** | **53** | grep this round (`Select-String`), same as §3 of this file |

Distribution at HEAD: lower.rs 35, `lower/analysis.rs` 3 (411, 625, 1140), `descriptor_data.rs` 2
(184, 503), `emit/mod.rs` 1 (1774), `emit/shader.rs` 2 (570, 826), `emit/sampler.rs` 1 (79),
`emit/rect.rs` 1 (26), `structure.rs` 1 (1000), `resource.rs` 6 (1014, 1935, 2017, 2410, 2689,
2693), `io.rs` 1 (283) = 53. At 63b902fe the crate had 13 markers outside `lower.rs` (mod 1, rect 1,
sampler 1, shader 2, io 1, resource 6, structure 1) and none in analysis/descriptor_data, which is
why 42 + 13 = 55 there.

**Drift checks.** The shader crate changed between the G5 audit (d699d67) and e1c034f by 5 commits
touching only `emit/container.rs` (+222), `emit/mesh_link.rs` (+433) and `src/native.rs` (+740); no
marker file changed, and all 35 `lower.rs` marker line numbers in the audit's §7 table are still
exact at HEAD (line-by-line re-check this round). **The audit's §7 table is correct**; only its §5
attribution is off:

1. `lower.rs`: 42 → 35 = 7 markers removed from the old file.
2. Crate-wide elsewhere: 13 (baseline) → 18 (HEAD) = 5 markers now in the two new/expanded files.
3. Therefore **5 of the 7 moved** (`analysis.rs:411,625,1140`; `descriptor_data.rs:184,503`) and
   **2 appear nowhere**. The audit's "4 now live ... and 3 appear nowhere" counts only 411/1140/184/503
   and misses `analysis.rs:625`, whose text is literally the "readfirstlane of differing values"
   marker it lists among the vanished (SOURCE-CONFIRMED, current comment text).

**E: citation check.** `E:\repo-surface.md` has 846 lines (read/grep tools agree). Section 4.1 item 8
is lines **656-657**: "emit/lower.rs (14,004 行) ... 42 处 shortcut 标记即「已知与硬件不完全一致」的
语义点" — i.e. the E: document records the 42 markers only as a *class* of known hardware divergence
points, with no per-site statement. Section 4.1 item 6 at line **708** records that GFX10 instruction
semantics are not in the GDK headers and come from AMD public ISA documentation plus measurement.
Reproduction trap: PowerShell `Get-Content` reports 411 lines for the same file (line-separator
handling); do not use it for E: line numbers.

**Second record drift (flagged, not corrected).** Repo-wide `*.rs` `shortcut:` markers in
crates/apps/xtask are **181**, while `AGENTS.md` says "170 in-tree". This is a documentation drift
outside this audit's scope; a future record edit should tag it with the revision it was counted at.

## 2. Method, evidence labels, used-path rubric

Sources read this round (all read-only): the working tree at HEAD (`lower.rs`, `lower/analysis.rs`,
`descriptor_data.rs`, `mod.rs`, `shader.rs`, `sampler.rs`, `rect.rs`, `structure.rs`,
`resource.rs`, `io.rs`, `container.rs`, `mesh_link.rs`, and the emit test modules);
`docs/research/translation-gap-audit.md`, `title-shader-census.md`, `gdkx-start-plan.md`,
`gdkx-residual-decisions.md`, `d3d12x-abi-calibration.md`; `docs/wave64-folded.md`,
`docs/findings.md`, `docs/bug-journal.md`, `docs/engineering-worklist.md`; the saved census
`C:\work\victory-test\shaders-r2-census.txt` and round-66 log
`C:\work\victory-test\run-shadersave-r2.err.log`; `E:\repo-surface.md`; git history
(`git show/grep` on 63b902fe and HEAD). No file was run through a compiler or the title.

Labels used: **X** = EXPERIMENTALLY-VERIFIED (a saved artefact read this round, or a recorded run);
**D** = DOCUMENT-SUPPORTED (repo or E: record); **I** = INFERRED (stage/comment/reason-table
reasoning only); **U** = UNREACHABLE in the recorded title population or gated off by default.
The **used-path** column uses those letters. "Not reached" claims rest on the recorded 25,760 +
225 = 25,985-container full-title translate (`findings.md:257-262`) whose 225 failures have exactly
three reasons (198 no program, 22 no wave32 lowering, 5 descriptor read as data), plus the round-66
saved log (2,010 translated, 0 "does not translate" — re-read this round). Caveat: a wave64
program that fails any late lowering step is reported under the single 22-class
"no wave32 lowering" reason, so refusal sites inside a wave64 attempt are not excluded by that
table (see §6).

Rank = correctness impact x evidence strength x verifiability, high to low. Classification:
(a) evidence-backed defect; (b) deliberate conservative shortcut whose replacement needs more
evidence or a run; (c) harmless/unreachable.

## 3. The 53 sites, classified and ranked

Gap legend: **G1** = `E:\repo-surface.md:656-657` (+ `:708`): the E: document records the marker
class only, and states GFX10 ISA semantics are outside the GDK headers. **P** = the official fact is
public AMD GFX10 ISA / Microsoft DirectX-Specs (external), not in an E: document. **R:file** = a
repo record. **C** = the marker's own recorded evidence.

| # | Site (file:symbol:line) | What the shortcut does | Class | Documentation gap | Used path | Failure mode if wrong | Test that would pin it |
|---|---|---|---|---|---|---|---|
| 1 | `emit/lower.rs:5373` `mesh_prologue` | mesh outputs still over 32 KiB after clamping to the lane count are emitted anyway; `VICTORY_MESH_OUTPUT_STRICT=1` refuses | a | R:`gdkx-residual-decisions.md` §3 (rule is public DirectX-Specs; E: docs say nothing) | X: validator rejects exactly 1 of 380 saved mesh containers; pipeline bound in saved runs | latent PSO reject / validator-parity loss on a stricter runtime or debug layer | `mesh_link.rs:370` budget pin + env-gated linked-pair validator test (residual §3.7); fix = mesh link default |
| 2 | `emit/lower.rs:13862` `loop_cap` | silent per-stage caps PS 128, VS/MS 256, CS 4096 while the default cap is 2^20 | b | R:`emit/mod.rs:143-164` (loop_limit doc); C: measured GPU hang (PS_Textured_Eight, 2026-11-24) | X: caps apply in all four used stages; a genuine loop above a cap is I | long loop cut: lanes killed/discarded, missing or wrong pixels | `diff_tests.rs:434,653`; add cap and cap+1 boundary per stage (no test hook for the stage caps today) |
| 3 | `emit/lower.rs:714` `with_local_waves` | a wave64 program lowered with each 32-lane half as a wave of its own | b | R:`docs/wave64-folded.md:14-34` (APPROXIMATE form, named shadow programs) | X: 175 programs folded (record); named APPROXIMATE programs | wave-wide result used as whole-console-wave data gets the half's value | wave64/folded tests; pin the "refuse, else half result" contract and the `VICTORY_WAVE_WHY` line |
| 4 | `emit/lower/analysis.rs:625` `wave_local` | firstlane of a differing value = this host wave's own first lane; only guarded plain writes modelled | b | G1; R:wave64-folded.md:31-34 | I: same local-wave path | silent wrong first-lane value where the guard is not seen | `wave64_tests` first-lane tests extended under local waves |
| 5 | `emit/lower.rs:12339` `image` | a non-pixel `image_sample` reads level 0 (a bias: that level) | b | C: validator refuses sample in CS; comment records 730 compute programs incl. G-buffer resolves and sky | X: 730 programs (record); corpus CS 653 | wrong mip in compute sampling, wrong resolve/sky | host GPU test: compute sample of a mip-coloured texture against a derivative reference |
| 6 | `emit/lower.rs:12570` `image` | gather level rounded to a whole level and coords clamped whatever the sampler says | b | C: the depth-pyramid gather defect and the title's meshlet culling are recorded in the comment | X: named title programs; corpus CS | fractional LOD and out-of-range coords differ from the console, occlusion errors | extend `cube_lod_tests` with gather level rounding/clamp and the offset form |
| 7 | `emit/lower.rs:2833` `barycentric` | i/j taken as the host's y/z weights; only triangle weights checked | b | P: GFX10 interpolation; G1 | I: PS barycentrics used, line/point topology unproven | wrong barycentrics on lines/points | host GPU line-topology `SV_Barycentrics` test, or record the host refusal |
| 8 | `emit/lower.rs:12401` `image` | cube sample with explicit gradients: no anisotropic filtering (longer axis decides the level) | b | P: anisotropy; C: the cube-gradient derivation | I: cube gradients used by reflections (`findings.md:64`) | wrong level for anisotropic cube gradients | `cube_lod_tests` extension with an anisotropic sampler |
| 9 | `emit/lower.rs:7723` `format_load` | descriptor channel swizzle identity; elements >= 4 B dword-aligned | b | P: GFX10 descriptor swizzle; G1 | I: typed buffer loads | wrong channels for a swizzled descriptor; mis-read unaligned element | synthetic used-resource with a non-identity mapping if the layer can build one; else pin identity and record |
| 10 | `emit/lower.rs:1666` `code_dword` | an index past the code table reads its last dword | b | G1 | I: rare | wrong constant for an out-of-range compiler table read | synthetic code-table index len and len+1, pin the clamp |
| 11 | `emit/lower.rs:1811` `flat` | a sub-dword field is taken not to cross a dword | b | P: flat_load field extraction | I | wrong value at offset 3 spanning a dword | synthetic `flat_load_ubyte` at byte 3 |
| 12 | `emit/lower.rs:3488` `root_memory` | a multi-dword root-view access is taken not to cross the host copy's end | b | G1 | I | out-of-copy access vs the console's range check | synthetic root view with a straddling access |
| 13 | `emit/descriptor_data.rs:184` `descriptor_data` | base level reads 0; addresses/formats have no host value | b | P: GFX10 descriptor layout; C | I: console compiler computes sizes (puddle/shadow masks) | sizes shift wrong for a view with a nonzero base mip | `diff_tests.rs:341` Sizes test with base_level != 0 |
| 14 | `emit/descriptor_data.rs:503` `unused_descriptor_kind` | an image whose kind nothing tells is taken for a 2D texture | b | C: the title's reads are 2D texel sizes | I: 2D masks named | a cube/3D image answers 2D sizes | synthetic descriptor-data with a cube/3D kind |
| 15 | `resource.rs:2017` `waterfall` | only the accesses are proven; other per-lane loop work is assumed to run per pass | b | G1 | I: waterfall loops in console code | an accumulating side effect before mask narrowing differs | `resource.rs:3928` shape test extended with a counter body |
| 16 | `resource.rs:2410` `lane_copies` | other VGPR contents ignored; one move seen | b | G1 | I: per-lane descriptor idiom | mis-identified descriptor for some lanes | `resource.rs:3301/4241` tests extended with an unrelated number |
| 17 | `io.rs:283` `raise` | v5 writes that may keep the old value (accumulators, half/d16, writelane, movreld, DPP, partial EXEC) pass unchecked | b | G1; C: "check those too if a mesh program writes v5 that way" | I: MS 380 used | group input wrong in active lanes | synthetic mesh writing v5 with `v_fmac`; assert the refusal |
| 18 | `structure.rs:1000` `mask` | a mask pair is named by its low dword; the high dword is taken from beside it | b | G1 | I | lanes 32-63 wrong when the halves are written apart | synthetic EXEC halves written by two `s_mov_b32` |
| 19 | `resource.rs:1014` `address` | a computed-term high half is taken as its carry (offsets below 4 GB) | b | G1 | I | wrong descriptor address above 4 GB | resource test with a 64-bit computed offset above 4 GB |
| 20 | `emit/lower.rs:10434` `valu16_op` | default host f32tof16 rounding (toward zero on NVIDIA); exact nearest only with `VICTORY_F16_NEAREST=1`, "exact but untried in a game run" | b | R:`lower.rs:735-748` switch doc | I: f16 ops in the title | 1 ULP low f16 results | `valu_tests` f16 tie vectors with `TEST_F16_NEAREST` both ways; plus the exact-arm run |
| 21 | `emit/lower.rs:12670` `image` | d16 results taken as floats rounded to nearest even; integer formats lose 16-bit semantics | b | P: typed loads; repo d16 notes | I | wrong integer d16 image results | `valu_tests` typed d16 tests extended with an integer d16 format |
| 22 | `emit/lower.rs:12703` `image` | cube direction assumes a cube, not a cube array | b | P: GFX10 cube addressing | I: no cube array in the record | wrong face for cube-array samples | pin `cube_direction` for faces 0-5; add a cube-array case or refusal |
| 23 | `emit/sampler.rs:79` `from_words` | a custom border colour (type 3 table entry) becomes transparent black | b | P: console sampler descriptor; G1 | I: no title border-table evidence | wrong border colour if a title uses the table | extend `sampler.rs:93` decode test with type 3, pin the fallback |
| 24 | `emit/rect.rs:26` `rect_list_gs` | rectangle flat values taken from the first vertex (unmeasured on rectangles) | b | R: module doc; public provoking-vertex rule | X usage: the comment names the title's full-screen rectangles and tiled lighting; rect tests exist | wrong flat values for tiled lighting/full-screen rectangles | `rect.rs:432` test extended with differing per-vertex flat values |
| 25 | `emit/lower.rs:2606` `input` | MergedWaveInfo sets only the wave index (bits 24-27) | b | G1; C: "read by no program" | I | wrong lane-count dependent computation | synthetic mesh reading the other bits; pin zero |
| 26 | `emit/lower.rs:5348` `mesh_prologue` | counts are the declared maxima; unused vertex/primitive slots | b | G1; residual doc §3.3 | X: MS used; one over-cap container | host cost only; primitives past the count culled | `mesh_link.rs` `mesh_psv` tests pin maxima; measure frame time before changing |
| 27 | `emit/lower.rs:557` `LOOP_LIMIT` | a genuine loop of more than 2^20 iterations is cut | b | R:`emit/mod.rs` loop_limit doc; C | I | truncated loop | `diff_tests` loop-limit tests pin the kill/discard |
| 28 | `emit/lower.rs:12885` `buffer` | per-lane CBV descriptor taken to have a 16-byte stride | c (verify) | D: `d3d12x-abi-calibration.md` §2.1 — individual CBV descriptor 16 B, CBV/SRV/UAV heap storage 32 B | I: per-lane indexed constant buffer | wrong constants if this indexes heap descriptors instead of 16-B rows | synthetic per-lane indexed CBV with two rows; record the G1a cross-check |
| 29 | `emit/lower.rs:4343` `atom` | "some lane of the quad is set" taken as true | c | R:`quad_divergent_on` doc (about a quarter of the title's shaders read quads in divergent flow); C | X: that flow is used; the added lanes only feed derivatives | wrong only if such a section had a side effect | `crosslane_tests.rs:1321` plus a side-effect-shaped synthetic section |
| 30 | `emit/lower.rs:5979` `ds` | LDS addresses taken as dword-granular | c | P: RDNA LDS dword addressing; R: `lds_bounds` doc | X: bounds on by default; 25 face programs exempt; 71 ms/frame measured without | none for dword accesses; sub-dword access unpinned | `lds_loop_tests` plus a sub-dword-address access pin |
| 31 | `emit/lower.rs:9227` `valu_op` | f32 `v_fma` lowered as FMad (driver may fuse) | c | P: DXIL FMad; `findings.md:74-75` (fused multiply-adds "nothing to 0.1 ms") | I: any f32 shader | <= 1 ULP | `valu_tests` FMA vs `fma()` reference |
| 32 | `emit/lower.rs:9429` `valu_op` | hardware reciprocal (1 ULP) lowered as division | c | P: GFX10 rcp precision | I: any shader | <= 1 ULP | `valu_tests` reciprocal reference |
| 33 | `emit/lower.rs:4211` `trig_turns` | below 2^-12 turns the hardware's scale constant differs from 2*pi by a last place | c | P: GFX10 sin/cos | I: shaders using sin/cos | 1 ULP at tiny angles | `valu_tests` sin/cos at 2^-13 turns |
| 34 | `emit/lower.rs:10477` `valu16_op` | fused f16 multiply-adds as f32 FMad (product exact, sum rounds twice) | c | P | I | tiny | `valu_tests` f16 mad chain |
| 35 | `emit/lower.rs:10788` `packed16` | FMad in f32 as `v_fma_f16` | c | P | I | tiny | `valu_tests` packed f16 fma |
| 36 | `emit/lower.rs:6271` `ds` (`lds_float_min_max`) | f32 denormals compare as kept; the float MODE register is not modelled | c | P: MODE register; G1 | I: LDS float atomics rare | ordering of denormals and +/-0 | emit test for denormal inputs ordering |
| 37 | `emit/shader.rs:826` `finish` | every output declared to depend on every input in `dx.viewIdState` | c | R:`gdkx-residual-decisions.md` §4 (the validator regenerates PSV0 and byte-compares; the conservative state is accepted) | X: 120 saved VS/PS containers are the all-ones expansion; pre-fix containers accepted | none today; the risk is the two encodings drifting | byte-level pin of both encodings (PSV0 + module metadata); keep per the residual doc |
| 38 | `emit/shader.rs:570` `heap_handle_at` | sampler index clamped to 2047, not the bound heap's count | c | none needed (host sampler-heap limit) | I | a wrong index reads a valid sampler instead of OOB | extend host sampler-heap tests for index 2047/2048 |
| 39 | `emit/lower.rs:2733` `load_input` | 16-bit vertex inputs are refused, not unpacked | c | P: GFX10 16-bit fetch; G1 | U: no "a 16-bit input" in the recorded 225-class reason table | translation fails (visible) if hit | synthetic VS with a 16-bit input pins the refusal |
| 40 | `emit/lower.rs:5301` `cross_lane` | a cross-lane op in a mesh shader is refused | c | P: SM 6.6 has no mesh wave size | U: not hit in the record (380 MS translated) | translation fails if hit | synthetic MS cross-lane program pins the refusal |
| 41 | `emit/lower.rs:6628` `sop` | the float MODE register and the fetch call's register reads are refused | c | P: MODE register | U | translation fails if hit | synthetic `s_setreg`/`s_swappc` program pins the refusal |
| 42 | `emit/lower.rs:9908` `valu_op` | firstlane when not every lane runs is refused unless `VICTORY_FIRSTLANE_OWN=1` | c | R: switch doc | U: off by default; not in the 225 classes | env-gated exact-or-refuse | `wave64_tests` first-lane refusal test pins both arms |
| 43 | `emit/lower.rs:10725` `fmac_half` | a constant operand of `v_pk_fmac_f16` is refused | c | G1 | U | translation fails if hit | synthetic program with an inline constant pins the refusal |
| 44 | `emit/lower.rs:11993` `image` | an image store of some channels is refused | c | P: GFX10 MIMG dmask; G1 | U: not hit in the corpus | translation fails if hit | synthetic partial-dmask store pins the refusal |
| 45 | `emit/lower.rs:13122` `buffer` | a typed buffer store of some channels or at an offset is refused | c | P | U | translation fails if hit | synthetic partial typed store pins the refusal |
| 46 | `emit/lower.rs:13403` `export` | render-target/viewport/point-size exports are refused; without the misc vector pos1/pos2 are clip/cull distances | c | P: GFX10 export targets | U: not hit in the corpus | translation fails if hit | synthetic export of kind 4/5/point-size pins the refusal |
| 47 | `emit/lower.rs:13937` `fill_phis` | joins only counted with `VICTORY_STRICT_JOINS` set | c | R: comment (40 programs stop by name with it) | U: env off by default | env-gated | diff/wave64 tests with the env set pin both arms |
| 48 | `emit/lower/analysis.rs:411` `lane_uniform` | phis count as uniform only where every predecessor is an all-lane block | c | G1 | U/I: an under-approximation causes fallback/refusal, never a wrong value | more conservative lowering | wave64/folded tests with a loop-carried uniform |
| 49 | `emit/lower/analysis.rs:1140` `lane_constant_masks` | masks only selects read are not followed | c | G1 | U: refusal class | translation falls back or refuses | synthetic `v_cndmask` mask join pins the refusal |
| 50 | `resource.rs:1935` `lane_phi` | a descriptor read from a first-lane phi at a loop header is refused | c | G1 | U: `resource.rs:4633` test names the refusal | translation fails if hit | existing test pins it |
| 51 | `resource.rs:2689` `copy_source` | only the one-operand constant forms are folded | c | G1 | U: failure to fold becomes a tracking refusal | translation fails if hit | `resource.rs:3454` constant tests extended |
| 52 | `resource.rs:2693` `copy_source` | a literal below 2^31 extended with zeros | c | P: SOP literal extension | U: same path | translation fails if hit | `resource.rs:3454` extended with `s_mov_b64` literals |
| 53 | `emit/mod.rs:1774` `emit_program_plain` | older containers without PSV0 runtime-info v2 fall back to the group's lane count | c | R:`gdkx-residual-decisions.md` §3.2 (the title's native PSV0 is runtime-info version 3) | U: title containers are v3 | wrong mesh stride only for old containers | synthetic PSV0 v1 container pins the fallback |

## 4. The one group-(a) site

`emit/lower.rs:5373` (`mesh_prologue`): when the declared maxima do not fit the 32 KiB mesh-output
budget even after clamping to the lane count, the shader is emitted anyway with the lower maxima,
and only `VICTORY_MESH_OUTPUT_STRICT=1` refuses. The evidence chain is EXPERIMENTALLY-VERIFIED and
already recorded: the 2026.10 validator rejects the saved
`72da0ba1efaec1e0.mesh` container with "vertex plus primitive output size is greater than 32768"
(68 components x 128/128); a scan of all 380 saved mesh containers shows exactly one over the cap
(34,816 B, next largest 31,744 B); the layer copies the title's own OSG1/native PSV0 maxima, so this
is the title's declaration, not an over-declaration; and saved title runs bind that pipeline with 0
failure lines, so the tested driver tolerates it while the official validator does not
(`gdkx-residual-decisions.md` §3.1-3.4). It stays in group (a) because the *emitted artefact* is
demonstrably wrong against an official rule on a *used* pipeline; the title currently not failing is
a property of one driver, not evidence the shortcut is safe. The recommended action is unchanged
from the residual record: default the in-tree mesh link for over-limit meshes, staged on one
same-stage run (tests already in `emit/mesh_link.rs:370` and the env-gated linked-pair validator
plan in §3.7 of that record).

## 5. Ranked shortlist for the lead

1. **`5373` mesh 32 KiB** — decision task, not a test: NARROW via mesh link per
   `gdkx-residual-decisions.md` §3.6, acceptance in §3.8.
2. **`13862` loop caps** — add cap/cap+1 boundary tests for PS/VS/MS/CS; decide whether to raise
   once shaders stop reading data not yet mirrored (the comment's own condition).
3. **`714` + `analysis.rs:625` local waves** — pin the approximate form and its fallback trigger;
   `docs/wave64-folded.md` is the record to extend.
4. **`12339` non-pixel sample level** — build the compute-sample A/B test; it is the largest
   recorded compute population (730 programs) with a known wrong-mip suspicion.
5. **`12570` gather level** — extend `cube_lod_tests` to the gather forms and offsets.
6. **`2833` barycentrics on lines/points** — one host GPU test decides refusal-vs-wrong.
7. **`12401` anisotropic cube gradients** — add the anisotropic sampler case to `cube_lod_tests`.
8. **`7723` descriptor swizzle** — build the swizzled-descriptor vector or record identity as the
   contract.
9. **`1666`, `1811`, `3488`** — three cheap synthetic boundary pins (code table, sub-dword flat,
   root-view straddle).
10. **`12885` CBV stride** — verify the reading against `d3d12x-abi-calibration.md` §2.1 and pin with a
    two-row CBV test; likely already DOCUMENT-SUPPORTED (individual CBV 16 B).

## 6. What this does not establish

- **No instruction-level census of the 2,010 containers was made** (that would need a GFX10 decoder
  over the saved ISA; not run here). The used-path column for silent sites is therefore INFERRED
  from the stage census, the marker's own recorded observations, and the failure-class evidence —
  not proven per opcode.
- The 225-class reason table is from a dated build (`findings.md:257-262`, 2026-11-28); shortcuts
  added after it (mesh link, f16 nearest, strict joins, firstlane own, LDS bounds, quad divergent,
  mesh output strict) are outside its coverage. For those the only saved evidence read here is the
  round-66 scene (2,010 translated, 0 failures), which does not exercise every stage path.
- A wave64 program that fails any late lowering step is reported under the single
  "no wave32 lowering for this wave64 program" reason, so refusal-type markers reachable only inside
  a wave64 attempt cannot be shown unreached by that table; the table's 22 class is not decomposed.
- The §1 correction to the audit's marker attribution is arithmetic plus one text match; it is not
  a full comment-text diff of all 7 baseline markers.
- The `181 vs 170` repo-wide marker count is a count taken this round; no revision-tagged recount
  of the fork's earlier state was made.
- `E:\repo-surface.md` was read as a text source only; no E: content beyond line references and the
  already-public "shortcut markers are known hardware divergences" statement is reproduced.

## 7. Reproduction (read-only, deterministic)

```text
# counts
git show 63b902fe:crates/victory-shader/src/emit/lower.rs | Select-String 'shortcut:' | Measure   -> 42
git show 63b902fe:crates/victory-shader/src/emit/lower.rs | Measure-Object -Line                    -> 14004
git grep -n 'shortcut:' 63b902fe -- crates/victory-shader/src | Measure                            -> 55
Select-String -Path crates\victory-shader\src\emit\lower.rs -Pattern 'shortcut:' | Measure        -> 35
Get-ChildItem crates\victory-shader\src -Recurse -Filter *.rs | Select-String 'shortcut:' | Measure -> 53
# round-66 saved scene (saved artefact, read only)
C:\work\victory-test\run-shadersave-r2.err.log: "shader translated" x2010; "does not translate" x0
C:\work\victory-test\shaders-r2-census.txt: 2010 containers, 0 errors; CS 653, MS 380, PS 785, VS 192
# E: line numbers must come from the read/grep tools (846 lines), not Get-Content (411)
```

## 8. NDA / GPL-3.0 compliance

This record contains only independently derived facts: line numbers and symbols of the owner's
repository, the marker text (the repository's own comments), counts, and references to public
hardware/API rules. It contains no header text or comment, no NDA document text, no container bytes,
no ISA, no `-dumpbin` output and no GDK binary content. The E: documents are cited by section and
line only.
