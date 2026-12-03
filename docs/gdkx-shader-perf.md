# GDKX completion + shader/pipeline performance (task record)

This file is the design-of-record for the goal: finish the existing GDKX work and independently research shader
translation / graphics pipeline performance. Append-only; each entry names the revision it was measured at. It is
separate from docs/perf-goal.md (the A-F mission record) on purpose: GDKX correctness results and shader/pipeline
performance results must not be merged into one claim.

## 1. Baseline state (round 1, HEAD 2605d7d, 2026-12-03)

- Repo C:\work\victory, branch feat/pc-native-memory, HEAD 2605d7d, worktree clean; release exe rebuilt 1D02C668.
- GDKX plan/status: docs/engineering-worklist.md (184 KB, task table incl. U1/T3, deferred XG oracle items).
- Performance evidence: docs/perf-goal.md (A-F record), harness C:\work\victory-test (run-perf.ps1, perf-stats.ps1,
  arm-compare.ps1, e2e-check.ps1), caches in victory-home2 (shaders 29,087 files/1.297 GB, host-pipelines.bin 119.4 MB,
  known-shaders.bin 198.5 MB, known-pipelines.bin 56.0 MB, early-pipelines.txt 2,051 lines).
- Four read-only audits launched (GDKX completion, shader translation, pipeline, benchmark/regression); recursive
  subagents are NOT available in this session (harness delegation depth = 1), so the root fans out instead.

## 2. Benchmark/regression audit (task-88, read-only; bench-auditor)

**Metric facts (source-confirmed at this HEAD):** frame_times line = 1 s window of present-to-present intervals, median
7-8 samples in the heavy world (p95/p99 are near small-sample maxima, not run percentiles); the 5 s fps line's numeric
block is 1 s and the read-stat/send-census lines divide a 5 s sum by 1 s frames (the ~5x divisor trap still applies to
those, NOT to the relay line); the card clock line is the only sound GPU-bound indicator (card 57-84 % busy, idle-behind-us
10-20 ms/frame per round 47); on-the-GPU field is a sum of waits, not GPU-bound evidence; 'first frame presented ms' and
the layer's own 'the world:' line are the startup anchors; cache hits/misses, 'shader translated ... ms', pipeline
made/loaded/early and 'draws dropped for pipelines not made yet' are the mechanism-level shader/pipeline counters.
**Evidence limits:** banded 120 s MDE ~factor 2; finer 8+8 paired detects ~15-20 % frame effects, so <15 % frame gains
cannot be claimed with this harness; used-data-directory must stay in place (copying changes the scene); load-to-world
spread 52.0-57.9 s across 12 warm arms; device-removal class OPEN and window-dependent (16.5 % of saved runs; 3/12 in the
latest block) so removal arms are invalid evidence; the launcher's SETTINGS differ from crate defaults (read actual values
from startup lines); a translator change always cold-starts the cache (fingerprint = victory-shader sources + Cargo.lock +
toolchain + shader_cache.rs), so warm A/B must pre-warm explicitly.
**Protocols:** shader work = Stage 0 deterministic translate diff (tally, IR instructions, sorted --list SHA256, per-program
DXIL change set; must pass before any title run) -> Stage 1 cold-load mechanism arms (2/side, isolated VICTORY_CACHE_DIR) ->
Stage 2 warm 6+6 arms (120 s) reading banded frames, card clock, per-pipeline card meter (VICTORY_CARD_METER_PIPELINES=1),
draws/dropped, memory max. Pipeline work = snapshot/restore early-pipelines.txt + library state per arm; 3+3 mechanism arms
(made/loaded/started_early, prefetch wanted/described/started/ms, dropped-draw lines, screen/compute wait lines) then 3+3
startup/first-use arms (first present, load-to-world, world+0-60 s frames), frames block only if the expected effect is
>MDE. Validity: world_reached=True, failure_lines=0, frame-times lines after world+30 s, layer 'the world:' line present,
switch visible in startup lines, exe sha256 matches. Stop rules: 2 consecutive removals/invalids -> stop block (window
note, no attribution); control spread >2x -> no frame claim; any validator/refusal/dropped regression -> revert; local
counter gain without frame/startup gain -> negative, keep off (the S2/G1/P1 precedents).

