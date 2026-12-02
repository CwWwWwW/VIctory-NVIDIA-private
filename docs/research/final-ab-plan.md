# Final same-stage A/B and failure-counting plan (memory workstreams)

Read-only planning note, 2026-12-02 14:14 Asia/Shanghai (final edit 14:18), by `final-ab-planner`
(subagent, shared task task-8). Repository `C:\work\victory`, branch `feat/pc-native-memory`, HEAD
`5b63119` (the design-158.1 probe commit). Working tree at the final edit: only this untracked file.
`target\release\victory.exe` = 108,332,405 B, sha256 `78383ABA...`, at 14:11:17, saved as
`C:\work\victory-test\victory-probe-fitted.exe`; the diagnostics probe build is `victory-diag-probe.exe`
133,933,691 B, sha256 `6791B1CB...`, at 14:12:31. Title run `q156-probe-1` (started 14:12:41) is the
first **probe-arm** run (`--set VICTORY_VIEW_HEAP_CLAMP_FITTED=1` on 78383ABA...): it completed **clean**
(`world_reached=True`, `failure_lines=0`, last artefact 14:17:38) with the probe one-shot line
`view heap handles clamp to the fitted title slot ... fitted=737855 null=999999` - one arm with no stock
comparator in the window, so it is not yet a discriminator. No build, no title run, no commit, no write
outside this file was made for the plan. The run summaries named in this task were re-read read-only for
the failure table (world_reached / failure_lines / last_err_line / exe_sha256).

Evidence labels are used as in the design of record: **DOCUMENT-SUPPORTED**, **SOURCE-CONFIRMED**,
**EXPERIMENTALLY-VERIFIED**, **INFERRED**, **UNKNOWN**.

## 0. What "final same-stage" means here, and the stage model

The migration rule (design of record, rounds 122-155) is: a default or feature change ships only with a
**same-stage** comparison - same window, same build, interleaved arms, one title run at a time - and a
removal in a default/fixed arm re-opens the claim and must be captured with the diagnostics build.
Three stages are relevant; do not mix them in one block:

| stage | binary | state | claims measured on it |
|---|---|---|---|
| **S-F1** | `BD680FF3F807...` 108,355,947 B, `victory-f1-window.exe` | committed `bb10173`; validated by `q156-f1-1` | every non-probe row (defaults, clamp rules, S4.2, S4.1, 156.1 rows) |
| **S-PROBE** | release 108,332,405 B sha256 `78383ABA...` (`victory-probe-fitted.exe`); diagnostics 133,933,691 B sha256 `6791B1CB...` (`victory-diag-probe.exe`) | committed `5b63119`; switch `VICTORY_VIEW_HEAP_CLAMP_FITTED=1`, off unless `1` (SOURCE-CONFIRMED, design 158.1: `descriptor/host.rs::view_heap_clamp_fitted`, applied in `HostHeap::new_with`; limitation: translations made before the first view heap keep the null-slot clamp and the cache key carries the limit, so each arm is a fresh process) | the design-158 descriptor probe only; its stock arm must reproduce S-F1 |
| **S-EVICT** | future 156.2 build | not implemented; design in flight (`docs/research/superseded-eviction-design.md` expected from eviction-designer) | 156.2 eviction default review |

If the probe wins its A/B and is flipped default-ON, that flip is a new stage and needs its own final
default confirmation block (2-3 runs) before any "shipping default" sentence is written.

## 1. Counting and recording rules (apply to every row of the ledger)

1. **Removal** = the run's last error line contains `relay: the device was lost before fence value N was reached`
   (0x887A0006); N is the fence. Producer: `host.rs:6687/6707` (format) via the fail path (`host.rs::fail`,
   `host.rs:1799`). Record world_reached, fence, and the `last_err_line=` field (`summary-<run>.txt`).
2. **Invalid run** = a recording failure (`a host command list did not close`, 0x80070057; e.g. `ec-fix-3`)
   or a loader stall with no removal (`q156-base-2`: `world_reached=False`, no error line). Excluded from both
   arms and replaced. **`failure_lines` is NOT a removal count**: `run-arm.ps1:74` counts four patterns
   (E_OUTOFMEMORY, out of memory, device removed, did not close), which is why `ec-fix-3` has
   `failure_lines=2` without a removal. Count removals from `last_err_line` only.
3. **Attribution is per run from now on**: the patched harness records `RUNNER: exe=... size=... sha256=...` in
   `auto-enter-<run>.log` (`run-arm.ps1:22-25`) and `exe_sha256=` in `summary-<run>.txt` (there `:68-83`).
   First run with it: `q156-f1-1` (`exe_sha256=BD680FF3...`). Earlier runs' arm attribution is DOCUMENT-SUPPORTED +
   INFERRED only (design 156.1 correction 4); do not strengthen it.
4. **Memory figures only in-run.** `memory now: committed N MB, the card's own N MB in use of a budget of N MB,
   the PC's shared with the card N MB in use` (`host.rs:1340`), last line before stop; at a removal use
   `at the removal: process committed ...` (`host.rs:1542-1560`). `perfinfo-*` is unusable for memory claims: the
   patched harness's pre-kill `perfinfo-end` read 33,406 MB system commit while the run's own process committed
   15,146 MB, and the post-kill sample read 13,399 MB (`q156-f1-1`; design 159.2; evidence check 3.2). Use
   `perfinfo` only as a host-state note.
