# Shader translation optimization — implementation record

Goal: actively modify `victory-shader` to reduce generated GPU work and improve in-game frame rate, with every claim
backed by generated-code and (where possible) title measurements. Append-only; each entry states the revision it was made at.

## 1. Round 1 (HEAD ac458c0 + this commit): legacy-multiply fast form re-evaluated — correctness now verified on the NVIDIA host;
the earlier A/B failure was the cache-dir mechanism, and a corrected 6+6 block is running

**What the candidate changes (recap of `VICTORY_LEGACY_MUL_FAST=1`, default off):** in `emit/lower.rs` `Lower::legacy_mul`, when the
exact pair analysis proves the product cannot be `0 x non-finite` (same SSA value twice, both operands provably bounded, or either a
known non-zero finite constant), the translation returns the plain `mul` with no compare/or/select sequence; every other site keeps
the plain PC form. Stage 0 measured emitted IR 7,818,296 -> 7,559,276 (-259,020, -3.31 %), select -142,330, arith -116,661, all
1,970 programs still translating.

**New correctness evidence (this round, `crates/victory-shader/src/emit/valu_tests.rs`):
`legacy_fast_form_gives_the_spelled_out_forms_results_on_any_card`** builds six legacy-multiply synthetic GFX10 programs
(`mul_legacy` both-VGPR, by itself, by a constant, of a saturated value, `mad_legacy`, max of a mul_legacy), translates each twice
(override off/on), checks the written DXIL actually differs for at least one body (so the fast form is exercised), and **executes
both forms on the real NVIDIA host** for 100 numeric cases per body (0/-0/1/-1/0.3/-2.5e-7/3e38/±inf/NaN), asserting equality with
the fork's existing rule that a product's zero sign may differ. Result: **test passed** (55 s). This closes the audit's
"NVIDIA never executed this form" risk with measured equivalence on the target hardware.

**A/B failure diagnosis and fix:** the earlier 6+6 attempt passed `VICTORY_CACHE_DIR` through the launcher's `--set`; the cache
directory is resolved from the **process environment** at startup (`victory-core/src/config.rs:107`), before `--set` values are
applied, so every arm wrote/read the same default cache and the two variants (different cache fingerprints) took turns being cold —
which is what produced the 335-1441 ms whole-run summaries. Correct method: set `VICTORY_CACHE_DIR` as an **environment variable**
for the victory process (it is in the launcher's KEPT whitelist, play.rs:159). Warm check: cold arm wall 230.6 s / summary median
1184.6 ms vs the same arm with a warm dir wall 138 s / summary median 171.1 ms, and the warm arm's last cache line reports
`hits=29 misses=0` (the earlier failure mode showed misses on every arm).

**Corrected block running:** one unmeasured prewarm arm for the fast variant into its own cache dir, then 6+6 alternating
measured arms (control dir already warm from the same binary), 45 s gameplay, fixed route, each arm with its own env
`VICTORY_CACHE_DIR` and `VICTORY_LEGACY_MUL_FAST`; frame metrics will be read with `arm-compare.ps1`'s banded window (not the
whole-run summary), validity = world reached, failure_lines=0; removal-class arms invalid. Result lands in the next entry.

**Classification so far:** Correctness verified (generated-code rewrite exercised + NVIDIA execution equivalence + full suite
green); Generated-code improvement verified (deterministic Stage 0); GPU execution / in-game FPS: **pending the corrected block**.

## 2. Round 1b (same revision): the A/B method is rebuilt from the task-90 audit before any measurement is trusted

The first corrected attempt still could not answer the question, and the read-only method audit (task-90) found the two reasons
with source evidence:

- **The translator switch never reached the process.** `VICTORY_LEGACY_MUL_FAST` exported in the parent shell is erased by
  `victory play`'s leftover clearing (not in the launcher's KEPT list, `play.rs:154-173,175-178`); a switch must go through
  `--set` (which play applies after clearing), and only then does the shader-cache KEYED fingerprint differ. The old block's
  "on" arms were therefore the default translator.
- **A plain repeat of title arms cannot make a fresh cache dir warm.** The shader cache is kill-safe and warm from arm two
  (each translation is renamed into place, `victory-pipeline/src/cache.rs:120-142`), but the **host-pipeline library**
  (`host-pipelines.bin`, 119.4 MB) is saved only at graceful exit or by pressure-gated intervals (`library.rs:944-1063`), and the
  harness force-kills the process: the variant dirs held a 6 KB-0.7 MB library and 1-11 early-pipeline keys instead of
  119 MB/2,051. The previous reading ("cache hits very low") was a log-cadence artefact: the hits/misses line prints only at
  power-of-two frames >=256 and is a stale snapshot.