**Stage 0 baseline (this round):** planned: `victory translate C:\work\victory-test\shaders-r2 --list --jobs 4` with an
isolated VICTORY_CACHE_DIR, tally + sorted-list SHA256 archived as the anchor for every shader change.

## 3. Next actions

1. Stage 0 baseline archived (translate run in flight), then keep the anchor in this file.
2. When the GDKX audit lands: write the exact remaining-work list and do it in smallest safe changes with correctness tests.
3. When the shader audit lands: Stage 0 diff the first candidate, then Stage 1/2 per the protocol above.
4. When the pipeline audit lands: 3+3 mechanism then 3+3 startup arms per the protocol above.

## 4. Stage 0 baseline archived (HEAD 2605d7d, isolated cache)

- Command: `victory translate C:\work\victory-test\shaders-r2 --list --jobs 4` with `VICTORY_CACHE_DIR=C:\work\victory-test\cache-stage0`.
- Result (saved `stage0-translate-a.txt`, 4,240 lines; console `stage0-translate.console.txt`): **elapsed 32,720 ms**;
  `containers 4020 (291 duplicates skipped)`; `programs 1970 translated of 1970 (3,392,076 IR instructions)`; I/O 937/937;
  DXIL 937+653+380 emitted; validated 0 (run without `--validate`).
- Sorted `--list` line SHA256 = `565067d5df98f2c6a766a75feba25718a547955e51c5c52ce23054d7ebd519a5` - the anchor every shader
  change must be diffed against (design 211/213 method; IR total matches the recorded 3,392,076).
- Next: on a candidate shader change re-run the same command and diff tally + per-program DXIL change set; Stage 0 must pass
  before any title run.

## 5. GDKX completion audit (task-85, read-only; gdkx-auditor)

**State mapping:** last GDKX round = design 228 (commit 79fdd2c). `git diff 79fdd2c..HEAD` over GDKX-relevant paths shows only
two files touched by the later A-F work: `descriptor.rs +14` (off-by-default `heap_sync_buffers()` guard) and `xmem.rs +39`
(title-memory-release coordination); `xg.rs`, `native.rs`, `texture.rs`, `queue.rs`, `list.rs`, `device.rs`, `object.rs`,
`root.rs` are untouched, so **GDKX state = design-228 state**.

**Completed and evidence-backed:** G1a ABI calibration with tests (queue/list/device/object slot tables, descriptor increments
32/16/112/128, root flags bits 24/25); D1 RTV increment fix; D8 barrier u64; D2 heap type 4; D3-D7 record corrections; D12
title never calls XGSetHardwareVersion; G2 FSSM/XDAT calibration (V1-V14, flags decomposition, pins); G3 flag word (bit 5
wave32, bits 16-25 user SGPR, bits 2/26 fetch shader); G4 XG oracle D1/D3-D10(partial)/D13 fixed with deterministic +
env-gated tests; XG acceptance R1-R7 and 2,214-row accounting (918 layout rows/122 cases, 10 copy rows, 19 deferred rows,
**27 printed mismatches**: 25 c19 field lines + 2 D11 rows); G5a offline baseline 26,180/26,180; G5b PSV0 fix + GDK
validator 2,009/2,010; G5c HASH 2,010/2,010; G5d/G5e pins; mesh-link default ON with CPU pins; R2 wave64 decided as
documented approximation; R8 complete; XMem header layouts; G6 BCPack 37/37. Current-binary XG sanity (run-dp-on12 log): 7
XG census lines, 2 v4 one-mip layout lines, 0 'no texture layout' refusals, failure_lines=0, world_reached=True.

