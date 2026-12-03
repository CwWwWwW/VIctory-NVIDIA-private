# Report B — Shader and Pipeline Performance Research

Revision of record: start `2605d7d`, final `73db588` + this report's commit, branch `feat/pc-native-memory`. Inputs (all read-only
at start, then lead-verified): task-86 shader-translation audit, task-87 pipeline audit (+ its independent verifier), task-88
benchmark/regression audit. Hardware: RTX 5050 Laptop 8 GB-class, 16 GB host, Windows 11; test harness
`C:\work\victory-test` (`run-perf.ps1`, `perf-stats.ps1`, `arm-compare.ps1`, `e2e-check.ps1`); workload: title at 120 fps cap,
45-120 s gameplay windows, fixed route `5-10:W,10-12:L,12-18:W`. **This report never mixes GDKX correctness results into a
performance claim.**

## 1. Paths investigated (verified against the source, not names)

**Shader translation (runtime):** first pipeline use -> `pipeline::Shader::translated()` (`pipeline.rs:168`) ->
`pipeline::translate()` (254-314: container parse, native programs, `shader_cache::host_shader` 266, store/writes/table
classification, mesh link) -> disk cache keyed on converter id + version + build fingerprint + container bytes ->
`emit::translate` (`emit/mod.rs:584`) -> `translate_plain` (container parse, `spill::build`, `structure`, `resource::track`,
`io::raise`, `emit`) -> `lower::lower` -> `Shader::finish` -> DXBC parts. **PSO bytecode is the emitted DXIL directly**
(`pipeline/host.rs:667-675, 689, 927`); no DXC/LLVM recompile of title shaders. Mesh programs over the output budget re-translate
at PSO time (`host.rs:749-790`). Always-run passes: spill/structure/track/raise/lower, then the custom IR clean-up (one dominator
walk + up to 4 fixed-point rounds; FOLD/REUSE/FACTS/LOADS/LICM/BARRIERS/DEAD/FIRST, `opt.rs:54-88,456-481`). Skipped: dxil
validator, D3D12 probe, censuses, dumps, and any post-write optimizer. No dead IR pass was found (each MODULE bit changes output).

**Pipeline:** title creates pipeline objects only (`pipeline.rs::create_*`), registering work (`make::adopt/early`, `known::note`);
the first draw/dispatch asks `pipeline::host_pipeline` -> `make::ready` -> 8 workers -> `Pending::make` ->
`HostPipeline::new` (root signature `host.rs:1321-1402`, PSO desc, shader translations) -> single cache funnel
`library::pipeline()` with name = BLAKE3(kind + root-sig blob + stage DXIL + graphics state + static-sampler places);
`ID3D12PipelineLibrary1` load or compile-on-miss under a memory permit. Failures: memory-deferred compiles retried, draws
dropped meanwhile; caps retry without library; static-sampler pipelines deliberately not loaded/stored; loose 0x1c8/0x218
`E_NOTIMPL`.

## 2. Identified bottlenecks and evidence

**Generated code (1,970 programs after 40 duplicate-code containers; census, static IR):** console 3,392,076 IR -> emitted
9,866,112 IR = 2.91x (VS 2.28x, PS 2.40x, MS 2.61x, CS 3.69x). Mix: arith 41.3 %, select 18.0 %, bitcast 14.5 %, math_call
10.9 %, guard_select 4.6 %, buffer_load 161,834. Clean-up is worth -6,841,562 IR (-40.9 %); per-pass static savings DEAD
2,239,014 / REUSE 1,977,774 / FOLD 1,438,044 / LOADS 157,665 / FACTS 127,362 / LICM 13,888 / BARRIERS 31 (piggybacks on the
shared merge walk). **Largest inflation:** 8 wave64 compute programs = 1,139,422 IR = 11.55 % of all emitted code at 8.98x
console IR, from per-VGPR guarded writes (one select each + boolean materialization) - a real-control-flow reconvergence
problem, no <=30-line fix; recorded as a future proposal pending evidence that those programs are hot each frame. WIDE
lowering (opt bit 64, off) = -91,870 IR (-0.93 %), buffer_load -40.0 %; the earlier 'no gain' record predates the current
pass set. RDNA-only float forms all-on = -2.27 % but not portable. Translation CPU: ~35 s wall at -j8 for 1,970 programs
(noisy under shared load), ~28 % in clean-up; saved-run runtime translation 2,489 ms summed, 40 masked `-mask` twins, cache
hits <1 ms each.

