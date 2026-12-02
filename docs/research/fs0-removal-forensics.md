# fs0-arm device removals: forensic comparison

Read-only log forensics for the two recorded device removals in the `VICTORY_PRE_STATE_FILE_MB=0`
arm (`q156-fs0-1`, fence 3651; `fab-fs0-1`, fence 4755), against the clean same-block controls and
the historical stock / binary-swap removals. Owner: `fs0-removal-forensics` (delegated). Work
2026-12-02 15:05-15:25 local. Repo `C:\work\victory`, branch `feat/pc-native-memory`, source read at
HEAD `8db2200` with a clean tree. This audit wrote only this file. `C:\work\victory-test` was opened
read-only; no title run, no build, no exe copy, no commit, `E:\` untouched.

Tree note: while this report was being written HEAD advanced to `61704bf` (design 163 / round 158)
and uncommitted S4-cleanup edits appeared in `crates/victory-gpu/src/host.rs`,
`host/send.rs`, `host/place.rs` and `shadow.rs`. They are not this audit's; the line anchors below
are against `8db2200` and the cleanup touches the pre-state piece code quoted in section 2, so re-read
those anchors before a new build acts on the mechanism section. The committed round-158 record already
says the `cap-fs0-1` diagnostics capture was clean and the class stays UNKNOWN with the capture env
retained, which agrees with section 9.4.

Evidence labels: **DOCUMENT-SUPPORTED** (stated in a committed doc), **SOURCE-CONFIRMED** (code read),
**EXPERIMENTALLY-VERIFIED** (value read from a saved run artefact), **INFERRED**, **UNKNOWN**. Log line
numbers are 1-based. Log timestamps are UTC; local time is UTC+8 on this host (the evidence-check
doc uses the same mapping, `docs/research/1561-evidence-check.md:38-39`).

## 0. Verdict

1. **The two fs0 removals share no tight signature with each other; they share only the class-level
   loss bundle with every historical stock/binary-swap removal.** Fences 3651 vs 4755, at-loss process
   commit 14,646 vs 15,705 MB, world→loss 6 vs 32 s, last frames 310.8 vs 1320.0 ms - all inside the
   historical stock-arm ranges (fences 3706-8298, commit 13,381-15,871 MB, world→loss 5-53 s). They ran
   on **different binaries** (fixed release `AC2B15...` and shipping census `8C6AF953...`) in two
   different blocks. **EXPERIMENTALLY-VERIFIED.**
2. **In the release logs neither removal carries any class identifier** - no DRED stopped list, no
   clamp-ring report, no slot-check line, no `title sends left out` warning (all capture instruments
   were off: `run-arm.ps1` sets only `VICTORY_MEMORY_REPORT=1` plus the arm). Classification therefore
   cannot be read off these logs; it must be inferred or captured. **EXPERIMENTALLY-VERIFIED (absence)
   + SOURCE-CONFIRMED (why).**
3. **The arm does not do what the record's shorthand says.** In this build (S4.2/S-F1 shape) the
   **dense CPU sides are 0 MB in both arms** (all 14 runs examined; `0 fell back whole`); what
   `VICTORY_PRE_STATE_FILE_MB=0` actually changes is the **sparse pre-state pieces** (~212-216 MB,
   ~3,400 pieces): file-cache views in the default arm, process-commit `VirtualAlloc` pages in the fs0
   arm. **SOURCE-CONFIRMED + EXPERIMENTALLY-VERIFIED.**
4. **Measurably, the fs0 removals differ from the clean same-block controls only in the arm's own
   memory-placement fingerprint** (missing "the pre-state is file-backed" line; `file-backed 0 MB of
   0 MB offered`). Headroom/deferral/frame differences exist but are not consistent across the two
   blocks and are contradicted by the clean fs0 runs (section 5). **EXPERIMENTALLY-VERIFIED.**
5. **Most probable reading (INFERRED): the fs0 removals are the same open residual device-hang class,
   and the arm is a contributing condition at most.** The only arm-specific causal channel is
   commit/physical-memory pressure from the ~0.2 GB of pre-state pages that stop being file cache; it is
   the only mechanism that matches the design direction, but the headroom data do not support it
   strongly (section 8). The decisive next evidence is a capture *in the same window as a removal*, not
   more arm counting; the lead already has the right capture configured (section 9).

## 1. Scope, sources, method, limits

Runs examined (artefacts under `C:\work\victory-test\`):

| run | arm (auto-enter:1 ARGS) | binary | window local | outcome |
|---|---|---|---|---|
| q156-fs0-1 | `VICTORY_PRE_STATE_FILE_MB=0` | fixed `AC2B15...` (DOCUMENT-SUPPORTED; no per-run hash, old harness) | 12:54:04-12:55:24 | **removed 0x887A0006 fence 3651** |
| q156-fs0-2 | `=0` | same block | 12:55:34-12:57:51 | clean |
| fab-fs0-1 | `=0` | census release `8C6AF953...` (auto-enter:2) | 15:06:04-15:07:50 | **removed 0x887A0006 fence 4755** |
| fab-fs0-2 | `=0` | `8C6AF953...` | 15:08:01-15:10:12 | clean |
| fab-def-1/2 | defaults | `8C6AF953...` | 14:53:37-14:56:09 / 14:56:20-14:58:32 | clean |
| q156-base-1/3 | defaults | fixed `AC2B15...` | 12:47:47-12:50:02 / 12:51:43-12:53:54 | clean |
| s42b-parent-1 | defaults, parent S4.1 | `E87CD5B7...` | 11:09:18-11:10:33 | **removed fence 3706** |
| s42b-new-2 | defaults, old S4.2 | `23172D40...` | 11:16:16-11:18:16 | **removed fence 8298** |
| s42c-new-2 | defaults, old S4.2 | `23172D40...` | 11:29:23-11:31:02 | **removed fence 4542** |
| s42d-new-3 | defaults, old S4.2 | `23172D40...` | 11:52:29-11:54:33 | **removed fence 8187** |
| q156-up0-2 | `VICTORY_UPLOAD_POOL_MB=0` (file-backed pre-state) | fixed `AC2B15...` | 13:08:01-13:09:42 | **removed fence 5495** |
| q156-vh-probe-1 | `VICTORY_VIEW_HEAP_CLAMP_FITTED=1` (**probe arm**, file-backed pre-state) | `78383ABA...` | 14:20:29-14:22:30 | **removed fence 4501** |

Also read as context: `q156-hv-fs0-1` (heavy world, `=0`, clean: `summary-q156-hv-fs0-1.txt:1,5`,
placement `run-q156-hv-fs0-1.err.log:15930`) and the diagnostics capture `cap-fs0-1` that was in
flight during this analysis (section 9.4). Binary hashes/sizes of the saved files were re-hashed:
parent `E87CD5B7...` 108,598,978 B; old S4.2 `23172D40...` 108,399,866 B; fixed `BD680FF3...`
108,355,947 B (`victory-f1-window.exe`); probe `78383ABA...` 108,332,405 B; census release
`6587B577...` 108,332,919 B; diag census `3107C150...` 133,934,424 B (now `target\release\victory.exe`).
**EXPERIMENTALLY-VERIFIED.**

Method: parse each `run-<run>.err.log` for the release loss bundle that `host::log_removal_context`
always prints (`crates/victory-gpu/src/host.rs:1542-1619`): "at the removal:" (process/card/shared),
`placement_at_removal`, the flights line, the "when the host device went" + 96-event trail
(`host.rs:1467-1469`: trail is on unless `VICTORY_TRAIL=0`); then the last 3 frame lines, the last
`memory now:`, `compile memory:` and `process memory:` lines, the last placement sample, the
`pipeline::refused` driver-`E_OUTOFMEMORY` deferrals (`crates/victory-gpu/src/pipeline/refused.rs:197-219,
331-338`) and the memguard gate lines (`crates/victory-gpu/src/memguard.rs:127-197`).

Limits, stated up front: (a) no run examined has DRED, GBV, the debug layer or slot check armed - those
are `cfg(feature="diagnostics")` only (`host.rs:2003-2026`, `:1310-1311`, `:3392-3426`), and every removal
in the list is a release run; (b) `q156-fs0-1` has no per-run exe hash (old harness); (c) n per arm per
block is 1-2 and the class is bursty (design `docs/pc-native-memory.md:5201-5203`); (d) the "clean"
runs are clean only over the ~60 s the harness gives them after world reached.

## 2. What the arm actually changes (and one wording correction)

**SOURCE-CONFIRMED design.** The pre-state arena is made from `pre_state_budget_mb`: `VICTORY_PRE_STATE_FILE_MB`
when named, 0 meaning "the stock CPU sides" (`crates/victory-gpu/src/shadow.rs:232-315`). With the budget
0 `pre_state_arena()` is None and `pre_state_take` returns None (`shadow.rs:424-454`):
- a **sparse pre-state piece** then falls back to a private `VirtualAlloc(MEM_COMMIT)` page
  (`shadow.rs:1004-1038`: `pre_state_take` first, then the private-page branch);
- a **dense CPU side** (lazy H4 fallback or the two-sided arena) would then take
  `host()?.shared_buffer()` - a system-memory D3D12 resource, i.e. commit (`shadow.rs:469-490`).

**Correction to the record's shorthand (SOURCE-CONFIRMED + EXPERIMENTALLY-VERIFIED).** In every run
examined the dense CPU sides are **0 MB** in both arms - `dense CPU sides alive: shared 0 MB, private
0 MB, file-backed 0 MB`, and `0 fell back whole` (e.g. `run-q156-fs0-1.err.log:11023`,
`run-q156-base-1.err.log:16650`). The figure printed as "file-backed N MB" is the whole pre-state
arena's handed-out bytes: `pre_state_take` adds to `PRE_STATE_FILE_BYTES` for pieces and dense sides
alike (`shadow.rs:452`), and `PrePiece::new` routes pieces through `pre_state_take`
(`shadow.rs:1014-1020`). That is why in default runs "file-backed 218 MB" equals "pre-state pieces
218 MB" exactly (base-1: 218/218; base-3: 218/218; fab-def-1: 220/220; fab-def-2: 214/214;
s42b-new-2: 227/227; s42c-new-2: 212/212; s42d-new-3: 214/214; up0-2: 210/210; vh-probe-1: 173/173).
So the arm's real change is: **the ~212-216 MB of sparse pre-state pieces move from file-cache pages to
process-commit pages**, not "dense CPU sides become system commit".

**Arm fingerprint in the logs (EXPERIMENTALLY-VERIFIED).**
- Default/file-backed runs print `the pre-state is file-backed (VICTORY_PRE_STATE_FILE_MB; on by default
  on a small host): its pages are the file cache, not commit mb=12288 small_host=true`
  (`run-q156-base-1.err.log:1733`, `run-fab-def-1.err.log:1724`, `run-fab-def-2.err.log:1747`,
  `run-q156-base-3.err.log:1798`); older S4.x binaries print the `VICTORY_MIRROR_FILE_MB` wording
  (`run-s42b-parent-1.err.log:1803`, and the same line in s42b-new-2/s42c-new-2/s42d-new-3).
- The four `=0` runs print **no such line at all**, and their placement line says
  `file-backed 0 MB of 0 MB offered (0 MB handed out of 0 MB reserved, file allocation not known)`
  (`run-q156-fs0-1.err.log:11023`, `run-fab-fs0-1.err.log:13528`, plus the clean `=0` runs). All
  historical removal runs in section 6 have the file-backed line (207-227 MB of 12,288 offered).

**No GPU-visible difference is expected from the pre-state.** The pre-state holder is the CPU reference
only; the GPU reads the card side, and the unit tests' design is explicit that the two-sided copy's CPU
side is what the title's bytes are merged against (`shadow.rs:558-563`). At both fs0 removals the
holders report **0 misses**, **0 fell back whole**, **0 pages left unread**, **0 file allocations
refused** (lines cited in section 3), so no "wrong bytes" defect path was engaged. **SOURCE-CONFIRMED +
EXPERIMENTALLY-VERIFIED.**

**Observability gap.** Nothing printed by default says the pieces are private: `PRE_PIECE_BYTES` does
not record the backing, `PRIVATE_CPU_BYTES` covers only `CardCpu::Private`, and the only counter that
would expose it is `SPARSE_ECHO[4]` ("{} private pre-state pieces made"), printed only under
`VICTORY_SPARSE_ECHO_STATS=1` (`shadow.rs:604-610, 1029-1033, 5128-5132`). **SOURCE-CONFIRMED.**

## 3. The two fs0 removals as the logs state them

### 3.1 q156-fs0-1 (fence 3651, 12:55:24 local)

| field | value | citation |
|---|---|---|
| run start / world / loss | 12:54:04 / 12:55:18 / 12:55:24 (loss 6 s after the watcher saw the world) | `run-q156-fs0-1.err.log:1,11122`; `auto-enter-q156-fs0-1.log:45` |
| removal | `0x887A0006`, `relay: the device was lost before fence value 3651 was reached` | `run-q156-fs0-1.err.log:11122` |
| at the removal | process committed **14,646 MB**, card 6,087 of 6,857 MB, shared 1,906 MB | `run-q156-fs0-1.err.log:11022` |
| placement at loss | device-local 2,466 (929 MB), CPU-visible 4,435 (1,344), staging 95 (733), CPU-mapped VRAM 3,234 (2,444); DXGI local 6,087/6,857, shared 1,906/7,183; dense shared/private/file-backed 0/0/**0 of 0 offered**; no-pre-state 517 copies 464 MB, 372 promoted (267 MB), **0 fell back**; pieces **3,398 / 212 MB / 368 copies / 0 misses**; read-only mapped 190 of 4,096; allocators 729+61; sends 10,489 (883 MB no before-hash); in-flight 85,119 checks all clean | `run-q156-fs0-1.err.log:11023` |
| flights | **25 flights, 245 lists**; oldest **#3651, 8 lists** (75, 789, 875, 93, 1010, 1069 ...) | `run-q156-fs0-1.err.log:11024` |
| when the device went | submitting thread **between submissions** (nothing of ours running), of 0 lists, **5,096.8 ms**; pipeline library no call running, file mapped, pages not zero; objects let go at once 0 / after a running submission 2,048,824; submissions **started 3,675 finished 3,650** | `run-q156-fs0-1.err.log:11025` |
| last 3 frame lines (before loss) | -5.9 s: **3.2 fps, 310.8 ms/frame** (prep 66.7, GPU 4.8, copy-back 10.7 ms), 1,668 draws/frame, dropped 400; -11.7 s: 2.8 fps, 354.4 ms, GPU 82.1, 1,156 draws, dropped 1,100; -18.8 s: 3.0 fps, 337.5 ms, GPU 47.7, 1,077 draws, dropped 812 | `run-q156-fs0-1.err.log:10984,10528,9331` |
| last `memory now` | -6.2 s: committed 14,702 MB, card 5,957/6,869, shared 1,884 | `run-q156-fs0-1.err.log:10925` |
| last `compile memory` | -1.8 s: process 14,675 MB private, 10,831 in memory; PC **1,216 MB free, 1,269 MB left to commit**; 1,162 compiles started/finished, 1,033 waited (19,026 ms), 9,717 put off; `pressured=true` | `run-q156-fs0-1.err.log:11021` |
| last `process memory` | -5.6 s: 14,738 MB private (10,824 in memory), 26,233 MB committed found in 104,121 regions; PC **1,271 MB free** | `run-q156-fs0-1.err.log:10995` |
| newest trail event | **-6,111.3 ms**: sweep of 20 host copies of textures (5,760 KiB); the trail has 96 events, mostly pipeline-library makes and sweeps | `run-q156-fs0-1.err.log:11026-11121` |
| instrumented lines | DRED block **ABSENT**, clamp-ring report **ABSENT**, slot-check **ABSENT**, `title sends left out` **ABSENT** (0 hits each; the switches were not set) | `auto-enter-q156-fs0-1.log:1` |

### 3.2 fab-fs0-1 (fence 4755, 15:07:50 local)

| field | value | citation |
|---|---|---|
| run start / world / loss | 15:06:04 / 15:07:18 / 15:07:50 (loss 32 s after the watcher saw the world) | `run-fab-fs0-1.err.log:1,13627`; `auto-enter-fab-fs0-1.log:46` |
| binary | census release `8C6AF953...` 108,331,623 B, hash recorded per run | `auto-enter-fab-fs0-1.log:2`; `summary-fab-fs0-1.txt:2` |
| removal | `0x887A0006`, `relay: the device was lost before fence value 4755 was reached` | `run-fab-fs0-1.err.log:13627` |
| at the removal | process committed **15,705 MB**, card 6,222 of 6,863 MB, shared 2,295 MB | `run-fab-fs0-1.err.log:13527` |
| placement at loss | device-local 2,915 (958 MB), CPU-visible 6,040 (2,227), staging 146 (849), CPU-mapped VRAM 4,650 (4,151); DXGI local 6,222/6,863, shared 2,295/7,183; dense 0/0/**0 of 0 offered**; no-pre-state 533 copies 465 MB, 381 promoted (268 MB), **0 fell back**; pieces **3,464 / 216 MB / 367 copies / 0 misses**; read-only 191 of 4,096; allocators 1,430+157; sends 15,464 (1,325 MB no before-hash); in-flight 133,013 checks all clean | `run-fab-fs0-1.err.log:13528` |
| flights | **19 flights, 225 lists**; oldest **#4755, 11 lists** | `run-fab-fs0-1.err.log:13529` |
| when the device went | **between submissions**, 0 lists, **4,174.5 ms**; objects let go at once 0 / after a running submission 5,065,573; submissions **started 4,773 finished 4,754** | `run-fab-fs0-1.err.log:13530` |
| last 3 frame lines | -6.1 s: **0.8 fps, 1320.0 ms/frame** (GPU 0.0), 2,294 draws, dropped 6,048; -11.2 s: 1.9 fps, 532.9 ms, GPU 92.1, 1,571 draws, dropped 1,697; -16.9 s: 0.7 fps, 1344.5 ms, GPU 11.3, 2,226 draws, dropped 3,048 | `run-fab-fs0-1.err.log:13474,13209,12851` |
| last `memory now` | -5.4 s: committed 15,718 MB, card 6,133/6,871, shared 2,296 | `run-fab-fs0-1.err.log:13482` |
| last `compile memory` | **-40.6 s**: PC 795 MB free, 847 MB left to commit (no later compile line before the loss); `pressured=true` | `run-fab-fs0-1.err.log:11406` |
| last `process memory` | -5.7 s: 15,780 MB private (11,448 in memory), PC **621 MB free** | `run-fab-fs0-1.err.log:13481` |
| newest trail event | **-5,379.1 ms**: sweep of 40 staging buffers (1,170 KiB) | `run-fab-fs0-1.err.log:13531-13626` |
| instrumented lines | DRED / clamp-ring / slot-check / `title sends left out` all **ABSENT** | `auto-enter-fab-fs0-1.log:1` |

## 4. Clean same-block controls as the logs state them

All six are world-reached with 0 failure lines; each survives ~60 s of gameplay after the world and is
then stopped by the harness. Values are the last sample before the stop.

| run | arm/binary | world→end | last frame | last commit (MB) | file-backed / offered | pieces / copies / misses | no-pre-state / promoted / fell-back | last compile: PC free / commit left | last procmem: PC free | SEND_UNMAPPED |
|---|---|---|---|---|---|---|---|---|---|---|
| q156-fs0-2 | `=0`, AC2B15 | 12:56:51→12:57:51 | 3.2 fps, 313.8 ms, 4,346 draws, drop 547 (`run-q156-fs0-2.err.log:16159`) | 15,270 (`:16182`) | 0 / 0 (`:15832`) | 3,423 / 372 / 0 (`:15832`) | 440 / 390 (270) / 0 (`:15832`) | 1,285 / 566 (`:15708`) | 1,572 (`:16180`) | none |
| fab-fs0-2 | `=0`, 8C6AF953 | 15:09:11→15:10:12 | 1.8 fps, 571.2 ms, 4,406 draws, drop 280 (`run-fab-fs0-2.err.log:16542`) | 15,501 (`:16554`) | 0 / 0 (`:16541`) | 3,441 / 386 / 0 (`:16541`) | 448 / 401 (273) / 0 (`:16541`) | 1,755 / 836 (`:16388`) | 1,972 (`:16550`) | none |
| fab-def-1 | defaults, 8C6AF953 | 14:55:08→14:56:09 | 10.4 fps, 96.1 ms, 4,682 draws, drop 290 (`run-fab-def-1.err.log:17185`) | 15,770 (`:17189`) | **220 / 12,288** (`:16215`) | 3,524 / 416 / 0 (`:16215`) | 448 / 431 (274) / 0 | 1,396 / 1,506 (`:17073`) | 1,289 (`:17190`) | 1 warning at 14:54:50 (793,296 B / 13 chunks, `run-fab-def-1.err.log:9636`) |
| fab-def-2 | defaults, 8C6AF953 | 14:57:31→14:58:32 | 7.1 fps, 140.4 ms, 4,098 draws, drop 332 (`run-fab-def-2.err.log:14697`) | 15,095 (`:14860`) | **214 / 12,288** (`:14696`) | 3,432 / 399 / 0 | 424 / 413 (274) / 0 | 1,872 / 2,173 (`:14608`) | 1,953 (`:14718`) | none |
| q156-base-1 | defaults, AC2B15 | 12:49:01→12:50:02 | 5.9 fps, 170.1 ms, 4,751 draws, drop 318 (`run-q156-base-1.err.log:16651`) | 15,656 (`:16707`) | **218 / 12,288** (`:16650`) | 3,489 / 382 / 0 | 478 / 401 (271) / 0 | 1,916 / 1,189 (`:16459`) | 1,748 (`:16665`) | none |
| q156-base-3 | defaults, AC2B15 | 12:52:53→12:53:54 | 12.4 fps, 80.9 ms, 4,572 draws, drop 277 (`run-q156-base-3.err.log:16228`) | 15,699 (`:16237`) | **218 / 12,288** (`:14451`) | 3,495 / 374 / 0 | 486 / 386 (270) / 0 | 1,459 / 1,036 (`:16085`) | 1,380 (`:16233`) | none |

Additional clean `=0` counter-observations: `q156-hv-fs0-1` (heavy world, clean, 15,142 MB in-run,
file-backed 0/0, pieces 3,326/207 MB, `run-q156-hv-fs0-1.err.log:15930`, `summary-q156-hv-fs0-1.txt:1,5`);
and the diagnostics capture `cap-fs0-1` (section 9.4).

## 5. Feature matrix: fs0 removals vs clean same-block controls

Only rows that are actually measurable from a release log are shown; "-" = no comparative value because
the clean run has no loss bundle. **EXPERIMENTALLY-VERIFIED** unless labelled.

| feature | q156-fs0-1 (removed) | q156 clean controls (base-1/3, fs0-2) | fab-fs0-1 (removed) | fab clean controls (def-1/2, fs0-2) | separates? |
|---|---|---|---|---|---|
| arm fingerprint | file-backed 0/0; no startup line | base: file-backed 218/12,288 + startup line; fs0-2: 0/0 | file-backed 0/0 | def: 220/214 of 12,288; fs0-2: 0/0 | **yes, arm only** |
| loss | 0x887A0006 fence 3651 | none | 0x887A0006 fence 4755 | none | yes by definition |
| world→loss/end | 6 s | 60-61 s (end only) | 32 s | 60-61 s (end only) | no (clean runs are not exposed past 60 s) |
| process commit at loss/last sample (MB) | 14,646 | 15,656 / 15,699 / 15,270 | 15,705 | 15,770 / 15,095 / 15,501 | no |
| last PC free / commit left (MB) | 1,216 / 1,269 | 1,916/1,189; 1,459/1,036; 1,285/566 | 795 / 847 (40.6 s before loss); PC free 621 at -5.7 s | 1,396/1,506; 1,872/2,173; 1,755/836 | **no** - clean fs0-2 (566 MB left) and base-3 (1,036) are as tight; fab-fs0-1 is lowest in its block but fs0-2 clean is close in left-to-commit |
| driver `E_OUTOFMEMORY` pipeline deferrals, last 30 s (sum of N in `pipeline failures: N ... deferred`) | 5,556 | 101 (base-1), 355 (base-3), 3,082 (fs0-2) | 578 | 0 (def-1), 458 (def-2), 118 (fs0-2) | **no** - clean fs0-2 is 3,082 (same arm); the block-level trend is arm > default but not removal > clean |
| memguard last line's free_commit | 347 MB (04:55:06) | 671 / 444 / 376 | 349 MB (07:06:56) | 376 / 755 / 287 | no (all under 1 GB; the gate is active everywhere) |
| last frame | 310.8 ms, 3.2 fps, GPU 4.8, drop 400 | base 170.1/80.9 ms; fs0-2 313.8 ms | 1,320.0 ms, 0.8 fps, GPU 0.0, drop 6,048 | def 96.1/140.4 ms; fs0-2 571.2 ms | **no** - clean fs0-2 is as slow as fs0-1; fab-fs0-1 is worst but fs0-2 is also much worse than defaults |
| flights / lists / oldest lists | 25 / 245 / 8 | - | 19 / 225 / 11 | - | no comparison; inside the stock range (section 6) |
| relay wait / submissions outstanding | 5,096.8 ms / 25 | - | 4,174.5 ms / 19 | - | inside the stock range |
| SEND/DRED/clamp/slot lines | absent | absent (fab-def-1 one SEND warning, early) | absent | same | no class information in any of them |

**Finding.** The only consistent, reproducible difference between the removals and the clean same-block
controls is the arm's memory-placement fingerprint (row 1). Every other candidate feature either lies in
the controls' range (commit, headroom partially, frames relative to the same-arm clean run) or is a
block-level arm difference rather than a removal-vs-clean difference (deferred-OOM counts in the fab
block, frames in both blocks). The two fs0 removals themselves are not alike: 14,646 vs 15,705 MB,
310.8 vs 1,320.0 ms, 25 vs 19 flights, 6 vs 32 s after world, different binaries. **EXPERIMENTALLY-VERIFIED.**

## 6. Historical stock / binary-swap removals (same extraction)

Local time, loss, at-loss memory, and the bundle fields. All are file-backed-pre-state arms (the startup
line is present in every one; values from each run's placement at loss). **EXPERIMENTALLY-VERIFIED.**

| run (local loss) | binary | fence | world→loss | commit at loss (MB) | card / shared (MB) | file-backed of offered | pieces | flights / lists / oldest | relay wait / submissions started-finished | last frame before loss | last compile: PC free / commit left |
|---|---|---|---|---|---|---|---|---|---|---|---|
| s42b-parent-1 11:10:33 (`run-s42b-parent-1.err.log:11224`) | parent S4.1 E87CD5B7 | 3706 | 5 s | 14,389 (`:11124`) | 5,861/6,831 / 2,052 | 207/12,288 (`:11125`) | 3,327 | 20 / 267 / 42 | 5,154.1 ms / 3,725-3,705 | 1.7 fps, 573.2 ms, drop 3,484 (`:10736`) | 684 / 1,363 (`:11123`) |
| s42b-new-2 11:18:16 | old S4.2 23172D40 | 8298 | 49 s | 15,871 (`:15928`) | 6,329/7,015 / 2,011 | 227/12,288 (`:15929`) | 3,642 | 6 / 79 / 1 list (oldest #8298) | 4,906.8 ms / 8,303-8,297 | 1.1 fps, 878.0 ms, drop 346 (`:15792`) | 1,745 / 1,265 (`:15888`) |
| s42c-new-2 11:31:02 | old S4.2 23172D40 | 4542 | 21 s | 14,770 (`:13135`) | 5,999/6,827 / 2,114 | 212/12,288 (`:13136`) | 3,406 | 19 / 210 / 48 | 4,967.8 ms / 4,560-4,541 | 2.9 fps, 342.5 ms, drop 2,611 (`:12970`) | 745 / 682 (`:11471`, 24.6 s before) |
| s42d-new-3 11:54:33 | old S4.2 23172D40 | 8187 | 53 s | 15,039 (`:13641`) | 6,229/6,797 / 1,672 | 214/12,288 (`:13642`) | 3,432 | 20 / 231 / 1 list (oldest #8187) | 4,748.9 ms / 8,206-8,186 | 7.4 fps, 134.3 ms, drop 302 (`:13522`) | 1,206 / 1,045 (`:13640`) |
| q156-up0-2 13:09:42 | fixed AC2B15 (DOCUMENT-SUPPORTED) | 5495 | 29 s | 15,437 (`:14438`) | 6,122/6,829 / 2,318 | 210/12,288 (`:14439`) | 3,365 | 22 / 255 / 1 list (oldest #5495) | 4,972.8 ms / 5,516-5,494 | 2.8 fps, 362.1 ms, drop 3,096 (`:14204`) | 1,161 / 1,152 (`:14436`) |
| q156-vh-probe-1 14:22:30 | probe 78383ABA, `VIEW_HEAP_CLAMP_FITTED=1` | 4501 | 33 s | 13,381 (`:11136`) | 5,689/6,858 / 1,560 | 173/12,288 (`:11137`) | 2,777 | 23 / 236 / 44 | 4,507.3 ms / 4,523-4,500 | 2.9 fps, 349.1 ms, drop 1,733 (`:10744`) | 1,892 / 875 (`:9618`, 19.8 s before) |

Two record-relevant corrections from this table: **`q156-vh-probe-1` is the probe arm, not a stock
arm** (ARGS carry `VICTORY_VIEW_HEAP_CLAMP_FITTED=1`, binary `78383ABA...`; design
`docs/pc-native-memory.md:5201-5203` records it as the probe-arm refutation), and the historical stock
removals run in the **5-53 s** window after world reached, i.e. inside the same post-load hazard window
as the fs0 removals - that is a property of the class, not of the arm. **EXPERIMENTALLY-VERIFIED +
DOCUMENT-SUPPORTED.**

## 7. Answers to the four questions

**Q1 - do the two fs0 removals share the same signature as each other (fence range, commit level,
frame/time-of-run)?** **No, not beyond the class-level bundle.** Fences 3,651 / 4,755 (30% apart);
commit 14,646 / 15,705 MB (~1.1 GB apart); last frame 310.8 / 1,320.0 ms; world→loss 6 / 32 s; 25 / 19
flights; different binaries and blocks. What they do share is (a) the same arm, (b) the same
`0x887A0006` loss seen by the relay while between submissions, and (c) the post-world-load position in
the run. Both values fall inside the historical stock ranges; there is no fs0-specific fence band or
commit plateau. **EXPERIMENTALLY-VERIFIED.**

**Q2 - do they differ from the clean same-block controls in any measurable way other than the arm
switch?** **Only weakly, and not consistently.** Yes, in the fab block the removal run shows the
block's lowest PC free (621 MB at -5.7 s; controls 1,289-1,972), the block's highest last-30 s
driver-`E_OUTOFMEMORY` deferrals among the controls (578 vs 0/458/118), and the block's worst last
frame (1,320 ms vs 96-571). But (i) the q156 block's clean same-arm run (`q156-fs0-2`, 566 MB commit
left, 3,082 deferrals in its last 30 s, 313.8 ms) is as tight/slow as the removed `q156-fs0-1`, and
(ii) all these quantities are the arm-vs-default difference (the fs0 arm is slower and allocates in a
different pattern) rather than a removal-vs-clean difference. No measured quantity separates
"removed" from "same-arm clean" deterministically; the loss bundle itself is the only clean
separation. **EXPERIMENTALLY-VERIFIED.**

**Q3 - do they look like the stock-arm class (descriptor/non-record, no clamp record) or a different
class?** **They look like the stock-arm class at the surface only; the class label cannot be carried
over.** Every release removal in section 6 (including the six file-backed ones) has the same bundle:
`0x887A0006`, relay waiting ~4.2-5.2 s for an unreached fence, submitting thread between submissions,
0 lists, 6-25 flights. That bundle is what a stock-arm release loss looks like, so "same class" is a
reasonable INFERENCE; but the diagnostic identifiers that define the descriptor/non-record class are
**absent from all of them** (no DRED stopped list/op, no page-fault VA, no clamp-ring report, no
slot check), and the only instrumented capture of that class, `run-res8-1.err.log`, has a *different*
relay shape ("the submitting thread was preparing a submission ... of 1 lists, for 571.0 ms",
`run-res8-1.err.log:10684`; DRED stop at `run-res8-1.err.log:10781-10817`). So: **same surface class
as the open residual, INFERRED; descriptor/non-record vs clamp-record vs send class = UNKNOWN** from
these artefacts. **EXPERIMENTALLY-VERIFIED (absence) + INFERRED (same class).**

**Q4 - most probable mechanism for a removal specific to removing the file-backed CPU side, given the
design?** The arm-specific channel is real but small: ~212-216 MB of pre-state pieces move from file
cache to non-reclaimable process commit, and the dense-side path (0 MB here) would also become
system-memory commit (`shadow.rs:232-315, 424-454, 469-490, 1004-1038`). Everything the GPU reads is
unchanged (the pre-state is the CPU-side reference; 0 misses, 0 fallbacks, 0 refused file allocations in
both removals). Ranked explanations and falsifiers are in section 8; the short version is that
**same-class/arm-independent (H2) is the most probable overall reading**, and **commit/physical-memory
amplification (H1) is the only plausible arm-specific mechanism, but it is not supported by the
headroom/deferral figures taken at the losses**. **INFERRED.**

## 8. Ranked hypotheses, labels, falsifiers

### If the association is real (arm-specific mechanism)

**M1 - commit/physical-memory amplification (INFERRED; the design-direction mechanism).**
File-backed pre-state pages are page cache and can be dropped/flushed; with `=0` the same
~0.21 GB becomes page-file-backed commit (`shadow.rs:987-1056, 424-454, 469-490`) on a host that is
already at its commit edge during the post-world compile storm: "the PC has 1216 MB free and 1269 MB
left to commit", `pressured=true`, 9,717 compiles put off (`run-q156-fs0-1.err.log:11021`), and the
driver itself returns `E_OUTOFMEMORY` for pipeline creations thousands of times (section 5). Under
this hypothesis the extra charge and the loss of reclaimable page cache push a driver allocation into
repeated failure/deferral while submitted GPU work cannot retire, ending in a device hang. Evidence
for: the design text itself (`shadow.rs:198-206: "the PC's commit is what the driver's shader compiles
need... File-backed pages are the system's cache, not commit"`), the low headroom at both losses, the
pervasive driver-`E_OUTOFMEMORY` deferrals. Evidence against: the removals are not the tightest
moments measured - clean `q156-fs0-2` had 566 MB commit left, clean `q156-base-3` 1,036 MB, both lower
than `q156-fs0-1`'s 1,269 MB - and `fab-fs0-1`'s last compile line is 40.6 s stale. **Falsified by:**
(i) an interleaved hot-window count in which `=0` removes >=2 while file-backed controls stay clean in
two windows; (ii) a memory-relief variant of `=0` (e.g. lower the read-only mapped cap or staging caps
by >=0.5 GB) showing no change in rate; (iii) the `VICTORY_SPARSE_PRIVATE=1` arm (same memory profile
as `=0`, section 9.3) being clean while `=0` keeps removing.