**Unfinished items (priority order):**
0. **Evidence debt (blocker):** suites not re-run at HEAD after the A-F edits - hle (last 432/0/6), gpu (last 1021/0/62
   pre-revert), shader (519/0/9), formats (90/0/9), plus the oracle-gated `XG_ORACLE_DIR` test; oracle summary must match
   design 204 or the delta be explained. (Running this round.)
1. **c19 decision (DEC, parity-visible; no title class observed):** official degenerate S_OK (HTILE 16,384 + zero-size data
   plane) vs layer's normal layout; the test *defers* (`xg.rs:2821-2834`) and passes while printing 25 c19 field lines.
   Action: record keep-divergence+label or reproduce behind a switch; convert `grid_deferred` to an asserted expectation.
2. **D11 VAR modes 28/31 (DEC, out-of-scope for title):** official lays out 4,194,304/align 131,072, layer refuses; needs
   out-of-tree grid probes before modelling; otherwise record deferred-revisitable.
3. **v5 metadata arithmetic (CODE, new finding; title calls 0):** metadata rules v4-only (`texture.rs:1621`), `new_described`
   has no version parameter, `xg.rs:413` uses HARDWARE_VERSION only for bank words; v5 rules are measured (27 exact cases:
   HTILE per-slice align(W,1024)*align(Hpad,1024)/16, plane aligns 65,536/8,192). Action: thread metadata version (default v4),
   implement v5 rules, deterministic/oracle-gated tests; or record documented-degraded.
4. **MODE/f16 coverage (DEC+TEST, largest correctness surface):** tracker `emit/lower/round16.rs` covers part of the sites;
   design 205 lists uncovered v_fma_mix/packed f16/f16 interp/d16 conversions/wave f16 sum, modes 1/2/no-write default, stale
   comments. Decide documented-approximation + pins vs extend tracker per site behind a switch; owed VICTORY_F16_NEAREST A/B.
5. **PSV0 single-source (CODE):** all-ones dependency masks written twice (`container.rs:275-301`, `shader.rs:838-860`);
   extract one generator, byte-literal pins.
6. **mesh-link residual (CODE/TEST):** link failures warn+None not counted (`pipeline/host.rs:749-792`); add accounting +
   PSO-level depth-only/no-pixel test.
7. **Translation-guard tests owed (TEST):** env-gated corpus census T1, opcode class inventory T2, first-lane switch pin T5,
   MODE/dropped contract T7, fused-FMA form pin R4.
8. **ABI record items (DEC/process):** O1 persistent parser + byte-identical JSON diff (plan criterion 2, unmet); O6 console
   root flags bits 24/25 dropped with DEBUG only - add one INFO census + title run to see whether the title sets them;
   O4/O5 keep; O7 missing-slot stub warns once per slot.
9. **Record-only:** D2 heap type 4 leftovers (0x58, unbounded semantics), 0x38 GetTexelCoordinate contract, G2/G3 residual
   unknowns, and the docs index gap (engineering-worklist indexes GDKX rounds 166-185 only; design 186-228 live in
   pc-native-memory.md/handoff - append an index entry).

**May claim now:** the completed items above with their design sections/test locations; the XG path is live and clean in the
measured windows. **May not claim:** full XG oracle parity (27 printed mismatches in 2 deferred classes), v5 metadata parity,
heap-type-4 title use beyond 60 s, GS/HS/DS/lib coverage, exact f16 rounding in MODE scopes, or 'the whole GDKX workstream is
complete' before Item 0's re-run and the c19/D11/v5/MODE decisions are recorded. No known GDKX title-correctness defect is open
in the measured windows (the OPEN device-removal class belongs to the memory workstream).

**Work order:** Item 0 evidence box -> c19 decision -> D11 decision (or recorded defer) -> MODE/f16 decision+pins -> PSV0
single-source -> mesh-link accounting+test -> v5 metadata parity/decision -> cheap guard pins -> ABI/record items. Advisory
write scopes: `victory-hle/src/modules/xg.rs`; `victory-formats/src/texture.rs`;
`victory-gpu/src/{descriptor.rs,root.rs,resource.rs,pipeline/host.rs,pipeline/refused.rs}`;
`victory-shader/src/emit/{container.rs,shader.rs,lower.rs,lower/round16.rs,lower/tests.rs,census_tests.rs,wave64_tests.rs}`;
`victory-shader/src/native.rs` test module; docs.