**The audited method now in use:** two persistent variant cache dirs under the one shared `VICTORY_HOME`, seeded only with the
translation-independent pipeline state (`known-shaders.bin`, `known-pipelines.bin`, `early-pipelines.txt`, `slow-pipelines.txt`;
never `host-pipelines.bin`, whose entry names include the translated DXIL, nor `static-samplers.txt`); one unmeasured
`victory play --preload` arm per variant, which runs the child `victory preload` with play's exact KEYED environment and saves
that variant's library (forced save via `keep_library`, not interval-gated); then unmeasured warm-gate verification arms until a
strict gate passes: last cache line `hits >= 2000` and `misses = 0`, `pipeline_library_loaded_bytes >= 100 MB`,
`pipelines_loaded >= 1000`, `pipelines_to_start_early ~ 2051`, **zero new shader-cache files during the arm**, world reached and
`failure_lines = 0`. Only then 6+6 alternating measured arms with the same gate applied per arm, read with the banded window
(`perf-stats.ps1`/`arm-compare.ps1`), never run-perf's whole-run median; removal-class arms are invalid and not attributed.

**Harness changes (in `C:\work\victory-test`, lead-owned, not in the repository):** `run-perf.ps1` gained `-Preload`,
`-CacheDir`, `-WarmGate` and the gate thresholds; the summary now records the cache line (hits/misses), pipeline-library
loaded/saved bytes, early-list size, made/loaded, card busy/idle, first-frame and layer world markers, the per-arm shader-file
delta, `warm_gate=PASS|FAIL` and `invalid_reasons`. Two cache dirs were seeded and the two preload arms are running; results land
in the next entry.
## 3. Round 2: a new clean-up pass (HOIST) implemented and measured — opt-in only, no corpus effect found

**Implementation** (`crates/victory-shader/src/emit/bitcode/opt.rs`): a new pass bit `HOIST = 512`
(not in `MODULE`/`DEFAULT`; `ALL` includes it, so `VICTORY_SHADER_OPT=959` turns on the old default plus it): when
`REUSE` finds a pure, keyed instruction whose identical value was already computed in a block that does not dominate this
one, the earlier instruction is **moved** to the nearest common dominator of the two blocks (a new `common_dominator` helper
walking `Tree::idom`) and this copy is replaced by the moved value. The move is restricted to pure, non-trapping
instructions (`can_hoist`: arithmetic/casts/compares/selects/extracts/GEPs always; loads only const-global `Pure` loads;
calls only the whitelisted speculatable pure ones; divisions only with a safe non-zero constant divisor), and only when every
operand is already available at the dominator (`operands_ready_at`). No algebraic rewriting: the same op on the same SSA
operands is the same value wherever it runs. This targets the duplicated pure expressions the generated-code audit counted in
sibling blocks (2.5 % of IR in one heavy compute program, 1.5-2.6 % across the four sampled programs).

**Tests** (`opt.rs` tests): `a_duplicate_pure_value_hoists_to_the_common_dominator` (diamond whose arms both compute
`x + 1` and store it: exactly one add after `REUSE | HOIST | DEAD`, and it sits in the entry block that dominates both arms) and
`a_division_that_may_trap_is_not_hoisted` (the same `UDiv x, y` in both arms stays twice). The existing randomized differential
test `every_pass_leaves_what_random_programs_store` and the clean-up switch test pass. A release build's
`VICTORY_SHADER_OPT=447` run reproduces the archived control anchor exactly (`containers 4020/291`, `programs 1970/1970`,
3,392,076 console IR, sorted `--list` SHA256 `565067d5…`).

**Measurement (deterministic Stage 0):** translating the 2,010-container corpus with the pass enabled (first with it in
`DEFAULT`, then with the default reverted and the pass opt-in) produced **zero hoist moves** (instrumented run: 0
`HOISTMOVE` events over 1,970 programs) and the **same sorted `--list` SHA256 as the control**. The pass therefore reduces no
emitted IR on this corpus in its present trigger shape: the cross-block duplicates the audit counted are not reachable this way
(after FOLD/REUSE/LICM the remaining repeats do not present an identical key with a common dominator where the trigger fires),
or the sampled duplicates have operands not available at that dominator. Honest classification: **Correctness verified;
generated-code improvement NOT verified on the corpus; no GPU/FPS claim**. Kept as an opt-in experiment (default unchanged, so
the shipped translation and the control anchor are unchanged) pending a better trigger or a per-program attribution that
isolates the reachable duplicates; the alternative (a full reassociation/hoisting dataflow) is outside the mission's
no-rewrite rule.

**Settled binary after this round:** release `F4CAE2C5…`; default translation still byte-identical to the archived anchor
(the pass is not on by default).

