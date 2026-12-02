# Final verification record: R1-R20 adjudication (same-stage A/B and failure counting)

Read-only drafting note, 2026-12-02 15:41 Asia/Shanghai (final read; the S4 cleanup commit landed while this
record was being written), by `final-adjudicator` (subagent, shared task `task-14`). Repository
`C:\work\victory`, branch `feat/pc-native-memory`, **HEAD `04e9071`** ("S4 residual cleanup executed (design
165)", 15:37:09). Working tree: clean except two untracked research notes (`workstream-completion-audit.md` and
this file). The cleanup commit `04e9071` is part of the adjudicated state: it is committed and its suite is
recorded green (DOCUMENT-SUPPORTED, design 165; not re-run here), a release was built from it at 15:36:58
(108,111,242 B, sha256 `82FAC2D79BCB...`, saved as `C:\work\victory-test\victory-ship-165.exe`), but **no title
run exists on that binary yet**. No build, no title run, no commit, no binary copy was made by this session;
`C:\work\victory-test` and `E:\` were opened read-only. The only file written is this one.

**Evidence labels** (project convention): **EXPERIMENTALLY-VERIFIED** = re-read in a saved run artefact in this
session (summary/log, with run name and line); **SOURCE-CONFIRMED** = read in the committed tree; **DOCUMENT-
SUPPORTED** = the committed record states it (not re-measured here); **INFERRED**; **UNKNOWN**.

**Adjudication basis.** `docs/research/final-ab-plan.md` (ledger R1-R20, counting rules, stage model, failure-
table skeleton) was read first, then the durable records: `docs/pc-native-memory.md` sections 151-164 (S3/S4
records, 156.1/156.2, 158/158.3/158.4, 159/159.2, 161 corrections, 162-164), `docs/pc-native-memory-handoff.md`
rounds 122-158, `docs/research/workstream-completion-audit.md` (its blocker rows), and the saved artefacts.
Every removal claim below was re-derived from the run's `last_err_line=` and the corresponding
`relay: the device was lost before fence value N was reached` line; the per-run layer hash/argv was re-read from
`summary-<run>.txt`/`auto-enter-<run>.log`. The cla-* block's status is stated as of **15:35 local**.

## 0. Stage map used (the plan's model, extended with the two census descendants)

| stage | commit (content) | release binary | diag binary | runs read as this stage |
|---|---|---|---|---|
| **S-F1** | `bb10173` (14:07) | `BD680FF3F807...`, 108,355,947 B (`victory-f1-window.exe`) | - | `q156-f1-1`, `q156-vh-stock-1/2` |
| **S-PROBE** | `5b63119` (14:12) | `78383ABAECD5...`, 108,332,405 B (`victory-probe-fitted.exe`) | `6791B1CB...` 133,933,691 B | `q156-probe-1`, `q156-vh-probe-1/2` |
| **S-CENSUS-a** | `d9c4442` content (14:53) | `8C6AF9531191...`, 108,331,623 B | `69EB2424...` | P-Q1 `fab-*` |
| **S-CENSUS-b** | `bcdf390` content (15:10) | `6587B577EDBD...`, 108,332,919 B | `3107C150EA6F...`, 133,934,424 B | `cap-*`, `census-*`, `cla-*` (and `cap-s42-1` on the fixed diag `6BFC6479...`, 133,868,248 B) |
| **S-165 (cleanup)** | `04e9071` (15:37) | `82FAC2D79BCB...`, 108,111,242 B (`victory-ship-165.exe`) | diag build still owed | **none yet** (the post-cleanup confirmation run is owed) |

**Release-behaviour equivalence across S-PROBE / S-CENSUS-a / S-CENSUS-b** (needed because P-Q1 and the census/cla
runs did not run the literal S-PROBE binary): INFERRED from SOURCE-CONFIRMED diffs. `git diff bb10173..HEAD --
crates/` changes exactly `copystat.rs` (census print), `descriptor/host.rs` (`VICTORY_VIEW_HEAP_CLAMP_FITTED`,
**default off**, commit `5b63119`), `resource.rs` (`targets_census` under
`#[cfg(all(windows, feature = "diagnostics"))]`, `resource.rs:3809-3810`; predicate fix `bcdf390`), and
`shadow.rs`/`host.rs` where the added/changed production items are inside `#[cfg(test)]` blocks (e.g.
`shadow.rs`'s `#[cfg(test)] impl Shadow` at the d9c4442 hunk) or are the diagnostics-bearing format strings.
So for a stock arm (probe unset), S-F1 -> S-CENSUS-b differ by a default-off switch and diagnostics-only code;
the plan itself allows R3's owed runs "at the committed S-PROBE binary with the probe unset, one stage only".
**Caveat that stays on the record:** P-Q1 ran `8C6AF953`, not `BD680FF3` or `78383ABA`; the equivalence is
argued from the diff, not from two runs of one binary.

## 1. Counting rules as applied (and verified)

1. **Removal** = last error line contains `relay: the device was lost before fence value N was reached`
   (0x887A0006); the fence is N. I re-read every removal line (table in section 4) - e.g.
   `run-fab-fs0-1.err.log:13627/13628` (fence 4755), `run-q156-fs0-1.err.log:11122/11123` (3651),
   `run-q156-vh-probe-1.err.log:11236` (4501), `run-q156-up0-2.err.log:14538/14539` (5495).
2. **`failure_lines` is not a removal count** (SOURCE-CONFIRMED, harness): `C:\work\victory-test\run-arm.ps1:74`
   counts four patterns (`E_OUTOFMEMORY|out of memory|device removed|did not close`); :81 stores
   `last_err_line`. Verified counter-example: `ec-fix-3` has `failure_lines=2` but is **not a removal** -
   `run-ec-fix-3.err.log:1779-1780` is `a host command list did not close ... (0x80070057)`, i.e. the invalid
   run the plan excludes. (Same class: `q156-base-2`, `world_reached=False`, loader stall, no error line -
   excluded.)
3. **One removal variant escapes the fence rule** (found in the sweep, not in the plan): three 12-01 old-stage
   runs end in `host GPU device removed after N submissions sent ahead (VICTORY_RELAY=1) ... (0x887A0004)`
   with **no fence**: `s5-sparse-base-r130`, `s5-sparse-oncopy-r139`, `pin-arm-b`. They are device removals
   detected on the relay path, hence not counted by rule 1; all are pre-S-F1 (2026-12-01, old sparse stages)
   and none is in the final windows. The fence-based counts below therefore under-count this variant in
   historical blocks only.
4. **Attribution is per run** (R1): `run-arm.ps1:22-25` records `RUNNER: exe=... size=... sha256=...` and :69
   writes `exe_sha256=` into the summary; the switch argv is in `auto-enter-<run>.log` `ARGS:` (:21).
   Verified: every run in the final blocks carries `exe_sha256=` (first: `q156-f1-1`); the pre-14:07 runs
   (`q156-base-*`, `fs0-*`, `hv-*`, ...) do not and stay DOCUMENT-SUPPORTED + INFERRED.
5. **Memory only in-run** (`memory now: committed ...` / `at the removal: process committed ...`); perfinfo
   never used as arm memory. Verified e.g. `run-q156-f1-1.err.log:13798` committed 15,146 MB, and the
   patched harness's `perfinfo-end-*` files exist only from 14:07.

## 2. Row verdicts

Legend: **MET** = the row's claim is supported by same-stage evidence and the licensed sentence can be written
(quiet-only rows are marked); **PARTLY** = one clause of the row is missing/unproven; **NOT MET** = not
supported (stale, refuted, or the work is not done); **OWED-hot-window** = cannot close without a window in
which a control arm removes.

| # | P | claim (short) | verdict | gate | key evidence |
|---|---|---|---|---|---|
| R1 | P0 | every final-block run attributed; removals counted correctly | **MET** | Q | `run-arm.ps1:22-25,69,74,81`; all post-14:07 summaries carry `exe_sha256=`; `ec-fix-3` proves the failure_lines trap |
| R2 | P0 | descriptor/non-record class is capped-heap index aliasing; probe removes it | **NOT MET (refuted)** | H+D+B | `q156-vh-probe-1` removed fence 4501 after its clamp line fired; `q156-vh-stock-1/2` clean; pair 2 both clean; class OPEN |
| R3 | P0 | S-F1 shipping defaults run clean with expected figures | **MET (quiet-only)** | Q | `q156-f1-1` (windows=3, 15,146 MB, pieces 3,394/210 MB, 0 misses, 0 fell back, arena 80 MB of 4096/0 shared); `fab-def-1/2`, `fab-dense-1/2` |
| R4 | P0 | F1 window fix: windows 2-3; `ARENA_ONE=0` control unchanged | **MET (quiet-only)** | Q | `fab-def-1/2` windows 2/3; `fab-arena0-1` windows=2, 6 pages/80 MB of 4096/0 shared; unit pin in design 159 |
| R5 | P1 | three clamp rules default-ON are backstopped at the final stage | **OWED-hot-window** | H | only pre-S-F1 evidence (design 153: fixed 0/12 valid vs controls 3/7); no `fab-clamp-*` run exists |
| R6 | P1 | S4.2-fixed vs old S4.2 discrimination | **OWED-hot-window** | H | 16 clean runs in the fixed-stage blocks (`s42e` 6, `s42f` 4, `s42g` 6, all arms), 0 fixed-arm removals; old 3/7 (`s42b-new-2` 8298, `s42c-new-2` 4542, `s42d-new-3` 8187); no same-stage block |
| R7 | P1 | S4.2 acceptance / title-only sends, figures right | **MET (quiet-only)** | Q | `q156-f1-1` dense 0/0, pieces 210 MB/368 copies, 0 misses, 0 fell back; audits: no dense-mirror send path |
| R8 | P1 | unmapped-send fix never zero-fills unmapped pages | **PARTLY** | Q(a)+H(b) | warning fires in 4 runs incl. default `fab-def-1:9636` (793,296 B/13 chunks); `VICTORY_SEND_UNMAPPED=0` control never run -> causality UNKNOWN |
| R9 | P2 | S4.1 one-buffer arenas default-ON, no added removals | **MET (quiet-only)** | Q | `fab-arena0-1` (15,814 MB, 6 pages/80 MB of 4096/0 shared) vs `fab-def-1/2`; earlier `s41/c41` 0/2 vs 0/2 |
| R10 | P2 | S3 sparse pre-state default vs dense at the final stage | **MET (quiet-only)** | Q | `fab-def-1/2` pieces 3,213/3,266 (200/204 MB), 0 misses; `fab-dense-1/2` 0 pieces + 267/266 MB dense sides |
| R11 | P3 | 156.1 row 1: keep `PRE_STATE_FILE_MB` 12,288 | **MET** (caveat) | Q | re-measured with patched harness: `fab-fs0-1` removed 4755 at 15,705 MB; `fab-fs0-2` clean 15,501; defaults 15,770/15,095; arm NOT shown causal (design 164) |
| R12 | P3 | row 2: keep `ALLOCATOR_TRIM` 5 s | **MET** | - | `q156-trim0-1/2` 15,179/15,150 MB, allocators 0+0; heavy `q156-hv-trim0-1` 15,570 vs baseline 16,104/15,664 |
| R13 | P3 | row 3: keep `UPLOAD_POOL_MB` 128 | **MET** | - | `q156-up0-1/2` 15,936/15,544, staging 680/766 vs 805/923; heavy 15,663; `q156-up0-2` removal 5495 = window |
| R14 | P3 | row 4: keep `BUFFER_POOL` off (small host) | **MET** | - | `q156-buf1-1/2` 16,751/16,802 MB, shared 2,975/2,989 vs 1,979/2,055; defaults' allocators 2,405+295 / 1,628+180 |
| R15 | P3 | rows 5-7: caps 4,096/4,096/4,096 stand (none binds) | **MET** | - | `q156-mro2-1` 191 MB of 2048/0 refused; `q156-win0-1` CPU-mapped 4,659 vs 5,197, shared 3,255 vs 1,979; `q156-arena1g-1` "at most 1024", 80 MB used |
| R16 | P4 | row 8: small-host classification matches the host | **PARTLY (X)** | X | SOURCE-CONFIRMED thresholds + observational host figures (physical_total_mb=15,662; shared budget 7,183 MB); no arm possible on this host |
| R17 | P4 | 156.2 eviction A/B (census falls, no removal rise) | **NOT MET (superseded)** | H+B | never run; 156.2 closed on evidence: `census-1` 0 candidates/18 superseded 57 MB; `census-heavy-1` 0/11 superseded 47 MB; no mechanism landed |
| R18 | P4 | 148 declaration-refill A/B (or written waiver) | **NOT MET** | Q | `decl-3`: 67,878 passes, 349 earlier-flight pieces, 1 (292 B) differing, clean; A/B never run and no waiver written; the `VICTORY_SPARSE_DECL_REFILL` control survives the cleanup commit |
| R19 | P5 | "shipping default has 0 removals" aggregate | **NOT MET** | H+D | default-shape runs since S-F1: 8 runs / 5 windows, 0 removals, but no same-stage control removed; R2 refuted, R5/R6 unrun; only a scoped sentence is licensed |
| R20 | P5 | cleanup F2-F8 + test items + one default run | **PARTLY** | Q | cleanup committed `04e9071` (+122/-441, 6 files), F2/F4/F6/F7/F8 in, F3 documented; suite recorded green (design 165, DOCUMENT-SUPPORTED); **post-cleanup default confirmation run still owed** (no title run on `82FAC2D7`) |

### 2.1 Row detail - what each verdict rests on, and the exact gap

**R1 - MET.** Harness SOURCE-CONFIRMED (`run-arm.ps1:22-25,69,74,81`). EXPERIMENTALLY-VERIFIED: every final-block
summary from `q156-f1-1` (14:09) to `cla-def-2` (15:34) has `exe_sha256=` and every arm's switch argv is in its
`auto-enter-<run>.log` (e.g. `fab-dense-1` `--set VICTORY_PRE_STATE=full`, `q156-vh-probe-1` `--set
VICTORY_VIEW_HEAP_CLAMP_FITTED=1`, `cla-fs0-1` the ring/source-check/echo-stats set plus
`VICTORY_PRE_STATE_FILE_MB=0`). Removals were re-confirmed one by one at the fence line (section 4), and the
two counter-examples of `failure_lines` usage are named (`ec-fix-3` invalid; relay-path variant). *Licensed:*
"final-block runs are attributable and removals are counted from the fence line, not from failure_lines."
*Not licensed:* attribution of pre-14:07 runs (no per-run hash).

**R2 - NOT MET (refuted).** `q156-vh-stock-1` (stock `BD680FF3`, no env) clean; `q156-vh-probe-1` (probe
`78383ABA` + `VICTORY_VIEW_HEAP_CLAMP_FITTED=1`) **removed at fence 4501** (0x887A0006) at 13,381 MB committed
(`run-q156-vh-probe-1.err.log:11136, :11236`), and the probe's own clamp line had fired before that
(`:263-264`: `view heap handles clamp to the fitted title slot ... fitted=737855 null=999999`). Pair 2
(`q156-vh-probe-2`, `q156-vh-stock-2`) was clean in both arms. The same-window diagnostics capture
(`cap-s42-1`, `6BFC6479` diag, design-158 env) ran clean, so no capture exists. *Licensed:* "candidate 1
(capped-heap index aliasing into `[fitted,null)`) is rejected as a prevention; the class's mechanism is
UNKNOWN and the descriptor/non-record removal class stays OPEN." *Not licensed:* the class is index aliasing;
the probe helps; any zero-removal statement. *Gaps:* the planned 4+4 A/B ran 2+2; the stock arm was the S-F1
binary rather than the probe binary with the switch unset (only the default-off probe code differs per the
stage-map diff, so the refutation stands, but the A/B was not the plan's literal same-binary form); the
class capture in a window where the **stock** arm removes is still owed (plan P-CAP).

**R3 - MET (quiet-only).** S-F1 `q156-f1-1`: `exe_sha256=BD680FF3...`, world reached, `failure_lines=0`,
committed 15,146 MB, arena line `5 pages (0 MB) in 1 arenas (80 MB on the card of at most 4096, 0 MB in shared
memory)` with `3 windows` (run err log; summary `placement_lines`/`frame_lines`), pieces 3,394/210 MB in 368
copies, 0 misses, 0 fell back whole, dense sides 0/0. P-Q1 defaults `fab-def-1/2`: 15,770/15,095 MB, pieces
3,213/3,266 in 320/316 copies, 200/204 MB, 0 misses; `fab-dense-1/2` (`VICTORY_PRE_STATE=full`): 0 sparse
pieces, 267/266 MB dense file-backed sides, 422/431 whole fallbacks (the dense shape), 15,659/15,383 MB. All
world reached, 0 failure lines. *Licensed:* "the shipping defaults ran clean in the prespecified quiet shape on
one stage and reported the documented figures." *Not licensed:* hot-window cleanliness; a no-removal claim for
the shipping default (a control arm in these very blocks - `fab-fs0-1` - removed, and the earlier quiet
block's `fs0`/`up0` arms removed in the same day).

**R4 - MET (quiet-only).** The F1 run-level signature: `q156-f1-1` windows=3; `fab-def-1/2` windows 2/3
(arena 6/5 pages, 80 MB of 4096, 0 shared, 17-18 reads/frame); control `fab-arena0-1`
(`VICTORY_ARENA_ONE=0`) windows=2, arena line "6 pages ... 80 MB on the card of at most 4096, 0 MB in shared",
committed 15,814 MB; no removal in any of them and no "past a copy spanning"/mixed-address text in **any**
post-14:00 err log (sweep, 22 logs). CAVEAT carried from the plan: release builds compile out the F1
`debug_assert`, so absence of assertion text is not evidence; the counter and the arena figures are. *Licensed:*
"the window class engages (2-3 windows) and the figures/classes are unchanged by the F1 fix; the two-sided
control path is behaviourally comparable."

**R5 - OWED-hot-window.** No same-stage block exists; `fab-clamp-*` was never run. Historical (pre-S-F1,
DOCUMENT-SUPPORTED + re-read summaries): EA ctl 2/2 removed (fences 5867, 2567) vs fix 0/2; EC ctl 1/3 (3396)
vs fix 0/3 valid; V1 old 2/2 (2320, 6060) vs new 0/2; WC old 1/3 (4456) vs fix 0/3; RB old 2/3 (6910, 5933)
vs fix 0/3; W2 0/2 vs 0/2 (cool). *Not licensed:* "the three clamp rules are confirmed on the final stage."
*Gap:* P-H2 (default vs `VICTORY_INDIRECT_EMPTY_ABSURD=0`, 4+4 interleaved, dense canary, stop rules, two
windows for "residual closed").

**R6 - OWED-hot-window.** Fixed-stage record: 16 clean runs across all arms, 0 fixed-arm removals (`s42e` 6:
old/fixed/parent x2; `s42f` 4: 2 pairs; `s42g` 6: 3 pairs, all re-read: `world_reached=True`,
`failure_lines=0`); old-S4.2
historical removals 3/7 (`s42b-new-2` 8298, `s42c-new-2` 4542, `s42d-new-3` 8187), parent S4.1 1/7
(`s42b-parent-1` 3706). *Not licensed:* "the round-137 fix lowers the removal rate" - the one missing
observation is a window where the old binary removes while the fixed binary stays clean (P-H3, hash-verified
swap of the saved binaries).

**R7 - MET (quiet-only).** S4.2 acceptance figures at the current stage: dense CPU sides `shared 0 MB, private
0 MB` plus file-backed pre-state (the documented holder), pieces 200-218 MB, 0 misses, `0 fell back whole`,
no SEND_UNMAPPED warning in the `fab-dense` arms, no removal. The eager mirror/dense send path is absent
(SOURCE-CONFIRMED by the s4-residual and test-invariant audits; the removed switch names have 0 hits). CAVEAT
recorded as planned: the lazy dense H4 fallback's title-run reachability is UNKNOWN - only deterministic tests
exercise it; this was declared non-blocking. *Licensed:* "S4.2's shipping shape reports the figures the fix
claims; no dense-mirror send path survives."

**R8 - PARTLY.** Mechanism engagement is on file and is deterministic: `title sends left out 793296 bytes in 13
64 KiB chunks whose source pages were not mapped (VICTORY_SEND_UNMAPPED)` in
`run-q156-hv-fs0-1.err.log:8944`, `run-q156-hv-up0-1.err.log:9039`, `run-q156-probe-1.err.log:7172`, and -
new since the plan - a **default** run `run-fab-def-1.err.log:9636` (same 793,296 B/13 chunks), all world
reached and clean. The plan's cheap sub-row (a) asked for an S-F1 heavy default; what exists is a default-arm
engagement on the later S-CENSUS-a stage plus the two fixed-stage heavy switch arms - mechanism engagement is
settled, the named stage is not. *Not licensed:* the causal claim "the fix removes a fatal class" - the `VICTORY_SEND_UNMAPPED=0` control has never run (P-H4);
without it the causality stays UNKNOWN. *Gap:* 2 control runs in a hot window, or a written UNKNOWN.

**R9 - MET (quiet-only).** `fab-arena0-1` (`VICTORY_ARENA_ONE=0`): committed 15,814 MB, pieces 3,382/211 MB in
367 copies, 0 misses, dense sides 291 MB, arena "80 MB on the card of at most 4096, 0 MB in shared", windows=2;
defaults `fab-def-1/2` 15,770/15,095 MB with the same arena classes and no removal. The earlier `s41-off-1/2`
0/2 vs `s41-on-1/2` 0/2 and `c41-def-1/2`, `c41-off-1` 0/2 are the historical record. *Licensed:* "the one-
buffer default and the two-sided control are behaviourally comparable; the default adds no recorded removal."

**R10 - MET (quiet-only).** Same-stage sparse/dense pair: `fab-def-1/2` (default sparse) pieces 3,213/3,266
(200/204 MB) in 320/316 copies, 0 misses, file-backed dense sides 200/204 MB *reported as offered* (the printed
"file-backed" figure counts the sparse pieces, design 164); `fab-dense-1/2` (`VICTORY_PRE_STATE=full`) 0
sparse pieces, 267/266 MB dense sides, 422/431 fallbacks. No removal in either. Earlier `s3v-sparse-1..3` 0/3
vs `s3v-dense-1..3` 0/3 remains the S3 record. *Licensed:* "the sparse holder is the default and the dense
holder is the documented opt-out, with the expected piece/side figures at the current stage."

**R11 - MET (caveat).** The re-measure the evidence check asked for is done on the patched harness: `fab-fs0-1`
removed at fence 4755 with `at the removal: process committed 15,705 MB` (`run-fab-fs0-1.err.log:13527`,
`:13627-13628`); `fab-fs0-2` clean with 15,501 MB; same-block defaults 15,770/15,095 MB - i.e. the no-file arm
shows **no memory separation**, confirming the retracted basis (design 5158-5160, 162). `fab-fs0-1/2` have
0 file-backed MB offered and 3,464/3,441 pre-state pieces in commit pages (design 164's correction: the arm
moves pieces from file cache to commit, not dense sides). *Licensed:* "the default is kept: `=0` shows no
measured benefit and the design rationale stands." *Not licensed:* "the `=0` arm is worse/causes the removal" -
the forensics (design 164) find the arm not causal (file-backed arms removed in the same window; the two fs0
removals share no tight signature) and no rate can be claimed (quiet `=0`: 1 removal/2; heavy `=0`: 0/1). The
row is closed as a **decision**, not as an arm-causality claim.

**R12/R13/R14/R15 - MET.** Re-read in-run `memory now:` lines: trim0 15,179/15,150 MB with
`allocators taken anew 0 (lists) + 0 (preludes)` vs defaults 15,656/15,699 MB; up0 15,936/15,544 MB, staging
680/766 vs the defaults' 805/923 MB (the plan's "~700-800" figure is the corrected one); buf1 16,751/16,802 MB
with shared-with-card 2,975/2,989 MB vs 1,979/2,055 MB, and the evidence-check correction re-verified - the
defaults' allocator figures are **2,405+295** (`q156-base-1`, `run-q156-base-1.err.log:16650`) and **1,628+180**
(`q156-base-3`, :14451), not base-2's excluded `154+7`. Caps: `q156-mro2-1` "read-only ... 191 MB of 2048 MB
offered (0 refused)"; `q156-win0-1` CPU-mapped 4,659 MB vs the default 5,197 MB (`q156-base-3`) and shared
3,255 vs 1,979 MB; `q156-arena1g-1` "title memory by address: 6 pages ... 80 MB on the card of at most 1024".
Heavy arms repeat the same classes. *Licensed:* "every 156.1 default is kept on measured evidence; each
alternative arm's numbers are recorded; no cap binds." *Not licensed:* any claim that the alternatives are
dangerous (rows 2/3 show no separation; row 3's removal is attributed to the window).

**R16 - PARTLY (X).** The classification (`small_host_ram()` < 24 GiB, `shared_is_small()`) matches the
measured host: physical_total_mb=15,662 in `perfinfo-before-q156-base-3.txt`; DXGI shared budget 7,183 MB in
every placement line; SOURCE-CONFIRMED threshold code. *Licensed:* "the small-host branch is the correct branch
for this host, on source + observation." *Not licensed:* any EXPERIMENTALLY-VERIFIED classification claim - no
alternative arm exists on this host, so it can never be measured here (plan gate X).

**R17 - NOT MET (superseded).** No `fab-ev-*` run exists and no eviction mechanism was landed; 156.2 closed on
evidence instead: `census-1` (diag `3107C150`, 120 s world, world reached, 0 failure lines) reads **0** at the
1 s candidate field with 18 superseded copies (57 MB) all held or used (`run-census-1.err.log:21332` census line,
in-run commit 15,843 MB); `census-heavy-1` (240 s world: world at 15:21:08, stopped 15:25:09) reads **0** with 11
superseded (47 MB), commit 15,307 MB (`run-census-heavy-1.err.log:30997`). *Licensed:* "156.2's closure is evidence-based: no evictable population at
1 s or 30 s in the 120 s and 240 s world shapes; the design and its switch remain documented, unbuilt."
*Not licensed:* "the eviction reduces the census" - no mechanism exists to measure.

**R18 - NOT MET.** The design-148 measurement stands (`decl-3`, world reached, `failure_lines=0`: 67,878
declaration passes, 1,167,961 pieces present, 349 in an earlier flight's range, 1 of those - 292 B - differing
from title memory; DOCUMENT-SUPPORTED, design 4885). The same-stage A/B (`VICTORY_SPARSE_DECL_REFILL=1` vs
unset) was never run, and the plan's alternative - an explicit written waiver - **has not been written**.
The control switch survives in the tree at HEAD `04e9071` (`git grep`: `shadow.rs:948-952` `VICTORY_SPARSE_DECL_REFILL`,
`VICTORY_SPARSE_DECL_CHECK`), so the 4 quiet runs remain possible; if a later cleanup deletes the switch the
waiver becomes mandatory. *Licensed:* "the declaration-refill defect was real and measured rare (1 piece/run); the
future-effect of the fix is INFERRED neutral, not A/B-verified."

**R19 - NOT MET.** A scoped aggregate can be written from the evidence: default-shape runs at the final stages
with 0 removals = `q156-f1-1`, `q156-vh-stock-1`, `q156-vh-stock-2`, `fab-def-1`, `fab-def-2`,
`census-1`, `census-heavy-1`, `cla-def-1` (8 runs, 5 windows: 14:07, 14:17-14:30, 14:53-15:10, 15:15-15:25,
15:25-15:35), plus `q156-base-1/3` on the earlier fixed stage. Each was re-read: `world_reached=True`,
`failure_lines=0`, no fence line. But the plan's R19 requires R2/R5/R6 first, and the decision rule (plan
rule 7) says an all-clean block is **inconclusive, never support**; no same-stage control arm has removed.
*Licensed:* "no removal has been recorded in default-shape runs to date (8 runs/5 windows at the final stages),
counted by the fence rule." *Not licensed:* "the shipping default has 0 removals", "the device-removal class is
closed", or any rate comparison.

**R20 - PARTLY (cleanup landed, confirmation run owed).** The cleanup was **committed as `04e9071` at 15:37:09**
while this record was being written: 122 insertions / 441 deletions in `shadow.rs`, `host.rs`, `host/send.rs`,
`host/place.rs`, `memory.rs`, plus design 165 in `docs/pc-native-memory.md`; the commit message and design 165
record **F2** deleted (`landings`/`landing`/`note_landing`/`land_card` call/`SPARSE_ECHO[2]/[3]`),
**F4** the four switches deleted with their paths, **F5** comment/label corrections, **F6** `no_mirror` ->
`has_no_pre_state`, **F7** dated alias removal boundary, **F8** `VICTORY_CARD_CPU_HEAP` documented, and **F3**
kept with history comments - SOURCE-CONFIRMED from the committed diff (`git show --stat 04e9071`: 6 files,
+139/-441) and re-checked in the tree (`note_landing` 0 hits; `has_no_pre_state` present; `keep_stores` retained
with comments). `VICTORY_SPARSE_ECHO_STATS` stays by the record's own reasoning (its branch is not empty), and
`VICTORY_SPARSE_DECL_REFILL`/`_CHECK` remain (R18's control). Suite `1000/0/59` is **DOCUMENT-SUPPORTED**
(design 165; not re-run by this session). Release built 15:36:58 (`82FAC2D79BCB...`, 108,111,242 B, saved
`victory-ship-165.exe`), but **no title run on it exists**, so the row's "suite + 1 default run" clause is half
met. *Gap:* the post-cleanup quiet default confirmation run (plan close-out; also the rejected probe switch's
keep/delete decision is still unrecorded, and test-invariant items 5/7/8/9/10 are not verified here). Then R19's
scoped aggregate becomes writable.

## 3. Aggregate failure-count table (windows actually run)

**Counting:** removals = runs whose `last_err_line` is the fence line (re-confirmed); a `failure_lines>0`
without that line is listed as NOT a removal (rule 2). All times local (UTC+8); log lines are UTC.

### 3.1 Final-stage windows (from 14:07; the runs this record's rows rest on)

| window (start-end) | stage / binary | arm | runs | removals (confirmed) | fences | failure_lines>0 without removal |
|---|---|---|---|---|---|---|
| 14:07-14:09 | S-F1 `BD680FF3` | default | `q156-f1-1` | 0/1 | - | - |
| 14:12-14:17 | S-PROBE `78383ABA` | probe on | `q156-probe-1` | 0/1 | - | - |
| 14:17-14:30 **hot** | S-F1 stock vs S-PROBE probe | pair1 stock/probe; pair2 probe/stock | `vh-stock-1`, `vh-probe-1`, `vh-probe-2`, `vh-stock-2` | **1/4** (`q156-vh-probe-1`) | 4501 | - |
| 14:22-14:25 (same hot window) | `6BFC6479` diag | design-158 env, sparse | `cap-s42-1` | 0/1 | - | - |
| 14:53-15:10 (quiet-intent; carried one alt-arm removal) | S-CENSUS-a `8C6AF953` | default | `fab-def-1/2` | 0/2 | - | - |
| same | same | dense `PRE_STATE=full` | `fab-dense-1/2` | 0/2 | - | - |
| same | same | `ARENA_ONE=0` | `fab-arena0-1` | 0/1 | - | - |
| same | same | `PRE_STATE_FILE_MB=0` | `fab-fs0-1/2` | **1/2** (`fab-fs0-1`) | 4755 | - |
| 15:12-15:15 | `3107C150` diag | fs0 + DRED set | `cap-fs0-1` | 0/1 | - | - |
| 15:15-15:19 | `3107C150` diag | default 120 s | `census-1` | 0/1 | - | - |
| 15:19-15:25 | `3107C150` diag | default 240 s | `census-heavy-1` | 0/1 | - | - |
| 15:25-15:35 | S-CENSUS-b `6587B577` | fs0, def, fs0, def + instruments | `cla-fs0-1`, `cla-def-1`, `cla-fs0-2`, `cla-def-2` | 0/4 | - | - |

**Final-stage total:** 21 runs, **2 removals**, both in non-default arms (`q156-vh-probe-1` probe; `fab-fs0-1`
`PRE_STATE_FILE_MB=0`); 0 removals in default/dense/arena0/diag-capture/census/cla-def runs.

### 3.2 Historical windows (pre-final-stage; removals re-read from summaries; plan's H-rows updated)

| window | stage | arm (runs) | removals (confirmed) | fences | non-removal failures | label |
|---|---|---|---|---|---|---|
| 06:23-06:31 | `45964cd` | EA ctl `ea-ctl-1/2`; fix `ea-fix-1/2` | ctl 2/2; fix 0/2 | 5867, 2567 | - | **hot** |
| 06:32-06:43 | `45964cd` | EC ctl `ec-ctl-1..3`; fix `ec-fix-1..3` | ctl 1/3; fix 0/2 valid | 3396 | `ec-fix-3` = `did not close` 0x80070057 (NOT a removal; excluded) | **hot** |
| 06:45-07:01 | `45964cd` | V1 old 2, new 2, dense 1; V2 new 2 | old 2/2; new 0/4; dense 0/1 | 2320, 6060 | - | **hot** |
| 08:49-09:31 | `3545f3a` | WC fix 3 / old 3 / dense 1; RB fix 3 / old 3; W2 2+2 | WC old 1/3; RB old 2/3; W2 0/2+0/2 | 4456; 6910, 5933 | - | **hot -> cool** |
| 09:32-09:46 | `5a64a2c` S3 | `s3v-sparse-1..3` / `s3v-dense-1..3` | 0/3 vs 0/3 | - | - | cool |
| 11:09-11:54 | parent S4.1 / new S4.2 | `s42b` 2+2, `s42c` 2+2, `s42d` 3+3 | parent 1/7; new 3/7 | 3706; 8298, 4542, 8187 | - | **hot** |
| 12:25-13:25 | old S4.2 / fixed / parent | `s42e` 6, `s42f` 4 (+1 aborted, no summary), `s42g` 6 | 0/16 | - | `s42f-old-3` aborted | cool |
| 12:47-13:40 | fixed `AC2B15` | base 2 valid (1 invalid), fs0 2, trim0 2, up0 2, buf1 2, mro2/win0/arena1g 1 each | **2/13 valid (+1 invalid)** (`q156-fs0-1`, `q156-up0-2`) | 3651, 5495 | `q156-base-2` loader stall (no error line, not a removal) | **hot evidence** |
| 13:41-14:02 | same | heavy: base 2, fs0 1, trim0 1, up0 1, buf1 1 | 0/6 | - | - | heavy/unknown |

**Historical note:** the removals across these blocks are all reproduced from the artefacts; the fence
rule misses only the three relay-path removals of 2026-12-01 (`s5-sparse-base-r130`, `s5-sparse-oncopy-r139`,
`pin-arm-b`), which are outside every window in this table.

## 4. OPEN items (explicit)

1. **Descriptor/non-record removal class - OPEN, mechanism UNKNOWN, pre-existing.** Established: `res8-1` is an
   ordinary DISPATCH 31x1x1 (not EXECUTEINDIRECT, no DRED page-fault VA; design 158 correction 1-2); candidate 1
   is refuted as prevention by the probe A/B (R2); the fs0 arm is not causal (design 164); it pre-dates the S4
   migration (parent S4.1 default `s42b-parent-1` removed, fence 3706) and removals appear across binaries.
   The capture path is retained (diag builds `6BFC6479`/`6791B1CB` + design-158 env set + ring/source-check
   instruments); no hot-window capture exists. **Not blocking the workstream-1/2 completion claim** (goal does not
   require zero removals; not a migration regression) but it **is** blocking every "device-removal closed"/"0
   removals" sentence.
2. **Hot-window blocks owed (cannot be scheduled; a cool block is inconclusive, never support).** **R2** - the
   planned 4+4 probe A/B is now moot (2+2 ran and refuted candidate 1; the probe is a documented rejected arm);
   what remains owed under R2 is the class capture (P-CAP, diagnostics build + the 5.2 instrument if it points at
   the handle path) in a window where the **stock** arm removes. **R5** (P-H2, clamp rules default vs
   `VICTORY_INDIRECT_EMPTY_ABSURD=0`, 4+4, two windows for "residual closed"). **R6** (P-H3, old S4.2 vs fixed,
   3 hash-verified pairs). **R8(b)** (P-H4, `VICTORY_SEND_UNMAPPED=0` 2 control runs - otherwise the causal claim
   is UNKNOWN).
3. **cla-* block status as of 15:35 local: COMPLETE, all 4 runs clean, no capture.** `cla-fs0-1` (15:27:45),
   `cla-def-1` (15:30:07), `cla-fs0-2` (15:32:33), `cla-def-2` (15:34:58) - every summary: world reached,
   `failure_lines=0`, `exe_sha256=6587B577...`, no fence line; the release build `6587B577` carries the
   non-feature-gated clamp ring and `VICTORY_CLAMP_SRC_CHECK` instruments (argv re-read). Consequence: this window
   produced **no clamp-record vs no-record distinction** (design 164's open question stays UNKNOWN); per design
   164 the next steps in this window are the diagnostics repeat (`cap-fs0-2`/`cap-def-1`...) and the mechanism
   discriminator, or wait for the next hot window. Design 165 (commit `04e9071`) records the same block as clean
   and INCONCLUSIVE with the capture env ready - consistent with this adjudication. Note this also closes the
   workstream audit's "6587B577 has no title run" gap in fact (4 runs), though not as a clean default
   confirmation (the runs carry extra env and `cla-fs0-*` are switch arms).
4. **Post-cleanup confirmation (R20's remaining clause).** The cleanup is committed (`04e9071`) with the suite
   recorded green (DOCUMENT-SUPPORTED) and a release built (`82FAC2D79BCB...`, 108,111,242 B, `victory-ship-165.exe`,
   saved 15:36:58), but **no title run exists on that binary**: the post-cleanup quiet default confirmation run
   (world reached / 0 removals / `exe_sha256=` recorded / placement+pre-state+frame lines equal to `fab-def-1/2`
   modulo the renames / windows 2-3 / no SEND_UNMAPPED warning unless real) is still owed, plus the diagnostics
   build if a capture is wanted. `VICTORY_SPARSE_ECHO_STATS` and `VICTORY_SPARSE_DECL_REFILL` remain in the tree
   (the latter is R18's still-live control); the rejected probe switch's keep/delete decision is unrecorded.
5. **R18 declaration-refill A/B or waiver.** Not run; waiver not written; control switch still in the tree.
6. **R16 small-host classification** stays SOURCE-CONFIRMED + observational (X) - never EXPERIMENTALLY-VERIFIED
   on this host.
7. **Record completeness:** design 165 exists (`04e9071`), but the worklist still ends at rounds 151-156 and the
   handoff has no round-159 entry (rounds 157-159 missing); handoff top prose is 2026-11-30 history without a
   banner; design 162's row-1 "strengthened" wording needs the design-164 pointer; `docs/research/final-ab-plan.md`
   still lists R2 as owed (now refuted) and R17 as planned A/B (now superseded) - this file supersedes those two
   ledger entries for direction.

## 5. What may and may not be claimed

**May be claimed (each line is checkable against the artefacts named above):** the memory workstreams'
mechanisms are implemented and default-ON on this branch (S3 sparse pre-state, S4.1 one-buffer arenas, S4.2
dense-mirror deletion + title-only sends, F1 window routing, the three clamp rules, `SEND_UNMAPPED`), they are
deterministically tested (suite 1000/0/59 at `d9c4442`, plus the F1 window pin), and they ran clean in the
final-stage quiet blocks: P-Q1 defaults/dense/arena0/fs0-2 all world-reached with 0 removals, `q156-f1-1`
validated F1 with windows=3, the census runs read 0 evictable copies at 1 s, the release-timing `cla` block
ran 4/4 clean on `6587B577`, and `SEND_UNMAPPED` engagement is deterministic (793,296 B/13 chunks, including
the default run `fab-def-1`). The 156.1 defaults are all kept on measured quiet+heavy arms. The S4 cleanup landed as commit `04e9071`
(recorded suite 1000/0/59). No removal has been recorded in default-shape runs to date (8 runs across 5 windows
at the final stages, re-read here).
**May not be claimed:** "the device-removal class is closed", "the shipping default has zero removals", or any
rate/"residual closed" sentence - the descriptor/non-record class is OPEN with UNKNOWN mechanism (candidate 1
refuted; capture absent), the clamp-rule and old-S4.2 discrimination blocks have never run in a window where a
control removed, the `SEND_UNMAPPED=0` control was never run (causality UNKNOWN), `VICTORY_PRE_STATE_FILE_MB=0`
is not shown causal for its two observed removals (design 164), the eviction mechanism does not exist (156.2
closed on a zero-census), the declaration-refill fix's effect is inferred (no A/B, no waiver), the small-host
classification is observational only, and while the S4 cleanup **is committed** (`04e9071`, suite recorded green)
it has no post-cleanup default confirmation run and the probe-switch keep/delete decision is unrecorded - so
"old paths removed and validated" is not licensed, only "cleanup landed and suite-green as recorded". Every zero-removal statement must carry its window, arm and count; cool
windows are inconclusive by the project's own decision rule and cannot be promoted to support.