5. **Launch form**: `& .\run-arm.ps1 -Name <run> -GameplaySeconds <60 or 120> -ExtraSet @('A=1','B=2')` - never
   `powershell -File` with a multi-element `ExtraSet` (it silently drops the second element; design 148, round 121).
6. **Multi-binary blocks**: save each binary, `Copy-Item` with retry, `Get-FileHash` check against the saved hash
   **before every run**, 5-6 s settle, abort on an unverified copy, restore with retry+verify at the end
   (the two recorded swap incidents: first `s42` block and `res8` restore). No `cargo` build and no other
   agent load during a block (`s42d` rule); one title run at a time.
7. **Decision rules** (recorded discipline): a block supports a claim only when the control arm removes
   (>=2 removals) while the arm is clean; all-clean blocks are **inconclusive (cool window), never support**;
   a removal in the arm under test **refutes** and goes to the diagnostics capture; a rate/closure claim
   needs **two different windows**; every block prints its stop rule before its first run.
8. Keep every run's artefacts: `run-<run>.log`, `run-<run>.err.log`, `summary-<run>.txt`, `auto-enter-<run>.log`,
   `perfinfo-before/end/postkill-<run>.txt`, `mirror-alloc-<run>.csv`.

## 2. Metric index - the exact line each ledger column reads

| metric | exact text to read | producer / where |
|---|---|---|
| world reached | `world_reached=True` or `False` | `summary-<run>.txt:1` (`run-arm.ps1:68`) |
| removal + fence | `relay: the device was lost before fence value N was reached ... (0x887A0006)` | err log ERROR line, `last_err_line=`; `host.rs:6687/6707` |
| binary attribution | `exe_sha256=` / `RUNNER: exe=... sha256=...` | summary / `auto-enter-<run>.log`; `run-arm.ps1:22-25,69` |
| in-run process commit, card use, shared-with-card | `memory now: committed N MB, the card's own N MB in use of a budget of N MB, the PC's shared with the card N MB in use` | `host.rs:1340`; at loss `host.rs:1542-1560` |
| placement line | `memory placement: host buffers the copy and transfer machinery made since the start, ... DXGI local U/B MB, shared U/B MB; ...` | `residency.rs:831`; last 3 samples in `summary:placement_lines=` |
| pre-state pieces / file-backed / fallback | inside the placement line: `dense CPU sides alive (lazy H4 fallbacks and the two-sided by-address arenas): shared X MB, private X MB, file-backed X MB of Y MB offered ...; copies with no pre-state yet: N copies N MB, N promoted (N MB), N fell back whole (N MB); pre-state pieces (VICTORY_PRE_STATE; the shipping holder): N pieces N MB in N copies, N misses` | `shadow.rs::pre_state_line` (`shadow.rs:564-595`) appended at `residency.rs:816` |
| frame line | `N fps, N ms/frame (N preparing: copies N ms N MB, textures N ms N MB; N on the GPU; N copying back N MB), N draws/frame, dropped ...` | frame line in `host.rs`; `summary:frame_lines=` |
| arena line ("title memory by address") | `title memory by address: N pages (N MB) in N arenas (N MB on the card of at most N MB, N MB in shared memory), N copies in all; per frame N dispatches that read ...; N pages looked at, N KB changed ...; N windows; ...` | `memory.rs:1149-1174`; printed in-world |
| window-class counter (F1) | the `N windows;` field of the arena line | counter `memory.rs:553/562` (only writer), printed `memory.rs:1149/1174`; expected 2-3 |
| targets census (156.2) | `host copies the sweep never lets go: N the host renders to or writes N MB (N placed N MB); ... all/superseded/unmapped/placed figures ...` | `copystat.rs:1137-1157` (`resource::targets_census`, `resource.rs:3805`); **compiled only with `--features diagnostics`** (`host.rs:16357-16375`) - not in the normal release |
| skipped unmapped send bytes (S4.2 fix) | `WARN ... title sends left out N bytes in N 64 KiB chunks whose source pages were not mapped (VICTORY_SEND_UNMAPPED); the card's bytes were kept for them ...` (fires only when non-zero) | `host.rs::log_send_unmapped` (`host.rs:14532-14540`); observed `q156-hv-fs0-1:8944`, `q156-hv-up0-1:9039` |
| clamp-rule captures (diagnostics only) | clamp ring `the faulting list ... its whole records ... source [...] clamped to [...]`, clamp-source counters, DRED stopped list/command | `indirect/clamp_ring.rs::at_removal`; `host.rs::log_removal_context` (`host.rs:1542-1617`) |

## 3. Priority-ordered claim ledger

How to read: **P0** rows must close before any "final"/"device-removal closed" sentence; **P1** are
correctness claims still owed a same-stage block; **P2** are stage-reconfirmations; **P3** are 156.1
defaults whose decision is recorded (only row 1 has an owed re-measure); **P4** are deferred/blocked
reviews; **P5** are aggregates and cleanup. "Gate" is what closes the row: **Q** = quiet-window runs only,
**H** = needs a hot window (a control arm must remove), **D** = needs the descriptor probe A/B, **B** =
needs a build/feature change, **X** = cannot close on this host.