**Pipeline:** in 12 newest warm runs: made 337-398, loaded 1,658-1,663, started_early 3,836-3,843, prefetch wanted
2,051/described 1,988/started 1,286-1,287 in 1,483-1,943 ms, library 119,418,584 B, book 93,567/19,106, 8 workers.
**~98.5 % of host-PSO work (1,992 of 2,021 constructions) happens in a ~3 s burst ~86 s before the world**, ~4.0-4.4 s worker
CPU (loads ~1 ms, compiles ~7 ms), none on title threads; prefetch describe 1.5 s; total pipeline thread time ~10-13 s/run.
First-use waits: diagnostics runs show 'waiting for pipelines' 0.0 ms/frame in 17-19 of 20-22 windows; maxima 375.5 ms/frame
over 12 frames tied to memory-pressure-deferred compiles (9 put-offs), not compile throughput; the ship binary lacks that line,
so steady-state ~0 is inferred from the equivalent diagnostics runs. Cache value is large: 12-02 runs with a 2.46 MB library
waited 264.6-402.4 ms/frame mean (max 1,001-1,144) for pipelines; the warm 119 MB library removes that class. **One real in-run
waste:** no library save occurs in the 12 current runs (pressure-gated 600 s interval; the harness force-kill skips the
graceful-end save), so each run re-creates 337-398 PSOs (17-20 %) earlier runs had made; a control run saved 22.7 s after
pressure cleared, so the path works. The gameplay cost itself is elsewhere (CPU prepare/copies and GPU occupancy), as recorded
in the A-F workstream; pipeline work is a loading-phase, background, bounded cost.

**Measurement quality (task-88):** frame_times is a 1 s window (median 7-8 samples in the heavy world; p95/p99 near
small-sample maxima); the 5 s fps line's numbers are a 1 s block; read-stat/send-census lines divide a 5 s sum by 1 s frames
(~5x divisor trap, not applicable to the relay line); the card clock line is the sound GPU-bound indicator; on-the-GPU is a
sum of waits, not GPU-bound evidence. Banded 120 s MDE ~2x; finer 8+8 paired detects ~15-20 % frame effects, so <15 % frame
gains cannot be claimed with this harness. Device-removal class is OPEN and window-dependent (16.5 % of saved runs; 3/12 in
one recent block) - such arms are invalid evidence, not an object to attribute. Load-to-world spread 52.0-57.9 s across 12 warm
arms. A translator change always cold-starts the cache (fingerprint = victory-shader sources + Cargo.lock + toolchain +
shader_cache.rs), so warm A/B must pre-warm explicitly.

## 3. Changes actually made

**1. Host-neutral legacy-multiply fast form — `VICTORY_LEGACY_MUL_FAST=1`, default off**
(`crates/victory-shader/src/emit/lower.rs`, `Lower::legacy_mul`; plus `legacy_mul_fast_any()` and the switch added to
`victory-gpu/src/shader_cache.rs` KEYED 45->46). When on and the exact pair analysis proves the product cannot be `0 x
non-finite` (same SSA value, both operands provably bounded, or either a known non-zero finite constant), the translation
returns the plain `mul` with no select; every other site keeps the plain PC form (the RDNA arm's console helpers are
untouched - an earlier arrangement that routed non-skip sites through them measured net ~0 and was corrected before recording).
Differential test `emit::diff_tests::float_semantics_are_the_consoles` now re-translates and dispatches the console-semantics
program with the override on and asserts identical results; this machine lacks the console toolchain, so that test skips here
(the KEYED test passes).

**2. PSV0 single source of truth (Workstream 1, correctness-only)** — `emit::container::dependency_word` shared by the PSV0
table and `dx.viewIdState`, plus two tests; deterministic identity verified (details in Report A §3.6).

## 4. Baseline versus optimized measurements