**M2 - CPU-timing/allocation-pattern perturbation (INFERRED; no direct measurement).**
With no arena, every 64 KiB piece is a separate `VirtualAlloc(MEM_COMMIT)` + first-touch page fault
instead of a `MapViewOfFile` view (`shadow.rs:1004-1038` vs `:1014-1020`), changing the preparing-time
distribution and the relay's queue depth during the load; a borderline GPU command sequence (the open
class) hangs only when the submission pattern lands a particular way. Evidence for: the arm is
consistently slower (frames 1.8-3.2 fps vs 5.9-12.4 fps across blocks), and diagnostics builds (slower
again) have twice been clean after release removals (`cap-s42-1`, design 5201; `cap-fs0-1`, section
9.4). Evidence against: no measured tie between preparing time and the loss; the clean fs0 runs are
equally slow. **Falsified by:** a capture that removes on the diagnostic build at a rate comparable to
the release; or a `=0` variant with pre-touched/warm pieces (same backing, less fault cost) at the same
rate.

**M3 - direct pre-state-content defect (SOURCE-CONFIRMED AGAINST / near-excluded).**
The GPU never reads the pre-state; a missing piece would warn and is counted; both removals report
0 misses, 0 fell back whole, 0 pages left unread, 0 refused allocations (section 3). **Falsified
already** for the sense "wrong bytes reach the card through the pre-state". What cannot be excluded is
an indirect effect through a stale CPU reference changing a send (the old candidate 5,
`docs/research/descriptor-heap-audit.md:237-270`), but the round-137 fix is in these binaries and
`title sends left out` did not fire at either fs0 loss.