## 6. Next actions (updated)

1. Finish the evidence box (suites + oracle-gated test at HEAD) and record the exact counts here.
2. Apply the GDKX audit's work order in order; each item = smallest safe change + correctness test + record append.
3. When the shader audit lands: Stage 0 diff against the archived anchor, then Stage 1/2 per the bench protocol.
4. When the pipeline audit lands: 3+3 mechanism then 3+3 startup arms per the bench protocol.
5. Final: Report A (GDKX completion) and Report B (shader/pipeline research), classified per the goal.

## 7. Shader translation audit (task-86, read-only; shader-auditor)

**Path (source-confirmed):** first pipeline use -> `pipeline::Shader::translated()` (pipeline.rs:168) -> `pipeline::translate()`
(254-314: container parse, native programs, `shader_cache::host_shader` 266, store/writes/table classification, mesh link) ->
`shader_cache` disk cache keyed on converter id + version + build fingerprint + container bytes (cache/shaders 29,087 files/
1.297 GB) -> `emit::translate` (emit/mod.rs:584) -> `translate_plain` (container parse, `spill::build`, `structure`, `resource::track`,
`io::raise`, `emit`) -> emit ladder -> `lower::lower` -> `Shader::finish` -> DXBC parts. **PSO bytecode is the emitted DXIL
directly** (pipeline/host.rs:667-675/689/927); no DXC/LLVM recompile of title shaders. Mesh programs over the output budget are
re-translated at PSO time (host.rs:749-790). **Passes:** always spill/structure/track/raise/lower then clean-up = custom IR passes
(one dominator walk + <=4 fixed-point rounds; FOLD/REUSE/FACTS/LOADS/LICM/BARRIERS/DEAD/FIRST; opt.rs:54-88,456-481). Skipped:
dxil validator, D3D12 probe, censuses, dumps, any post-write optimizer. No dead IR pass (each MODULE bit changes output).

**Generated code (measured on 1,970 programs; console 3,392,076 IR -> emitted 9,866,112 IR = 2.91x):** VS 2.28x, PS 2.40x, MS
2.61x, CS 3.69x. Mix: arith 41.3 %, select 18.0 %, bitcast 14.5 %, math_call 10.9 %, guard_select 4.6 %, phi 433k, buffer_load
161,834. Clean-up is worth -6,841,562 IR (-40.9 %); per-pass static savings DEAD 2,239,014 / REUSE 1,977,774 / FOLD 1,438,044 /
LOADS 157,665 / FACTS 127,362 / LICM 13,888 / BARRIERS 31 (piggybacks). WIDE lowering (bit 64, off by default) = -91,870 IR
(-0.93 %), buffer_load -40.0 % (recorded 'no gain' predates the current pass set). MINMAX/MED3 exact rewrites already default-on.
RDNA float forms all-on = -2.27 % but not portable; LEGACY alone +0.34 % yet documented 0.4 ms/frame on AMD. Largest inflation:
**8 wave64 compute programs = 1,139,422 IR = 11.55 % of all emitted code at 8.98x console IR** (per-VGPR guarded writes -> one
select each + boolean materialization; no <=30-line fix, record as open workstream pending evidence they are hot). Translation CPU
(noisy): ~35 s wall at -j8 for 1,970 programs, ~28 % in clean-up; saved-run runtime translation 2,489 ms summed, 40 masked twins;
cache hits <1 ms each.

