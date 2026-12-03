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