### Overall (which reading explains the observations)

**H2 - the arm is a marker, not the cause: same open residual class, bursty, small-sample association
(INFERRED, best supported).** n=2/6 `=0` runs vs 0/4 file-backed defaults in the same two blocks; but
the class removed on file-backed arms the same day and on the same fixed release
(`q156-up0-2`, fence 5495, file-backed 210/12,288, `run-q156-up0-2.err.log:14438-14439`), and six of
the eight historical removals are file-backed arms. The record's design 162 already says the window
"carried the pre-existing removal class" (final-ab-plan H14, `docs/research/final-ab-plan.md:167`).
Falsified by a hot-window count where `=0` removes >=2 with file-backed controls 0 in two separate
windows. **INFERRED.**

**H1/H2 combined reading:** the most probable sentence is "the removals are the class; the `=0` arm may
raise its probability through memory pressure (M1) but nothing measured here shows it; the record
should keep the KEEP decision on the removal+frame evidence and must not record an arm-specific
mechanism until a capture exists". **INFERRED.**

**H3 - the two removals and the arm switch share a hidden confound** (e.g. both blocks had a hot window,
the q156 one because `q156-up0-2` removed 15 min earlier in the same quiet block; the fab one because
the quiet block followed the probe hot window). **UNKNOWN**; not separable without the interleaved block.