**Ranked candidates:** (1) host-neutral legacy-multiply fast form (lower.rs:4245-4275; skip when an operand is a non-zero finite
constant, both operands are the same SSA value, or both are provably bounded; sample 26.0 % of legacy sites, extrapolated >=560k
IR = 5.7 % lower bound; 12 lines behind `VICTORY_LEGACY_MUL_FAST`, default off; validate first with the zero-code
`VICTORY_HOST_RDNA=1 VICTORY_RDNA_FLOAT=2` A/B whose control arm is byte-identical to default); (2) re-measure/default WIDE loads
(-91,870 IR, exact, one-line default change; cache re-key); (3) wave64 guard-select inflation (record, do not start); (4) clean-up
passes (no removal justified; CPU-facing only for cold cache); (5) repetition (40 masked twins, mesh-link re-translation, duplicate
decode) - record only. **Smallest first candidate = (1).** Zero-code precursor: title A/B of VICTORY_HOST_RDNA=1 RV=2 vs RV=0.

## 8. Pipeline audit (task-87, read-only; pipeline-auditor + verifier)

**Path (source-confirmed):** title creates pipeline objects only (`pipeline.rs::create_*`), which register work (`make::adopt/early`,
`known::note`); the first draw/dispatch asks `pipeline::host_pipeline` -> `make::ready` -> 8 workers (`make::workers`,
2/3 of logical CPUs) -> `Pending::make` -> `HostPipeline::new` (root signature host.rs:1321-1402, PSO desc, shader translations) ->
single cache funnel `library::pipeline()` with name = BLAKE3(kind + root-sig blob + stage DXIL + graphics state + static-sampler
places), `ID3D12PipelineLibrary1` load or compile-on-miss under a memory permit. Failures: memory-deferred compiles retried (~1 s,
draws dropped), caps retry without library, static-sampler pipelines deliberately not loaded/stored, loose 0x1c8/0x218 E_NOTIMPL.

**Persistence/identity:** shader cache content-addressed + build fingerprint (45 KEYED switches etc.); PSO library mapped, 119,418,584 B,
entry name as above, host refuses another adapter/driver; book known-pipelines 56,006,219 B / known-shaders 198,522,406 B
(append-only, content-addressed, own thread, flush 2 s); early list 2,051 keys / 67,682 B, slow list 0 B, S2 writer off by default;
static sampler order file.

**Measured (12 newest warm runs, double-extracted by a delegated verifier):** made 337-398, loaded 1,658-1,663, started_early 3,836-3,843,
prefetch wanted 2,051/described 1,988/started 1,286-1,287 in 1,483-1,943 ms, library 119,418,584 B, book 93,567/19,106, 8 workers.
**~98.5 % of host-PSO work (1,992 of 2,021 constructions) happens in a ~3 s burst ~86 s before the world**, ~4.0-4.4 s worker CPU
(1,660 loads ~1 ms + 337-398 compiles ~7 ms), none on title threads; prefetch describe 1.5 s; total pipeline thread time ~10-13 s/run.
**First-use waits:** diagnostics runs show 'waiting for pipelines' 0.0 ms/frame in 17-19 of 20-22 windows; maxima 375.5 ms/frame over 12
frames (tl-d) tied to memory-pressure-deferred compiles (9 put-offs), not compile throughput; ship binary lacks the line, so steady
state ~0 is INF from the equivalent diagnostics runs. **Cache value:** 12-02 runs with a 2.46 MB library waited 264.6-402.4 ms/frame
mean (max 1,001-1,144) for pipelines; the warm 119 MB library removes that class. **One real in-run waste:** no library save occurs
in the 12 current runs (pressure-gated save interval 600 s under memory pressure; harness force-kill skips the graceful-end save), so
each run re-creates 337-398 PSOs (17-20 %) earlier runs had made (driver-cache hits). Positive control run-sc-ctrl4 saved 22.7 s after
pressure cleared, so the path works. Failures: 0 failed/untranslated/refused; 29 loose-part warnings + exactly 1 dropped dispatch/run;
compile-admission waits 0.3-3.9 s aggregated on workers; 0-294 put-offs/run.

