# 156.1 adaptive-default review, rows 1-4: independent evidence check

Read-only verification, 2026-12-02 (13:40-14:10 local), by `evidence-verifier` (delegated). Repo
C:\work\victory, branch `feat/pc-native-memory`. Source was read at HEAD `3c2ebdf` (clean tree); the
record was re-read at HEAD `36f6b44` - a docs-only commit that landed during this check and added design
rows 5130-5135. Rows 1-4 stayed at design 5124-5129 and the line numbers below are unchanged. The check
opened the run artefacts under `C:\work\victory-test` and the repo read-only; no title run was started, no
exe was copied or replaced, no build/test was run, nothing was committed, `E:\` was not touched, and the
only file written is this one.

Evidence labels: **DOCUMENT-SUPPORTED** (stated in design/handoff/worklist), **SOURCE-CONFIRMED** (code
read), **EXPERIMENTALLY-VERIFIED** (value read from the harness's own run artefacts), **INFERRED**,
**UNKNOWN**. In the tables the status column is only about the figure: MATCH = the exact value is in the
artefact, MISMATCH = the artefact holds another value, NOT-FOUND = no artefact records it. A MATCH does not
by itself validate the interpretation put on the figure; section 3 is where interpretations fail.

Sources of record checked:

- `docs/pc-native-memory.md` section 156.1: quiet baseline 5124, row 1 5125, row 2 5126, row 3 5127, row 4
  5129, review table 5102-5110.
- `docs/pc-native-memory-handoff.md` rounds 143-150 addenda, lines 2433-2473 (the handoff still ends at
  round 150 at `36f6b44`; the round-152 heavy baseline is only in design 5135).
- `docs/engineering-worklist.md` lines 996-1005 (the consolidated ledger of the same rows).
- Harness: `run-arm.ps1` (the run protocol), `perfinfo.ps1` (what `commit_total_mb` etc. are),
  `auto-enter.ps1`.
- Run artefacts: `summary-<run>.txt` (field layout verified on all 11 files: `world_reached` line 1,
  `placement_lines` line 2 = last three samples P0/P1/P2, `frame_lines` line 3 = last three, `failure_lines`
  line 5, `last_err_line` line 7), `run-<run>.err.log` (line numbers below are 1-based), `perfinfo-before/after-<run>.txt`,
  `auto-enter-<run>.log` line 1 (`ARGS:` = the switch arm).

## 1. Run inventory, arms, windows and binary attribution

| run | arm (from `auto-enter-<run>.log:1`) | window UTC (perfinfo mtimes) | world/failure (summary:1,:5) | removal |
|---|---|---|---|---|
| q156-base-1 | only `VICTORY_MEMORY_REPORT=1` | 04:47:45-04:50:06 | True/0 | - |
| q156-base-2 | only `VICTORY_MEMORY_REPORT=1` | 04:50:09-04:51:25 | **False**/0 | - |
| q156-base-3 | only `VICTORY_MEMORY_REPORT=1` | 04:51:41-04:53:58 | True/0 | - |
| q156-fs0-1 | `VICTORY_PRE_STATE_FILE_MB=0` | 04:54:02-04:55:28 | True/**2** | 0x887A0006 fence 3651 |
| q156-fs0-2 | `VICTORY_PRE_STATE_FILE_MB=0` | 04:55:33-04:57:55 | True/0 | - |
| q156-trim0-1 | `VICTORY_ALLOCATOR_TRIM=0` | 04:59:53-05:02:16 | True/0 | - |
| q156-trim0-2 | `VICTORY_ALLOCATOR_TRIM=0` | 05:02:21-05:05:15 | True/0 | - |
| q156-up0-1 | `VICTORY_UPLOAD_POOL_MB=0` | 05:05:34-05:07:54 | True/0 | - |
| q156-up0-2 | `VICTORY_UPLOAD_POOL_MB=0` | 05:07:59-05:09:46 | True/**2** | 0x887A0006 fence 5495 |
| q156-buf1-1 | `VICTORY_BUFFER_POOL=1` | 05:25:53-05:28:09 | True/0 | - |
| q156-buf1-2 | `VICTORY_BUFFER_POOL=1` | 05:28:14-05:30:30 | True/0 | - |

Switch attribution is **SOURCE-CONFIRMED** for every run (the `ARGS:` line above contains exactly the
recorded arm; the default runs carry no extra switch). The base runs and the two removal runs the record
labels as removals are labelled correctly; `q156-base-2` is the only run with `world_reached=False` and it
is correctly excluded as a baseline. The summary's failure counter is reproduced exactly by the logs:
base-1/2/3 = 0, fs0-1 = 2, fs0-2 = 0, trim0-1/2 = 0, up0-1 = 0, up0-2 = 2, buf1-1/2 = 0.

Binary attribution: **INFERRED (strong) at best, NOT-FOUND per run.** No artefact under
`C:\work\victory-test` records the layer exe hash or size for a run (grep over the q156 summaries, perfinfo
files, run logs and err logs finds none); `run-arm.ps1:10,22` always starts
`C:\work\victory\target\release\victory.exe` and never hashes it; the banner at `run-<run>.log:2`
("build Xbox Series master (b99f876b...)") is the *title* image build - it is identical for the old-S4.2
`s42e-old-1` run, so it does not identify the layer binary. What can be checked:

- `C:\work\victory\target\release\victory.exe`: 108,355,831 B, mtime 2026-12-02T04:17:53.882Z (12:17:53
  local), sha256 AC2B15BC6920... - identical to the saved C:\work\victory-test\victory-fixed-s42b.exe
  and to the record's AC2B15BC6920. No later build exists in the tree, so the fixed release is the file
  present now and was built at 12:17:53, before every q156 run.
- The saved arm binaries match the record's sizes/hashes: parent E87CD5B7... 108,598,978 B; old S4.2
  23172D40... 108,399,866 B; fixed AC2B15... 108,355,831 B; diag fixed 6BFC64... 133,868,248 B at
  12:36:15; diag S4.2 133,742,468 B (**DOCUMENT-SUPPORTED + SOURCE-CONFIRMED by hashing the saved files**).
- The s42g old-vs-fixed block ran 05:10:51-05:25:37, i.e. between `q156-up0-2` and `q156-buf1-1`; row 4's
  arms therefore started 16 s after the last s42g run. The last s42g run was a *fixed*-arm run and the
  current target file is the fixed exe, so `buf1-1/2` on the fixed release is probable but still only
  INFERRED - no artefact says which saved binary was in place at 05:25:53.

Result: "the q156 runs ran the fixed release" is **DOCUMENT-SUPPORTED + INFERRED**, not
EXPERIMENTALLY-VERIFIED. The record itself does not claim a per-run hash, so this is a limitation of the
evidence, not a contradiction.

## 2. Per-figure checks

### 2.1 Quiet baseline (design 5124; handoff 2440; worklist 999)

| recorded figure | artefact (exact) | status |
|---|---|---|
| fixed release hash AC2B15BC6920 | current target exe / saved fixed binary sha256 AC2B15BC6920... (see 1) | MATCH (INFERRED per run) |
| base-1 last placement sample: device-local 1015, CPU-visible 3382, staging 923, readback 3, CPU-mapped VRAM 7713 MB | `run-q156-base-1.err.log:16650` - "device-local 1015 (929 MB), CPU-visible 3382 (1898 MB), staging 923 (826 MB), readback 3 (1 MB), CPU-mapped VRAM 7713 (3297 MB)" | MATCH (EXPERIMENTALLY-VERIFIED) |
| base-1 pre-state pieces 218 MB in 382 copies, 0 misses | same line - "pre-state pieces (VICTORY_PRE_STATE; the shipping holder): 3489 pieces 218 MB in 382 copies, 0 misses" | MATCH |
| base-1 dense CPU sides file-backed 218 MB of 12,288 offered | same line - "file-backed 218 MB of 12288 MB offered (218 MB handed out of 12288 MB reserved, file allocation 5 MB; 0 allocations refused the file)" | MATCH |
| base-1 copies with no pre-state 478 copies 460 MB, 401 promoted (271 MB), 0 fell back whole | same line | MATCH |
| base-1 read-only mapped 191 MB of 4,096 MB | same line - "read-only buffers mapped in card memory: 191 MB of 4096 MB offered (0 refused the card)" | MATCH |
| base-1 system commit 12,868 -> 13,525 MB; physical available 11,291 -> 10,302 MB | `perfinfo-before/after-q156-base-1.txt` (`commit_total_mb=12868/13525`, `physical_available_mb=11291/10302`) | MATCH |
| base-1 frame 170.1 ms/frame, 159.2 ms GPU, 4,751 draws | `summary-q156-base-1.txt:3` sample 3 - "5.9 fps, 170.1 ms/frame (... 159.2 on the GPU ...), 4751 draws/frame" | MATCH |
| base-2 excluded: world_reached=False, no failure lines, no removal line, loader stall | `summary-q156-base-2.txt:1` False, :5 0; `run-q156-base-2.err.log` has no line matching the summary's failure regex | MATCH |
| base-2 "0 draws/frame, 18.9-52.8 ms frames" | `summary-q156-base-2.txt:3`: sample 1 = "18.9 fps, 52.8 ms/frame ... 0 draws/frame"; samples 2-3 = 31.5/33.2 ms with 3 draws/frame | **MISMATCH in units** - 18.9 is fps, not ms; and "0 draws" is only the first sample (see 3.4) |
| base-3 repeated and valid | summary world True/0, window 04:51:41-04:53:58 | MATCH |

### 2.2 Row 1 - pre-state file budget (design 5125; handoff 2446-2447; worklist 1000)

| recorded figure | artefact (exact) | status |
|---|---|---|
| default `q156-base-3` file-backed 218 MB | `run-q156-base-3.err.log:14451` - "file-backed 218 MB of 12288 MB offered" | MATCH |
| base-3 pre-state pieces 218 MB/374 copies/0 misses | same - "3495 pieces 218 MB in 374 copies, 0 misses" | MATCH |
| base-3 system commit 12,758 -> 13,176 MB (+418) | `perfinfo-before/after-q156-base-3.txt` | MATCH |
| base-3 physical available 11,014 -> 10,768 MB | same | MATCH |
| base-3 frame 80.9 ms at 4,572 draws | `summary-q156-base-3.txt:3` sample 3 - "12.4 fps, 80.9 ms/frame ... 4572 draws/frame" | MATCH |
| fs0-1 file-backed 0 MB | `run-q156-fs0-1.err.log:11023` (the at-the-removal placement line) - "file-backed 0 MB of 0 MB offered ... file allocation not known" | MATCH (sample is the at-removal diagnostic, not a periodic sample - see 3.4) |
| fs0-1 system commit 13,083 -> 24,997 MB (+11,914) | `perfinfo-before/after-q156-fs0-1.txt` | MATCH to file; **interpretation NOT SUPPORTED (3.2)** |
| fs0-1 physical available 2,681 MB after | `perfinfo-after-q156-fs0-1.txt` | MATCH to file; **interpretation NOT SUPPORTED (3.2)** |
| fs0-1 device removal 0x887A0006 at fence 3651 | `run-q156-fs0-1.err.log:11122` - "the device was lost before fence value 3651 was reached ... device removed: ... (0x887A0006)" (duplicate console line :11123) | MATCH |
| fs0-2 file-backed 0 MB | `run-q156-fs0-2.err.log:15832` - "file-backed 0 MB of 0 MB offered" | MATCH |
| fs0-2 system commit 12,859 -> 21,419 MB (+8,560) | `perfinfo-before/after-q156-fs0-2.txt` | MATCH to file; **interpretation NOT SUPPORTED (3.2)** |
| fs0-2 physical available 5,318 MB | `perfinfo-after-q156-fs0-2.txt` | MATCH to file; **interpretation NOT SUPPORTED (3.2)** |
| fs0-2 frame 313.8 ms at 4,346 draws | `summary-q156-fs0-2.txt:3` sample 3 - "3.2 fps, 313.8 ms/frame ... 4346 draws/frame" | MATCH |
| decision KEEP file-backed default | - | DOCUMENT-SUPPORTED; the removal + frame regression support it, the recorded commit/physical basis does not (3.3) |

### 2.3 Row 2 - allocator trim (design 5126; handoff 2452; worklist 1001)

| recorded figure | artefact (exact) | status |
|---|---|---|
| trim0-1/2 both world reached, no failure lines | summaries, world True, failure 0 | MATCH |
| allocators taken anew 0 (lists) + 0 (preludes) | all placement lines in both runs - e.g. `run-q156-trim0-1.err.log:14485` and `run-q156-trim0-2.err.log:17622`, "allocators taken anew 0 (lists) + 0 (preludes)" | MATCH (switch demonstrably active) |
| process commit at last sample 15,179 / 15,150 MB | `run-q156-trim0-1.err.log:15051` "memory now: committed 15179 MB"; `run-q156-trim0-2.err.log:17636` "committed 15150 MB" | MATCH |
| system commit 12,908 -> 13,235 and 13,261 -> 20,274 MB | perfinfo files | MATCH to file; the 20,274 after-sample is the same transient as 3.2 |
| physical available 10,215 / 5,275 MB after | perfinfo-after files | MATCH to file; 5,275 is transient (next before-sample has 10,020 MB free) - see 3.2 |
| frames 306.8 / 290.2 ms | `summary-q156-trim0-1.txt:3` sample 3 "306.8 ms" at 4,774 draws; `summary-q156-trim0-2.txt:3` sample 3 "290.2 ms" at 4,563 draws | MATCH |
| defaults process commit 15,656 / 15,699 MB | `run-q156-base-1.err.log:16707` "committed 15656 MB"; `run-q156-base-3.err.log:16237` "committed 15699 MB" | MATCH |
| defaults system commit +657/+418 MB | perfinfo deltas | MATCH |
| defaults frames 170 / 80.9 ms | base-1 sample 3 = 170.1 ms; base-3 sample 3 = 80.9 ms | MATCH to file; 170.1 is the sample design 5124 itself calls a loading/thermals sample (3.4) |
| table correction: read-only mapped cap is VICTORY_MAPPED_READONLY_MB 4,096, not 3,072; 3,072 is VICTORY_WINDOWS_BAR_MB (unset: 4,096 small shared budget, 3,072 small host, 0 big) | `shadow.rs:673-676` (unwrap_or(4096)); `shadow.rs:2348-2367` (exact branch order); every run's placement line says "of 4096 MB offered" | MATCH (SOURCE-CONFIRMED + EXPERIMENTALLY-VERIFIED) |

### 2.4 Row 3 - upload pool (design 5127; handoff 2458; worklist 1002)

| recorded figure | artefact (exact) | status |
|---|---|---|
| up0-1/2 process commit 15,936 / 15,544 MB | `run-q156-up0-1.err.log:16895` "committed 15936 MB"; `run-q156-up0-2.err.log:14407` "committed 15544 MB" | MATCH |
| defaults 15,656 / 15,699 MB | see 2.3 | MATCH |
| staging 680 / 766 MB | `run-q156-up0-1.err.log:14417` "staging 680 (680 MB)"; `run-q156-up0-2.err.log:14439` - the at-the-removal placement line - "staging 766 (766 MB)" | MATCH (up0-2 value from the at-removal diagnostic) |
| "(defaults ~700-800 MB, same class)" | default arms' last samples: 805 MB (base-3 `:14451`) and 923 MB (base-1 `:16650`); 701 MB is `q156-base-2`'s line (`run-q156-base-2.err.log:6549`, excluded run) | **MISMATCH** (see 3.4) |
| pre-state unchanged 3,473/3,365 pieces 217/210 MB, 0 misses | up0-1 `:14417` "3473 pieces 217 MB in 374 copies, 0 misses"; up0-2 `:14439` "3365 pieces 210 MB in 367 copies, 0 misses" | MATCH |
| up0-1 clean | world True, failure 0, no removal line | MATCH |
| up0-2 device removal 0x887A0006 at fence 5495 | `run-q156-up0-2.err.log:14538,14539` | MATCH |
| process committed 15,437 MB at the loss | `run-q156-up0-2.err.log:14438` "at the removal: process committed 15437 MB, the card's own 6122 MB in use of a budget of 6829 MB, the PC's shared with the card 2318 MB in use" | MATCH |
| frame 362.1 ms, 1,099 draws | `summary-q156-up0-2.txt:3` sample 3 - "2.8 fps, 362.1 ms/frame ... 1099 draws/frame" | MATCH |
| "the default arms were clean throughout" | base-1/base-3 clean, but base-2 is also a default run and never reached the world | partial - needs the exclusion qualifier (3.4) |

### 2.5 Row 4 - buffer pool (design 5129; handoff 2470; worklist 1003)

| recorded figure | artefact (exact) | status |
|---|---|---|
| buf1-1/2 both clean | world True, failure 0 both | MATCH |
| process commit 16,751 / 16,802 MB | `run-q156-buf1-1.err.log:17877` "committed 16751 MB"; `run-q156-buf1-2.err.log:16725` "committed 16802 MB" | MATCH |
| defaults 15,656 / 15,699 MB | see 2.3 | MATCH |
| shared-with-card 2,975 / 2,989 MB vs 1,979 / 2,055 MB | same two lines: shared 2975 / 2989; base-3 `:16237` 1979, base-1 `:16707` 2055 | MATCH (record lists the default pair as 1,979/2,055, i.e. base-3/base-1 order - harmless ordering note) |
| allocators taken anew 1,717+203 / 1,603+171 | `run-q156-buf1-1.err.log:16223` "allocators taken anew 1717 (lists) + 203 (preludes)"; `run-q156-buf1-2.err.log:15110` "1603 (lists) + 171 (preludes)" | MATCH |
| "against the defaults' 154+7" | 154+7 is `run-q156-base-2.err.log:6549` (the **excluded** run; its next sample line is 156+7). The default arms' last samples are **2,405+295** (`run-q156-base-1.err.log:16650`) and **1,628+180** (`run-q156-base-3.err.log:14451`) | **MISMATCH** (see 3.1) |
| "staging/readback/pre-state unchanged" | buf1-1 `:16223` staging 622 MB, readback 3 MB, pre-state 3,574 pieces 223 MB/389 copies; buf1-2 `:15110` staging 766 MB, **readback 23 MB**, pre-state 3,605 pieces 225 MB/417 copies; defaults 805/923 MB, 2/3 MB, 3,489/3,495 pieces 218/218 MB | **MISMATCH as stated** (same class except readback; see 3.4) |
| frames noisy 429.7 / 86.5 ms | `summary-q156-buf1-1.txt:3` sample 3 "429.7 ms"; `summary-q156-buf1-2.txt:3` sample 3 "86.5 ms" | MATCH |
| "~1.1 GB process commit, ~1 GB shared-with-card" (handoff 2468) | deltas: 1,095 / 1,103 MB commit; 920 / 1,010 MB shared | MATCH |
| the "64 MiB L0 blocks sit until empty whole ... past the 8 GiB Windows gives the card" | `pool.rs:1268-1278` (`buffers_on`) comment; `pool.rs:30` `BLOCK: u64 = 64 << 20` | MATCH (SOURCE-CONFIRMED) |

### 2.6 Heavy baseline (design 5135, round 152; added after the checked rows - verified because it is the same section)

| recorded figure | artefact | status |
|---|---|---|
| hv-base-1/2 both world reached, 0 failure lines | summaries | MATCH |
| CPU-mapped VRAM 9,332 / 8,110 MB | summary:2 last samples | MATCH |
| pre-state 218/212 MB in 377/386 copies, 0 misses | summary:2 last samples ("3503 pieces 218 MB in 377 copies, 0 misses" / "3403 pieces 212 MB in 386 copies, 0 misses") | MATCH |
| file-backed 218/212 of 12,288; read-only mapped 191 of 4,096 | summary:2 last samples | MATCH |
| process commit 16,104 / 15,664 MB | `run-q156-hv-base-1.err.log:18636`; `run-q156-hv-base-2.err.log:17178` | MATCH |
| frames 173.4 / 85.4 ms (GPU 143.7 / 114.1) at ~4,550 draws (4,540/4,574) | summary:3 sample 3 | MATCH |
| caveat for the heavy A/B now running | `perfinfo-after-q156-hv-base-1.txt` = 25,575 MB, `perfinfo-before-q156-hv-base-2.txt` = 13,480 MB 5 s later | the same transient as 3.2 - do not read heavy rows' after-commit as memory |

## 3. Findings

### 3.1 [MISMATCH, must fix] Row 4's "defaults' 154+7" is the excluded loader-stall run

The design (5129), handoff (2470) and worklist (1003) all compare the buffer-pool arm's allocator counts
"against the defaults' 154+7". "154 (lists) + 7 (preludes)" is exactly
`run-q156-base-2.err.log:6549` - `q156-base-2`, the run the record itself declares invalid
(`world_reached=False`). The default arms' last samples are 2,405+295 (base-1) and 1,628+180 (base-3).
The comparison is not only sourced from the wrong run, it reverses: base-1's 2,405 is *higher* than either
buffer-pool arm (1,717 / 1,603), so on the default arms' own last samples the allocator figure does not
"show the pooled blocks in use" at all. This is the one place where a run with `world_reached=False` is
used as a default/clean sample - a direct violation of the record's own exclusion.

### 3.2 [EXPERIMENTALLY-VERIFIED harness defect] perfinfo-after is a 3-s post-kill snapshot, not an end-of-run memory figure

`run-arm.ps1:55-59`: the title process is force-killed (Stop-Process -Force), the script sleeps 3 s, and
only then samples `perfinfo.ps1`. In 9 of the 18 runs sampled in and around the quiet block (11 q156 +
6 s42g + the heavy base) the after-commit is 20.3-25.6 GB and the *next* run's before-sample (measured
5-118 s later) is 12.7-13.6 GB - i.e. 7.0-12.2 GB of the charge was still outstanding at the after-sample and
was released afterwards:

| run | after commit (UTC) | next run's before (UTC) | gap | released |
|---|---|---|---|---|
| q156-fs0-1 | 24,997 (04:55:28) | fs0-2 12,859 (04:55:33) | 5 s | 12,138 |
| q156-fs0-2 | 21,419 (04:57:55) | trim0-1 12,908 (04:59:53) | 118 s | 8,511 |
| q156-trim0-2 | 20,274 (05:05:15) | up0-1 13,232 (05:05:34) | 19 s | 7,042 |
| q156-up0-1 | 24,925 (05:07:54) | up0-2 12,973 (05:07:59) | 5 s | 11,952 |
| q156-up0-2 | 24,909 (05:09:46) | s42g-old-1 12,733 (05:10:51) | 65 s | 12,176 |
| s42g-fixed-1 | 25,396 (05:15:39) | s42g-old-2 13,647 (05:15:46) | 7 s | 11,749 |
| s42g-old-2 | 25,266 (05:18:09) | s42g-fixed-2 13,449 (05:18:16) | 7 s | 11,817 |
| s42g-fixed-3 | 24,953 (05:25:37) | q156-buf1-1 13,027 (05:25:53) | 16 s | 11,926 |
| q156-hv-base-1 | 25,575 (05:44:35) | hv-base-2 13,480 (05:44:40) | 5 s | 12,095 |

The other 9 runs sampled in the same chain are clean (after-before deltas -105..+1,025 MB), including
`q156-buf1-1/2` (+405 / -74 MB) - the arm the record measures as ~1.1 GB *heavier* than the defaults - and
the same harness artefact appears in the earlier s42e/s42f blocks too (e.g. `s42e-parent-1`
12,973 -> 25,277 MB; `s42f-fixed-2` 13,205 -> 21,815 MB). So the value is **arm-independent and
run-timing-dependent**, not a property of the switch.

Consequences for the record:

- Row 1's "+11,914 MB" (fs0-1) and "+8,560 MB" (fs0-2) and its "physical available 2,681 / 5,318 MB" are
  post-kill snapshots taken while the killed process's charge was outstanding; they are not the run's
  committed memory. Both alternative runs used for the row show large after-deltas in the quiet block
  (fs0-1 +11,914; fs0-2 +8,560 MB), and the "same window" the record leans on (04:54-05:09) is exactly the
  window where this artefact is frequent.
- Row 2's "physical available 5,275 MB after" (trim0-2) is the same artefact (next before-sample has
  10,020 MB free); the record already calls the system commit "noisy" but still quotes the physical figure.
- The heavy-world baseline already shows the same pattern (25,575 -> 13,480 MB in 5 s), and the heavy A/B
  runs now in flight will repeat it if read the same way.

The root cause is inferred (process teardown/release not complete 3 s after Stop-Process), but the
consequence is measured: the after-sample cannot separate arms by memory.

### 3.3 [Contradiction of the recorded basis] the =0 arm's own in-run committed figures are not above the defaults

The row-1 headline (handoff round 146: "the =0 stock CPU sides arm tripled process commit (up to +11.9 GB)")
is not supported by the numbers the same runs report while alive:

- `q156-fs0-1` at its removal: `run-q156-fs0-1.err.log:11022` "at the removal: process committed
  **14646** MB"; `q156-fs0-2` last sample: `run-q156-fs0-2.err.log:16182` "memory now: committed **15270** MB".
- Default arms: `run-q156-base-1.err.log:16707` "committed **15656** MB"; `run-q156-base-3.err.log:16237`
  "committed **15699** MB".

The =0 arm's own committed figure is 14.6-15.3 GB against the default's 15.7 GB - not higher. The recorded
"tripling" exists only in the post-kill system snapshot. What remains solid for row 1 is the removal
(`q156-fs0-1`, fence 3651) and the frame regression (last frame samples 310.8 / 313.8 ms at 1,668 / 4,346
draws against the default's 80.9 ms at 4,572 draws - 2/2 alternative runs much slower). The record's sentence
"the commit/physical-availability and frame evidence is what decides the default" should become "the removal
and frame evidence decides the row; the perfinfo after-sample does not measure the run's memory".

### 3.4 [Minor mismatches / inconsistent labels to correct]

1. Row 3: "defaults ~700-800 MB" staging - the default arms' last samples are 805 (base-3) and 923 MB
   (base-1); 701 MB is the excluded base-2's placement line. State "805/923 MB".
2. Row 4: "staging/readback/pre-state unchanged" - buf1-2's readback is 23 MB against 2-3 MB in the
   defaults; staging 622/766 vs 805/923 MB; pre-state 3,574/3,605 pieces (223/225 MB) vs 3,489/3,495
   (218/218 MB). "Same class, readback +20 MB in buf1-2" is honest; "unchanged" is not.
3. Baseline 5124: `q156-base-2` "18.9-52.8 ms frames" - 18.9 is fps; the samples are 52.8, 31.5, 33.2
   ms/frame, and "0 draws/frame" is only the first of the three (3 draws in the other two). The stall
   conclusion is unaffected.
4. Row 2: the default frames "170 / 80.9 ms" reuse base-1's 170.1 ms sample that design 5124 itself treats
   as a loading/thermals-phase sample; either drop it or label it.
5. Row 3: "the default arms were clean throughout" - base-2 is a default arm and never reached the world;
   add the exclusion qualifier.
6. Rows 1 and 3 cite placement figures from the two removal runs that are the "at the removal, the layer's
   memory:" diagnostic line (fs0-1 file-backed 0; up0-2 staging 766 / pre-state / process committed 15,437),
   not from a periodic sample. That is legitimate for a loss-time figure, but the record should say so.

### 3.5 Adjacent claims in the same rounds (checked because the task names rounds 141-152)

- S4.2-fixed tally "16 clean runs (s42e 6, s42f 4, s42g 6), zero fixed-arm removals": **MATCH** - exactly
  16 `summary-s42[efg]-*.txt` exist, every one `world_reached=True` and `failure_lines=0`; the old-arm runs
  s42g-old-1/2/3 are clean too (so "inconclusive" is the correct verdict). Saved binaries' sizes/hashes
  match the record (see 1). Per-run exe hash still NOT-FOUND (same limitation as q156).
- There is an **aborted third-pair trace** the record does not mention: `s42f-old-3` started 04:45:58, world
  reached 04:47:11, no failure lines, and its log stops at 04:47:32 with **no summary and no perfinfo-after**
  (the harness process was interrupted). "s42f stopped after two pairs" is right for completed runs, but an
  aborted old-arm attempt exists; worth one clause in the trace.
- Handoff round 149 / design 5128: "s42g was launched 4 minutes after the `q156-up0-2` removal at 13:09" -
  the removal is 05:09:42.8 UTC and the first s42g perfinfo-before is 05:10:51 (**1 min 9 s** later), so
  "4 minutes" is wrong by the artefacts. It does not change the block's outcome (all clean) but the
  "the window had cooled before the block began" wording should be checked against the 69 s gap.

### 3.6 Out-of-scope cross-checks (flag only, owners: cap-auditor / lead)

- The design review table (5102-5110) still lists the read-only-mapped cap as 3,072 MB (line 5108) although
  row 2's correction says it is 4,096 (`shadow.rs:673-676`); the table row should be fixed with it.
- The unset `VICTORY_WINDOWS_BAR_MB` default on this host is **4,096 MB, not 3,072** (worklist 1002 says
  3,072): `shadow.rs:2359-2365` returns 4,096 when the shared budget is small, and this host's DXGI shared
  budget is 7,183 MB (< 10 GiB) with mapped card memory present. This is the cap-auditor's row; it is
  already recorded in `docs/research/heavy-world-pass.md`.

## 4. What the record can keep (verified solid)

- Every row-1/2/3 figure matches its artefact except the interpretation caveats in 3.2/3.3 and the one
  mis-stated range in 3.4.1 (row 3 staging); row 4 matches except "154+7" (3.1) and "unchanged" (3.4.2).
- Removal fences and codes (3651, 5495, 0x887A0006), world/failure flags, base-2's exclusion, switch arms
  (ARGS lines), pre-state/staging/placement/allocator-class figures, all `memory now:` process-commit figures,
  and the frame samples quoted by the record are exact.
- The default decisions themselves are defensible with the surviving evidence: row 1 - the removal and the
  2/2 frame regression; row 2 - no measured movement (the alternative's process commit is 477-549 MB lower,
  acknowledged); row 3 - no memory benefit plus the removal (window not the switch, as recorded); row 4 -
  the +1.1 GB commit / ~1 GB shared cost and the source-grounded L0-block mechanism.
- The buffer-pool arm - the one the record measures as ~1.1 GB heavier - shows after-sample deltas of only
  +405 / -74 MB (no post-kill inflation at all), a direct demonstration that the after-sample does not track
  run memory.

## 5. Record corrections needed (in the order worth applying)

1. **design 5129, handoff 2470, worklist 1003** - replace "the defaults' 154+7" with "the default arms'
   2,405+295 / 1,628+180 (last placement samples; 154+7 is `q156-base-2`, the excluded run)".
2. **design 5125, handoff 2444/2447, worklist 1000** - rewrite row 1's basis: drop the commit/physical
   sentence; add that `perfinfo-after` is sampled 3 s after Stop-Process (`run-arm.ps1:55-59`) and that
   12,138 / 8,511 MB of fs0-1/fs0-2's after-commit was released by the next before-sample; state the in-run
   committed figures (14,646 / 15,270 MB) and rest the row on the removal + frame regression.
3. **handoff 2444 headline** - "the =0 arm tripled process commit (up to +11.9 GB)" is not supported; replace
   with the removal + frame evidence, and note the after-sample caveat.
4. **design 5126, handoff 2452, worklist 1001** - mark "physical available 5,275 MB after" as a post-kill
   snapshot too (the next before-sample has 10,020 MB free), and fix "frames 170/80.9" labelling.
5. **design 5127, worklist 1002** - staging "~700-800 MB" -> "805 / 923 MB (last samples)"; qualify
   "default arms were clean throughout".
6. **design 5129, worklist 1003** - "staging/readback/pre-state unchanged" -> the measured values in 3.4.2.
7. **design 5124** - base-2 "18.9-52.8 ms frames" -> "18.9 fps, 52.8 ms/frame (first sample); 31.5/33.2 ms
   after; 3 draws/frame on the last two".
8. **design 5108** - the review table's mapped-read-only cap 3,072 -> 4,096 (row 2's own correction).
9. **handoff 2464 / design 5128** - "4 minutes after the removal" -> 69 s (perfinfo timestamps).
10. **optional trace note** - the aborted `s42f-old-3` run (world reached, 0 failures, no summary/
    perfinfo-after) in the s42f record.
11. **harness (do before reading the heavy A/B)** - `run-arm.ps1` should sample `perfinfo-after` only after the
    title process is really gone (poll process count / wait for commit to settle), or sample `memory now:`
    in-run and use that as the memory figure. Without this the heavy rows will reproduce row 1's error.

## 6. Next actions

1. Apply corrections 1-11 (the lead commits; this check wrote no code and ran no title).
2. Re-read the heavy A/B runs (row 1 heavy `q156-hv-fs0-1` is in flight now; rows 2/3 next) with in-run
   `memory now:` as the memory figure and the frame line as the second figure; do not use `perfinfo-after`
   commit/physical for arm comparison until the harness is fixed.
3. If the record wants a defensible row-1 memory claim, add a targeted same-shape re-measure with the fixed
   sampling (in-run commit sampling at the end of the world stay is enough; no new instrument).
4. Cap rows / heavy baseline: not in this check's scope beyond 2.6/3.6; hand the two cap notes to
   cap-auditor (they are already in `docs/research/heavy-world-pass.md`).