## 9. The exact next capture (binary, env, arm), what it decides, and stop rules

The class is the open item; the arm question is a secondary rate question that cannot be closed by the
artefacts on file. The plan below gives one cheap timing-faithful capture (9.1), one full-class capture
the lead has already started (9.2), and one sharp mechanism discriminator (9.3). Run one title at a
time, from the harness directory, never `powershell -File` with a multi-element `ExtraSet`
(`docs/research/final-ab-plan.md:55-56`); keep every artefact.

### 9.1 Timing-faithful clamp capture on the shipping release (first choice; no new build)

Binary: the shipping census release `victory-census.exe` sha256 `6587B577...` 108,332,919 B
(`C:\work\victory-test\victory-census.exe`; re-hash before the block; the current target is the
diagnostics census `3107C150...` so the lead must restore/hash-verify). Why this build: the removals
happened on release builds, and the clamp ring + clamp-source report are **not** feature-gated
(`crates/victory-gpu/src/indirect/clamp_ring.rs:88-93`; wired in `host.rs:1567-1618`), while DRED,
GBV, the debug layer and slot check are `cfg(feature="diagnostics")` only
(`host.rs:2003-2026, 1310-1311, 3392-3426`) - so a release capture keeps the timing and still produces
the clamp-record vs no-record distinction at the loss.