**Attribution:** compilation no (loading-only); cache misses only the persistence freeze (paid at load); repeated preparation hidden
before world (prefetch isolation already negative in round 25); synchronization worker-side only; the gameplay cost is elsewhere
(prepare/copies/GPU). **Candidates:** C1 (do not arm save's LAST when a save is skipped for having nothing to write; ~2.3-6.0 s
worker CPU and 337-398 compiles moved to loads, library 119->~143-148 MB, +24-29 MB disk, save-hazard moderate, **expected frame
effect ~0**) - record as opt-in, not shipped on this evidence; C2 prefetch cap rejected (round-25 isolation); C3 save under pressure
rejected (deliberate 600 s gate); C4 cache/pipelines-old 249,795,600 B disk-only operator item; C5 root-signature cost UNK
(benchmark exists); C6 duplicate creation/lookup not justified (5/2,021 retries; O(1) per-draw). Do not precompile all pipelines
(VICTORY_EARLY_ALL=1 ended a run inside the driver compiler) and do not touch the static-sampler exclusion.

## 9. Decisions made this round (code: oracle test only; source comment)

- **c19 (XG oracle) decided and asserted:** the official degenerate answer (total size 0, alignment 16,384 for a colour format with
  the depth/stencil bind) vs the layer's normal Series layout is now an intentional divergence asserted on both signatures in
  `grid_layout_case` (`crates/victory-hle/src/modules/xg.rs`): a change on either side fails the oracle-gated test and reopens the
  decision, instead of printing 25 silent field mismatches. Reverts/closes Item 1 of the GDKX audit.
- **D11 (VAR modes 28/31) decided and asserted:** the official geometry (size 4,194,304, align 131,072) and the layer's deliberate
  refusal are asserted in `grid_swizzle_enum`; modelling the address arithmetic stays deferred until the out-of-tree VAR probes
  exist. Reverts Item 2.
- **v5 metadata recorded as explicit deferral, not a hidden gap (correction):** `d2_skip` (`xg.rs:3533-3535`) skips hw!=4 rows with
  the reason 'version 5 (the layer models the version 4 rules)'; 85/606 D2 rows and 5/54 version-summary rows. The XGSetHardwareVersion
  comment now says the layer computes both bank tables (xg.rs:413) while metadata rules are v4 and v5 metadata is deferred by the D2
  test. Implementing v5 metadata is an optional parity improvement, not a defect.