| # | P | claim | arms (exact) | run shape / N | metrics | evidence on file | still owed | gate |
|---|---|---|---|---|---|---|---|---|
| R1 | P0 | Every final-block run is attributed and removals are counted correctly | none (record discipline) | every run | `exe_sha256`, `last_err_line`, `RUNNER` | patched harness `run-arm.ps1:22-25,59-65,68-83`; `q156-f1-1` summary has `exe_sha256=BD680FF3...` | verify this field on every block summary; never use `failure_lines` as a removal count | Q |
| R2 | P0 | **Descriptor-heap / non-record class** (design 158; res8-1: dispatch 31x1x1 of `d3e44e754b3eb6aa`, no page-fault VA) is capped-heap index aliasing; probe `VICTORY_VIEW_HEAP_CLAMP_FITTED` removes it | stock (unset) vs `VICTORY_VIEW_HEAP_CLAMP_FITTED=1`; same S-PROBE binary; if a removal appears, diagnostics build + capture | hot window, 60 s, 4+4 interleaved (extend to 6+6 only if both arms clean and the window is hot); capture loop only if a removal | removal/fence per arm; if removal: DRED stopped list/op, capture fields (stopped shader's cb0 words, `min(cb0[2]*336,999999)`, `describe_slot`), `slot check`, probe `view heap handles clamp to the fitted title slot` line | `res8-1` (pre-round-137 build, world_reached=False, fence 3585); disassembly (loop-free, `createHandleFromHeap`); `docs/research/descriptor-heap-audit.md` sections 0-5; probe committed `5b63119` (release `78383ABA...` 108,332,405 B; diagnostics `6791B1CB...` 133,933,691 B); first probe-arm run `q156-probe-1` **clean** (0 failure lines, probe one-shot line fired; no stock comparator in that window) | run the 8-run A/B in a hot window; build/use the 5.2 instrument (cb0 index + `describe_slot`) on the diagnostics probe build if a removal appears; the debug layer is unavailable on this host (`0x887A002D`, design 112) so `VICTORY_D3D12_DEBUG`/GBV naming is UNKNOWN/BLOCKED - the 5.2 instrument is the route | H+D+B |
| R3 | P0 | **S-F1 shipping defaults**: sparse pre-state default + arena one-buffer + title-only sends + SEND_UNMAPPED + three clamp rules + F1 fix run clean and report the expected figures | defaults (no env) vs dense control `VICTORY_PRE_STATE=full` | quiet window, 60 s, 2 default + 2 dense interleaved (1 default already on file) | world_reached/removal; `memory now`; placement + pre-state line; arena line + `N windows`; frame line | `q156-f1-1` (BD680FF3): clean, windows=3, pieces 3,301/3,364/3,394 in 365/368/400 copies, 206-212 MB, 0 misses, 0 fell back, arena 5 pages/1 arena/80 MB of 4096/0 shared, 17 reads/frame, committed 15,146 MB | 1-2 more default + 2 dense at S-F1 (or at the committed S-PROBE binary with the probe unset, one stage only) | Q |
| R4 | P0 | F1 window fix: small title-buffer windows keep title-address spans under `arena_one`; control path (`VICTORY_ARENA_ONE=0`) unchanged | default vs `VICTORY_ARENA_ONE=0` (also serves R9) | quiet, 60 s, 1 pair | `N windows` (2-3), arena line (5-6 pages, 80 MB of 4096, 0 shared), no mixed-address warning | unit pin `shadow::window_page_device_tests::a_title_window_keeps_the_title_page_while_the_arena_gives_the_buffer_address`; suite 999 passed/1 known flake/59 ignored; `q156-f1-1` windows=3 and clean (design 159.2) | the `VICTORY_ARENA_ONE=0` control run at the final stage (CAVEAT: release builds compile out the `debug_assert`, so the run-level evidence is the windows counter + figures, not "no assertion text") | Q |
| R5 | P1 | **Three clamp sanity rules default-ON**: impossible dispatch count, draw instance count >= 2^23, draw `count*instances` >= 2^23 run empty (design 151/153) | default (rules on) vs `VICTORY_INDIRECT_EMPTY_ABSURD=0` (old caps), plus 1 dense | hot window, 60 s, 4+4 interleaved; support needs control >=2 removals and arm 0; two such windows for "residual closed" | removal/fence per arm; if the arm removes: diagnostics capture | historical: EA (ctl 2/2 vs fix 0/2), EC (ctl 1/3 vs fix 0/3 valid; `ec-fix-3` invalid), V1/V2 (old 2/2 vs new 0/2; new 0/4 aggregate), WC (`wc-old-1` removed 4456, fix 0/3), RB (`rb-old-1` 6910, `rb-old-3` 5933, fix 0/3), W2 (all clean/cool), S3V sparse 0/3; design 153 amendment records fixed 0/12 valid vs controls 3/7 - all on pre-S-F1 builds | same-stage block on S-F1 in a hot window, two windows; if the arm removes, capture and classify (design 152/153 tree) | H |
| R6 | P1 | **S4.2-fixed vs old S4.2 discrimination**: the round-137 unmapped-send fix lowers the old S4.2's removal rate | old S4.2 (`23172D40...`, 108,399,866 B, `victory-new-s42.exe`) vs fixed S-F1 (`BD680FF3...`); hash-verified binary swap | hot window, 60 s, 3 pairs (6 runs); stop when old removes with fixed clean (support) or fixed removes (refute -> capture with `victory-diag-fixed.exe`) | removal/fence per run; on removal the run's pre-state line + last frame line | old arm 3/7 removals (`s42b-new-2` 8298, `s42c-new-2` 4542, `s42d-new-3` 8187); parent S4.1 1/7 (`s42b-parent-1` 3706); fixed arm 16 clean runs (`s42e` 6, `s42f` 4, `s42g` 6), zero fixed removals; `s42e`/`s42f`/`s42g` all cool/inconclusive for the rate | the single evidence not on file: one hot window where old S4.2 removes while the fixed binary stays clean. Opportunistic, cannot be scheduled | H |
| R7 | P1 | **S4.2 acceptance / title-only sends**: eager dense mirror gone, `Shadow::data()` null for carded copies, sends title-only, lazy dense H4 fallback exists, report figures right | S-F1 defaults vs parent S4.1 (`E87CD5B7...`, 108,598,978 B) and vs old S4.2 | 60 s, figures read from the R3/R6 runs | dense CPU sides shared/private 0 MB; pieces N/N MB, 0 misses; `0 fell back whole`; no SEND_UNMAPPED warning unless real; no removal | `s42c`/`s42d` refutation + `f316bb1` fix; 16 clean fixed runs; `q156-f1-1` figures (pieces 206-212 MB, dense 0/0, 0 fell back) | no new runs of its own (R3 covers the figures); the fallback path is deterministic-test evidence only - no title run will naturally exercise it (reachability UNKNOWN; not a blocker) | Q |
| R8 | P1 | **Unmapped-send fix** `VICTORY_SEND_UNMAPPED` (default on; `=0` old zero-fill control): title sends never zero card bytes for unmapped pages | default vs `VICTORY_SEND_UNMAPPED=0` control | mechanism: 1-2 heavy defaults (120 s); attribution: 2 control runs in a hot window | the `title sends left out ...` warn line (chunk count + bytes); removal/fence; pre-state line | warning fired in `q156-hv-fs0-1:8944` and `q156-hv-up0-1:9039` (793,296 B / 13 chunks each, both clean); `host.rs:14508-14541`; unit tests `send_unmapped_tests` | (a) confirm the warning on an S-F1 heavy default run (cheap); (b) failure attribution needs a hot window with the `=0` arm - the fix's causal claim is UNPROVEN, only mechanism-engagement is on file | (a) Q, (b) H |
| R9 | P2 | **S4.1 one-buffer arenas default-ON** (`VICTORY_ARENA_ONE=1` unless `0`): correct classes, no added removals | default vs `VICTORY_ARENA_ONE=0` (two-sided) - the same control run as R4 | quiet, 60 s, 1 pair | arena line classes (card vs shared), DXGI local/shared, frame line, no removal | `s41-off-1/2` 0/2 vs `s41-on-1/2` 0/2; `c41-def-1/2` 0/2, `c41-off-1` 0/1; arena line 6 pages/80 MB of 4096/0 shared, 17-18 reads/frame; `q156-f1-1` shows the same class | 1 pair at S-F1 (shares R4's control run) | Q |
| R10 | P2 | **S3 sparse pre-state default vs dense** at the final stage | default (sparse) vs `VICTORY_PRE_STATE=full` (dense) | quiet, 60 s, 2+2 (default runs shared with R3) | pre-state pieces MB/copies, file-backed offered vs handed, dense pieces 0 in the dense arm, `memory now`, no removal | `s3v-sparse-1..3` 0/3 vs `s3v-dense-1..3` 0/3 (all reached; sparse 217-223 MB, dense 0 pieces; mirror file-backed 302-303 vs 347 MB); S3 decision design 154 | the dense arm of R3 at S-F1; the sparse preparing-time follow-up stays recorded as non-blocking (design 154 item 5) | Q |
| R11 | P3 | **156.1 row 1** - keep `VICTORY_PRE_STATE_FILE_MB` 12,288 file-backed default | default vs `VICTORY_PRE_STATE_FILE_MB=0` | quiet, 60 s, 2+2 (default runs shared with R3) | `memory now` process commit, pre-state file-backed MB/offered, frame line, removal | `q156-base-1/3` (default); `q156-fs0-1` **removed fence 3651**, `q156-fs0-2` clean (frames 310.8/313.8 vs default 80.9 ms); heavy `q156-hv-fs0-1` clean 15,142 MB/1,780; row-1 memory basis RETRACTED (evidence check 3.2/3.3) | the re-measure with the patched harness the evidence check asked for (2 `=0` runs; in-run `memory now` + `perfinfo-end`); the removal-risk part is n=1 each way and cannot be rate-claimed | Q |
| R12 | P3 | 156.1 row 2 - keep `VICTORY_ALLOCATOR_TRIM` 5 s small-host default | default vs `VICTORY_ALLOCATOR_TRIM=0` | quiet 60 s + heavy 120 s (already run) | `memory now`, `allocators taken anew`, frame line | `q156-trim0-1/2` 15,179/15,150 MB, `allocators 0+0`; defaults 15,656/15,699; heavy `q156-hv-trim0-1` 15,570/1,771 | none (no separation in quiet or heavy; decision recorded) | - |
| R13 | P3 | 156.1 row 3 - keep `VICTORY_UPLOAD_POOL_MB` 128 | default vs `=0` | quiet 60 s + heavy 120 s (already run) | `memory now`, staging MB, pre-state, frame, removal | `q156-up0-1/2` 15,936/15,544 MB (staging 680/766 vs 805/923); `q156-up0-2` removed fence 5495 (window, not switch); heavy `q156-hv-up0-1` 15,663/1,841 | none (no memory benefit; decision recorded) | - |
| R14 | P3 | 156.1 row 4 - keep `VICTORY_BUFFER_POOL` off on this small host | default vs `=1` | quiet 60 s + heavy 120 s (already run) | process commit, shared-with-card, readback, frame | `q156-buf1-1/2` 16,751/16,802 MB, shared 2,975/2,989 vs 1,979/2,055; `154+7` figure corrected to 2,405+295 / 1,628+180; heavy `q156-hv-buf1-1` 16,116/2,596 | none (default stands; heavy shared ~450 MB above baseline) | - |
| R15 | P3 | 156.1 rows 5-7 caps - `VICTORY_MAPPED_READONLY_MB` 4,096, `VICTORY_WINDOWS_BAR_MB` 4,096 (this host), `VICTORY_MEMORY_CARD_MB` 4,096 all stand | default vs `=2048`, `=0`, `=1024` respectively | one run per arm (already run) | class figures/refused: read-only 191 MB of 2048/0 refused; mapped-window CPU-mapped 4659 vs 5197 and shared 3255 vs 2052; arena 80 MB of 1024 | `q156-mro2-1`, `q156-win0-1`, `q156-arena1g-1`; heavy baseline class figures no bind | none (no cap binds; use 4,096 for the read-only cap - design 5108 still says 3,072 and needs the evidence-check correction) | - |
| R16 | P4 | 156.1 row 8 - small-host classification (`small_host_ram` < 24 GiB, `small_budget`) matches the measured host | none (no arm exists) | n/a | the same artefacts read against 15,662 MB RAM / 7,183 MB shared budget | host state in `docs/research/heavy-world-pass.md` section 1; SOURCE-CONFIRMED thresholds | no experimental arm is possible on this host; record as SOURCE-CONFIRMED + observational only | X |
| R17 | P4 | **156.2 superseded-idle target-copy eviction** (`VICTORY_TEXTURE_SUPERSEDED_MS`, off first): heavy-world census falls, no removal rise, frame line not worse | `=0` control vs `=N` (N measured) | heavy world 120 s on the S-EVICT build; 2 baseline + 2 off + 2 on | `targets_census` fields (all/superseded/unmapped/placed), placement line, frame line, removal/fence | design 156.2 audit (design 5113-5122; `resource::targets_census`, `let_go_idle`, `HostHeap::texture_slot_gone/flip`); NO runs yet (the census is not printed by the normal release) | design doc (eviction-designer), implementation, build; the A/B; **and an observability decision**: `targets_census` is `#[cfg(feature="diagnostics")]` only (`host.rs:16357-16375`), so run this A/B on the diagnostics build (both arms same build) or add a default-off switch that prints the census in normal builds | H+B |
| R18 | P4 | 148 declaration-refill fix (`VICTORY_SPARSE_DECL_REFILL`, pre-fix control) - A/B never run | default (fix) vs `=1` (pre-fix refill) | quiet, 60 s, 2+2 (only if budget allows) | removal/fence; `VICTORY_SPARSE_DECL_CHECK=1` line | unit test `shadow::no_mirror_tests::a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against`; `decl-3` measured 1 affected piece/292 B in a clean run; design 148 | either 4 quiet runs or an explicit written waiver that the fix is correctness-only with a measured-rare effect and no failure link (INFERRED) | Q |
| R19 | P5 | **Final failure counting / shipping default has 0 removals** (the sentence the workstream exists for) | aggregate of R3 (default clean), R5 (guards), R6 (old-arm discrimination), R2 (probe decision) | the blocks above | the section-4 table | historical blocks in section 4; `q156-f1-1` | all of R2/R5/R6; then one written aggregate over >=2 windows with >=6 default runs and 0 removals | H+D |
| R20 | P5 | Cleanup F2-F8 / test-invariant edits / investigation-switch retirement (design 157) | behaviour-neutral code edits; suite + 1 default run | suite + 1 default run | suite counts, one clean default run (figures modulo names) | design 157 list; `docs/research/test-invariant-audit.md` items 1-10; S4.3 renames seen in `s42e`/`q156-f1-1` lines | lead's code edits; suite green (0 failed); no title A/B | Q |

### 3.1 Notes on the P0/P1 blocks (exact sequences and stop rules)

- **R2 probe block** (`fab-probe-*`, hot window): run stock and `=1` alternately (stock, probe, probe, stock,
  ...) on the **same binary** (the switch is env-only, so no binary swap); 4+4, then stop: any probe-arm
  removal = candidate-1 mechanism not sufficient -> capture with the diagnostics build + 5.2 instrument;
  stock-arm removal(s) with probe clean = supportive but still needs a second window; all clean = cool
  window or no effect, record inconclusive and retry when hot. Do **not** flip the default on one window:
  flip only after a supportive block plus the design's default-flip stage confirmation. Each arm is
  a separate process by construction; translations made before the first view heap keep the null-slot
  clamp in both arms (design 158.1 cache-key limitation), so only later-translated pipelines differ.
- **R5 clamp block** (`fab-clamp-*`, hot window): default and `VICTORY_INDIRECT_EMPTY_ABSURD=0` alternately,
  4+4; stop on arm removal (capture with the diagnostics build; the capture tree is design 152's:
  stopped list/command -> ring record -> classify dispatch/draw/non-record) or when the control reaches
  2 removals with the arm clean (support, then repeat in a second window). A dense canary run (1) keeps
  the "dense clean" clause of the historical blocks.
- **R6 discrimination block** (`fab-s42-*`, hot window): 3 pairs old-S4.2 -> fixed S-F1, binary swap
  hash-verified before every run (saved binaries already exist); stop when the old arm removes with the
  fixed arm clean (support) or the fixed arm removes (refute -> `victory-diag-fixed.exe` capture with
  `VICTORY_PRE_STATE=sparse VICTORY_INDIRECT_CLAMP_RING=1 VICTORY_CLAMP_SRC_CHECK=1 VICTORY_D3D12_DRED=1`).
- **R8 control block** (`fab-send0-*`, hot window): 2 runs `VICTORY_SEND_UNMAPPED=0` interleaved with
  2 default runs already on file; the `=0` arm's report can only be read for removal/fence (the warn line
  is absent by construction). If the window cannot spare the runs, record the causal claim as UNKNOWN/owed.
- **R3/R4/R9/R10/R11 quiet block** (`fab-def/dense/arena0/fs0-*`): one quiet window, idle host (no builds,
  no other agent load), 60 s: `fab-def-1`, `fab-fs0-1`, `fab-def-2`, `fab-arena0-1`, `fab-dense-1`,
  `fab-fs0-2`, `fab-dense-2` (7 runs; `fab-def-1/2` also serve R3/R10/R11, `fab-arena0-1` serves R4/R9).
  Stop if any default run removes -> capture with the diagnostics build and re-open R3.

## 4. Failure-counting table skeleton

Historical rows are pre-filled from the saved summaries (EXPERIMENTALLY-VERIFIED, re-read for this plan);
planned rows are the skeleton to fill. "Invalid" = non-removal failure/stall, excluded. Fences are the
`relay: ... fence value N` values.

### 4.1 Historical (on file)

| # | window | stage | arm | runs | removals | fences | invalid | verdict |
|---|---|---|---|---|---|---|---|---|
| H1 | 12-02 06:21-06:33 hot | `45964cd` | EA: dispatch rule control `=0` vs fix | `ea-ctl-1/2`, `ea-fix-1/2` | ctl 2/2; fix 0/2 | 5867, 2567 | - | supportive (design 151) |
| H2 | 06:33-06:45 hot | same | EC | `ec-ctl-1..3`, `ec-fix-1..3` | ctl 1/3; fix 0/3 valid | 3396 | `ec-fix-3` (did not close) | supportive; shows `failure_lines` is not removals |
| H3 | 06:45-07:00 | `45964cd` default-on | V1: dense / new / old-behaviour | `v1-dense-ctl`, `v1-new-1/2`, `v1-old-1/2` | new 0/2; old 2/2; dense 0/1 | 2320, 6060 | - | default-on validated |
| H4 | 07:00-07:17 | `45964cd` | V2 default-on | `v2-new-1/2` | 0/2 | - | - | aggregate new 0/4, old/control 5/7 |
| H5 | 08:49-09:25 hot->cool | `3545f3a` | WC: fixed / old / dense | `wc-fix-1..3`, `wc-old-1..3`, `wc-dense-1` | fix 0/3; old 1/3; dense 0/1 | 4456 | - | supportive |
| H6 | 09:09-09:25 | same | RB | `rb-fix-1..3`, `rb-old-1..3` | fix 0/3; old 2/3 | 6910, 5933 | - | supportive |
| H7 | 09:22-09:35 | same | W2 second window | `w2-old-1/2`, `w2-fix-1/2` | 0/2 vs 0/2 | - | - | cool/inconclusive (not support) |
| H8 | 09:31-09:49 | `5a64a2c` S3 flip | sparse default vs dense | `s3v-sparse-1..3`, `s3v-dense-1..3` | 0/3 vs 0/3 | - | - | S3 validated |
| H9 | 11:10-11:22 hot | parent S4.1 vs new S4.2 | `s42b` | `s42b-parent-1/2`, `s42b-new-1/2` | parent 1/2; new 1/2 | 3706, 8298 | - | not attributable |
| H10 | 11:22-11:35 hot | same | `s42c` | `s42c-parent-1/2`, `s42c-new-1/2` | parent 0/2; new 1/2 | 4542 | - | refuted S4.2 (defect) |
| H11 | 11:41-12:00 | same | `s42d` stopped at pair 3 | `s42d-parent-1..3`, `s42d-new-1..3` | parent 0/3; new 1/3 | 8187 | - | rule (b) -> fix |
| H12 | 12:10-12:45 cool | parent / old / fixed | `s42e` 3 arms x2, `s42f` old-vs-fixed x2 | as named | 0 everywhere | - | `s42f-old-3` aborted (no summary) | inconclusive; fixed 10 clean |
| H13 | 13:13-13:28 cool | old vs fixed | `s42g` 3 pairs | `s42g-old-1..3`, `s42g-fixed-1..3` | 0 everywhere | - | - | inconclusive; fixed 16 clean total |
| H14 | 12:48-13:45 quiet | `AC2B15...` | 156.1 quiet rows | `q156-base-1/3`, `q156-fs0-1/2`, `q156-trim0-1/2`, `q156-up0-1/2`, `q156-buf1-1/2`, `q156-mro2-1`, `q156-win0-1`, `q156-arena1g-1` | `fs0-1` 3651; `up0-2` 5495; others 0 | 3651, 5495 | `q156-base-2` loader stall (excluded) | rows 1-7; window carried the pre-existing removal class |
| H15 | 13:44-14:02 heavy | `AC2B15...` | 156.1 heavy rows | `q156-hv-base-1/2`, `q156-hv-fs0-1`, `q156-hv-trim0-1`, `q156-hv-up0-1`, `q156-hv-buf1-1` | 0/1 each (all clean) | - | - | rows 2-4 no separation; row-1 `=0` clean counter-observation |
| H16 | 14:07-14:09 | F1 `BD680FF3...` | default | `q156-f1-1` | 0/1 | - | - | F1 validated; windows=3 |
| H17 | 14:12-14:17 | S-PROBE `78383ABA...` | probe on (`VIEW_HEAP_CLAMP_FITTED=1`) | `q156-probe-1` | 0/1 | - | - | probe arm clean (one arm only; no stock comparator in the window - not an A/B data point) |
| C1 | capture (not A/B) | diag builds | faulting-list / class captures | `res-3` 2720; `res3-1` 4583; `res4-3` 2726; `res5-1` 6153; `res7-1` 6830; `res8-1` 3585; `corr3-3` 6063 | - | - | classes: dispatch count (corr3-3), draw instance (res5-1), draw work (res7-1), non-record dispatch (res8-1) |

### 4.2 Planned (fill when run; one row per block)

| # | window (quiet/hot, date-time) | stage/binary sha | arm | runs | removals | fences | invalid | verdict/stop rule |
|---|---|---|---|---|---|---|---|---|
| P-Q1 | quiet / __ | S-F1 (or S-PROBE with the probe unset) / __ | default x2 + dense x2 + `ARENA_ONE=0` x1 + `PRE_STATE_FILE_MB=0` x2 | `fab-def-1/2`, `fab-dense-1/2`, `fab-arena0-1`, `fab-fs0-1/2` | expected 0 in default/dense/arena0; `fs0` may remove (row-1 risk) | - | - | stop on any default removal -> diagnostics capture; block supports R3/R4/R9/R10/R11 figures |
| P-H1 | hot / __ | S-PROBE / __ | stock vs `VIEW_HEAP_CLAMP_FITTED=1` | `fab-probe-off-1..4`, `fab-probe-on-1..4` | __ | __ | __ | stop on probe-arm removal (capture) or stock removals + probe 0 (support, second window) |
| P-H2 | hot / __ | S-F1 / __ | clamp rules on vs `EMPTY_ABSURD=0` + dense canary | `fab-clamp-on-1..4`, `fab-clamp-off-1..4`, `fab-clamp-dense-1` | __ | __ | __ | stop on on-arm removal (capture) or off >=2 with on 0 (support, second window) |
| P-H3 | hot / __ | old S4.2 vs S-F1 | `fab-s42-old/new-1..3` (binary swap, hash-verified) | 6 | __ | __ | __ | stop on old removal + fixed clean (support) or fixed removal (refute -> capture) |
| P-H4 | hot / __ | S-F1 / __ | `SEND_UNMAPPED=0` vs default | `fab-send0-1/2` | __ | __ | __ | 2 control runs only; attribution is the claim |
| P-EV | heavy / __ | S-EVICT (diagnostics build for the census) | baseline x2 + `SUPERSEDED_MS=0` x2 + `=N` x2 | `fab-ev-*` | __ | __ | __ | on-arm census drop in both baseline pairs with no removal rise; else keep off |
| P-CAP | opportunistic | diagnostics build + 5.2 instrument | capture loop | up to 6 runs only when a probe/clamp/old arm removes | - | __ | - | extract stopped list/op, ring record, cb0-derived index, `describe_slot` |

## 5. Exact order for the lead's remaining blocks

Assumes the lead keeps the serial title-run slot. Each 60 s run is ~2.5 min wall; a 120 s run ~4-6 min.

0. **No title run - bookkeeping.** The probe is committed (`5b63119`, design 158.1); both probe binaries
   are built and saved (release `78383ABA...` 108,332,405 B, diagnostics `6791B1CB...` 133,933,691 B) -
   record both in the handoff if not yet. `q156-probe-1` (first probe-arm run) finished **clean**; it is
   one arm with no stock comparator in that window, so it is a probe-arm observation only, not the A/B.
1. **Quiet block P-Q1 first** (works in any window, no heat needed): 7 runs `fab-def-1, fab-fs0-1,
   fab-def-2, fab-arena0-1, fab-dense-1, fab-fs0-2, fab-dense-2` (~20-25 min). This closes R3/R4/R9/R10 and
   re-measures R11 with the patched harness, on one stage. If the probe build is not yet committed, run
   this on S-F1 (`BD680FF3`) and keep the S-PROBE runs for P-H1; never mix stages inside one block.
2. **When a hot window returns** (a removal is observed, or the window is hot by the project's
   experience), run in this order, interleaved arms, one block at a time:
   a. **P-H1 descriptor probe** 8 runs (~25 min) - the only open stability class (design 158). If both
      arms are clean but the window later proves hot in (b), treat (a) as inconclusive and re-run 2-3 pairs.
   b. **P-H2 clamp rules** 9 runs (~25 min) - the guard-rail claim; its control arm is also the window's
      heat witness.
   c. **P-H3 S4.2 discrimination** 6 runs (~20 min) - binary-swap block; save/restore binaries with hash
      verification.
   d. **P-H4 SEND_UNMAPPED control** 2 runs (~6 min) only if the window is still hot and it does not displace
      a re-run of (a).
   Stop a block when its stop rule fires; a cool block is recorded inconclusive, not support, and the
   remaining runs are not spent.
3. **Diagnostics capture** (P-CAP, up to 6 runs) only if a removal appears in an arm under test (probe,
   clamp default, fixed S4.2, default): build the diagnostics release with the 5.2 instrument (cb0 words +
   `min(cb0[2]*336,999999)` + `describe_slot`) and capture; classify against the four known classes before
   changing anything.
4. **R5 second window** and **R6 retry** as soon as another hot window returns if the first attempt was
   cool; do not open R17/156.2 before these blocks and the eviction design are ready.
5. **156.2** after the design lands and the observability decision is made (targets_census only in the
   diagnostics build): build S-EVICT, 6 heavy runs `fab-ev-*` (~30 min), then the default decision.
6. **Close-out**: aggregate the section-4 table, write the final A/B/failure-count record, then the R20
   cleanup commit + suite + one default confirmation run (reuse a P-Q1 run only if it is the same build).
   Only then the GDKX workstream (out of scope here).

## 6. Flags - claims that cannot close as written

1. **"Device-removal closed" / any zero-removal shipping sentence (R2/R19)** cannot be written without
   (a) the **descriptor probe** A/B in a hot window and, if a removal appears, the 5.2 capture instrument;
   and (b) a **hot-removal window** for the clamp-rule and S4.2 discrimination controls. A cool broad
   sample is not a substitute under the project's own rule.
2. **R5 clamp rules** - existing evidence is on pre-S-F1 builds/windows; the same-stage block on S-F1 in a
   hot window is still owed. Without a control removal it is inconclusive.
3. **R6 S4.2 discrimination** - the fixed binary's acceptance rests on 16 clean runs in cool windows; the
   rate discrimination against old S4.2 needs a window where old S4.2 removes. This is opportunistic and
   cannot be scheduled.
4. **R8 unmapped-send fix** - mechanism engagement is on file (2 heavy runs, 793,296 B/13 chunks), but the
   causal claim (it removes a fatal class) needs the `=0` control in a hot window; otherwise record UNKNOWN.
5. **R17 156.2 eviction** - cannot close without a **build/observability change**: `targets_census` is
   diagnostics-feature-only (`host.rs:16357-16375`), so the A/B must run on the diagnostics build (both arms
   same build) or a default-off census print must be added; and its "no removal rise" clause needs a hot
   window or a large clean sample. No runs of this exist yet.
6. **R16 small-host classification** - no alternative arm exists on this host; it can only stay
   SOURCE-CONFIRMED + observational, never EXPERIMENTALLY-VERIFIED here.
7. **R18 declaration-refill A/B** - if it is not run, write the waiver explicitly; it is the one recorded
   "next step" from design 148 that the later rounds did not close.
8. **Evidence caveats for the record**: `failure_lines` is coarse (R1); the F1 `debug_assert` is compiled out
   of release builds, so its absence in a release run is not evidence; pre-14:06 runs have no per-run
   binary hash; `perfinfo` figures are system-wide transients, never arm memory.

## 7. Evidence index (for the rows above)

- Design of record: `docs/pc-native-memory.md` sections 151 (device-removal dispatch class), 152 (residual
  draw class), 153 (draw rules + round-127 amendment), 154 (S3 decision record), 155 (S4 decision +
  S4.1/S4.2/S4.3 records), 156.1 (adaptive defaults + heavy rows at 5163-5173), 156.2 (eviction plan),
  157 (S4 residual/test audits), 158 (descriptor audit + probe), 159/159.2 (F1 fix + validation run).
- Handoff: `docs/pc-native-memory-handoff.md` rounds 123 addenda e-i (empty-absurd), 124 a-d (draw
  classes), 125 a-c (work ceiling), 126 a-e (WC/RB/W2/S3), 127 a (S3V), 128 a-130 c (S4.1), 131 a-135 a
  (S4.2 refutation/fix), 137 a-139 a (fixed validation), 143 a-153 b (156.1 rows, heavy, F1, evidence check).
- Worklist: `docs/engineering-worklist.md` rounds 118-153 (lines 922-1005) and the 156.1/heavy summary.
- Research notes: `docs/research/1561-evidence-check.md` (findings 3.1-3.6), `docs/research/heavy-world-pass.md`
  (caps/heavy plan), `docs/research/descriptor-heap-audit.md` (sections 0-5), `docs/research/s4-residual-audit.md`
  (F1), `docs/research/test-invariant-audit.md` (items 1-10), `docs/research/pre-state-and-one-buffer.md`.
- Code: `run-arm.ps1:22-25,59-65,68-83` (harness), `host.rs:1340,1542-1617,6687/6707,14508-14541,16357-16375`,
  `residency.rs:816,831`, `shadow.rs:564-595`, `memory.rs:547-567,553,1149-1174`,
  `copystat.rs:1137-1157`, `resource.rs:3805`, `descriptor/host.rs::view_heap_clamp_fitted` (committed `5b63119`),
  `victory-shader/src/emit/shader.rs:545-596`, `emit/mod.rs:455-473`.
- Run artefacts: `C:\work\victory-test\summary-*.txt` (all rows above re-read), saved binaries
  `victory-parent-s41.exe` (108,598,978 B), `victory-new-s42.exe` (108,399,866 B), `victory-fixed-s42b.exe`
  (108,355,831 B), `victory-f1-window.exe` (108,355,947 B), `victory-probe-fitted.exe` (108,332,405 B),
  diagnostics `victory-diag-s42.exe` (133,742,468 B), `victory-diag-fixed.exe` (133,868,248 B) and the
  probe diagnostics `victory-diag-probe.exe` (133,933,691 B); probe release sha256 `78383ABA...`.