Arm/env (fs0): `VICTORY_PRE_STATE_FILE_MB=0 VICTORY_INDIRECT_CLAMP_RING=1 VICTORY_CLAMP_SRC_CHECK=1
VICTORY_SPARSE_ECHO_STATS=1` (`VICTORY_MEMORY_REPORT=1` is already in the harness). Control: the same
minus `VICTORY_PRE_STATE_FILE_MB=0` (default file-backed), same switches, same build.

Form (2+2, interleaved, 60 s gameplay): `cla-fs0-1, cla-def-1, cla-fs0-2, cla-def-2`; stop on any
removal. The removal run then reports: `at the removal, the lists' clamp notes` / the clamp ring's
`the faulting list ...` section / `its whole records` / `noted after it and not in the ring`
(`host.rs:1582-1598, 1614-1618`), plus `VICTORY_CLAMP_SRC_CHECK`'s source-copy line, the placement
line and the 96-event trail. **This is the cheapest decisive class test**: a clamp record at the stopped
list = clamp-record class; "no journal entries for list X" with records of another list = the
descriptor/non-record class (the same reading the descriptor audit used for `res8-1`,
`docs/research/descriptor-heap-audit.md:54-58`). **SOURCE-CONFIRMED + DOCUMENT-SUPPORTED.**
Falsifier of the plan: if 4 clean runs, the window was quiet - inconclusive, not a negative result.