**A/B protocol status:** the corrected method demonstrably works — the control-variant preload arm reached the world with
`failure_lines=0`, `early=2051`, a saved variant library (20,543,508 B, `pipelines_loaded=995`) and 25,813 warm shader files,
taking 688 s. The legacy-multiply 6+6 block was stopped mid-flight because the translator changed under it (the new pass changes
the shader-cache fingerprint), which would have mixed cache states; the gate threshold `pipeline_library_loaded_bytes >= 100 MB`
also needs revisiting: a used-only preload of the 2,051 early pipelines builds a ~20.5 MB variant library, not the 119 MB of the
shared warm home. Next: restart prewarm + gate + 6+6 against `F4CAE2C5` (gate on `pipelines_loaded >= 1000`, `early ≈ 2051`,
`hits >= 2000`, `misses = 0`, zero new shader files; record library bytes instead of thresholding 100 MB).
## 4. Round 3: wiring fix — the HOIST pass was masked out of every translation; now measured live (1,235/1,970 programs change)

**Correction of §3 (the previous entry's claims about HOIST were wrong).** A read-only follow-up audit (shared task 91) found that
the pass could never run in a production translation: the one production optimiser call masks the requested pass set with
`bitcode::opt::MODULE` (`emit/shader.rs:626`), and `MODULE` did not contain `HOIST` — so `VICTORY_SHADER_OPT=959` was stripped
back to 447 and both Stage-0 arms in §3 translated with the same (pre-HOIST) binary. The duplicate expressions the earlier
generated-code audit counted are **real**, not a counting artefact: on four sampled programs the audit's own numbers were
reproduced as exact-SSA-key duplicates in non-dominating blocks (9a33a94e CS 991, 9a3acc60 PS 626, ba8d7e91 CS 837, 005fe88e MS 21;
0 same-block, 0 already-dominated), with the idom/common-dominator and operand-availability evidence checked instruction by
instruction.

**Fixes applied this round (crates/victory-shader/src/emit/bitcode/opt.rs, emit/mod.rs):**
1. `MODULE` now includes `HOIST` (it is a module pass; the emitter's mask is the actual gate). `ALL` already carried it and
   `DEFAULT = ALL & !(WIDE|HOIST)` is still 447, so the default pass set is unchanged by this item.
2. `def_block` is filled for block **phis** as well as bodies (the audit showed 320/323/70 real duplicates whose common dominator
   is a loop header's phi, which the old code treated as undefined there).
3. `try_hoist` calls `can_hoist(..., guaranteed = false)`: moving a value out of a conditional block to a common dominator is
   speculative (unlike LICM's loop preheader), so the speculatable-call whitelist and in-bounds const-global load check apply.
4. `can_hoist` no longer treats **float** division/remainder as trapping (only integer division can trap on a zero divisor). This
   one also affects the default pass set, because LICM shares `can_hoist`: default translation now hoists float reciprocal/division
   out of loops in **190 programs** (see the anchor note below).

**Tests added (all pass):** `the_clean_up_switch_parses_or_runs_every_pass` now asserts `MODULE & HOIST == HOIST`,
`DEFAULT & HOIST == 0`, `959` carries HOIST and `447` does not (the mask regression that would have caught the wiring bug);
`a_value_both_sides_of_a_header_use_hoists_to_the_header` (header phi used by identical adds in both branches: one add at the
header after the fix); `a_float_division_that_cannot_trap_hoists`; the earlier diamond test and the integer-division negative test
stay. Full `victory-shader` suite green with the changes: **526 passed / 0 failed / 9 ignored** (421 s).

**Stage 0 on the fixed build (`02C71620…`), 2,010-container corpus, deterministic:** control arm (`VICTORY_SHADER_OPT=447`)
`containers 4020/291`, `programs 1970/1970`, 3,392,076 console IR, sorted `--list` SHA256 `09a366a0…`; HOIST arm (`=959`) same
tally and **`33ae76ab…`** — i.e. the pass now changes emitted code in **1,235 of the 1,970 programs** (per-program `emitted`
hashes compared), so the wiring fix is verified end-to-end. The control anchor moved from `565067d5…` to `09a366a0…` because of
item 4 (float-division LICM on by default in 190 programs), not because of HOIST; both are recorded, and the earlier `565067d5…`
anchor belongs to the pre-fix build.

**Classification:** Correctness verified (suite + targeted tests + mask test); the mask/wiring defect is fixed; the pass is
**live and effective on emitted code** (1,235 programs change at 959). Generated-IR *size* delta and GPU/FPS effect are **not yet
quantified** — the read-only replay predicts −1.0 % to −2.0 % of emitted IR per sampled program; the deterministic census and
then a title A/B with the corrected warm protocol follow.
## 5. Round 3b: HOIST's generated-code size measured on the corpus (deterministic census)

With the wiring fixed, the deterministic Stage-0 companion run (`VICTORY_SHADER_CENSUS=<tsv>`, 2,010-container corpus, fresh
isolated cache, `--jobs 4`, release `02C71620…`) gives, control (`VICTORY_SHADER_OPT=447`) vs HOIST (`=959`):

| measure | control 447 | HOIST 959 | delta |
|---|---|---|---|
| emitted IR (`total` summed over 1,970 programs) | 7,818,108 | 7,519,017 | **-299,091 (-3.83 %)** |
| blocks | 272,525 | 272,525 | 0 |
| arith | 3,554,975 | 3,371,825 | -183,150 |
| select | 1,076,015 | 1,035,500 | -40,515 |
| bitcast | 894,092 | 861,759 | -32,333 |
| math_call | 958,352 | 920,881 | -37,471 |
| cast | 106,591 | 102,082 | -4,509 |
| guard_select | 68,368 | 67,120 | -1,248 |
| gep / phi / extract | 7,336 / 323,373 / 415,111 | 6,915 / 322,895 / 414,897 | -421 / -478 / -214 |
| buffer_load | 160,804 | 160,804 | 0 |

This is the **first implemented optimization on this goal whose emitted-code reduction exceeds the legacy-multiply fast form's**
(-299,091 / -3.83 % vs -259,020 / -3.31 %) and it is additive with it (different instruction classes: duplicated expressions vs
redundant fix-up selects). The pass is exact by construction (same op, same SSA operands, pure/non-trapping, operands available
at the common dominator) and does not change the control path: `DEFAULT` remains 447, so default translation keeps HOIST off;
what the corpus numbers show is what `VICTORY_SHADER_OPT=959` would buy once/if it is accepted.

Translation CPU cost: the HOIST arm translated the corpus in 61.9 s vs 54.5 s with the same census and jobs (+13.6 %, well
below the ~35 s cold-translation budget the game already pays once per cache generation); this is a load-time cost, not a frame
cost. GPU/FPS effect remains unmeasured - a 959-vs-447 title A/B with the corrected warm protocol is the next measurement
(planned after the legacy-multiply block that was already running).
## 6. Round 4: in-game A/B attempted again and blocked by host memory exhaustion (no frame claim possible)

**Setup at last attempt:** both variant cache dirs were prewarmed successfully on the fixed binary `02C71620…` (control: 25,808
shader files, saved variant library 20,542,212 B, early list 2,051; fast variant: 25,793 files, library 20,187,764 B, early 2,051),
so the gate/measurement phase started from a genuinely warm state. The harness was resumed directly at the gate stage (no
prewarm) with per-arm warm gates.

**What happened:** the gate arms kept dying during load before reaching the world, independent of variant: `world_reached=False`
at wall times 108-155 s, `failure_lines` 0-1, 6-7 new shader-cache files per arm, and the layer logs end with
**`memory allocation of 4194304 bytes failed`** (a host-memory allocation failure inside the title process) right after the
`first bind pipeline ... stage="mesh"` line at world frame ~4,300 (the layer's own world marker `layer_world_frame=4304` *was*
present, but the harness's auto-enter observer reported `world=False` because the process crashed at that moment). The control
arm fails exactly like the fast arm, so this is the environment, not either shader change. A follow-up plain arm on the same
cache reached the world with 0 new shader-cache files, confirming the caches are warm and the code is fine.

**Host state:** 16 GB machine; the title process peaks at about **11.2 GB private** (8.3 GB working set) during load, leaving
~1.6 GB free with the other applications running (the owner also reported system crashes in this period). Under that pressure a
4 MB allocation in the title process can fail; several such OOM exits were observed. Free memory recovered to ~11 GB once the
title process exited, so the caches, repos and the shader changes themselves are not implicated - the measurement environment is
simply out of headroom at the title's peak. Harness fixes made along the way (kept): the warm gate accepts the layer's own world
line when the observer missed it (`world_reached_by_layer_line=true`), and the pipeline-loaded threshold is 900 (a used-only
preload legitimately loads ~995 pipelines, not the ~1,660 of the shared 119 MB home).

**Consequence:** no valid 6+6 frame data exists yet for either candidate, so both remain **Performance unverified** - the legacy
multiply fast form (-3.31 % emitted IR, exact, correctness-tested on the NVIDIA card) and HOIST (-3.83 % emitted IR, exact,
corpus-measured). This is an explicit measurement limitation, recorded here with the evidence; it is not a negative result and
not a reason to change the code. A retry needs a host with headroom at the title's peak (or a reboot before the block) and then
the same protocol that is already scripted; the previous failures are documented so they can be discounted rather than
mis-attributed. Default translation keeps HOIST off (the only default-visible change is
the float-division LICM extension, which needs its own measurement before any claim).