**Legacy-multiply fast form:** deterministic Stage 0 over the 2,010-container corpus (control sorted `--list` SHA256
`565067d5…` = anchor; test `0597eea0…`): emitted IR **7,818,296 -> 7,559,276 (-259,020 = -3.31 %)**; select 1,076,021 ->
933,691 (-142,330), arith 3,555,152 -> 3,438,491 (-116,661), math_call -28, bitcast -1, guard_select/buffer_load unchanged;
all 1,970 programs still translate; no refusals. Translation wall time 25.9 s -> 24.8 s in the same conditions (within noise).
**Title A/B: no valid result.** A 6+6 alternating block with per-variant `VICTORY_CACHE_DIR` was stopped after 8 arms: the
cache manipulation did not yield a reliably warm state for both variants (later arms still showed very low hits; whole-run
summaries 335-1441 ms/1.6-3 fps where cold in-run translation dominates the summary metric, which the bench audit already
rules out as an A/B metric), and 4 of 8 arms carried `failure_lines=2` (the OPEN removal class). **No frame or GPU claim is
made.** If prioritized later: prewarm two full homes (one per variant) with unmeasured runs, require `misses ~= 0` on every
measured arm, then 6+6 banded arms.

## 5. Correctness and regression tests

- Project compiles; `victory-shader` suite with the legacy fast form: **519/0/9** (483 s). With the PSV0 refactor:
  **521/0/9** (386.6 s). `victory-gpu` KEYED-switch test passes. Stage 0 identity for the PSV0 refactor is byte-identical.
- The legacy form is exact by construction; the differential test that proves it against the console compiler is env-gated and
  skipped on this machine (no console toolchain) - stated, not hidden.

## 6. RAM / VRAM / startup impact

- Legacy-multiply fast form: no measured memory or startup change (the translation writes slightly different code, same pipeline
  cache shape; the cache re-keys once per translator change, as any translator change does).
- Pipeline findings (not changed): library 119.4 MB mapped + trimmed, shader cache 1.297 GB/29,087 files (81 % byte-identical
  duplicates across generations, disk-only), known book 254.5 MB, early list 67.7 KB/2,051 keys. Candidate C1 (persistence
  freeze) would grow the library to ~143-148 MB and +24-29 MB disk, move 337-398 compiles to loads, and is expected to have
  ~zero frame effect; recorded as opt-in, not shipped.

## 7. Classifications

| Result | Classification |
|---|---|
| Shader/pipeline execution paths traced against source | **Correctness verified** (investigation) |
| Legacy-multiply fast form: exact rewrite, tests, deterministic Stage 0 -3.31 % IR | **Correctness verified / Performance unverified** (keep default off) |
| WIDE lowering (opt bit 64) re-measure then default | **Deferred** (one-line default change; needs warm A/B; -0.93 % IR static) |
| Wave64 guard-select reconvergence | **Deferred as future proposal** (11.55 % of IR in 0.4 % of programs; needs hot-program evidence and a control-flow rewrite - excluded by the no-rewrite rule) |
| Clean-up pass removal | **Rejected** (every pass changes output; no dead pass) |
| Pipeline C1 persistence fix | **Deferred / opt-in** (mechanism real, expected frame effect ~0, save-hazard moderate) |
| Pipeline C2 prefetch cap / C3 saving under pressure / C5 root-sig / C6 duplicate creation | **Rejected** (round-25 isolation, deliberate 600 s gate, no measured cost, no duplicate path) |
| PSV0 single source (WS1) | **Correctness verified** |

## 8. Unverified hypotheses and higher-risk future opportunities

1. The -3.31 % emitted IR may not move GPU time at all (static count != executed work; below the harness's MDE).
2. WIDE lowering (-0.93 % IR, buffer_load -40 %) is exact and cheap to test, but its GPU value is unknown.
3. Wave64 compute reconvergence is the only large generated-code bound found (11.55 % of IR); it needs a control-flow
   restructuring, which this task's rules exclude from implementation - record as a proposal with the measured bound.
4. Pipeline persistence freeze/C1 has a clear mechanism but is loading-phase; value depends on whether warm-start CPU becomes a
   goal.
5. Per-pipeline GPU attribution exists (`VICTORY_CARD_METER_PIPELINES=1`) but was not used for the candidate; a future block
   should combine it with a pre-warmed-home A/B.