### 9.2 Diagnostics capture (full class identity): repeat `cap-fs0` interleaved

Binary: diagnostics census `3107C150EA6FAF34...` 133,934,424 B (the lead's `cap-fs0-1` binary,
`auto-enter-cap-fs0-1.log:2`). Env: exactly the lead's `cap-fs0-1` env (DEBUG+DRED+GBV+sparse+
`FILE_MB=0`+CLAMP_RING+CLAMP_SRC_CHECK+SLOT_CHECK) **plus `VICTORY_SPARSE_ECHO_STATS=1`** so the
at-removal line and the placement line name the arm's private-piece count (the only in-log proof
that the pieces are private, `shadow.rs:604-610`). Form: `cap-fs0-2, cap-def-1, cap-fs0-3, cap-def-2`
(60 s gameplay); stop on any removal. A removal then yields the DRED stopped list/op, any page-fault
VA, the clamp report, slot-check findings, the SEND_UNMAPPED warning and the driver-deferral burst -
the full classification. **EXPERIMENTALLY-VERIFIED that the env is read** (`cap-fs0-1` logs
`crash tracing on (device-removed data) breadcrumbs=true markers=true`,
`run-cap-fs0-1.err.log:309`; clamp ring and slot check print; the debug layer is unavailable on this
host, `0x887A002D`, `run-cap-fs0-1.err.log:308`).