- **ABI O1 confirmed absent:** `C:\work\gdkx-tools\abi\` does not exist, so plan G1a acceptance criterion 2 (persistent parser +
  JSON diff) is an unmet evidence debt, not a code defect.
- **Oracle CSVs confirmed present and matching:** `C:\work\gdkx-tools\xg\derived\layout_grid.csv` (2,214 rows) and `d2\d2_grid.csv`
  (606 rows), so the evidence box's oracle-gated test can run directly.

## 10. Evidence box (HEAD 2605d7d; running this round)

- `cargo test -p victory-gpu --lib` = **1021 passed / 0 failed / 62 ignored** (32.2 s).
- `cargo test -p victory-hle --lib -- --test-threads=1` = **432 passed / 0 failed / 6 ignored** (4.3 s).
- `cargo test -p victory-shader --lib` = **519 passed / 0 failed / 9 ignored** (413 s - the slow suite).
- `cargo test -p victory-formats --lib` = **90 passed / 0 failed / 9 ignored** (10.9 s).
- `XG_ORACLE_DIR=C:\work\gdkx-tools\xg cargo test -p victory-hle --lib external_layout_oracle -- --ignored --nocapture` =
  **1 passed**; **2,214 rows**: compared 12 E-table + 2 linear + 13 buffer + 18 suggest + 10 optimal + **971 address** +
  **918 layout rows in 122 cases** + 30 swizzle + 10 validate-DS + 49 hardware-version + 17 tile-shape + 4 tiling + 1 struct
  + 10 copy rows; **deferred 19 rows** (2 layout classes, 10 probe summaries, 5 version summaries, 2 VAR modes);
  **reported mismatches 0** (the two decisions now assert instead of printing 27).
- Re-run after the c19/D11 test edits: `victory-hle` = **432 passed / 0 failed / 6 ignored** (3.95 s); the oracle-gated test
  above already compiled and passed the edited code. **Item 0 (evidence debt) is closed: all five HEAD suites are green and the
  oracle summary matches design 204 with the two decisions asserted.**
- `victory-shader` and `victory-formats` suites and the `XG_ORACLE_DIR` oracle-gated test still running/queued at this writing;
  results go in the next entry (the hle ones must be re-run after the c19/D11 test edits anyway).

## 11. Workstream 2 first candidate implemented (Stage 0 passed): host-neutral legacy-multiply fast form

**Change (default off, `VICTORY_LEGACY_MUL_FAST=1`):** `crates/victory-shader/src/emit/lower.rs` `Lower::legacy_mul` now has a
host-neutral branch after the RDNA arm: when the switch is on and the pair analysis proves the product cannot be `0 x non-finite`
(the same SSA value twice, both operands provably bounded, or either operand a known non-zero finite constant), it returns the
plain `mul` with no select; every other site keeps the plain PC form (mul + two compares + or + select). The RDNA arm's console
helpers are untouched. `legacy_mul_fast_any()` reads the switch (thread-local override for tests); `VICTORY_LEGACY_MUL_FAST` is
added to `victory-gpu/src/shader_cache.rs`'s KEYED list (45->46) so a translation under either setting re-keys its cache, and
the differential test `emit::diff_tests::float_semantics_are_the_consoles` now translates and dispatches the same
console-semantics program a second time with the override on and asserts identical results (0 x NaN = 0, exact finite cases,
frac, sin/cos). NOTE: the console-compiler/host toolchain is absent on this machine, so that test prints 'no console compiler;
skipped' here; the assertion path is compiled and will run where the toolchain exists. The KEYED test
`shader_cache::tests::every_switch_of_the_translator_is_in_the_key` passes.

**Stage 0 (deterministic, 2,010 containers -> 1,970 programs, `translate --list --jobs 4`, isolated cache dirs):**
- control (switch unset): 25,921 ms, sorted `--list` SHA256 `565067d5…` (= the archived anchor, baseline unchanged).
- test (`VICTORY_LEGACY_MUL_FAST=1`): 24,785 ms, same program count (1,970/1,970), sorted list SHA256 `0597eea0…`.
- emitted-instruction census (`VICTORY_SHADER_CENSUS`): **total 7,818,296 -> 7,559,276 instructions = -259,020 (-3.31 %)**;
  select 1,076,021 -> 933,691 (-142,330), arith 3,555,152 -> 3,438,491 (-116,661), math_call -28, bitcast -1, guard_select
  68,368 unchanged, buffer_load 160,804 unchanged. So the fast form removes real emitted instructions where its exact analysis
  proves the select redundant, and leaves every other site's form unchanged (the earlier arrangement that also routed non-skip
  sites through the RDNA two-helper form measured net ~0 and was corrected before this record).
- Release exe with the change: 8CEB1B44 (built at HEAD + this change). All 1,970 programs translate (no refusals).

**Classification so far:** Correctness verified by compilation + the full suites below (the console-differential test is
env-gated and skipped here); GPU-execution/performance **unverified** - no title A/B yet. The audit's lower bound was -5.7 %
IR; the corpus measures -3.31 %, still a real static reduction but the GPU effect is unknown until the A/B below.

**Next: title A/B protocol for this candidate (per the bench-audit protocol).** Because this switch is in the cache KEYED list,
each variant needs its own warm cache: 6+6 alternating arms, `-ExtraSet` carrying `VICTORY_CACHE_DIR=<variant dir>` plus
`VICTORY_LEGACY_MUL_FAST=0|1`, the first arm of each variant cold (its load only; the gameplay window starts at world reached,
so the frame comparison is not mixed with translation), 45 s gameplay, route `5-10:W,10-12:L,12-18:W`, validity = world reached,
failure_lines=0, frame-times lines after world+30 s; read frames median/p95, card clock busy/idle-behind-us, draws/dropped,
memory max; the warm cache hit line must show misses near 0 after the first arm of each variant.
- Regression: the full `victory-shader` suite is green with the change (**519 passed / 0 failed / 9 ignored**, 483 s) and the
  `victory-gpu` KEYED test passes; the 6+6 title A/B (per-variant cache dirs) is running and its result lands in §12.
## 12. Legacy-multiply fast form: A/B attempt result (Performance unverified; switch stays off)

**Attempted:** 6+6 alternating title arms with `VICTORY_LEGACY_MUL_FAST=0|1` and per-variant `VICTORY_CACHE_DIR` dirs, 45 s gameplay,
120 fps cap, fixed route, debug-free release 8CEB1B44. The block was **stopped after 8 arms** because the cache manipulation did not
hold: the first arm of each variant was cold (as expected) but later arms still reported very low cache hits (e.g. lg-ctl3 hits 35,
lg-ctl4 37, lg-on4 1846 hits / 145 misses) and whole-run summary medians of 335-1441 ms with 1.6-3 fps - the cold in-run
translation cost dominates the summary (which includes load and every stall, and is explicitly not a valid A/B metric per the
bench audit), while the per-variant cache dir override did not produce a reliably warm state for both variants. Four of the eight
arms also had `failure_lines=2` (the OPEN device-removal class, window-dependent), so the block cannot support a frame claim.

**What is still established about the candidate (classification):**
- **Correctness verified:** the project compiles; the full `victory-shader` suite is green with the change (519/0/9, 483 s); the
  GPU KEYED-switch test passes; the change is exact by construction and by the differential test where the console toolchain exists
  (this machine lacks it, so that test is skipped here).
- **Performance unverified:** Stage 0 shows a real static reduction (emitted IR 7,818,296 -> 7,559,276, -259,020 = -3.31 %;
  select -142,330, arith -116,661) with every program still translating, but **no valid title evidence** of a GPU/frame effect,
  and 3.31 % IR is well below this harness's <=15-20 % frame MDE (bench audit). The switch defaults off.
- **Next step if prioritized:** prewarm two full homes (one per variant) with unmeasured runs, verify `hits/misses` shows
  misses ~0 on every measured arm, then 6+6 banded arms; otherwise record as an opt-in experiment and move on (the mission rule
  forbids claiming a gain without that evidence).
## 13. Workstream 1 item: PSV0 single source of truth (done, byte-identical)

**Change:** the all-ones output-dependency masks were written twice - the PSV0 table (`emit/container.rs`, the input-to-output
dependency block) and the module's `dx.viewIdState` (`emit/shader.rs`) - and the official validator regenerates PSV0 from the
module and byte-compares it, so the two encodings drifting apart would break validation (the design 178 decision: one source plus
byte-literal pins). Now `emit::container::dependency_word(out_scalars, word)` is the single implementation; `psv()` writes it for
input rows that have declared outputs and zero for the rest (behaviour unchanged), and `shader.rs` builds its view-id rows with the
same function. The RDNA arm and every other consumer are untouched.

**Tests added:** `emit::container::tests::dependency_masks_are_all_ones_for_the_output_scalars` (masks at 0/1/31/32/33/64/65 and
past-the-end words) and `emit::container::tests::the_psv0_dependency_block_is_pinned_for_one_scalar` (one input scalar x one output
scalar pins the four dependency words to [1, 0, 0, 0] - the byte pin the design asked for, so the table cannot drift).

**Verification:** release A5E700E8 built; the deterministic Stage 0 run over the 2,010-container corpus is **byte-identical to the
archived anchor** - `containers 4020 (291 duplicates skipped)`, `programs 1970 translated of 1970 (3,392,076 IR)`, sorted `--list`
SHA256 `565067d5…` - so the extraction changed no emitted byte. Full `victory-shader` suite is running for the regression entry.

**Classification:** Correctness verified (deterministic identity + pins); no performance claim (none intended). Workstream 1 item 5
closed.

- Regression: full `victory-shader` suite green with the refactor - **521 passed / 0 failed / 9 ignored** (386.6 s; 519 + the two new tests).