### 9.3 Mechanism discriminator: `VICTORY_SPARSE_PRIVATE=1` (no new build)

The `=0` arm's *only* memory difference is where the sparse pieces live. `VICTORY_SPARSE_PRIVATE=1`
makes the pieces private pages while keeping the file arena for the (currently 0 MB) dense sides
(`shadow.rs:1012-1035`). Pair it against the default in a hot window: `spr-1` (SPARSE_PRIVATE=1),
`def-ctrl-1` (defaults), `spr-2`, `def-ctrl-2`. Outcome map: if `spr` removes like `=0`, the
private-commit pieces are the arm-specific factor (supports M1); if `spr` is clean while `=0` keeps
removing, the difference is the arena's absence/its file itself (new question: the file mapping's
presence changes the memory layout, not the commit); if everything is clean, the window was quiet.
**SOURCE-CONFIRMED** (switch and code path), no artefact yet.

### 9.4 What is already on file / in flight (do not re-run blindly)

`cap-fs0-1` ran 15:12:51-15:15:39 local on `3107C150...` with the full design-158 env and the fs0 arm
and **did not remove** (`summary-cap-fs0-1.txt`: `world_reached=True`, `failure_lines=0`; no
`at the removal` line; world reached 15:14:38, last log 15:15:39, i.e. 61 s of gameplay). It is the
first instrumented fs0 capture; it is **clean**, so the diagnostics build's reproducibility at the
next window is the open question (the earlier `cap-s42-1` was clean too, design 5201). This is an
in-flight observation read while the run was finishing, not part of the committed record.
**EXPERIMENTALLY-VERIFIED (artefacts as of 15:17 local).**

## 10. Record nudges (small; for the lead to accept or reject)

1. **"dense CPU sides become system commit"** needs the piece qualification of section 2: in this build
   the dense sides are 0 MB; the file-backed delta is the sparse pieces (~212-216 MB). The existing
   record's "dense CPU sides file-backed 218 MB" figures (e.g. `docs/research/1561-evidence-check.md:85`)
   are the pre-state arena's bytes, which are the pieces here.
2. **The row-1 KEEP evidence** as recorded in design 5227 - "two removals in the alternative arm, every
   same-block default/control clean (11 runs)" - is what the logs show for the *named* controls
   (4 file-backed defaults + the fab dense/arena0 controls), but the same quiet window contains a
   **file-backed arm removal** (`q156-up0-2`, fence 5495, `run-q156-up0-2.err.log:14438-14439`) and the
   same day a file-backed probe-arm removal (`q156-vh-probe-1`, fence 4501). The KEEP decision can rest
   on the two removals + frames, but the record should not imply the class needs the file-less arm.
   **EXPERIMENTALLY-VERIFIED.**
3. **`q156-vh-probe-1` is the probe arm**, not a stock arm (section 6); when it is used as a "stock"
   removal in a table, the caption is wrong.
4. If a capture is ever taken, the at-removal line should print the arm's own engagement (the
   `SPARSE_ECHO[4]` private-piece count; already computed, just not printed by default) - one format
   string, no behaviour change (`shadow.rs:608-609`).

## 11. Limits of this report

- No capture instruments in any removal log: class = INFERRED/UNKNOWN, mechanism = UNKNOWN.
- One removal per arm per block; the same-arm clean runs are one per block; no rate claim is possible.
- Binary attribution: `q156-fs0-1` has no per-run hash (DOCUMENT-SUPPORTED/INFERRED as fixed
  `AC2B15...`); all fab and later runs carry per-run hashes (EXPERIMENTALLY-VERIFIED).
- `perfinfo-after`/`perfinfo-end` are post-kill/post-exit snapshots and are not used as run memory
  (design 5158-5160, `docs/research/1561-evidence-check.md:183-222`); only in-run `memory now`,
  `compile memory`, `process memory` and the at-removal line are used here.
- The 60 s harness window means "clean" cannot exclude a removal after 60 s of gameplay; the removals
  all happen 5-53 s after the world, so the controls are exposed over the relevant window - that is the
  strongest thing the controls say.
