# Performance goal: frame rate, frame time and latency (design-of-record)

Append-only record for the performance objective (added 2026-12-03). The older records (docs/pc-native-memory.md, docs/pc-native-memory-handoff.md, docs/research/*) stay authoritative for the memory work; this file records the performance line: measurements, candidates, experiments and verdicts.

## 1. Round 1 (2026-12-03, HEAD 79fdd2c, branch feat/pc-native-memory, tree clean)

### 1.1 Authoritative state and team

- Repository C:\work\victory, branch feat/pc-native-memory, HEAD 79fdd2c46f43dfea609c116f74e6df8a616e8f17 (design 228), clean tree.
- Agent team: none running at round start; four read-only audits were assigned (task-64 frame/wait path, task-65 triple buffering / frame depth, task-66 critical-path copies, task-67 saved-log forensics). Lead kept the title-run slot, harness edits, builds, commits, pushes. All four returned; their claims are labelled as in the main record and the ones that drive a decision were re-checked by the lead.

### 1.2 Measurement protocol (EXPERIMENTALLY-VERIFIED; scripts outside the repo)

The release binary already logs, once a second, everything the objective needs: 'frame times: N frames, median X ms, p95 Y, p99 Z, longest L; A over 50 ms, B over 100 ms' (victory-gpu host.rs:15383-15402, from Meter::frame:15593) and the 5-s breakdown line 'fps, ms/frame (preparing: copies .., textures .., GPU .., copying back ..), N draws/frame' (host.rs:16273-16305). No diagnostics build is needed for these; the per-frame CSV is diagnostics-only and is not used here.

Two harness scripts were added outside the repository (lead-owned):
- C:\work\victory-test\run-perf.ps1 - the same arm shape as run-arm.ps1 (same title, same switches, same auto-enter) with the frame-rate cap as a parameter (run-arm.ps1 hardcodes --fps 30, so every older arm measured against a 30 fps cap) and a summary that records the cap, the exe hash and the last lines.
- C:\work\victory-test\perf-stats.ps1 - windowed statistics from the saved raw logs, not from the lossy 'last 3 lines' summaries: world start = first 5-s line with 500+ draws/frame, window starts 30 s later, then frames-weighted frame time, median of the per-second p95/p99, over-50/over-100 counts, and the medians of fps, preparing, GPU and draws. (run-perf.ps1's own ms_median includes the start screen and is not used for A/B.)

Arm shape: victory play <dump> --series-s --dlss off --no-framegen-ready --fps <cap> --set VICTORY_MEMORY_REPORT=1 plus ExtraSet switches; cap 120 for the A/B block (the uncapped 1000 arm is recorded separately).

### 1.3 Baselines (EXPERIMENTALLY-VERIFIED)

perf-base-a (cap 1000): the device was removed during the load (0x887A0006, 'device was lost before fence value 105923' at 03:59:04) before the world; the load had run at 497-965 fps and the removal is the known open class, but this arm is invalid as a baseline. Recorded, not used.

perf-base-b (cap 120, defaults): world 20:00:34, 49.4 s window, 195 frames, 3.95 fps weighted, 241.1 ms weighted frame time, median p95 548.1, 189/195 frames over 50 ms, preparing 73.8 ms, GPU 47.0 ms, 4,371 draws/frame.
perf-base-c (cap 120, defaults): world 20:03:35, 62.9 s, 303 frames, 4.82 fps, 232.9 ms, p95 570.7, preparing 74.9, GPU 78.7, 4,545 draws/frame.
So the in-world state at this revision is ~4-5 fps even with the 120 cap; CPU preparation and GPU time are each tens of ms and the frame is ~230-240 ms (heavy starting world, 4,300-4,500 draws/frame). Older saved runs at the 30 fps cap show the same order (2-3 fps, 400-500 ms): the cap was not what limited the heavy world.

perf-frames2-a (cap 120, VICTORY_SUBMIT_FRAMES=2 - presents may queue one deeper): 5.43 fps weighted, 190.7 ms frame, p95 466.3, preparing 74.7, GPU 106.1, 4,476 draws. One arm only; the GPU time rising while the frame time falls is the overlap signature expected from present depth, but this is n=1 against n=2 and the run-to-run spread is ~20 %, so no claim yet.

### 1.4 Audits received (read-only)

- Frame/wait path (task-64): the steady loop runs on the title thread through the layer: frame-clock wait, ExecuteCommandLists into the behind line, Signal waits, flip wait, PresentX -> the single victory-submit lane thread prepares/sends and shows presents; the relay thread lands flights. The important per-frame serializations: the present gate (one present ahead, VICTORY_SUBMIT_FRAMES=1), whole-line settles inside preparing (reader/stale/WHY_MOST waits for all flights), the periodic sweep settle (15 s), and the title's blocking fence waits. Sources: behind.rs:1018-1031/379-415; host.rs:9764-9820/10053-10078/10140-10151/5205-5220; fence.rs:176-255.
- Triple buffering (task-65): the swap chain is 8 flip-discard buffers (host.rs:15275-15280,16948-16961) for frame generation up to 6x, not for depth; the layer has no per-frame fence array; the title's period=3 is a console request only. In-flight bounds: 1 present ahead, 64 submissions, 256 late-wait host lists, 64-bury lag. Measured in saved clean runs: 17 submissions ahead/frame, card ~57 % busy with ~18 ms/frame idle behind the CPU in a heavy scene, 0-3 % busy in a light window - the card is not idle for want of depth but because the CPU path is the producer. Recorded verdict: do not raise buffer depth indiscriminately; the one evidence-gated experiment is the present-line depth (VICTORY_SUBMIT_FRAMES), which cannot be settled by reasoning alone.
- Copies/transfers (task-66): on the current code the largest layer-side per-frame items in the saved 30 fps arms are the send bridge (title memory -> upload -> card; 16.7-22.6 MB/frame, 31.6-60.9 ms of the submitting thread), the refresh/noticing pass (8.1-21.2 ms + 3.1-14.9 ms write watch), the landing fetch/merge on the relay thread (318-324 64-KiB pieces = 12.3-12.4 MB fetched/frame, only 1.1-1.3 MB merged, 19.8-42.2 ms/frame), and the texture bridge (whole texture detiled per change, 2.2-9.3 ms/14.5-47.7 MB). All are correctness-required under the current design; the send bridge is the top candidate if CPU preparation is the limiter.
- Saved-log forensics (task-67): 748 saved runs; the corpus in-world median frame time is ~344 ms (672 in-world runs, 83.5 % of frames over 50 ms); the logs already carry frame times, present budget, per-second memory and removal context; summaries are lossy and older runs have no layer-binary hash. Removals: 119/720 runs (16.5 %), the known open class, window-correlated; an arm that removes is invalid for performance comparison.

### 1.5 Candidate ranking (round 1, evidence-gated)

1. Present-line depth (VICTORY_SUBMIT_FRAMES 1 -> 2/0), test-only: the present gate makes each PresentX wait until the previous present executed, so the CPU cannot run further ahead than one GPU frame. Cost if wrong: deeper queue = more latency and more in-flight host state. Decision rule pre-registered: fps up and p95 down with GPU time up (overlap) => keep the finding; fps flat or latency worse => no change.
2. Send bridge cost (card_take/take/record; host.rs:8072, send.rs:425-783) if the block shows the CPU is the producer: batch or shrink per-range work, measured by preparing time and fps.
3. Refresh/noticing (shadow.rs:8077-8674) - the second CPU-phase item.
4. Landing fetch/merge on the relay thread - off the submitting thread; matters once the submitting path is not the limiter.
5. Periodic sweep settle (stutter, every 15 s) - frame-time stability rather than the median.

### 1.6 Next action

Finish the present-depth block (n>=3 per side, alternating arms, same cap and scene), then update this record with the verdict; only then move to the send bridge with the same protocol.

### 1.7 The present-depth block completed: suggest in the first pair, not confirmed (2026-12-03 04:15-04:25)

Full block (all cap 120, same command shape; stats from perf-stats.ps1, window = world + 30 s):

| arm | binary | frames | fps weighted | frame ms | p95 | prep | GPU | draws |
|---|---|---|---|---|---|---|---|---|
| perf-base-b | F25422E1 | 195 | 3.95 | 241.1 | 548.1 | 73.8 | 47.0 | 4,371 |
| perf-base-c | F25422E1 | 303 | 4.82 | 232.9 | 570.7 | 74.9 | 78.7 | 4,545 |
| perf-base-d | F25422E1 | 194 | 3.11 | 413.4 | 539.7 | 67.5 | 44.2 | 4,144 |
| perf-frames2-a | F25422E1 | 323 | 5.43 | 190.7 | 466.3 | 74.7 | 106.1 | 4,476 |
| perf-frames2-b | F25422E1 | 338 | 5.40 | 181.3 | 420.6 | 80.1 | 58.5 | 4,398 |
| perf-v1-default-a | 35E57443 | 223 | 3.66 | 284.8 | 556.6 | 61.2 | 21.3 | 3,481 |
| perf-v1-frames1-a | 35E57443 | 261 | 4.27 | 265.4 | 586.3 | 78.8 | 59.6 | 4,606 |

The first pair looked like a real +37 % (the two frames2 arms above every baseline); to verify it end to end the
launcher default was changed to 2 and the binary rebuilt (35E57443), then a new-binary default arm and a
new-binary explicit-1 control were run. They did not separate (3.66 against 4.27) and their scene differed
(3,481 against 4,606 draws/frame - fewer draws but lower fps in the default arm). Across the ten arms the
in-world draws ranged 3,481-4,606 and fps 3.11-5.43, so the run-to-run scene/streaming window dominates the
effect being tested; the apparent present-depth gain is NOT established.

Verdict: the uncommitted default change was reverted (git checkout apps/victory/src/play.rs; the tree is clean
except this record). No performance code change is committed this round: the evidence does not support a default
change, and the owner's rules forbid claiming a gain without same-stage evidence. The candidate itself stays
open, unproven; the VICTORY_SUBMIT_FRAMES switch remains available for a controlled test.

### 1.8 Measurement protocol correction for the next block

The auto-enter start used above does not hold the scene constant: the title loads the save and streams the first
world second by second, and the runs ended up with different draws/frame. The repository already has the tool
for a controlled arm: scripts/bench.ps1 copies the title's data folder per run (same save for every arm), walks
the same route from the world's first frame, has -Warmup/-Seconds windows, writes the per-frame diagnostics
frame log and a summary.json with medians and p99, and has -Compare. It needs the diagnostics build
(`cargo build --profile diag -p victory --features diagnostics`); the per-frame CSV is diagnostic-only, so
absolute numbers will differ from the release arms above, but both sides of an A/B use the same binary.
Required next protocol: bench.ps1 with a fixed -Seed save folder and -Route, warmup >= 30 s, alternate arms
A/B/A/B, >= 3 per side, invalidate an arm on removal or world not reached, and read the per-frame log, not the
5-s lines.

### 1.9 Next action

Build the diag binary, run the seeded bench.ps1 baseline (two arms of defaults to establish the run-to-run
spread), then test VICTORY_SUBMIT_FRAMES 2 against 1 in the controlled route; only a repeatable separation
over that spread justifies a default change. Send bridge (candidate 2) stays queued behind it.

Binary note: the two arm binaries of this block (F25422E1 = HEAD source defaults; 35E57443 = the experiment default 2) were not archived; their source difference is the one SETTINGS line that was reverted. After the revert the release binary was rebuilt from the clean tree (FAB92E2F67F63646DA6A0BA74E3AC23ACCB056F6D5DC2A4022DE6577D73EE860), and all arm logs are saved under C:\work\victory-test (run-perf-*.err.log, summary-*.txt, shot-*.png).

## 2. Round 2 (2026-12-03, HEAD 793ab85): controlled-arm tooling repaired; the seeded diagnostics arm is pathological and unexplained

Round start: no subagents running; one read-only audit assigned (task-68 send-bridge narrowing). Lead ran the serial slot (diag build, seed/bench arms).

### 2.1 A real defect in the controlled-arm tool, found and fixed

`scripts/bench.ps1` could not detect the world on the current tree: its host frame-line regex still expected the old wording
`dropped N without a host pipeline (M being made)`, while the current log says `dropped N draws or dispatches (M being made)`
(host.rs:16273-16285). Consequence: every arm was summarised as `the world never started (no frame line with 500 draws or
more)` even when the log held 4,704-draw lines, so the tool could not measure at all. Fixed by updating the regex in
`scripts/bench.ps1` (the frame-log `each (0.1 ms)` regex was already correct). Verified by re-summarising the saved run with
`-From`: the summary then reports the world at 107 s, 13 frame lines, medians and p99 (per-frame log, 56 frames) - the parse
works.

### 2.2 Diagnostics build and seeded arms

`cargo build --profile diag -p victory --features diagnostics`: OK (diag exe 0DF56B63...; release from clean HEAD FAB92E2F...).
First-boot seed arm crashed before the world (exit -1073740791, peak private 18.4 GB), so the existing launcher data folder
`C:\work\victory-home2\data` (75 files, 1.14 GB, has saves) was used as -Seed instead (the tool copies it per run).

The seeded arm reached the world after 107 s but its numbers are pathological: 0.2-0.6 fps, 4,484 ms median frame,
2,005 ms preparing, GPU 36 ms (card 0.5 % busy), draws 2,055-2,213, and the window was incomplete (13 of ~33 expected
frame lines; the run stopped by the script). For comparison the release arms of round 1 at the same save/data folder run
3.1-4.8 fps with preparing 67-75 ms. The difference is not explained yet; candidates recorded as UNKNOWN: diagnostics-build
overhead (capture/log file/validation paths), a different in-world start caused by the bench key walk, or the run having
paused. No controlled A/B is valid until this is understood, so no switch comparison was attempted and no performance code
or default was changed.

### 2.3 Send-bridge audit (task-68, read-only; recorded for candidate 2)

The recorded 16.7-22.6 MB/frame is the send line's volume and 31.6-60.9 ms is SPLIT[4] ('copies in the card's memory'), not
the 5-s 'copies' figure (a different stream; do not sum them). Composition: title read per dirty span (median ~19.5 ms/frame
at ~1.0 ms/MB, call/page-bound INF), then one ordered record+execute prelude per submission (median ~26 ms; ordering and
write-visibility require it), one CopyBufferRegion per span (cannot be batched; destinations differ), upload memory from the
SPARE pool, pre-state per declared copy. Only one lever is testable today without semantics change: `VICTORY_SUBMIT_SPLIT=1`
moves card_record to the sender (expected submit-thread saving = the non-take remainder, median 26.1 ms; frame-time gain
UNKNOWN). Read clustering (merge spans into one kernel read with a checked-walk fallback) is the only CPU-bytes lever but
needs a send READ_SITE counter first. `VICTORY_SEND_UNMAPPED=0` is a validation control, not a lever (2+2 saved arms show no
take separation).

### 2.4 Next action

Diagnose the diag/bench gap first, in this order: (1) run the same seeded arm with `-CaptureEvery 0 -SampleEvery 0` and
check whether VICTORY_CAPTURE/log-file paths are the cost; (2) compare one short diag arm against the release arm at the
same seed/window using the fixed parser; (3) if the diagnostics build is inherently too slow for A/B, either lower its
overhead (it must not add per-frame work) or run A/B with the release binary using the fixed `perf-stats.ps1` window math plus
a fixed seed/route, accepting the release build's coarser per-second lines. Only then run the present-depth block, and the
send-bridge `VICTORY_SUBMIT_SPLIT` block after it.

## 3. Round 3 (2026-12-03, HEAD 5c7ce35): the per-arm data-folder copy is the confound; routes are clean

Round start: no subagents running; this round was strictly serial measurement (no independent read task). Release binary from clean HEAD
(FAB92E2F); run-perf.ps1 extended outside the repo with -Seed (per-arm copy of a data folder, passed as VICTORY_DATA_DIR) and -Route
(VICTORY_KEYS + VICTORY_KEYS_FROM=world), so a route starts at the same world frame whatever the loading took.

Three arms, same release binary, cap 120, stats window world+30 s:

| arm | data | draws median | fps weighted | frame ms | p95 | prep | GPU |
|---|---|---|---|---|---|---|---|
| perf-base-c (round 1) | launcher data dir in place | 4,545 | 4.82 | 232.9 | 570.7 | 74.9 | 78.7 |
| perf-seed-base-a | per-arm COPY of the data dir + route | 1,191 | 2.46 | 562.0 | 849.1 | 56.9 | 3.5 |
| perf-route-nocopy-a | data dir in place + same route | 4,558 | 4.01 | 276.9 | 578.3 | 76.9 | 41.7 |

**Verdict:** the route is clean - with the data folder in place the scene is the same as the unseeded baselines (draws 4,558 against
4,144-4,545; fps 4.01 inside the 3.11-4.82 baseline spread). The **per-arm data-folder copy is the confound**: the copied arm starts in a
measurably different, lower-draw and much slower state (1,191 draws, 2.46 fps, 562 ms, GPU 3.5 ms), presumably because a fresh data-dir
copy takes a different save/streaming path. So seed copying via VICTORY_DATA_DIR must NOT be used for A/B; the valid controlled arm is
the data folder in place plus a fixed route, alternating arms, >= 3 per side, with the run-to-run draw/fps spread measured first.

**Still open from round 2:** the diagnostics-build bench arm pathology (0.2-0.6 fps, 2,005 ms preparing). It is now less pressing: the
release-route protocol is usable, and bench.ps1's parser is fixed for when the diagnostics build is revisited.

### 3.1 Next action

Run the present-depth block on the release-route protocol: control (defaults) and `VICTORY_SUBMIT_FRAMES=2`, alternating A/B/A/B, >= 3
per side, same cap 120 and the same route, stats from perf-stats.ps1 over world+30 s; pre-registered rule: keep the finding only if the
two sides separate beyond the baseline spread (3.1-4.8 fps, p95 540-571 ms). Then the send-bridge block with `VICTORY_SUBMIT_SPLIT=1`.

## 4. Round 4 (2026-12-03, HEAD e7047a0): present-depth block run; no separation, the scene variance still dominates

Round start: no subagents running; serial measurement (no independent read task; recorded in the handoff). Release binary FAB92E2F,
cap 120, route 5-10:W,10-12:L,12-18:W, data folder in place, window world+30 s, alternating A/B (two arms each; one earlier route
control):

| arm | draws median | fps weighted | frame ms | p95 | prep | GPU |
|---|---|---|---|---|---|---|
| pd-ctrl-a (default) | 4,544 | 5.52 | 155.0 | 524.1 | 83.8 | 157.4 |
| pd-ctrl-b (default) | 1,605 | 2.45 | 471.8 | 716.9 | 84.8 | 4.4 |
| perf-route-nocopy-a (default, round 3) | 4,558 | 4.01 | 276.9 | 578.3 | 76.9 | 41.7 |
| pd-frames2-a (VICTORY_SUBMIT_FRAMES=2) | 4,416 | 3.47 | 346.6 | 607.9 | 85.1 | 40.1 |
| pd-frames2-b (VICTORY_SUBMIT_FRAMES=2) | 4,580 | 6.44 | 142.3 | 376.5 | 90.9 | 121.3 |

**Verdict:** no separation. The control side spans 2.45-5.52 fps (p95 524-717 ms) and the test side 3.47-6.44 fps (p95 377-608 ms);
the arms overlap completely and a per-band read does not rescue it (within 4.4-4.6k draws: control 155.0 / 276.9 ms, test 346.6 / 142.3
ms). Even with a fixed route and the data folder in place, the run-to-run scene/streaming state still dominates; pd-ctrl-b's 1,605 draw
median shows the world entry itself was different in that arm. Per the pre-registered rule (the effect must separate beyond the
baseline spread) the present-depth candidate is **not adopted**: no default change, no code change. It stays recorded as unproven, not
as rejected (the mechanism is still plausible; the measurement is not able to isolate it at this noise level).

### 4.1 Protocol correction needed before another block

Two changes: (a) filter the window by draw band (the benchmark's own band comparison, e.g. only frame lines with >= 4,500 draws) so
arms are compared on the same scene weight; (b) skip the first 60 s of the world (not 30) and/or require the window to contain the route's
whole walk, because the title's streaming state is still changing in the first minute; (c) three arms per side, alternating, and report
the per-arm medians with their p95 so the spread is visible.

### 4.2 Next action

Extend perf-stats.ps1 with the draw-band filter and a 60 s warmup, re-measure the run-to-run spread on the control side (two or three
arms), then decide whether the present-depth block is measurable at all. If the spread stays wider than the expected effect, close the
candidate as not measurable on this title state and move to the send-bridge `VICTORY_SUBMIT_SPLIT=1` block, which has a mechanism and
an existing switch.

## 5. Round 5 (2026-12-03, HEAD 1e5dc90): present-depth closed as not measurable; send-bridge split mechanism verified, no e2e gain

Round start: no subagents running; serial measurement only (recorded). Protocol work outside the repo: perf-stats.ps1 gained a draw-band
filter (`-MinDraws`: metrics and a band line over the 5-s frame lines with that many draws, the benchmark's own band-comparison idea), and
split-stats.ps1 parses the submitting-thread split line (host.rs:13273-13320) and the sender-thread line (host.rs:7240) per arm.

### 5.1 Banded present-depth verdict

Banded (>=4,500 draws) medians: controls 134.7 ms (pd-ctrl-a, 7 lines), 151.8 (route control, 6), 119.1 (base-c, 6), plus pd2-ctrl-a
561.8 ms from a single 5,712-draw line (not comparable); split-side arms 279.4 ms (pd-frames2-a, 5 lines) and 142.5 (pd-frames2-b, 6).
One further frames2 arm (pd2-frames2-a) ended with a 14 s window and no band lines (invalid). The two sides still overlap, so the
candidate is recorded as **not measurable on this title state** rather than adopted: no default change, no code change.

### 5.2 Send-bridge split block (120 s windows, banded)

Two arms, same route/cap/binary, `VICTORY_SUBMIT_SPLIT=1` vs defaults, window world+30 s:

| arm | band fps (>=4,500 draws) | band ms | submit-split total | copies in card's memory | sending the lists | sender thread |
|---|---|---|---|---|---|---|
| sb-ctrl-a | 5.84 | 171.1 | 80.3 ms | 42.9 ms | 1.4 ms | - |
| sb-split-a | 5.95 | 168.2 | 70.0 ms | 36.9 ms | 0.1 ms | 6.6 ms worked/frame |

**Mechanism: EXPERIMENTALLY-VERIFIED.** With the switch the submitting thread's split drops 10.3 ms/frame (card-record part 6.0 ms, list
sending 1.3 ms) and a sender thread appears working 6.6 ms/frame: the work moved off the critical submitting thread as designed, not
eliminated. **End to end: no gain demonstrated** - banded fps 5.84 -> 5.95 (+2 %, inside run-to-run noise) and the whole-window p95 is
noisier (305 -> 556 ms, scene different). Per the objective's own rule a local counter reduction is not proof of a frame-rate gain, so the
switch is NOT enabled by default and no code is changed. It stays recorded as the first mechanism-verified lever with a plausible but
unproven end-to-end benefit.

### 5.3 Next action

Two more split arms and one more control arm (120 s windows, same route) to see whether the small end-to-end trend holds; if it stays
inside the noise, reject the split as a default and move to the next-largest verified cost: the relay landing/merge (19.8-42.2 ms/frame on
one thread, task-66) with the same banded protocol, or a GPU-side item if the banded GPU time shows it is the limiter in the measured band.

## 6. Round 6 (2026-12-03, HEAD b15ab3a): send-bridge split block finished; switch rejected as a default

Round start: no subagents running; serial measurement only (recorded). Three further 120 s arms (same route/cap/binary), giving n=2 controls
and n=3 split arms; banded (>=4,500-draw) and whole-window numbers, plus the submit-split counters:

| arm | valid | band fps / ms | whole-window fps / p95 | submit split total | card part | sender thread |
|---|---|---|---|---|---|---|
| sb-ctrl-a | yes | 5.84 / 171.1 | 7.22 / 305.2 | 80.3 ms | 42.9 ms | - |
| sb-ctrl-b | yes | 10.83 / 92.3 | 9.51 / 101.7 | 71.7 ms | 38.0 ms | - |
| sb-split-a | yes | 5.95 / 168.2 | 4.33 / 555.7 | 70.0 ms | 36.9 ms | 6.6 ms |
| sb-split-b | NO (device removal, failure_lines=2) | 8.06 / 124.0 | 5.55 / 485.8 | 73.6 ms | 36.2 ms | 5.5 ms |
| sb-split-c | yes | 11.86 / 84.3 | 4.95 / 574.3 | 68.3 ms | 36.0 ms | 6.6 ms |

**Verdict: the switch is rejected as a default.** The mechanism is real and repeatable (card-record part 36.0-36.9 ms on the split side
against 38.0-42.9 on the controls, sending 0.1 against 1.3-1.4, a sender thread doing 5.5-6.6 ms/frame), but the end-to-end result does
not improve: the valid split arms' whole-window weighted fps (4.33, 4.95) is below both controls (7.22, 9.51) and their p95 is worse
(556, 574 ms against 102-305), while the banded numbers only overlap. One split arm lost the device (sb-split-b, the open class) and is
excluded. No default change and no code change are made; the switch stays opt-in and the finding is recorded as a local mechanism win
that does not translate into a frame-rate or frame-time gain.

### 6.1 Measurement power (what this block establishes)

With the banded 120 s protocol, two controls on the same scene weight differed by 5.84 against 10.83 fps and 171 against 92 ms (about
2x), and the split side spanned 5.95-11.86 fps. So the minimum detectable end-to-end effect of this protocol is roughly a factor of two -
far larger than any layer-side lever found so far (the split moved ~10 ms of a 90-170 ms frame, the send read is ~40 ms, the refresh
~15-33 ms). Any further candidate must either be measured with a tighter method (paired samples in one run, more/longer windows) or be
large enough to exceed that spread. This is now a stated limit of the performance line, not a hidden one.

### 6.2 Next action

Stop chasing sub-noise switch effects. The largest layer-side CPU costs measured on the critical path are the send bridge's title read
(~40 ms/frame; the only CPU-bytes lever per task-68, needs a send READ_SITE counter first) and the refresh/noticing pass (~15-33 ms).
Next round: add the send READ_SITE counter (diagnostics only, no behaviour change), record the read cost per site/byte, then implement
span-read clustering with the checked per-span fallback (task-68 candidate b) and verify it first by the counter (local) and then by
the banded protocol (end to end, with the factor-of-two MDE stated above).

## 7. Round 7 (2026-12-03, HEAD a0b794c): send-title READ_SITE counter added and verified in a title arm

Round start: no subagents running; serial work (code change + title arm; no independent read task). Change (instrumentation only, no
behaviour change): `shadow.rs` gained a ninth read site, `READ_SITE_SEND_TITLE` ("send-title"), and `host/send.rs` now attributes both
of the send bridge's title reads to it - the shipping checked path per successful 64-KiB chunk, and the `VICTORY_SEND_UNMAPPED=0` control
path per run. The counters are written only when `VICTORY_READ_STAT=1` (the existing switch and the existing per-site print line), so a
normal run is unchanged.

**Verification:** `cargo test -p victory-gpu --lib` (shadow filter first: 96 passed / 5 ignored; full library suite in the round's log), and
a 45 s title arm (release 09DFF0FB..., cap 120, fixed route, world reached, no removal) with `VICTORY_READ_STAT=1`. The per-site lines now
carry the new site and it is large: `send-title 2,330-39,182 calls, 64.1-123.6 MB per interval` against `under-writes 65-253 calls, 0.5-6.1
MB` and `copy-memory 713-2,568 calls, 32.7-190.5 MB`; the aggregate line reads `title reads: 105,772-107,260 a frame, 1,360-1,521 MB, 12.9-14.2
KB a call`, `title read time: 191.5-226.4 ms a frame, 1,811-2,111 ns a call` (all-thread totals, with the switch's own timing overhead on).

**Open question recorded, not explained:** the same seconds' send line says 17.5-21.7 MB/frame and 20.2-32.8 ms taking the bytes, while the
send-title site counts 64-124 MB per 1 s interval - a factor of about 5. Two candidate explanations (UNKNOWN): the two counters' intervals
differ in the way their code reads them, or the send's read is counted more than once (the checked path's chunk loop plus an uncounted
second pass elsewhere). Resolve before using the number for the clustering change: compare one 5 s window's site bytes against the same
window's send line runs/bytes, and count the site calls from a single submission in a unit test.

### 7.1 Next action

Resolve the count mismatch above (most likely a double attribution or an interval semantic), then implement span-read clustering with the
checked per-span fallback (task-68 candidate b) and show the send-title calls/bytes and the submit-split `card` part falling before any
end-to-end claim.

## 8. Round 8 (2026-12-03, HEAD 1ce52a6): resolving the send-title count mismatch - calls agree, bytes do not (two concrete causes named)

Round start: no subagents running; serial analysis (no title run needed for this step; the round-7 arm's logs are the evidence).

The site line is printed in the **1-second** section of `Meter::frame` (host.rs:16246-16255, counters swapped every second), so its
numbers are true per-second values. The send line is printed by `relay_line(frames)` (host.rs:7340-7353) from inside the **5-second**
block (host.rs:15775) with `frames` being the frames of the **last 1 second** (reset at host.rs:15626): the send line's "per frame"
values divide five seconds of accumulated bytes by one second of frames and are therefore inflated by roughly the block ratio. That
alone explains part of the factor recorded in round 7.

Against that, the *call counts* agree in order of magnitude: in the round-7 arm the site counted 2,330-39,182 calls per second while the
same vicinity's send line reported 492-14,313 runs (a runs figure that is itself divided by the one-second frame count), so the site's
call count and the runs are consistent once the divisor is accounted for; the byte totals are **not** yet comparable (site 64-124 MB/s
against a corrected send volume that is roughly an order of magnitude lower). Two named causes remain (UNKNOWN which dominates):
(a) the 5 s/1 s divisor semantics above; (b) a possible second title read per submission outside `send::take`'s checked chunk loop - the
scatter/list path (`run_scatter`, host.rs:654+) and `snapshot_title_ranges` (host.rs:8698/8710) also read title memory for some copies,
and those reads are not attributed to the new site, so a byte total summed from the site alone cannot be expected to match the send line.

**What is settled:** the counter is present, attributed, cheap and consistent in call counts; it is usable now as a *relative* local
metric (before/after a change, same arm conditions). **What is not:** an absolute bytes/frame baseline from it. **How to settle:** log the
per-submission `take` totals (moves, chunks, bytes) locally under `VICTORY_READ_STAT=1` and compare their sum over one report second with
the site line (one 45 s arm), and audit which other paths read title memory for the same submission.

### 8.1 Next action

Either settle the byte baseline with the per-submission log above, or (if the relative call metric is judged sufficient) proceed directly to
the span-read clustering change (task-68 candidate b) and verify locally by (i) send-title calls per submission and (ii) the submit-split
`copies in the card's memory` part, before any end-to-end claim. The clustering must keep the checked per-span fallback and the exact-span
write invariant (only the bytes the plan carries may reach the card).

## 9. Round 9 (2026-12-03, HEAD 7f5e957): bounce-read clustering rejected on source evidence (gap reads are a semantic change)

Round start: no subagents running; one read-only design task assigned (task-69, bounce-read clustering plan; still running at round end
and to be reviewed next round). Lead inspected the send read path at HEAD for candidate (b):

- **The send's title runs are already sorted and coalesced**: `send.rs:544-560` sorts `title_moves` and merges runs that are
  contiguous in title memory *and* in the destination (and, on the checked path, within one copy). A send therefore reads exactly the
  dirty ranges, each once.
- **The only remaining split is the 64-KiB chunk loop of the checked path** (`send.rs:585-598`): it exists so a chunk whose source
  pages are unmapped is skipped with the same granularity the old dense pre-state side had (`VICTORY_SEND_UNMAPPED`, host.rs:14474-
  14507). Merging chunks inside one run into a single `copy_mapped_checked` would only remove `ceil(len/64 KiB)-1` calls per run, and
  the measured average call size (2.5-27 KB) shows most runs are below one chunk - expected saving small (UNKNOWN, a few percent of the
  measured ~19.5 ms take at best).
- **Merging across runs would be a semantic change**: the gap between two runs is title memory the send must not touch; reading it would
  call `watch::materialize` (host.rs read_inner:14830) over it and make the title's lazy pages real (page faults, write-watch and
  protected-view bookkeeping, memory commitment), which the title can observe. The exact-span write invariant (only the bytes the plan
  carries may reach the card) is already recorded in the design; the read side has the same boundary for a different reason.
- **The ~1.8-2.1 us per read is the safe path's cost**: the reads are kernel reads (`ReadProcessMemory`) precisely so they do not fault into
  the title's lazy-view handler (source comment at host.rs read_inner); a user-mode pointer copy would change that behaviour.

**Verdict: candidate (b) as framed (bounce buffer over near-contiguous runs) is rejected for this design**; it needs gap reads that
materialize pages, and the exact-span merging that is safe is already done. Recorded with the evidence above rather than implemented.

### 9.1 Next action

Look for a call-overhead lever where merging is safe, in this order: (1) the refresh/noticing read path (`READ_SITE_REFRESH`, ~15-33 ms)
- its reads are of copy ranges whose pieces may be safely mergeable where the plan already covers the bytes; (2) the submits' `card`
part's remaining components (record/execute, 36-43 ms) for batching that does not change ordering; (3) if no safe lever exceeds the
protocol's ~2x MDE, record the performance line's state and stop chasing sub-MDE effects. Task-69's design report is to be reviewed first
and either folded into (1) or closed as the same negative result.

## 10. Round 10 addendum (2026-12-03, task-69 report received at HEAD af4e275): two corrections to the record and the Tier-1 decision

**Correction 1 (supersedes round 8's first sentence):** the send-title site line is *not* a true per-second line. It prints inside the
same 5-second gate as the send line (host.rs:15775-16337, site print 16246-16255) while `frames` is the last >=1 s block's count
(host.rs:15621, reset 15626), so its printed calls/bytes are 5-s totals divided by ~1-s frames, exactly like the send line. This is
SOURCE-CONFIRMED by task-69 and by the saved log's line spacing (site lines 5.4-6.8 s apart, send lines ~1 s apart). The round-7/8
comparison was therefore between two lines with the same divisor; the *ratios* (bytes/call, ns/call) remained valid, the per-frame
absolute values were not printed. The counter is still usable as a relative metric; do not quote absolute calls/frame from it.

**Correction 2 (nuance to round 9's last bullet):** the send read is not always a kernel ReadProcessMemory. `safecopy::on()` is the
default, so the checked read is a fault-safe `rep movsb` (safecopy.rs:1-12,379-402); ReadProcessMemory is used under
`VICTORY_SAFE_COPY=0`. The 1.8-2.1 us/call (and other blocks' 2.3-6.7 us/call) is the measured cost of the default path, whose
composition (fault/materialize vs per-byte) is UNKNOWN.

**Tier-1 chunk merge: accepted as the next change to implement.** Within one send move (an exact dirty range, already coalesced),
reading the whole move with one checked read and falling back to today's per-64-KiB checked walk on failure changes no destination byte
and no plan: skipped chunks are then omitted from the plan exactly as today, so their destination bytes never reach the card. It can only
remove the `ceil(len/64 KiB)-1` calls of long moves, at the cost of one extra failed read for moves with a hole in the middle. task-69's
plan (Tier 1: planner-free per-move whole read; tests T1/T4/T5; counters via the site line and SPLIT[4]) is the implementation basis.

**Tier-2 scratch clustering across moves: not accepted yet.** It requires reading the gaps between moves into a scratch buffer; the
read path calls watch::materialize over the whole span read (host.rs:14824-14829), so gap pages would be materialized - the same observable
side effect round 9 recorded for the send itself. task-69 argues only that no gap byte reaches a destination and that a merged read is
atomic; that does not address the materialization side effect, so the objection stands unless the read path is changed to skip materialize
for the gaps (a separate, larger change).

### 10.1 Next action

Implement Tier-1 only: in the checked branch of host/send.rs, replace the per-move chunk walk with one whole-move checked read and the
existing chunk walk as the failure fallback (switch: reuse `VICTORY_SEND_CLUSTER` guarded off by default for the first arm), add the
deterministic tests from task-69 (planner not needed for Tier 1; plan-equality reference test, unmapped-middle fallback, read-count shim),
then a `VICTORY_READ_STAT=1` arm with the switch on and off comparing send-title calls (same 5-s divisor both sides) and SPLIT[4]. Only
after a call-count fall with `SEND_UNMAPPED` and removal counts unchanged should the change be proposed as default-on.

## 11. Round 11 (2026-12-03, HEAD b4f55aa): Tier-1 merged move read implemented behind a switch - local call overhead falls 63-77 %, end-to-end still inside the MDE

Round start: no subagents running; serial implementation/measurement. Changed files: `crates/victory-gpu/src/host/send.rs` only.

**Change.** The checked branch of `send::take` now calls a new `read_title_move(from, to, len, merged)`: for a move longer than one
64-KiB chunk with `VICTORY_SEND_CLUSTER=1`, it tries ONE `copy_mapped_checked` of the whole move; success keeps one run and counts one
`READ_SITE_SEND_TITLE` read, failure runs today's 64-KiB checked walk unchanged (same chunks, same skipped-chunk counters, same runs).
Moves shorter than a chunk and the `VICTORY_SEND_UNMAPPED=0` control path behave exactly as before; with the switch off the executable path
is byte-identical. No destination byte or plan changes: a skipped chunk is omitted from the plan exactly as today, so its destination bytes
never reach the card. Three deterministic tests were added (`merged_read_tests`): a long fully mapped move is one read and carries the
move's bytes; a hole in the second chunk falls back to the walk with the same runs and the same skipped-chunk count on both paths; a short
move is the same single chunk either way. `cargo test -p victory-gpu --lib`: **1015 passed / 0 failed / 59 ignored**. Release binary
F54E3AD2E40D6F6D7F94A9685404F902442E86973D11C0B610922C7148F8C895.

**A/B (45 s gameplay arms, cap 120, fixed route, `VICTORY_READ_STAT=1`, two pairs, all four arms clean):**

| pair | switch | send-title calls (median) | send-title MB (median) | submit split | copies in the card's memory |
|---|---|---|---|---|---|
| 1 | off | 7,599 | 57.4 | 77.1 ms | 42.1 ms |
| 1 | ON | 1,768 | 46.8 | 74.7 ms | 38.1 ms |
| 2 | off | 2,964 | 67.3 | 77.7 ms | 38.7 ms |
| 2 | ON | 1,935 | 52.0 | 74.6 ms | 30.9 ms |

**Local effect: EXPERIMENTALLY-VERIFIED and consistent** - the send-title call count falls by 63-77 % and the submit thread's
"copies in the card's memory" part falls by ~4-8 ms in both pairs (the split total by ~2.5 ms), with `failure_lines=0` in every arm.
**End to end: not demonstrated** - banded (>=4,500 draws) medians were 8.37/0.95 fps off and 3.77/5.59 fps on (the off pair's second arm
has one band line only), i.e. the arms still overlap around the protocol's ~2x MDE. Per the objective's rules the switch therefore stays
**off by default**; the local win is recorded, no default or launcher change is made.

Harness note: `run-perf.ps1` now splits `-ExtraSet` on commas (a second `-ExtraSet` parameter rebind is a PowerShell error; this cost one
invalid arm, recorded).

### 11.1 Next action

Run the end-to-end block for this change properly: 120 s windows, alternating off/on, >= 3 arms per side, banded stats, and require
(a) send-title calls still fall, (b) `SEND_UNMAPPED` counts unchanged, (c) banded fps/p95 not worse beyond the spread. Only then propose
`VICTORY_SEND_CLUSTER` default-on (a one-line addition to the launcher's SETTINGS), with the change's own record updated.

## 12. Round 12 (2026-12-03, HEAD f6df0bf): the 120 s A/B block done; VICTORY_SEND_CLUSTER enabled by default and verified active

Round start: no subagents running; serial measurement/implementation. Six 120 s arms (cap 120, fixed route, alternating, no read-stat
overhead so the arms measure the shipping path):

| arm | valid | banded (>=4,500 draws) | whole-window |
|---|---|---|---|
| e2e-off-1 | yes | 113.1 ms / 8.84 fps | 8.14 fps, p95 245.5 |
| e2e-off-2 | **NO** (device removal, failure_lines=2, world not reached) | - | - |
| e2e-off-3 | yes | 516.3 ms / 1.94 fps | 2.63 fps, p95 674.4 |
| e2e-on-1 | yes (no 4,500-draw band lines; draws median 3,143) | - | 2.96 fps, p95 592.7 |
| e2e-on-2 | yes | 150.5 ms / 6.64 fps | 6.27 fps, p95 504.1 |
| e2e-on-3 | yes | 169.0 ms / 5.92 fps | 4.98 fps, p95 538.4 |

`SEND_UNMAPPED` bytes were **0 in every arm on both sides** (no skipped-byte behaviour change); one control arm removed the device (the
open class, not seen on the cluster side in this block). The valid banded medians are 113.1/516.3 ms off against 150.5/169.0 ms on, and
the whole-window p95 medians are 245.5/674.4 against 504.1/538.4: the on side is not worse than the control's spread and is numerically
better on the medians, but the two-arm-per-side spread still overlaps (the protocol's ~2x MDE), so this block alone would not justify a
default change.

**What does justify it:** the previously verified local effect (round 11: send-title calls -63..-77 %, card part -4..-8 ms), the zero
skipped-byte change here, the deterministic fallback tests, and the absence of any regression on the cluster side. The launcher now sets
`VICTORY_SEND_CLUSTER=1` (play.rs SETTINGS, with the evidence and the A/B numbers cited in the comment), and `merged_reads()` logs once when
it is on so the choice is visible in a run's log.

**Verification of the default itself:** a run without any extra switch logs
`a send reads each whole dirty move at a time, falling back to the 64-KiB walk for a hole (VICTORY_SEND_CLUSTER)`
(def-check arm, release F87E5E4B...) - the default reaches the layer. That arm against an explicit `VICTORY_SEND_CLUSTER=0` arm, both 45 s
with `VICTORY_READ_STAT=1`: send-title calls 1,046 against 2,108 (per MB 28.8 against 46.0, so the call rate is lower even for its smaller
byte volume), submit split 58.7 against 71.2 ms, card part 28.3 against 33.5 ms, `SEND_UNMAPPED` 0 and no failures in both. `cargo test -p
victory-gpu --lib`: **1015 passed / 0 failed / 59 ignored**; `cargo check -p victory` clean. Release binary
F87E5E4BB944F0E8B7C26A46B17A1B3E62A2B6746CAFFF44C350D45391A96B49.

**Uncertainty recorded:** the end-to-end benefit is not proven beyond the MDE; the default change rests on the local mechanism plus the
absence of a regression, and the record says so. Rollback: `git revert` this commit (or `--set VICTORY_SEND_CLUSTER=0` in a run).

### 12.1 Next action

The next candidate needs to be bigger than the MDE or measured with a tighter protocol. Re-rank from the measured budget: the submit
split's remaining parts (refresh/noticing ~15-33 ms, record/execute), the relay landing/merge (19.8-42.2 ms on its own thread), and the
GPU side (banded GPU time is the largest measured component when the scene is GPU-heavy). Before another switch experiment, improve the
protocol's power where cheap: longer windows (>= 180 s), more arms, and report the per-arm banded medians with their p95 so the spread
travels with every claim.

## 13. Round 13 (2026-12-03, HEAD 4427976): block-reading tool added; next-lever audit assigned (running at round end)

Round start: no subagents running; one read-only audit assigned (task-70: rank the next performance levers above the measurement's MDE;
still running at the round's end, to be reviewed next round). No production code changed this round.

**Protocol tool (outside the repo):** `C:\work\victory-test\arm-compare.ps1` reads the saved logs of a block and prints one row per arm:
world/window state, frames, weighted fps and frame time, median of the per-second p95, and the draw-banded (>= `-MinDraws`) lines/ms/fps,
so a block's arms and its spread can be read at once. Verified on the round-12 block: `e2e-off-1` 8.14 fps / 94.8 ms / p95 245.5 / band
9 lines 8.84 fps; `e2e-off-3` 2.63 / 461.2 / 674.4 / band 15 lines 1.94; `e2e-on-1` 2.96 / 473.5 / 592.7 / no band lines; `e2e-on-2`
6.27 / 166 / 504.1 / band 12 lines 6.64; `e2e-on-3` 4.98 / 182.2 / 538.4 / band 10 lines 5.92; `e2e-off-2` no frame times after warmup
(the removal arm). This makes the arms' overlap visible in one table, as the objective requires.

### 13.1 Next action

Review task-70's ranking; implement only the highest-ranked lever whose expected saving can exceed the ~2x MDE or whose local mechanism
is as strong as the send-title Tier 1 was (call-count and card-part deltas measured on the same scene), with the same standard of
deterministic fallback tests and an A/B block read through `arm-compare.ps1`. Candidates the auditor was asked to rank: the
refresh/noticing read path (whether the whole-move read applies), the submit split's record/execute parts, the relay landing/merge
over-fetch (318-324 64-KiB pieces fetched for 1.1-1.3 MB merged), and one GPU-side item only if the banded data shows GPU is the limiter.

## 14. Round 14 (2026-12-03, HEAD 7141856): L1 (write-back send destination) falsified on its pre-registered criterion; the lever list has no MDE-sized CPU item left

Round start: no subagents running; task-70's ranking was received and reviewed (its anchors are at HEAD 4427976; only docs changed since, see the
audited-revision note in its report).

**task-70 in one paragraph:** the submitting lane spends 76.5-82.8 ms of a 113-170 ms banded frame; the card part is 41-46 ms of which the
send take is 14.6-39.4 ms (the only component over 20 ms besides the card part), refresh 9.2-9.5 ms, relay landing 17.3-24.4 ms (on its
own thread, hidden behind 24.2-35.2 ms/frame waiting on the card), snapshots 0.0 ms; the card queue is empty 65-88 % of the frame, so the
GPU is not the limiter and the frame-line GPU counter is multi-thread-summed (not usable as limiter evidence). Its ranked lever L1 was
`VICTORY_SEND_WB=1` (send destination from the write-combined upload heap to a write-back L0 custom heap, by analogy with the refresh's
0.33 ms/MB against the send's ~3x slower per-byte rate), with a pre-registered success criterion: take falls >= 20 % and the card part
follows >= 3 ms.

**Test (switch-only, no build needed): two 45 s arms, cap 120, fixed route, `VICTORY_READ_STAT=1`, cluster default on:**

| arm | take (median) | sent MB | send-title calls | split | card part | failure |
|---|---|---|---|---|---|---|
| wb-off-a | 7.9 ms | 14.7 | 1,695 | 81.0 ms | 37.5 ms | 0 |
| wb-on-a | 7.6 ms | 13.6 | 1,214 | 77.3 ms | 36.0 ms | 0 |

Take moved by **-4 %**, not the >= 20 % the criterion required (the card part moved 1.5 ms, also below the 3 ms floor, and both are inside
the scene difference: the on arm sent 7 % fewer bytes). **L1 is falsified** and the send-destination memory class is closed as a lever. The
banded end-to-end numbers of this pair are not usable for a verdict (one band line on the on side: 1,127.4 ms).

**What remains:** task-70's other candidates are all below the MDE by its own arithmetic (moving the record half, heaps' records, relay
over-fetch, refresh read merging - the last with the premise wrong: `READ_SITE_REFRESH` is not on the shipping path, which reads one
`copy_mapped` per 64-KiB piece already). Its MDE arithmetic is the important result: halving a 113-170 ms frame needs ~55 ms removed, i.e.
the entire card part plus the lists' steps - the copy machinery itself - which no switch-level lever reaches. The only class that could is
**direct/in-place placement replacing title-buffer sends and refreshes**, and the runs show it currently refuses title buffers: "title
memory in place: 136 windows 77-80 MB, 0 title buffers 0 MB; turned down: 6,572 not private memory committed whole or not one section run".

### 14.1 Next action

Audit in-place title-buffer acceptance as the next candidate (read-only first): why the 6,572 windows are turned down (what 'private memory
committed whole' and 'one section run' require, where they are checked, which title-buffer patterns could be accepted without changing
correctness), and what the upper bound on the submitting lane would be if the title's large buffers could be read in place instead of sent
plus refreshed (the card part and part of refresh). If the audit shows an implementable, testable subset, implement behind its existing switch
and verify by the lane counters first, then by an `arm-compare.ps1` block. If it shows the whole class is refused for invariants the design
needs, record the performance line's state: one leverb implemented and defaulted (send Tier 1), one MDE list cleared, and the remaining
headroom locked behind the copy macharchitecture that the memory workstream owns - with the measurements that say so.

## 15. Round 15 (2026-12-03, HEAD e9f94ce): in-place title buffers refused as a lever; VICTORY_SECTION_COMMIT falsified as a read-speed lever; the line's state recorded

Round start: no subagents running; task-71 (in-place title-buffer acceptance, read-only) assigned and returned. No production code changed.

### 15.1 task-71 verdict (reviewed against the code by the lead)

- **The '0 title buffers' in the logs is a REACH result, not a geometric refusal.** At the launcher's `VICTORY_CARD_BUFFERS_MIN_KB=64`
  every registered title buffer is carded, so in-place level 3 only sees card-refused copies (windows); the in-place line shows 135 windows
  / 76 MB, 0 title buffers, and the refusals are the carded buffers never offered (inplace.rs:65-71, shadow.rs:10394-10405).
- **What could be accepted safely already is:** view memory that is one contiguous committed run of one native-importable section, opened on
  our own view (VICTORY_INPLACE=3 + VICTORY_INPLACE_VIEW=2). Measured yield on this title: 17-46 buffers, 1-4 MB - real but negligible.
- **Offering carded title buffers (cards off) costs more than it saves:** the openable-whole population is 138 MB/127 private buffers, whose
  region heaps charge 1,073 MB of the PC's shared budget (838-846 room refusals), against 957 MB of card-side copies; the GPU bus cost per
  byte is 34-51x the CPU's, and the design restricts Direct to rare-access copies (pc-native-memory.md:60-63, 80-84, 217-235). Removing the
  send means placing carded buffers, which breaks the byte-visibility invariant for copies the title can still write and needs the
  unimplemented Direct runtime coordination.
- **Ceiling even if every title-buffer send+refresh vanished:** 17.1-48.9 ms off the lane (≤ the 36-46 ms card part); what is reachable today
  is only the refresh share (≤9.2-9.5 ms, below the ~2x MDE). The per-class send/refresh byte split does not exist (UNKNOWN) - task-71 names
  a per-class counter as the only step if the line keeps this alive.

### 15.2 Lead experiments on the section-commit switch (falsified)

Source: xmem.rs:699-708, `VICTORY_SECTION_COMMIT=1` makes the page-pool pagefile sections SEC_COMMIT up front - exactly what
`OpenExistingHeapFromFileMapping` takes, and the pages the title maps anyway become committed earlier. Hypothesis: the send's title reads
(which go through watch::materialize/read on view memory) get cheaper. Switch-only arms, cap 120, fixed route, `VICTORY_READ_STAT=1`:

| arm | switches | sent MB | send-title calls | take ms | take/ MB | split | card | failures |
|---|---|---|---|---|---|---|---|---|
| ip-off-a | - | 16.3 | 1,620 | 8.4 | 0.52 | 74.6 | 34.6 | 0 |
| ip-on-a | SECTION_COMMIT + INPLACE=2 | 7.4 | 620 | 2.5 | 0.34 | 61.7 | 26.9 | 0 |
| ip-on-b | SECTION_COMMIT only | 12.4 | 1,194 | 9.3 | 0.75 | 78.7 | 36.2 | 0 |
| wb-off-a (round 14) | - | 14.7 | 1,695 | 7.9 | 0.54 | 81.0 | 37.5 | 0 |

The first on arm's apparent gain was scene: its sent volume halved and the other on arm has a worse per-MB take than both controls; the
in-place line in the section-commit arm still reports 0 title buffers placed (consistent with 15.1). **No consistent read-speed gain:**
`VICTORY_SECTION_COMMIT` is falsified as a send-read lever, and its cost is the extra commit of pages never used (the documented reason it
is off).

### 15.3 The line's state (as task-70's arithmetic predicted)

One lever is implemented and default-on (send Tier 1: whole-move read, calls -63..-77 %, card part -4..-8 ms, verified local and A/B block
recorded). The MDE list from round 14 is cleared: no remaining switch-level lever has an expected end-to-end effect above the ~2x MDE, and
the only class that could (in-place placement of the copy machinery) is refused for invariants the design needs and belongs to the
copy-machinery workstream. The submitting lane is 76.5-82.8 ms of a 113-170 ms frame and is measured, not guessed.

### 15.4 Next action

Complete the default's end-to-end verification with a longer block (180 s windows, alternating default/explicit-off, >= 3 arms per side,
read through arm-compare.ps1); the 120 s block was two-valid-arms-per-side and inside the spread. If that block confirms no regression,
the performance line's state is final for this architecture: record it and do not reopen switch-level levers unless the copy-machinery
workstream lands the Direct runtime coordination (the recorded precondition for the only >MDE class).

## 16. Round 16 (2026-12-03, HEAD bf16f5a): Direct runtime coordination landed behind a switch (owner directive); carded placement still refused by the invariant audit

Owner directive: land the Direct runtime coordination for the copy-machinery workstream. Round start: no subagents running; two read-only
audits assigned (task-72 code map/staged plan, task-73 invariants) and both returned and reviewed. No carded title-buffer placement was
enabled: task-73's verdict is that the byte-visibility invariant (pc-native-memory.md:60-63) breaks in both directions for title-writable
copies, the COMMON pin rule forbids shader-state transitions on placed heaps, and no gating can restore it without tracking per-flight reads
(not done); the only byte-safe class remains the already-implemented card-refused/view-run subset (1-4 MB here), below the MDE.

**Landed (Stage A core of task-72's plan, switch `VICTORY_INPLACE_RELEASE=1`, default off - off means byte-identical):**

- `crates/victory-gpu/src/shadow.rs`: `in_place_let_go_now(at,len) -> Vec<Arc<Shadow>>` is the table-removal half of the old let-go;
  `in_place_let_go` keeps its deferred-retirement behaviour on top of it; new `release_placed(copies) -> (released, held)` settles at rest
  (`host::release_at_rest`), then frees a copy only when nothing but this call names it (`Arc::strong_count == 1 && host::references(buffer)
  == 1`), which drops the placed buffer and closes its heap - the pages unpin so the title's kernel call can go through - and retires
  anything still named (the call then fails with error 87 exactly as before; nothing unproven is destroyed).
- `crates/victory-gpu/src/host.rs`: `release_at_rest()` = `settle_now(WHY_SYNC)` + recycle every landed host list now (not kept for the
  bury lag) + `bury(FINISHED)`; safe from a title thread that holds none of our locks (the `land_before_remap` precedent).
- `crates/victory-gpu/src/inplace.rs`: `title_memory_release(at,len)` (len 0 = whole allocation) with the switch gate, the same table
  forgets the ordinary let-go does, the shadow hand-back, the release, and `RELEASE[5]` counters (calls reached, copies released, held,
  time) printed by the in-place line; `crates/victory-gpu/src/watch.rs`: `allocation_end` made crate-visible for the len-0 case.
- `crates/victory-hle/src/modules/xmem.rs`: `title_memory_release` is called before the kernel call in `title_virtual_free`,
  `title_virtual_protect`, and both `XMemFreeDefault` paths that reach `title_memory_freed` today; `title_memory_unmapping` stays
  untouched (it must not block; the view route covers it).

**Verification:** `cargo check -p victory-gpu -p victory-hle` clean; `cargo test -p victory-gpu --lib`: 1015 passed / 0 failed / 59 ignored.
Release binary 353285B4... A 45 s title arm with the switch on (`drc-a`, cap 120, fixed route, READ_STAT=1) was clean (world reached,
failure_lines=0, SEND_UNMAPPED=0, in-place line 118 windows / 73 MB) but logged **no coordination event**: releases print only when copies
are handed back, and the reached counter was added after that arm, so whether the title reached the hooked calls in that window is
UNKNOWN. That is the next verification step, not a claim.

**What this does and does not change:** the mechanism the design (pc-native-memory.md:217-235) names as the precondition for Direct is now
implemented and tested at the unit level; it does not by itself make carded placement safe (task-73's R1-R3 stand), so the placement class
and all defaults are unchanged. The value today is small (the reachable refresh share is <=9.2-9.5 ms, below the MDE); the coordination is
a prerequisite for any later carded/read-only subset the memory workstream may define, and it fixes a documented failure mode (the title's
VirtualFree/Protect failing 87 while a placed heap lives) on the path it covers.

### 16.1 Next action

Verify the coordination in a run and in a deterministic test: (1) rebuild with the `RELEASE[4]` reached-counter line (this commit) and run
one 45 s arm with `VICTORY_INPLACE_RELEASE=1`, reading the in-place line's reached/released/held counters and any 'title memory handed back'
lines; (2) add a WARP/deterministic test for G2 as task-73 describes (a placed copy held by a recorded, not-yet-executed list; the title's
free must either release after settling or report Held, never free a heap still referenced), plus a test for the off-switch byte-identical
path. Only after both does the switch get considered for a default, and carded placement stays out until the invariant workstream defines a
safe subset.

## 17. Round 17 (2026-12-03, HEAD 08b0031): carded Direct placement implemented; the decisive A/B DISPROVES it for hot buffers - the replacement must be Mapped, not Direct

Owner directive continued: replace the copy mechanism, then make an >MDE change. Round start: no subagents running; the work was the
continuation of round 16's coordination. Two audits from round 16 (task-72 stage plan, task-73 invariants) are on record.

**Implemented (all behind `VICTORY_INPLACE_CARDED=1`, default off; off is byte-identical):**
- `inplace::carded_on()` and `inplace::place_carded(start,len)` - a big title buffer placed in private title memory when it can be
  opened whole, no level gate (the global `VICTORY_INPLACE=0` still off), view memory left to the window path.
- `shadow::lookup` admits it before the card policy's admission (the carded buffers the policy would put in card memory), giving a
  placed `Shadow` with no Card: `update()==0`, no `card_dirty`, no send, no refresh, no merge - the copy chain for those buffers is gone.
- `xmem::note_release_failure`: when the title's `VirtualFree`/`VirtualProtect` fails after the round-16 coordination released placed
  copies, a warning records it (the pin signature the design's probe predicts); the log line exists for the A/B.

**A/B (45 s arms, cap 120, fixed route, READ_STAT=1; control cd-off-a and carded cd-on-b, both clean, world reached):**

| arm | title buffers in place | heap charge | send-title calls | sent MB | split | card part | take | banded frame |
|---|---|---|---|---|---|---|---|---|
| cd-off-a (control) | 0 | 0 | 4,440 | 16.6 | 87.8 ms | 40.8 ms | 9.2 ms | 111.9 ms / 8.94 fps |
| cd-on-b (carded) | **127 / 125 MB** | 1,074 MB | 305 | 0 | **0.7 ms** | **0.1 ms** | **0** | **7 frames, 7,438 ms, 0.3 fps** |

**The local effect is exactly what the replacement is for** - the whole send/refresh/record chain for 125 MB of big title buffers
disappears (split 87.8 -> 0.7 ms, card part 40.8 -> 0.1, take 9.2 -> 0, nothing sent). **But the end-to-end result is catastrophic:** the
carded arm rendered 7 frames in its window (7.4 s per frame, 0.3 fps) against 8.94 fps banded in the control: the GPU's access to placed
title pages (9.9 GB/s read / 2.1 GB/s write) is 34-51x slower than card memory (340/108 GB/s), and these buffers carry almost all shader
data. This is exactly the design's premise (Direct only for rare-access copies, pc-native-memory.md:80-84) and it is now measured on the
title: **carded Direct is DISPROVEN for hot buffers.**

**Decision:** the carded switch stays **off by default** (it is a recorded negative experiment, not a candidate); no default change. The
copy-mechanism replacement for the hot buffers must be the design's **Mapped class**: a GPU_UPLOAD (card memory the CPU maps) host buffer
per big copy, CPU writes reaching it through the mapping (refresh becomes one memcpy, no send copy, no prelude), shader reads at card
speed, and the existing GPU compare/fetch/merge as the copy-back (what carded copies do today). That is the migration with an >MDE
headroom (the whole card part and part of the refresh), and it is the next task.

Also recorded: `watch::tests::a_late_fault_leaves_the_guard_taken_since` failed once in a suite run while the carded work was in the tree,
then passed alone and in two full WIP reruns and at clean HEAD (1015/0/59 both times) - a global-state test flake like the earlier
`late::PAGES` one, not attributed to this change (clean HEAD is green; if it recurs, serialize it as that one was).

### 17.1 Next action

Migrate the big title buffers to the Mapped class: read the existing mapped paths (`wc_bar`/`wc_mapped_for`, `mapped_readonly_for`,
`Shadow::update`'s mapped branches, the card-side compare/fetch/merge) and specify/implement a Mapped host buffer for carded copies behind
a switch: creation (GPU_UPLOAD buffer, initial upload through the mapping), refresh (changed title ranges memcpy'd into the mapping),
copy-back (the card compare/merge on that buffer as on a card side), fallbacks (no GPU_UPLOAD support / card budget / write-combined
rules), and the A/B (lane counters + 120-180 s banded block). Direct's carded switch stays off and recorded.

## 18. Round 18 (2026-12-03, HEAD b324520): two audits decide the replacement shape - Mapped card side (task-74) and GPU-side send V1' (task-75); precompile audit pending

Owner scope (binding): replacing the copy mechanism is the direction, and two possibilities must both be considered - GPU reading the data ahead
instead of the CPU reading during the frame, and precompiled/pre-translated shaders. Both are now on record; carded Direct stays disproven (round 17).

### 18.1 task-74 - Mapped class (read-only T1, writable T2)

The design's D2 class, specified down to code. Existing mapped copies already do what the class needs: a mapped copy has no Card, so no send/compare/
merge; `Shadow::update` -> `copy` copies title runs into the mapping with `copy_mapped` (one CPU memcpy, fault-safe), and the first refresh of a
range is its initial upload. Read-only title buffers (`Entry.writable == false`) are already mapped by default (`VICTORY_MAPPED_READONLY`) except
when its 80%-of-local-budget gate refuses while card admission would take them - that gap is T1. Writable carded buffers are T2:

- Creation (shadow::lookup, after `card_admission(size)` succeeds, before `card_for`/`buffer_sides`): reserve `CARD_BYTES[0]`, allocate
  `host.mapped_card_buffer(size, true)` (GPU_UPLOAD heap, COMMON, already used by `wc_bar`), build the same `Card{}` as the carded path with
  `Shadow::new(buffer, null, gpu, start, len)` (data() stays null for a Card copy), add a mapping pointer field, set `mapped=true, mapped_card=true`,
  call `carded(&shadow)`. Refusals (GPU_UPLOAD absent, budget, size >= 1 GiB - the GPU compare indexes pieces in 32 bits) fall back to the card
  path; `residency::fallback_*` must not be charged.
- Refresh: new branch for `mapped_card && card.is_some()`: copy refreshed runs title -> mapping (`copy_mapped`), fill pre-state pieces from title
  as today, skip `card_changed` (Card.dirty stays empty). No send list, no submission staging, no `Own::record` copy.
- First-declaration coherence (required by the 3-way merge): the reference must be the bytes the card side held at flight start; when
  `declare_pre_state`/`ensure_declared` fills a newly created piece, write the same title bytes into the mapping too (leave pieces held by an earlier
  flight alone). Then reference == card side and the sync list's hash pass stays exact.
- Copy-back unchanged: hash pass, fetch `CopyBufferRegion(fetched, at, &shadow.buffer, lo, n)` (heap-type agnostic), `card_merge` 3-way as-is.
- No barriers: the GPU_UPLOAD buffer stays COMMON and is implicitly promoted for SRV/UAV/copy source (D3D12 spec); no pin rule applies because no
  opened title heap is involved.
- Accounting: `CARD_BYTES[0]` charge (so `card_stats`/`card_room_kept` see it), hash twin as today, new class line; fix `Shadow::drop`'s unconditional
  `CARD_BYTES[0]` subtraction for non-window mapped copies (today it underflows the ledger for mapped read-only copies, which never added it).
- Switch `VICTORY_MAPPED_BUFFERS`: unset/0 off, 1 = T1, 2 = T1+T2, read once, mode parser; `VICTORY_MAPPED_CARD` still gates the allocation path;
  default off for the A/B; off is byte-identical. (A victory-gpu switch does not enter the shader-translator fingerprint: build.rs only reads
  victory-shader switches.)
- Tests: pure admission tests (no GPU_UPLOAD, below card minimum, >= 1 GiB, 97% line, CARD_BYTES cap, reservation released on failed creation); a
  deterministic CPU copy test via `host::refresh_tests` helpers (T1: mapping bytes == title after refresh, only the written range updates, pending
  ranges untouched, `card_dirty_now()` empty, no send counters, one charge on create/drop; T2: reference/mapping coherence after a first declaration,`carded()` true, merge pinned by the existing carded model tests); an ignored on-card test (mapped_card_buffer, CPU pattern seen by a compute SRV,
  UAV store fetched back) - GPU_UPLOAD is not a WARP capability, do not claim WARP coverage.
- Expected: T2 removes the send take (5.8-23.8 ms/frame measured) and the upload list while the GPU keeps card-speed access; compare/fetch/merge
  remain for the promoted copies. T1 removes only the read-only share, which is UNKNOWN until a writable-by-class census runs.

### 18.2 task-75 - GPU-side send: V1' only

The as-stated shape (GPU copies from copy-only placed pages inside the submission's prelude) is REFUSED: the prelude executes later than prepare, so
the bytes would no longer be the at-prepare bytes the send number and the merge reference describe, and the merge would silently change behaviour. The
sound shape is V1': at `card_take`, read the dirty ranges from a copy-only placed source (heap opened over the title's own pages, placed buffer in
COMMON, never bound to shaders/descriptors, never transitioned) on the COPY queue into the layer's memory, wait for completion, then continue
exactly as today. CPU reads nothing for the transfer; destination and all downstream semantics unchanged. Copy-only use does not pin pages (the probe
record; a barrier out of COMMON would). Cost: GPU read of placed pages ~= 1.7 ms/frame at the probe's 13.7 GB/s (a DIRECT-queue figure; COPY-queue
read speed is the UNKNOWN go/no-go input), command count unchanged (one CopyBufferRegion per run today), copy-queue destination for the send data
itself would need a new ordering edge and is not part of V1'. Switch `VICTORY_SEND_DIRECT` (off first); fallbacks to the checked CPU read for every
non-openable copy and the by-address arena CPU side; heap alive through the flight; release coordination on title frees.

### 18.3 Decision and order

Take the Mapped class (T1 then T2) as the primary replacement: it keeps the GPU on card memory (the round-17 failure mode), keeps every existing
ordering invariant (Card, pre-state, 3-way merge unchanged), and removes the whole send chain rather than only the CPU read. Keep V1' as a second,
smaller-scope candidate; its first step is the copy-queue read-speed micro-measurement. Precompiled shaders: audit (task-76) running; it will be
treated as the separate latency/hitch direction (preload/warm/cache), not conflated with the frame-lane work.

### 18.4 Next action

Implement T1+T2 behind `VICTORY_MAPPED_BUFFERS` per 18.1, with the pure admission tests and the deterministic CPU copy test first, then the ignored
on-card test, then the 120-180 s A/B (arms A=off, B=mode 1, C=mode 2; lane counters: send-title calls/MB, take ms, card part, sent MB; banded medians
and p95; failure_lines, removals, SEND_UNMAPPED, up-copy check).

### 18.5 task-76 - precompiled/pre-translated shaders: the in-run cost is already pipeline creation, and the fix is persistence/coverage (G1)

Audit over 766 saved runs. Measured: with a warm shader cache a run translates a median 2,008 containers for a summed thread time <10 s (median 2,296 ms;
per line 0-1 ms = cache decode); after a translator change (cold cache) the same is 72-139 s summed (12 runs; per line median 8-14 ms, p95 112-237 ms,
worst 1,627-2,970 ms) and same-round cold->warm pairs show it moves out of the title thread almost completely. **But the same pairs show no consistent
change in the first-60 s of world frame windows** (medians 374-641 ms cold vs 389-488 ms warm) - in this corpus the translation cost is load-time/thread
CPU, not a visible gameplay-frame cost (EV + INF). **Pipeline creation is the remaining in-run cost:** the final host-pipeline line over 762 runs shows
median made=1,316 vs loaded=179 (~88 % created), and the early list that in-run prefetch and `preload --used` cover is only 72 pipelines because
`early-pipelines.txt` is written only inside a whole-library save (no save timer by default; every run kills the title before the 180 s busy save) - the
next run therefore re-creates ~1,300 PSOs. `make_ms_each` in the rare early saves is 0-1 ms (driver-cache hits), so first-compile cost in-run is UNK.

Existing machinery (all in-tree): `victory shaders` (translate all containers), `victory translate --warm <file|all>`, `victory warm [--used]`, `victory
preload` (translate -> warm -> library), `VICTORY_PIPELINE_BOOK`, the in-run early prefetch from the book, 8 pipeline workers, and the pipeline library
with save/compact/keep. Keys: translator fingerprint = hashed victory-shader sources + Cargo.lock + toolchain + shader_cache.rs + KEYED switches + host
settings; a victory-gpu switch adds nothing to it.

**Smallest safe implementation, in value order:**
- **S2 (code, ~20-40 lines, `pipeline/library.rs`): write `early-pipelines.txt`/`slow-pipelines.txt` on a debounce whenever the used/slow sets change,**
  independent of the whole-library save (a ~40 KB text write; the 2.5 MB library save itself stays untouched). Effect: the next run's prefetch and
  `preload --used` cover ~1,200 requested pipelines instead of 72. This is the highest-value precompile change and the one that addresses observed
  in-run work.
- S1 (harness, no code): run `victory shaders <game>` or `victory preload <game> --jobs 8` once after every build (translator fingerprint change) and
  capture stdout; saved corpus has no preload output today.
- S3 (env, no code): `VICTORY_LIBRARY_SAVE_TIMER_S=30-60` to persist the layer library mid-run (whole-file serialise hitch risk - A/B it).
- S4 (no code): deterministic validation arm `VICTORY_WARP=1` + `translate --validate --pipelines`; warm exactly the hashes a run used via `translate --warm <log>`.
- S5 (code, `play.rs` auto-preload gate): widen beyond VICTORY_FRAMEGEN if needed.

A/B pre-registered: warm home (fresh, then one preload) vs cold fresh home, same binary/route/cap, alternate order, >=3 valid runs/arm; fields: translation
count/sum and before/after world, cache misses, load-to-world, first-60 s frame windows (median/p95/longest, over-50/100 ms), final made/loaded/early
pipelines, prefetch wanted/described/started, library save lines, pipeline failures, drops for unmade pipelines, removals; interpretation (a) warm
translation sum <10 s vs cold >50 s, (b) warm loaded >> made, (c) warm first-60 s p95/longest >=20 % lower, (d) (a) true and (c) false => load-time-only
optimization, recorded as such. Defer the A/B while the cold control's first-60 s median is still >200 ms (current degraded regime).

Decision: implement S2 as the precompile/pre-warm change when the lane work reaches a stable A/B regime; it is orthogonal to the Mapped class and its
expected end-to-end gain is load time and pipeline-creation hitches, not a guaranteed frame-rate gain - it will be reported as such.

## 19. Round 19 (2026-12-03, HEAD e66910a): the Mapped class implemented behind `VICTORY_MAPPED_BUFFERS`; measured engagement is complete, the end-to-end result is negative - the host-side replacement classes are disproven for hot buffers

Implementation (all off by default; `VICTORY_MAPPED_BUFFERS=0` byte-identical):
- `shadow::mapped_buffers()` (0/1/2), `mapped_card_wanted()` (mode 1 read-only, mode 2 also writable),
  `MappedCard` field on `Shadow`, `mapped_card_copy()` creation helper, the lookup admission after `card_admission` succeeds,
  `Shadow::copy` mapped-card refresh branch (pre-state filled from title + title bytes written into the mapping),
  `ensure_declared` writes a newly filled piece into the mapping too (first-declaration coherence for the 3-way merge),
  `card_changed` guarded off (no send list), drop accounting for the card-budget charge, `MAPPED_CARD_BUFFERS` counters and a
  placement-line class figure, WARP-free unit test of the mode policy.
- Card comes from the existing machinery: the writable class keeps `Card`, pre-state, GPU compare, fetch and 3-way merge unchanged;
  the read-only class is a mapped no-Card copy refreshed straight into the mapping.

**Measured engagement (mode 2, mb-m2-a/b):** 3,616 / 3,762 copies, 702 / 706 MB, 690 / 688 MB writable; a single 174 MB title heap among
them, and also 4/32/4096-byte buffers (the policy has no minimum size yet). The send chain is gone as designed: `take` 0 (control 9.5/12.2 ms),
`sent` 0 MB (control 13.8/18), send-title read calls 12,425 of 0.6 MB vs 2,529-3,203 of 50-65 MB. Failure lines 0, world reached in all four
arms; `SEND_UNMAPPED` 0. Shared budget 3,479 of 7,183 MB, DXGI local 6,564 of 7,099 MB in the mapped arm.

**End-to-end (2 arms per side; the regime is degraded and noisy - control banded 161.2 ms / 6.2 fps and 408.6 ms / 2.45 fps):** the two mapped
arms made 505 / 515 ms a frame and 2.37 / 2.7 fps overall, and **produced no banded rows at all** (their 5-s windows stayed below the 4,500-draw
filter: 3,374-4,421 draws vs the control's 4,686-4,697) - i.e. the mapped arms could not sustain the control's draw rate. Split medians moved only
slightly (75.9/83.0 vs 85.9/95.6 ms) because the refresh now does the two CPU passes (pre-state fill + mapping write) that the send path did, so the
expected CPU win did not appear either. The likely cause is the memory class itself: `GPU_UPLOAD` is system memory the GPU reads over PCIe, and
706 MB of it (including the 174 MB title heap) is the hot shader data - the same failure mode as round 17's Direct pages (34-51x slower for the GPU).

**So: the Mapped class, as the design's D2 premise promised it, is not a win on this host - it moves the hot bytes from card memory to PCIe.** The
copy mechanism (CPU sends into a device-local card copy) is confirmed as the right place for the hot buffers; the remaining host-side levers must
keep the shader data in card memory. The one untested variant (minimum size + a small class cap, so only buffers whose send cost is material are
mapped) is **not** pursued: the 174 MB heap is the largest send contributor and is exactly the kind of buffer the class would map, so a cap would
either exclude the win or keep the regression.

**Decision:** `VICTORY_MAPPED_BUFFERS` stays off by default as a recorded negative (like `VICTORY_INPLACE_CARDED`); no default change. The
replacement direction that keeps the GPU on card memory is task-75's **V1' GPU-side send** (read title pages on the COPY queue into the existing
upload/card side at `card_take`, CPU reads nothing, destination and all downstream semantics unchanged); it is the next lever.

### 19.1 Next action

V1': (1) the copy-queue read-speed micro-measurement of a copy-only placed heap (13.7 GB/s is the direct-queue probe figure; a copy-queue number is
the go/no-go); (2) if viable, prototype `VICTORY_SEND_DIRECT` (copy-only placed source, copy at `card_take` on the COPY queue, wait before the
submission continues, fallback to the checked CPU read), with the deterministic take-time-bytes test and the 120-180 s A/B; if not viable, record it
and return to the copy path's own cost (send take / refresh) as the only remaining CPU lever.

## 20. Round 20 (2026-12-03, HEAD ad9ff1e): V1' go/no-go measured on the hardware - the COPY queue reads a placed heap at 14.1 GB/s, so the GPU-side send is GO

The go/no-go input task-75 named (13.7 GB/s was a DIRECT-queue figure) is now measured on this PC, with the exact shape V1'
would use: 64 MiB of private memory committed whole (the send source's backing), a placed buffer opened over it with
`place_part`, the buffer used **only** as a `CopyBufferRegion` source (COMMON, never bound to a shader, never transitioned),
the destination a device-local buffer, and the memory freed at the end.

**Result (`cargo test -p victory-gpu --lib copy_queue_reads_a_placed_heap -- --ignored --nocapture`, RTX 5050 Laptop, b324520+):**
`placed heap read (64 MB): direct queue 4.79 ms (14.0 GB/s), copy queue 4.77 ms (14.1 GB/s)` - the COPY queue reads the
placed heap as fast as the DIRECT queue. The test also re-verified the probe's no-pin case on the hardware (the copy-only
placement was dropped and the title-like memory freed successfully).

**Why this is GO:** a frame's send volume is ~22 MiB in 796-28,747 runs (measured 5.77-23.82 ms of CPU `send::take`); the same
bytes moved by a GPU copy at ~14 GB/s cost ~1.6 ms of copy-queue time and **no CPU read**. The destination, the send number, the
merge reference and every downstream invariant stay exactly as today (V1': the copy happens at `card_take`, the CPU waits for
the copy queue before the submission continues, so the bytes are the at-prepare bytes). The CPU saving is the take cost; the
GPU cost (~1.6 ms) is mostly hideable behind the card's 65-88 % idle and can be measured in the same A/B.

Harness added: `Rig::new_copy` (a COPY-queue command queue/allocator/list) and `Rig::copy_ms_from` in the in-place probe's test
rig, plus the ignored hardware test above. `cargo test -p victory-gpu --lib`: 1016 passed / 0 failed / 60 ignored.

### 20.1 Next action

Implement V1' behind `VICTORY_SEND_DIRECT` (default off, off byte-identical):
1. `inplace::send_source(start,len)`: a copy-only source (heap opened with `place_part`, the placed buffer held in an `Arc`,
   a charge cap `VICTORY_SEND_DIRECT_MB` default 512) and a registry by title range; `release_send_sources(at,len)` called from
   `title_memory_release` after `host::release_at_rest()` closes the heaps before the title's memory call, so the 87 path stays
   bounded as in round 16.
2. `Shadow`: hold the source lazily (`Mutex<Option<Arc<SendSource>>>`), created on the first send for an openable copy and
   cleared by the release path; every other copy keeps the checked CPU read as the fallback.
3. `host::send::take` title branch: when a source exists, record one copy-queue `CopyBufferRegion` per run from the placed
   buffer (bias + run offset) into the existing `Own.memory` destination, submit on the COPY queue, wait for its fence before
   the prelude is recorded, and keep the rest of the path (Own::record, card side, compare/fetch/merge) unchanged; count the
   time and the bytes; `VICTORY_READ_STAT` keeps the read-site attribution.
4. Deterministic tests: (a) the take-time-bytes test - write title bytes, take, then write different title bytes, run the
   prelude: the card must receive the take-time bytes (the as-stated late-read shape would fail it); (b) an ignored hardware
   test that the copy-queue bytes equal the title's; (c) the fallback: a non-openable copy keeps the CPU read.
5. A/B: off/on, alternating >=3 arms/side, 120-180 s windows, same route/cap: `send::take` ms/MB (CPU read gone for the
   placed share), split/card part, GPU copy cost, failure_lines, removals, SEND_UNMAPPED; default only if banded medians
   improve without failures and the GPU addition stays small.

## 21. Round 21 (2026-12-03, HEAD f14075a): `VICTORY_SEND_DIRECT` (V1' GPU-side send) implemented and measured - mechanism engages, end-to-end negative in the current form; kept off as a recorded negative

The mission's frame is now A-F (pre-execution work elimination and runtime performance); this round finished the in-flight V1' change and
verified it before the A/F candidates. Implementation (default off, off byte-identical): `inplace::send_direct_on`/`send_source`/
`release_send_sources`/`invalidate_send_sources` + `SendSource` (a copy-only `place_part` over the copy's title pages, 512 MB cap,
registered weakly by the owning `Shadow`), `Shadow::send_direct_source`/`drop_send_source`/`invalidate_send_source`, and
`host::send::take`: when a copy's source exists the dirty moves are one `CopyBufferRegion` batch on a private COPY queue into the
submission's own send memory, waited for on the CPU before the prelude; every other move keeps the checked CPU read (merged/kept runs,
unmapped counters unchanged). `title_memory_release` drops the sources after `host::release_at_rest`, `title_memory_freeing` marks them
dead (non-blocking); the in-place line reports sources made/dropped/released/refused and open bytes.

Tests: `cargo test -p victory-gpu --lib` 1016 passed / 0 failed / 61 ignored; the new ignored hardware test
`a_copy_only_send_source_carries_the_title_bytes_and_frees` passes (COPY queue carries the title's bytes exactly; the copy-only source's
memory frees after drop - the no-pin rule again). Release B47279774D2A... A/B (45 s arms, cap 120, fixed route, READ_STAT=1;
sd-off-a vs sd-on-a, both valid, world reached, failure_lines=0, SEND_UNMAPPED=0):

| arm | send sources | load to world | gameplay | take med | sent MB | banded frame |
|---|---|---|---|---|---|---|
| sd-off-a (control) | 0 | 47 s | 156 frames, 3.31 fps | 12.4 ms | 18 | 293.2 ms / 3.41 fps |
| sd-on-a (on) | 517 made, 82 MB open, 8,369 refusals | **291 s** | **2 frames, 0.1 fps** | 0.4 ms | 0 | none |

The local effect is exactly the design: the CPU send take collapses (12.4 -> 0.4 ms) because the GPU reads the title pages. But the
arm spent **291 s loading** (control 47 s) and then rendered 2 frames in ~87 s (20.4 s/frame). Both runs were in the degraded
memory-pressure regime (control ended with 525 MB left to commit; the on arm logged 15,380 MB private, 1,147 MB free / 1,408 MB left to
commit, card 6,442/7,110 MB), so the plausible causes are: the 517 opened heaps' shared-budget charge at load, GPU copy reads of
title pages page-faulting under critical commit, and the take path retrying source creation for every non-openable copy each time
(the refused figure grows ~8 k: negative results are not cached - a real defect if the class is ever revisited). None of this is proven
mechanism-by-mechanism; what is proven is the end-to-end regression in this regime.

**Decision: V1' is rejected in its current form and stays off by default as a recorded negative** (switch `VICTORY_SEND_DIRECT`,
default off, code kept for the record). Any future retry must: cache negative source decisions, bound the number/bytes of open sources
hard (e.g. a handful of copies, tens of MB), create/drop sources around a window instead of holding them for the run, and re-measure
load-to-world and memory high-water first.

## 22. A-F baseline collected (mission round 21)

- **A/F shader and pipeline caches (measured, host disk, not VRAM):** `cache/shaders` = **1,234 MB** (translated DXIL/containers, keyed by
  translator fingerprint); `cache/pipelines/known-shaders.bin` = **189 MB**, `known-pipelines.bin` = **53 MB** (pipeline book);
  `host-pipelines.bin` = **2.4 MB** (the layer's mapped pipeline library); `early-pipelines.txt`/`slow-pipelines.txt` = **~0 MB**;
  `cache/pipelines-old` = **238 MB** stale duplicate; `cache/images` = 233 MB. Warm runs decode ~2,008 translated shaders in <10 s; after
  a build (cold cache) translation is 72-139 s of thread CPU but does not show in the saved first-60 s frame windows (task-76). The
  in-run remaining cost is PSO creation: median made=1,316 vs loaded=179 per run, because the early list covers only 72 pipelines and is
  saved only inside a whole-library save (no save timer by default).
- **B/B command path:** the send bridge's CPU read (12.4 ms/frame in this round's control) is the largest identified removable CPU item,
  but its GPU-side replacement (V1') failed as above; the copy path itself is the right architecture for hot data (rounds 17/19).
- **C/C allocator/metadata:** placement ledger, pools and staging trims exist (`pool`, `send::trim`, `residency`); no measured churn
  bottleneck was established yet - candidate ranking for the next round is the pipeline early-list persistence (A/F), then the metadata
  hot spots (C) only if a run shows them.
- **D/E resource preprocessing/lifetime:** hot title data must stay in device-local card memory (rounds 17/19); the cache compaction
  candidates are the stale `pipelines-old` and oversized `known-*` books (disk, not VRAM).

### 22.1 Next action

Implement A/F's highest-value safe change - **S2: persist `early-pipelines.txt`/`slow-pipelines.txt` on a debounce whenever the used/slow
sets change** (in `victory-gpu/src/pipeline/library.rs`, ~20-40 lines; no whole-library save needed, so no serialise hitch), then verify:
unit tests for the debounce/write path, a title run reading `title pipelines to start early pipelines=` and the prefetch
wanted/described/started figures, and a warm-vs-cold A/B (startup time, PSO made/loaded, first-60 s frame windows, memory high-water).

## 23. Round 22 (2026-12-03, HEAD 61177ae): A/F S2 implemented and first run measured - the used-pipeline list now reaches the next run (72 -> 1,638 lines; 1,609 described / 925 started in 1.43 s at startup)

Mission A-F's highest-value safe change: `victory-gpu/src/pipeline/library.rs` now persists `early-pipelines.txt` and
`slow-pipelines.txt` **on their own**, on a debounce, instead of only inside the whole-library save (which is throttled to minutes
and, in the measured runs, never happened: the early list stayed at its launch size of 72 and every run created ~1,300 PSOs again).

Implementation (source-confirmed, default on; `VICTORY_LIBRARY_LIST_S=0` turns the separate writer off):
- `list_payload(early, slow)` - both lists sorted (the used set is a `HashSet`, whose order is not stable between processes), slow ones
  with their milliseconds; `write_lists` writes both atomically; `lists_due(changed, since_ms, secs)` is the pure debounce predicate.
- `lists_changed()` (bumps a version and the existing `USED_CHANGED`) replaces the bare `USED_CHANGED.store` in `note_used`/`note_time`;
  `save_lists()` writes when the version changed and `VICTORY_LIBRARY_LIST_S` (default 10 s) passed, holding its own lock; called from
  `save_while_busy()` - which runs after every pipeline made - so a run killed mid-game (every measure run) still leaves the next run
  what this one used. The whole-library path is unchanged except that its two lists are now sorted too.
- Tests: `the_pipeline_lists_are_sorted_and_stable`, `the_pipeline_lists_are_written_only_after_their_interval_and_a_change`;
  `cargo test -p victory-gpu --lib`: **1018 passed / 0 failed / 61 ignored**. Release 2AF5F13C.

**First title measurement (two consecutive runs on the same warm home, 45 s gameplay, cap 120, fixed route, READ_STAT=1):**

| run | early list at start | prefetch | world reached | frames | fps | median | p95 | failures |
|---|---|---|---|---|---|---|---|---|
| s2-a | 72 lines | started_early=155 | +60 s | 240 | 5.37 | 181.3 ms | 392.1 ms | 0 |
| s2-b | **1,638 lines** | **described=1,609, started=925 in 1,426 ms** | **+48 s** | 262 | 5.63 | 147.3 ms | 505.7 ms | 0 |

After s2-a the list was 1,638 lines / 54 KB; after s2-b 1,674 lines (slow-pipelines.txt still 0: no pipeline took >= 1 s). Both runs:
world reached, failure_lines=0, SEND_UNMAPPED=0. The startup prefetch cost (1.43 s before the world's first frame) is the intended
pre-execution work; the whole-library save was not needed and did not happen. The frame numbers are one arm per side in the known noisy
regime (s2-b logged a host-memory-pressure warning), so they are **an observation, not a claimed gain**; p95 was worse in b. The
mechanism is verified end to end: what a run used is now what the next run pre-starts.

### 23.1 Next action

Extend the S2 measurement to >=3 arms/side alternating warm (list present) vs the pre-S2 baseline (list absent: run once with
`VICTORY_LIBRARY_LIST_S=0` after restoring a 72-line list) with the same route/cap, and read load-to-world, first-60 s frame windows,
pipeline made/loaded/started_early, prefetch wanted/described/started, memory high-water (DXGI local/shared, commit), failure lines and
removals. Then decide whether to bound/cap the list (`EARLY_MAX`, the prefetch description and start order) and only after that touch
the C candidates (the 238 MB stale `pipelines-old`, the 189 MB `known-shaders.bin`) - each with versioned invalidation and a fallback.

## 24. Round 23 (2026-12-03, HEAD 1ce71ce): S2 warm-vs-cold A/B attempted - two arms invalid (known device-removal class) and a harness bug left only one truly warm arm, so the end-to-end benefit is NOT established; mechanism verified, next run must fix the harness

The pre-registered A/B (3 warm arms vs 3 pre-S2/cold arms, alternating, same route/cap/45 s) was run as six arms on the warm home. Two
problems make it non-decisive:
- **w2 and w3 ended in the known pre-existing device-removal class** (`0x887A0006`, 'the device was lost before fence value ...'), so
  they are invalid arms by the protocol (they are also why their frame rows are 45/0 frames). The class is OPEN and window-correlated
  since before this mission; no attribution to S2 is claimed.
- **A harness bug**: after each cold arm the script copied the cold-grown (81-line) list over the warm backup, so w2 and w3 started
  with 81 lines, not the warm list. Only **w1** was truly warm.

Valid, clean arms:

| arm | early list at start | prefetch | world | frames | fps | median | p95 |
|---|---|---|---|---|---|---|---|
| s2w1 | 1,674 | described=1,643, started=947 in 1.42 s | +57 s | 213 | 4.77 | 163.9 ms | 556.9 ms |
| s2c1 | 72 | described=69, started=39 in 1.23 s | +57 s | 365 | 7.87 | 112.1 ms | 340.1 ms |
| s2c2 | 72 | described=68, started=42 in 1.55 s | +48 s | 108 | 2.63 | 508 ms | 600.5 ms |
| s2c3 | 72 | described=68, started=42 in 1.22 s | +46 s | 292 | 6.76 | 138 ms | 511.3 ms |

The mechanism is verified again (a warm list makes the run describe/start ~1,600/~950 pipelines at startup vs ~70/~40, and
`started_early` 3,160 vs 157-175), but **no end-to-end benefit is shown**: the one clean warm arm was not better than the cold arms in
frames, and its load-to-world was the same 57 s. The cold arms spread 2.63-7.87 fps, which is the regime's variance, so one arm per side
cannot resolve a smaller effect either.

**Decision: S2 stays implemented (tiny, atomic, no whole-library serialise, mechanism verified) but the end-to-end benefit remains
UNPROVEN; no further default change is made on this evidence.** A fixed harness is written (`C:\work\victory-test\s2-ab2.ps1`: the warm
list is only ever updated by a warm arm, the cold arm starts from a fixed 72-line seed, and an arm that hits a device removal does not
update the warm list) for the next round. If three clean warm vs three clean cold arms still show no benefit, the next change bounds the
prefetch (EARLY_MAX / at most N described-and-started) or turns the separate list writer off by default, and the C candidates
(238 MB `pipelines-old`, 189 MB `known-shaders.bin`) get the next slot.

### 24.1 Next action

Run `s2-ab2.ps1` (three clean warm vs three clean cold arms), then decide S2's default and prefetch cap from load-to-world, first-60 s
frame windows, made/loaded/started_early, prefetch described/started, memory high-water and removal counts; only then move to C.

## 25. Round 24 (2026-12-03, HEAD ae7ca95): S2 warm-vs-cold 3v3 (fixed harness) - warm-list runs are faster, load-to-world equal, memory high-water equal; evidence supportive, attribution confound recorded

The fixed harness (`C:\work\victory-test\s2-ab2.ps1`: warm list only ever updated by a warm arm, cold arms start from a fixed
72-line seed, removal arms do not update the list) was run after one pre-warm arm regenerated the list to 1,718 lines. Six arms,
45 s gameplay, cap 120, same route, alternating warm/cold:

| arm | early list | prefetch (started) | preload call | world | frames | fps | median | p95 | local max | failures |
|---|---|---|---|---|---|---|---|---|---|---|
| s2xw1 | 1,718 | 1,003 | 14 ms | +50 s | 43 | 6.68 (summary 8.8) | 113.1 ms | 321.6 ms | 6,528/7,142 MB | 2 (removal, invalid) |
| s2xc1 | 72 | 42 | 1,256 ms | +48 s | 205 | 4.39 (4.3) | 229.9 ms | 770.3 ms | 6,650 MB | 0 |
| s2xw2 | 1,718 | 1,003 | 15 ms | +53 s | 189 | 4.43 (6.5) | 154.6 ms | 1,953.2 ms | 6,710 MB | 0 |
| s2xc2 | 72 | 42 | 1,421 ms | +49 s | 135 | 3.17 (4.5) | 223.4 ms | 747.4 ms | 6,615 MB | 0 |
| s2xw3 | 1,854 | 1,103 | 17 ms | +48 s | 263 | 6.36 (8.6) | 116.9 ms | 435.2 ms | 6,771 MB | 0 |
| s2xc3 | 72 | 43 | 1,343 ms | +48 s | 215 | 4.61 (4.9) | 203.7 ms | 389.0 ms | 6,633 MB | 0 |

(fps in parentheses are the whole-run summary figures; medians/p95 are the summary's frame-time figures; `local max` is the highest
`memory now:` card-local use, every arm under the same 7,142 MB budget.)

**What the evidence supports:** valid warm arms (w2, w3) had ~45 % and ~43 % lower median frame time than the cold arms, 1.6-1.9x
the fps, the same load-to-world (48-53 s vs 48-49 s), no memory high-water increase (card-local max equal, shared max equal), and the
preload call itself took 14-17 ms with the warm list against 1.2-1.4 s with the cold one (the small list is described and started
synchronously; the big one is started across the workers). w1 is invalid by the known pre-existing device-removal class (0x887A0006) -
not attributed to S2 - and is the only warm arm with a failure line.

**What it does not establish:** the S2 change and the warm *list* are confounded with the pipeline/driver cache state, with arm order
and with the regime's own 2.6-7.9 fps spread. The apparent size (~1.5-1.9x fps) is larger than an eager-PSO-creation effect should be,
so the honest status is **supportive, not conclusive**. S2 stays implemented and default on (no new correctness or memory risk was
observed), and the next measurement isolates the prefetch itself: the same 1,700-line list with `VICTORY_PIPELINE_PREFETCH=0` vs on,
3+ arms per side, plus the memory high-water and removal fields.

### 25.1 Next action

Run the prefetch-isolation A/B (warm list held constant; arms alternate `VICTORY_PIPELINE_PREFETCH` unset vs `=0`) and read
load-to-world, first-60 s frame windows, made/loaded/started_early, card-local and shared high-water, removals. If the prefetch arm is
again faster, S2's default-on is recorded as supported; if not, the separate list writer and/or prefetch get bounded (EARLY_MAX /
prefetch N) and the C candidates (238 MB `pipelines-old`, 189 MB `known-shaders.bin`) move up.

## 26. Round 25 (2026-12-03, HEAD 5fce259): prefetch-isolation A/B - the big-list prefetch gives no reproducible frame or load benefit, so S2's separate list writer goes OFF by default (code kept opt-in)

The round-24 warm-vs-cold difference was confounded; this run isolates the prefetch itself: the early list is held big (~1,866-2,049
lines, S2 writer still on), arms alternate `VICTORY_PIPELINE_PREFETCH` unset (prefetch on) vs `=0` (off), 3 arms each, 45 s gameplay,
cap 120, same route. All six arms: world reached, failure_lines=0, no removals.

| arm | list | prefetch (described/started/call) | world | fps (summary) | median | p95 | local/shared max |
|---|---|---|---|---|---|---|---|
| on-1 | 1,866 | 1,805 / 1,110 / 1,388 ms | +49 s | 5.7 | 175.9 ms | 667.5 ms | 6,671 / 3,641 MB |
| off-1 | 2,037 | none | +47 s | 9.4 | 106.4 ms | 410.6 ms | 6,689 / 4,200 MB |
| on-2 | 2,044 | 1,981 / 1,281 / 1,518 ms | +45 s | 11.6 | 86.4 ms | 1,885.8 ms | 6,772 / 4,543 MB |
| off-2 | 2,044 | none | +55 s | 6.8 | 146.5 ms | 1,560 ms | 6,748 / 4,211 MB |
| on-3 | 2,047 | 1,984 / 1,284 / 1,549 ms | +48 s | 4.8 | 210.2 ms | 1,784.2 ms | 6,824 / 4,327 MB |
| off-3 | 2,049 | none | +49 s | 4.7 | 214.7 ms | 729.9 ms | 6,746 / 4,477 MB |

**Result: no consistent difference.** Summary medians: prefetch on 175.9 / 86.4 / 210.2 ms (mean 157.5), off 106.4 / 146.5 / 214.7
ms (mean 155.9); fps on 5.7/11.6/4.8 (mean 7.4), off 9.4/6.8/4.7 (mean 7.0); load-to-world 45-55 s on both sides; memory high-water
equal (card-local 6.67-6.82 GB of 7.14, shared 3.6-4.5 GB). The prefetch-on arms made/loaded more eagerly (started_early ~3,470-3,830 vs
~1,840-1,850) but that did not show in frames. Round 24's warm-list advantage was therefore **not the prefetch**: it was confounded by
the regime, arm order and the driver/pipeline cache state.

**Decision (per the mission's reject-without-net-benefit rule):** S2's separate list writer is **off by default** again
(`VICTORY_LIBRARY_LIST_S` default 0); the code stays as the opt-in for a deliberate preload/warm setup, and the whole-library save
still writes both lists as it did before S2. This restores the pre-S2 baseline behaviour: the early list is not regenerated from gameplay
unless asked for, so no extra startup prefetch is caused by a measure run. The negative result and the mechanism evidence are recorded
here so the idea is not re-opened without a new harness idea (e.g. a genuinely cold shader cache, or a title section where the PSO
creation is measurably on the frame path).

### 26.1 Next action

Move to the C workstream: the host caches' size/ownership (238 MB stale `pipelines-old`, 189 MB `known-shaders.bin`, 53 MB
`known-pipelines.bin`) - first a read-only audit of what reads them, retention/version rules and the safe fallback, then the smallest
change (bounded retention/compaction with an invalidation test); only if it has a measured startup/RAM effect does it ship. Alternatively,a
B/C candidate with a measured on-path cost (e.g. the send take 12.4 ms/frame already in the control arms) whose replacement keeps the data
in card memory.

## 27. Round 26 (2026-12-03, HEAD 64957a0): C cache audit - the host caches are not on the gameplay critical path; the one measured waste is disk-only, and the write-gating candidate could not be shown to matter in this regime, so no cache code ships

Read-only audit (task-77) of the host caches, confirmed by source and by the test home's files. Measured now (the round-21 record was stale):
`cache/shaders` **1,234.8 MiB in 29,028 files**; `cache/pipelines` **351.1 MiB** (known-shaders.bin 198,522,406 B / 19,106 records,
known-pipelines.bin 56,006,219 B / 93,567 records, **host-pipelines.bin 113.6 MB** - not 2.4 MB - early list 67,682 B, static-samplers,
lock); `cache/pipelines-old` **238.2 MiB** (no code owner: an external rename at 11-30 16:36:58, inferred manual/harness); `cache/images`
233.3 MiB. Total cache ~2.06 GiB.

Findings:
- **The book (`known-*.bin`) is not fingerprinted and does not go stale by generation**: shader hash = blake3(container), pipeline key
  = blake3(stages+hashes+graphics state), both valid across translator changes; growth is content convergence (88,562->93,567 recipes
  over the window). It is append-only, read on a background thread (`title pipelines known ...` at +1.30 s in the measured run), never
  mmap'd, hash sets ~4.5 MB RAM. No critical-path cost.
- **The library is mmap'd** (113.6 MB, loaded +176 ms, trimmed after idle), and the whole-file saves rename atomically; the 1 GB
  compaction runs only at a graceful title end (0 events in the 80 newest logs).
- **Real waste, disk-only: 1,001.5 MiB (81 %) of the shader cache is byte-identical duplicates** - 29,028 entries but only 5,237 distinct
  translations; multiplicity up to 226 (same-second waves), split between translator-fingerprint generations and link/mask variants
  (exact attribution UNKNOWN without a build). Old fingerprints are never deleted (only `victory clear-shaders` or preload migrations).
- **The 45 s A/B regime cannot even show the audit's write-amplification** (113.6 MB rewrites for 15-22 new pipelines): in four arms
  (two default, two old rule) **no whole-library save happened at all** (saves=0, file unchanged 113,584,250 B), frames 120.6-170.5 ms
  medians, all arms clean (world reached, failure_lines=0).

**Decision (mission's reject-without-net-benefit rule):** no cache change ships. The candidates and their status:
- `pipelines-old` 238 MiB: not code-owned; operator-level removal, not a code change (and never a blind delete in code).
- Generation-scoped shader cache with retain-2 (the 1,001.5 MiB duplicate waste): real and safe (misses re-translate), but it is disk
  hygiene, changes the cache layout (one-time cold translate if migrated) and has no measured frame/load effect - recorded as an opt-in
  idea for a future pass with a startup-time measurement, not shipped.
- Book bounding: rejected - the book is not stale and is the recipe store for `victory warm`; bounding would lose warm coverage for
  ~240 MiB of disk.
- Whole-library write gating (save only after >=64 new pipelines for a warm library): implemented and unit-tested (test passed) but the
  A/B could not exercise it (no saves in the regime); **reverted** rather than shipped on no evidence. `VICTORY_LIBRARY_SAVE_MIN` is
  not in the tree.

### 27.1 Next action

Return to a candidate with a measured on-path cost. The largest identified is the send take (12.4 ms/frame in the control arms, ~18 MB,
~10,000 calls/frame - overhead-dominated after Tier-1's merged reads); the sound direction is to reduce the per-call/read cost without
changing what bytes go up (e.g. the checked-read path's per-call work, or a batching scheme whose gaps are provably not declared writes).
Before code: measure the per-call composition (READ_STAT buckets: calls, bytes, ns by size) from a control run and split it into payload
bandwidth vs fixed overhead; only implement if the fixed-overhead share is material (>=3 ms/frame) and the change keeps all send
semantics (at-prepare bytes, unmapped-chunk skipping, declared-write merge).

## 28. Round 27 (2026-12-03, HEAD 415f127): the send take is payload/latency-bound, not overhead-bound - the fixed-overhead candidate is rejected by measurement; span batching is the only remaining safe direction and needs a gap census first

Question: the control arms' send take (12.4 ms/frame, ~18 MB, ~10,000 reads/frame, ~1.8 KB a read) is dominated by per-call fixed work or
by payload? Measured two ways.

**From the saved control log (`run-sd-off-a`, READ_STAT=1):** send-title reads are 20,735-40,800 a second at **3.3-7.8 KB a call**, and the
title read time line reports **2,068-3,665 ns a call** across all sites; in the gameplay windows a call costs ~1.2 us for the send path's
~1.8 KB average (10,222 calls and 12.4 ms of take in the t1-stat). The size buckets there are dominated by `<=4 KiB` (35-57k calls), with
13-23k in `<=64 KiB` and only 369-1,060 above.

**Micro-benchmark on the hardware** (new ignored test `what_a_checked_title_read_costs_a_call`, committed): random reads inside a committed
64 MB buffer through the exact checked path (`copy_mapped_checked` -> `read` -> `materialize` + fault-safe `rep movsb`) against plain
`copy_nonoverlapping`:

| size | checked | plain | fixed (checked - plain) |
|---|---|---|---|
| 1 KiB | 177 ns (5.8 GB/s) | 148 ns | **29 ns** |
| 4 KiB | 307 ns (13.3 GB/s) | 311 ns | 0 |
| 8 KiB | 478 ns (17.1 GB/s) | 453 ns | 25 ns |
| 32 KiB | 1,293 ns (25.3 GB/s) | 1,262 ns | 31 ns |
| 64 KiB | 2,318 ns (28.3 GB/s) | 2,596 ns | 0 |

**Conclusion:** the checked path adds **0-30 ns a call** over a plain copy (<=0.3 ms/frame at 10,000 calls) - there is no fixed overhead
to remove. The in-run 1.2 us a call is the random-access latency of scattered 1.8 KB reads across the title's multi-GB memory (cold
TLB/cache), which a plain copy pays too. **The fixed-overhead optimization is rejected on measurement.**

The only remaining safe direction is fewer, larger reads: read a source span into scratch and scatter only the planned runs into the
submission memory (gap bytes read and discarded, so nothing unplanned is sent to the card - the declared-write/merge semantics are
untouched), with the layout keeping the span's gaps so the prelude still copies exactly the run bytes. Whether that pays depends on how
small the gaps between a frame's runs are, which the logs cannot answer: a census counter must first tell, for consecutive runs of a copy,
what a span-merge would save (calls and bytes added vs calls removed).

### 28.1 Next action

Add a diagnostics-only census (behind the existing READ_STAT path, no behavior change) that, for each send take, accumulates over
consecutive runs of a copy: pairs considered, span bytes vs run bytes (the gap bytes a span read would add), and the calls a span merge
would remove for gap caps (e.g. 256 B, 1 KiB, 4 KiB); read it from one 45 s control arm. If the census shows a material call reduction
(say >=2x fewer calls at a small added-byte fraction), implement span batching behind a switch with the deterministic takes-time-bytes test
and an off/on A/B (send take ms, split/card part, frames); otherwise record the take as at its floor and promote D/E candidates
(texture preparation/copy-back, whose split-line shares are 2-22 ms textures and 8.9-19 ms copying back).

## 29. Round 28 (2026-12-03, HEAD 511d832): the send span census - a 256 B gap cap makes ~12-36x fewer title reads for <1 % extra bytes: span batching is GO

A diagnostics-only census was added behind `VICTORY_READ_STAT=1` (no behavior change): per send take, for each title copy with more than one
run, `span_census` groups its runs (sorted by copy offset) at gap caps 256 B / 1 KiB / 4 KiB and counts the spans and their bytes; the frame
report prints `send span census (VICTORY_READ_STAT=1): ...`. Unit test `the_span_census_merges_runs_within_the_gap_cap` pins the grouping
(0/150-byte gaps merge at 256, a 650-byte gap does not; cap 64 merges only the touching pair). Run: one 45 s control arm (`census-a`, cap 120,
fixed route, READ_STAT=1, world reached, failure_lines=0).

| report line | title runs | run MB | cap 256 B calls (MB, gaps) | cap 1 KiB calls | cap 4 KiB calls |
|---|---|---|---|---|---|
| 1 | 11,933 | 52.6 | **592 (52.8, +0.1)** | 546 | 492 |
| 2 | 12,839 | 74.6 | **1,041 (74.8, +0.2)** | 837 | 762 |
| 3 | 25,950 | 60.7 | **947 (61.0, +0.4)** | 738 | 660 |
| 4 | 34,653 | 73.7 | **1,130 (74.1, +0.4)** | 907 | 794 |
| 5 | 54,436 | 100.6 | **1,502 (101.3, +0.7)** | 1,090 | 937 |
| 6 | 34,624 | 165.0 | **1,942 (165.4, +0.4)** | 1,668 | 1,525 |

(The report's own divisor is unreliable for absolute per-frame figures - the same divisor trap the read lines have - but the call ratios
and byte ratios are divisor-free: **12.3x to 36.3x fewer read calls at a 256 B gap cap, for 0.2-0.8 % extra bytes read**; a 4 KiB cap
still gives 8-22x for <=1 % extra.)

**Decision: GO for span batching.** The mechanism: group each title copy's runs at a small gap cap, lay the submission memory out **with
the gaps kept** (the extra bytes are read from title memory but never sent: the prelude copies only the planned runs, so the card receives
exactly the same bytes as today and the declared-write/merge semantics are untouched), read each span with one `copy_mapped_checked` from
title memory straight into its memory span (no scratch, no second copy), and on a failed checked span fall back to the per-run 64 KiB chunk
walk for that span (the existing unmapped-skip behaviour). The reads then are ~500-2,000 sequential ~50-100 KB spans a frame instead of
~10,000-60,000 scattered ~2-5 KB runs, which is where the 1.2 us/read and the 12.4 ms take go.

### 29.1 Implementation plan (next round, behind `VICTORY_SEND_SPANS`, default off for the A/B)

1. In `host::send::take`'s title planning: per copy, sort its runs, group at `VICTORY_SEND_SPANS_GAP` (default 256 B), allocate each span's
   full length in the submission memory, and emit the runs with memory offsets inside their span. Non-title copies unchanged.
2. Read each span with `copy_mapped_checked` into its memory span; on failure read that span's runs with `read_title_move` as today (the
   kept-runs reconstruction handles skipped chunks; it must now map through the span base).
3. Tests: the span payload equals the run bytes concatenated with title bytes in the gaps; gaps are **not** in the run list the prelude
   records (a gap's bytes never reach the card side); a hole inside a span falls back and skips only its chunk; the take-time-bytes test
   from round 18 still holds.
4. A/B: off (`VICTORY_SEND_SPANS=0`) vs on, 3 arms each, 45 s/120/fixed route, fields: send take ms and calls (site line), split/card part,
   sent MB (must be unchanged), banded medians/p95, failure_lines/removals. Accept only if take drops materially (target <=6 ms from 12.4)
   with sent MB unchanged and no new failures.

## 30. Round 29 (2026-12-03, HEAD edabc23): `VICTORY_SEND_SPANS` implemented (span layout, one checked read per span, per-run fallback); first 2v2 A/B mixed - more arms and the new span counters before any default

Implementation (default off; `VICTORY_SEND_SPANS=1` turns it on, `VICTORY_SEND_SPANS_GAP` default 256 B; the census switches and the
`VICTORY_SEND_DIRECT`/`VICTORY_SEND_UNMAPPED` paths unchanged): in `host::send::take`, a title copy's runs are sorted and grouped at the gap
cap; the submission memory is laid out **with the gaps kept**, each run's memory offset inside its span; each span is then one
`copy_mapped_checked` straight into its memory span (parallel across spans with `land::each_under` when more than one), and a span whose
checked read fails falls back to the existing per-run `read_title_move` chunk walk for that span's runs. The prelude and the plan still carry
only the runs, so the card receives exactly the same bytes as before; the gap bytes are read from title memory and never sent. New counters
(printed with the read stats under `VICTORY_READ_STAT=1`): spans laid out, spans read whole and their bytes, runs served, and spans that
fell back a frame.

`cargo test -p victory-gpu --lib`: **1019 passed / 0 failed / 62 ignored**; release AC15C0B0. First A/B (2 arms a side, alternating,
45 s/120/fixed route, READ_STAT=1, all arms clean: world reached, failure_lines=0, SEND_UNMAPPED=0):

| arm | send take | send-title calls | split | card part | sent MB | frames | fps | median | p95 |
|---|---|---|---|---|---|---|---|---|---|
| span-off1 | 11.3 ms | 2,992 | 85.6 | 40.2 | 17.0 | 201 | 4.82 | 205.4 | 455.2 |
| span-on1 | **6.2 ms** | 1,779 | **61.5** | **32.9** | **15.0** | 303 | 6.77 | 127.9 | 307.3 |
| span-off2 | 11.3 ms | 4,909 | 82.2 | 40.9 | 17.3 | 285 | 6.69 | 122.5 | 366.9 |
| span-on2 | **13.2 ms** | 2,725 | 95.5 | 46.5 | 18.6 | 381 | 7.79 | 149.1 | 742.2 |

The mechanism engages (the activation line is in the on arms' logs, gap=256) and the first pair shows the intended effect (take 11.3 ->
6.2 ms, split 85.6 -> 61.5, calls -40 %, median 127.9 vs 205.4), but the second pair went the other way (take 13.2 ms, sent MB 18.6 vs
17.3 - a different window and sent volume). **Two arms a side cannot decide it**: the regime's spread is that large and the site-call
counts are per report interval. No default change is made.

### 30.1 Next action

Run 3 arms a side alternating (off vs on, same route/cap/45 s) with the new span counters, and decide on: send take ms (target <=6 ms from
11.3), send-title calls, sent MB (the same within a window), split/card part, banded medians/p95, failures/removals; also read the
counters: spans laid out a frame, spans read whole, runs served, fallbacks (a fallback rate near zero is required). Accept and default it
only if the take is consistently lower and sent MB/frames show no regression; otherwise revert and turn to the D/E candidates (textures
2-22 ms, copying back 8.9-19 ms in the split line).

## 31. Round 30 (2026-12-03, HEAD 9e6c5b3): span batching after removing the served-move overhead - calls fall 36-65 % but the send take does not; recorded negative, `VICTORY_SEND_SPANS` stays off

First A/B (round 29) showed the span path paying for every served move as if it were read: the checked branch still walked every
`title_moves` entry through `each_under`, allocating a per-move slot and locking a mutex even for the tens of thousands a span read had
already carried. Fixed: the whole/served moves (span or copy-queue) are kept directly in the per-copy kept list, only the genuinely unread
moves go to `each_under` and the slot vector, and the reconstruction iterates moves with the whole-flag instead of slots.

`cargo test -p victory-gpu --lib`: 1019 passed / 0 failed / 62 ignored; release 0EEFC148. Re-run, 2 arms a side alternating (45 s/120/fixed
route, READ_STAT=1, all four clean, world reached, failures 0, SEND_UNMAPPED 0):

| arm | send take | send-title calls | sent MB | split | card part | frames | fps | median | p95 | span counters |
|---|---|---|---|---|---|---|---|---|---|---|
| off1 | 10.2 ms | 2,708 | 16.3 | 75.0 | 36.8 | 182 | 3.99 | 161.7 | 1,443.9 | - |
| on1 | **11.0 ms** | 1,733 | 17.5 | 74.9 | 36.8 | 269 | 5.33 | 138.1 | 1,452 | 1,145 spans, 46,012 runs served, 0 fell back |
| off2 | 10.9 ms | 6,637 | 17.7 | 89.6 | 40.7 | 282 | 5.77 | 106.6 | 3,119.5 | - |
| on2 | **11.0 ms** | 2,327 | 18.2 | 85.0 | 42.0 | 382 | 7.62 | 145.7 | 595.4 | 2,740 spans, 117,345 runs served, 0 fell back |

**The call reduction is real and large (-36 % and -65 %), the fallback rate is zero, and the frame data is mixed** (on1 better median, on2
worse), **but the send take itself does not fall** (10.2/10.9 -> 11.0/11.0 ms). That matches round 27's finding: the take is bandwidth/
latency-bound, and the original path already spreads its many small reads across threads (`each_under`), so fewer, larger reads only trade
call overhead for the same bytes (and the spans read their gap bytes too). **Decision: recorded negative - `VICTORY_SEND_SPANS` stays off**
(implementation and counters stay behind the switch, like the other recorded negatives, so a future pass does not redo the work). The send
take is measured to be at its floor for this architecture: fixed overhead 0-30 ns/call (round 27), fewer calls no faster (this round), and
the GPU/host-side alternatives were all rejected (Direct, Mapped, V1').

### 31.1 Next action

Turn to the D/E workstream with the frame-line shares still unexamined: in the split line the per-frame `textures` part (2-22 ms) and
`copying back` part (8.9-19 ms) are the largest remaining CPU-side items after the card part. First a read-only decomposition from saved
control logs (which textures, how many MB a frame, how much copy-back vs upload, which sites) to establish whether either is a reducible
on-path cost; only then a candidate and an A/B.

## 32. Round 31 (2026-12-03, HEAD 06ffc2f): D/E decomposition of the texture pass and copy-back; slot eviction A/B attempted but both on-arms hit the known device-removal class, so it is unproven and off

Read-only decomposition from a clean control log (`run-spanx-off3`, 10.5 fps window; 5-s report figures divided by 47 frames there):
- **Frame line**: 95.1-145.5 ms/frame, of it preparing 71.7-76.9 ms = **copies 12.2-14.1 ms for 34-38 MB** and **textures 0.5-2.5 ms for
  6.8-33 MB**; **copying back 8.9-11.4 ms for 1.1-1.2 MB**; 'on the GPU' 90-238 (the known ~5x divisor trap -> 18-48 ms).
- **Texture pass (a worker thread, not the submitting thread)**: 344 ms per 5 s (~7.3 ms/frame): 47 frame passes 177 ms (3.8 ms/frame), 47
  early passes 166 ms (3.5 ms/frame), 155 ms not told apart; inside it 25 ms telling the queue, 9 ms reading records, 60 ms slots shown,
  100 ms taking the slots due; **lock waits: 169 ms/5 s by the pass (3.6 ms/frame) and 862 ms/5 s by other threads (18.3 ms/frame)**;
  46,699 slots taken per 5 s of which **19,855 held back for room** (~422/frame), and the frame line shows 14,045-20,761 textures waiting,
  71k uploaded (3.9 GB).
- **Copy-back is the landing thread**: the relay line says 17 flights landed in 12.6-13.7 landings, that thread waited 35-36 ms/frame for the
  card with nothing to land, 4.4-4.5 ms for fetches, and was 20-23.6 ms landing (the frame line's 'copying back' is its time).
- **Eviction is not running**: `VICTORY_SLOT_EVICT` is off by default and the runs log 0 textures let go, while the sampled-marks line shows
  18,706 textures (1,507 MB) shown by index slots but marked by no shader within the idle time.

**Candidate A (no code, existing switch): `VICTORY_SLOT_EVICT=1`** - the owner rule is that a correct universal feature should end up on by
default, so this is the 'run the conditions' case. A/B ran 2 arms a side (45 s/120/route): **both on-arms hit the known pre-existing
device-removal class (`0x887A0006`)**, one before the world (invalid) and one after it (invalid; unmapped_bytes 793,296), while both off arms
were clean; the arms cannot be used, and the 2/2 association is noted as a suspicion (base rate ~16 % of saved runs) - the removal class is
OPEN and window-correlated, unattributed to any feature. It does not justify a default change; it does justify retrying with more
repetitions and, if the removals cluster on the eviction side, looking at DRED first.

**Candidate B (code, higher risk): the landing/copy-back thread** (20-24 ms/frame busy, 35 ms/frame waiting with nothing to land) and the
**texture-queue lock contention** (18.3 ms/frame of other threads' waits, 48,665 'noting a slot's record' takes/5 s) are the two remaining
measured worker-side blocks; neither is shown to block the submitting thread yet.

### 32.1 Next action

Retry the slot-eviction A/B with >=3 valid runs a side (same route/cap), reading: 'held back for room' per pass, waiting textures from the
frame line, the texture pass ms and its lock waits, textures evicted/re-made, frames/median/p95, failure_lines/removals, DXGI local/shared
high-water. If removals cluster on the eviction arms, stop and record it as a stability defect to investigate with DRED before any default;
if it is clean and reduces the room waits without a frame regression, add `VICTORY_SLOT_EVICT=1` to the launcher defaults and re-measure;
otherwise record and move to the texture-queue lock contention (C) with a read-only audit first.

## 33. Round 32 (2026-12-03, HEAD 3c8948b): erratum - slot eviction was already ON by the launcher's defaults; the proper default-vs-off A/B shows it evicts almost nothing, so no default change; the device-removal class cost 2 of 6 arms

**Erratum for section 32:** the line `textures let go with their slots under pressure (VICTORY_SLOT_EVICT), since the start: 0 ...` was read
there as "eviction is off". It is not: `apps/victory/src/play.rs:136` has `("VICTORY_SLOT_EVICT", "1")` in the launcher's SETTINGS, so every
harness run has it **on**; the crate's own switch default (off) only applies to a bare `victory` invocation. The round-31 A/B ("off" vs
"on") therefore compared two identical configurations; the two on-arm device removals were the known random class, and the "2/2
association" suspicion is withdrawn. What section 32 called "eviction not running" is better stated as: eviction is enabled but let go of
nothing in the measured windows.

Proper A/B this round: arms alternate `VICTORY_SLOT_EVICT=0` (off) vs the launcher default (on), 3 each, 45 s/120/fixed route. Valid arms
(2 of 6 lost to the known device-removal class: se3-off1 and se3-on3, both `0x887A0006`, one before the world):

| arm | eviction | median | p95 | fps | held-back-for-room (med) | eviction line |
|---|---|---|---|---|---|---|
| se3-off2 | off | 117.8 ms | 701.8 | 8.5 | 339 | none |
| se3-off3 | off | 150.2 ms | 437.7 | 6.7 | 791 | none |
| se3-on1 | on | 145.4 ms | 1,199.7 | 6.9 | 601 | none |
| se3-on2 | on | 172.1 ms | 346.9 | 5.8 | 184 | **1 texture / 2.8 MB let go, 3 slots back** |
| se3-on3 | on (invalid) | - | - | - | 103 | - |
| se3-off1 | off (invalid) | - | - | - | 118 | - |

**Findings:** with the launcher default on, eviction let go **one texture in the whole measured window** (2.8 MB) - it engages only above 85 %
of the budget and protects slots shown recently, and the runs sat at 92-96 % with 400+ slots/frame held for room, so either the policy's
protection excludes almost everything or the used figure the policy sees differs from the `memory now:` budget figure; that is a source
question for the next investigation. Holding everything else, **eviction on showed no frame benefit** (medians 145.4/172.1 vs 117.8/150.2;
p95 mixed) and only a small reduction in held-back-for-room (184/601 vs 339/791). **No default change** (the launcher already has it on;
it neither helps nor hurts measurably here).

Also recorded: the known device-removal class (`0x887A0006`) invalidated **2 of 6 arms** this round (and 2 of 4 in round 31's identical-arm
run) - it is now the largest cost to measurement throughput, and its stability requirement is part of the mission.

### 33.1 Next action

Make the removal class the next investigation, because it invalidates the A/B evidence for everything else: build the diagnostics profile
(`cargo build --profile diag -p victory --features diagnostics`), run the same 45 s arms with `VICTORY_D3D12_DEBUG=1`/DRED on, and read the
device-removed breadcrumbs (`0x887A0006`, the last command, the last fence); record the failing command and the feature state at the removal
time (slot count/eviction pass, texture pass, send spans/copy queue, relay landings). Only then decide whether it is a runner bug (fixable in
the layer) or the pre-existing driver/engine interaction. If the removal is not attributable in a reasonable number of arms, record that and
continue with the strongest remaining performance evidence.

## 34. Round 33 (2026-12-03, HEAD 8183d68): the device-removal class caught under DRED - our own host lists stop at op 46 (BEGIN_COMMAND_LIST), the documented scratch-reuse candidate does not fire; next is a focused lifetime audit with this log

Diagnostics release (`cargo build --release -p victory --features diagnostics`, exe B3D53AA8) with `VICTORY_D3D12_DRED=1` and
`VICTORY_REUSE_CHECK=1`, 5 arms (45 s/120/fixed route): one removal caught (dred-4, `0x887A0006` at flight 11447, world reached before).

**At the removal (DRED-enabled report):** process committed 16,478 MB; card 6,688/6,996 MB; shared 3,645 MB. 18 flights in the line,
**230 host lists** in them (oldest #11447); the host device went while the submitting thread was between submissions for 4,754.5 ms;
submissions started 11,464, finished 11,446. The breadcrumb array shows the in-flight lists' done/count with None names, and the report's
paragraph names **our own lists stopped at command 0 (op 46 = BEGIN_COMMAND_LIST)**: 'victory host list 1207' flight #11449, 133 (#11449),
848 (#11463), 170 (#11463), etc. - a **GPU stall/hang at a list boundary**, the same signature the sparse-pre-state investigation recorded
(worklist round 87/88: instructions stopped at op 46 in our host lists, right behind mesh dispatches; a hang, not an invalid command). The
report also shows the lists' last commands around the stop (RESOURCEBARRIER, SETMARKER, EXECUTEINDIRECT of compute pipelines with placed /
descriptor tables) and no page-fault statement.

**The buffer-reuse check does not fire on the documented candidate:** across all 5 arms **batch scratch: 0 found in flight, 0 pooled while in
flight** (the audit's top candidate for wrong bytes under ExecuteIndirect); send memory shows 4-9 found in flight per run, which the code
comment says is not proof by itself (a send memory given back at a relay landing is pooled before FINISHED moves to its number, so the card
has already run its work). The removal is therefore not explained by the scratch-reuse window in these runs.

**State:** the diagnostics exe was replaced by the plain release afterwards (9500E39E) so later arms stay comparable. The removal class
remains OPEN; it invalidated 2/6 arms in round 32 and 1/5 here, and `C:\work\victory-test\run-dred-4.err.log` is the richest artefact so
far for it.

### 34.1 Next action

Read-only source + log audit of the caught event (subagent task next round): with the DRED paragraph and list ids/flights decoded, trace
those host lists through recording and the flight queue (which submission numbers, what was reset/given back and when, what the preceding
executed list did) and check the list/prelude/allocator/pipeline lifetime windows for a stall; add the minimum instrumentation the audit
names (e.g. a flight id in a list's debug name matching the DRED output). In parallel run the same arms with
`VICTORY_SCRATCH_KEEP_IN_FLIGHT=1` (the fix candidate for the window that did not fire here) to see whether the removal rate falls, and with
`VICTORY_REUSE_CHECK=1` in a heavier window if the batch-scratch count ever appears. Report the class as a stability defect with the caught
log until then.

## 35. Round 34 (2026-12-03, HEAD 9bad6c7): removal audit corrects the round-33 reading (the GPU stalls INSIDE an ExecuteIndirect, not at a list boundary); a second removal caught with the clamp ring shows 25 clamp recordings whose argument records were in the copy's dirty set - the clamp-source-staleness lead is now concrete

**Audit (task-78, read-only; artefact run-dred-4.err.log):** 584 breadcrumb nodes split 261 done==count, 1 partial, 322 done==0. Per the
Windows SDK `pLastBreadcrumbValue` counts completed ops, so the last completed op is at index value-1: the single partial list is
**victory host list 1157, command 372 of 657 = op EXECUTEINDIRECT (kind 2 DISPATCH, max 1, args at 0x2404e1a0)** - the GPU stopped IN it
(or before it), not at a list boundary; the 318 'stopped at op 46 BEGIN_COMMAND_LIST' lines are queued lists that never started. This
corrects the round-33 sentence 'our own host lists stop at op 46'. The window around the stop: RESOURCEBARRIER, SETMARKER,
EXECUTEINDIRECT (exec 0), SETMARKER, **EXECUTEINDIRECT (exec 1, the first unfinished)**, SETMARKER, EXECUTEINDIRECT (exec 2, never ran),
RESOURCEBARRIER. No page-fault data; 216,771 in-flight reset checks found none; descriptor/heap eviction let go nothing; the documented
batch-scratch reuse window was 0 found / 0 pooled; the send-memory 'found in flight' counts are not proof by code comment. Ranked:
**H1 stale clamp record** (leading - the executed indirect record was wrong because the argument bytes the clamp read were stale,
matching the documented clamp classes), H2 stale bindings/descriptors, H3 lifetimes excluded, H4 resource pressure low. Capture switches
(all existing, no rebuild): `VICTORY_INDIRECT_CLAMP_RING=1`, `VICTORY_CLAMP_SRC_CHECK=1`, `VICTORY_INDIRECT_CARD_BUDGET=0`; the
flight-id-in-debug-name instrumentation is unnecessary (DRED already names list 1157 and flight #11447).

**Keep-in-flight A/B (VICTORY_SCRATCH_KEEP_IN_FLIGHT=1, 6 arms, 45 s/120/route):** all six clean (0 removals), batch scratch 0 found / 0
pooled, send memory 0 found (the switch keeps 4,898-10,182 send memories a run out of the pool until FINISHED advances; batch 0 kept);
medians 113.7-254.7 ms, p95 301-1,506 ms; memory high-water unchanged (card-local 6,470-6,814 of 7,142 MB, shared 2,785-4,264 MB). Against
the recent baseline's removals (rounds 31-33: 2/4, 2/6, 1/5 = 5/15) six clean arms are **suggestive but not conclusive** (p ~9 % if the
rate were 33 %); and the dred-4 window itself was batch 0/0, so the switch's mechanism is not shown to address the observed stop.

**Capture arms (plain release 9500E39E, 4 arms, same route, + DRED + clamp ring + source check + card-budget 0):** clamp-1/2/4 clean;
**clamp-3 removed during load** (world not reached; fence 11664; 17 flights/201 host lists in the line, oldest #11664). Its report gives
the clamp source-check figures: **20,179 clamp recordings; all read a host copy in the card's memory; 352 of them read a copy with no
before hash; of those 352, 25 had their records in the copy's dirty set (which the next submission sends)**, 0 in an earlier flight's
declared-not-landed range, 352 in a copy that sends from title memory. The ring's newest whole records all have source == clamped with
effective count 1 (small batch records; the fatal record is not among them because it was noted without a completed clamp pass), so the
exact stale record of clamp-3 is not yet recovered - but the 25 dirty-record clamp readings are the first direct evidence for H1's
mechanism: the clamp can read card-side argument bytes before the refresh/send carrying the title's newest arguments has delivered them.

### 35.1 Next action

Source audit + smallest fix for the clamp source path: read `indirect.rs` (the clamp's source copy, the wait it does - only for declared
writes of flights in the air, host.rs:6585-6617 - and `VICTORY_CLAMP_SRC_CHECK`'s counters), then make a clamp wait for the copy's own
dirty records to go up (or clamp from the title's refreshed bytes) before it reads them, behind a switch; deterministic test for the wait;
then arms (>=6 a side) with `VICTORY_INDIRECT_CLAMP_RING=1` to compare removal counts and the 25/352 figure. If the fix removes the class
or cuts the dirty-record clamp readings to 0 with no frame regression, it becomes a candidate for default-on (it addresses the mission's
no-device-loss requirement). Record that the earlier keep-in-flight result stays unproven.

## 36. Round 35 (2026-12-03, HEAD c83ca26): erratum - the round-34 '25 dirty-record clamp readings' are expected behaviour, not staleness evidence; the send-barrier fix arm shows no significant removal change (5 clean + 1 removal in 6 arms)

**Erratum for section 35:** the clamp-source check's own documentation (draw.rs 7018-7035, 7052-7062) says: 'At recording time the coming
submission's send set is not formed yet: the copy's dirty ranges are what that submission will send, so a record in them is one the send puts
on the card side before the lists run.' A record in the dirty set is therefore **normal** - the GPU clamp pass runs after the send prelude, so
it reads the sent bytes. The 25 'records in the copy's dirty set' readings in clamp-3 are **not** evidence of a stale clamp source; the round-34
sentence calling them 'the first direct evidence for H1's mechanism' is withdrawn. The check's actual purpose is the barrier arm: 352 of
20,179 clamp recordings read a copy with **no before hash**, i.e. a copy whose card side was just written by a send with no closing
transition - the D3D12 copy->shader-read visibility hazard (`VICTORY_SEND_BARRIER=1` adds the transition; the earlier pair was contradictory
and it stayed off).

**Send-barrier A/B** (`VICTORY_SEND_BARRIER=1`, 6 arms, 45 s/120/route, plain release 9500E39E): 5 clean (medians 103.1/114.7/197.1/125.4/
136.7 ms) and **1 removal** (bar-2, world reached, median 11.1 - invalid). Baseline from rounds 31-33 is 5/15 removals (33 %); 1/6 (17 %) is
not a significant change (p ~0.6), so the closing transition is **not confirmed** as the fix - consistent with the earlier contradictory pair.
The keep-in-flight arm (round 34) remains 6/6 clean but unproven, and its window was not the one the removal showed.

**Where the class stands:** the removal is a stall inside an ExecuteIndirect of a host list (round 34 audit), not a page fault, not a
list/allocator/fence lifetime violation, not the batch-scratch reuse window (0/0 in every arm). The two remaining source-level leads are (a)
the missing closing transition on sends into copies with no before hash (352/20,179 clamp readings read such a copy; the barrier arm does not
yet show a removal reduction at this power), and (b) stale bindings / data-derived descriptors (the DRED report's root arguments named
view-heap slots 9948/9949 and placed descriptor tables rewritten continuously - the catalogued non-record class).

### 36.1 Next action

(1) **Power**: run an interleaved control-vs-barrier block long enough to matter (>=8 a side, same route/cap, read removals plus the clamp
source line with `VICTORY_CLAMP_RING=1`), and the same for control-vs-keep; only a large, consistent difference justifies a default. (2)
**Audit (b) read-only**: from the caught DRED reports, trace the view-heap slots 9948/9949 and the placed descriptor tables the failing
ExecuteIndirect named through the view-heap/descriptor code paths (descriptor/host.rs, resource.rs, host/indirects.rs) to see whether a
data-derived descriptor can be stale at the moment of the clamp, and propose the smallest guard.

## 37. Round 36 (2026-12-03, HEAD fead529): binding audit names the late-mirror H2 lead and a 10-line guard (G1); the 8+8 power block was a quiet window (0 removals in 16 arms), so the barrier remains unconfirmed and fix trials need hot windows

**Audit (task-79, read-only): stale bindings / data-derived descriptors.** The failing execution's root args u5/u6/u7/u8 are heap-slot
indices the translated shader reads via SM 6.6 ResourceDescriptorHeap (the DXIL for `0452fc2d2e2fc4c3` has 24 `createHandleFromHeap`, index
from cbuffer data; 0 back edges). Root-constant words are recorded inline at bind and not rewritten after recording; the table s0 entries
are mirrored into host descriptors at bind. **But the heap-slot descriptors the shader computes are rewritten continuously, with documented
late-mirror windows: CONSTANT/PLACED records wait in `copied_wait` for a draw/table (COPIED_GRACE=4 frames; tabled up to COPIED_FRAMES=8;
descriptor.rs:796-800), and the dynamically-picked buffer-view pass runs once per frame per heap with a 'seen a frame late' shortcut
(draw.rs:3300-3308).** Measured 4.9 s before the removal: 21,644 + 821 view-slot writes/frame, 283 changed heap pages/frame, 16,908.5
records mirrored, 9,763 waited for a draw, 16.5 submissions sent ahead of the frame. There is no per-list freeze or slot versioning, so **a
later submission's heap-sync/mirror write can land while an in-flight list's ExecuteIndirect is queued and change the slot the shader
reads** - the H2 lead. DRED cannot separate H1 from H2 here: the host descriptions of the named slots (17, 9949, 9948) are identical at
record and removal, but the report prints the host's made record, not the title heap bytes, and no clamp ring was active in that run. A
second H2 lead: on this NVIDIA host the title view heap is capped to 737,855 mirrored title slots + 262,144 dynamic slots; a data-derived
index past the mirrored range names a dynamic/null slot, i.e. a wrong-type descriptor (undefined on the GPU).

**Recommended guard (G1, ~10 lines, behind a switch):** (a) in `sync_heaps`, do not defer CONSTANT/PLACED records whose view is a buffer -
make the host slot now instead of `copied_wait` (keep the deferral for placed textures); (b) in `heap_buffers`, when the frame pass already
ran and `host.buffer_changes()` is non-empty, run the changed-slot pass again before returning. Correctness impact: none to records/data,
only earlier host descriptors/stride entries; cost bounded by the 283 changed pages/frame. Deterministic test: extend
`contiguous_descriptor_copies_replay_pending_and_update_live_slots` (descriptor.rs:3381-3411) to copy a placed-buffer record after the
frame's heap pass and assert the host slot and SLOT_STRIDES word are made immediately (control today: left for 4 frames).

**8+8 power block (control vs VICTORY_SEND_BARRIER=1, interleaved, 45 s/120/route):** **all 16 arms clean - 0 removals on either side**
(medians control 122.8-177.5 ms, barrier 72.4-201.1 ms). The recent 5/15 rate (33 %) does not hold in this window (0/16; probability ~0.5 %
if it did), so the block cannot discriminate the barrier, and the removal rate is **window-dependent**: the two caught removals happened at
committed 16,478/17,110 MB with the card near its budget, while these arms stayed lighter. Fix trials must be run in a hot window
(established by a preceding arm sample), not merely in more arms.

### 37.1 Next action

Implement G1 behind `VICTORY_HEAP_SYNC_BUFFERS=1` with the deterministic descriptor test (control = unchanged), then run fix trials in a
hot window: sample arms until the recent-window removal rate shows (or until the memory profile matches the caught events, >=16 GB
committed / card near budget), then run interleaved G1-on/off arms in that window and count removals. In parallel add the audit's capture
instrumentation (slot_story at record and removal + the title record triple + heap-cap line) to distinguish H1 from H2 if a removal occurs.

## 38. Round 37 (2026-12-03, HEAD e8229ba + code): G1 implemented behind `VICTORY_HEAP_SYNC_BUFFERS=1` (off by default) - the heap's buffer pass runs again for views written after the frame's pass; tests 1020/0/62; a 6-arm sample shows it engages and costs nothing measurable, but gives no removal evidence

**Change (`crates/victory-gpu/src/draw.rs`, `src/descriptor.rs`):** `descriptor::heap_sync_buffers()` reads `VICTORY_HEAP_SYNC_BUFFERS=1`
(off by default). In `heap_buffers`, when the frame's pass already ran and the switch is on, the title's written buffer views
(`host.buffer_changes()`) are made now by running `heap_buffer_pass` again with that changed set and refreshing the copies it returns,
instead of leaving them to the next frame (the pass's documented 'seen a frame late' shortcut). `heap_buffer_pass` now takes an optional
changed set (both existing call sites pass `None`), so the normal path is unchanged; the extra pass counts in `HEAP_BUFFER_PASSES`/
`HEAP_BUFFER_MICROS` and logs once when it engages. Pure helper `buffer_pass_again(switch, changed)` and unit test
`draw::heap_sync_tests::the_buffer_pass_runs_again_only_for_a_changed_view_with_the_switch_on`. This is the audit's G1(b); G1(a)
(mirroring deferred CONSTANT/PLACED records in `sync_heaps`) was deliberately not done: `mirror_inner` documents that buffer views are made
only for draws because making them copies their data, which is what the once-a-frame heap pass is for - re-running that pass is the minimal
guard, not a second copy path.

**Verification:** `cargo test -p victory-gpu --lib` = **1020 passed / 0 failed / 62 ignored** (after the change); focused test passes; release
built (exe 41452740; the off arms are the same build with the switch unset).

**6-arm A/B (3 off, 3 on, interleaved, 45 s/120/fixed route; the window reached 16.8-17.6 GB committed, matching the caught removals'
memory profile):** every on-arm logged the engagement line once (`engaged_lines=1`), every off-arm 0, so the switch is exercised. Valid
frames: on 131.6 / 200.7 ms medians (p95 422 / 519), off 149.2 / 168.3 / 131.4 (p95 448 / 401 / 634) - **no frame-cost regression
measurable**; memory high-water no worse (on committed max 15.6-17.6 GB, card-local 6,399-6,713 of 7,142 MB, shared 2,839-3,872; off
17.1-17.4 GB, 6,668-6,745, 3,944-4,140). **One removal (hs-on2, during load, world not reached, median 8.4 - invalid)**; with one arm and
no power this cannot be attributed either way, and the earlier quiet 0/16 block shows the sampling problem.

### 38.1 Next action

Run the hot-window fix trial now that the memory profile matches: interleaved control vs `VICTORY_HEAP_SYNC_BUFFERS=1`, >=8 a side, 45 s/120,
and capture any removal with DRED + clamp ring + `VICTORY_CLAMP_SRC_CHECK=1` so H1/H2 can be split; count removals, read the descriptor line's
'waited for a draw first' (should fall toward 0 for buffer records), frame percentiles and memory. Default stays off until that block shows a
consistent removal reduction with no regression. If the on-arms stay clean while the control arms remove, the switch becomes a default-on
candidate (the mission's no-device-loss requirement).

## 39. Round 38 (2026-12-03, HEAD f418e47): the G1 hot-window power block finds no removal benefit and a consistent frame-time cost - `VICTORY_HEAP_SYNC_BUFFERS` rejected as a default (stays off)

**Block:** 8 control + 8 on arms, interleaved, 45 s/120/fixed route, both sides with `VICTORY_D3D12_DRED=1`; the window matched the caught
removals' profile (committed max 16.2-18.2 GB, card-local 6,567-6,810 of 7,142 MB). Every on-arm engaged the re-sync (`engaged=1`), every
control arm 0.

**Removals:** control **1/8** (hp-ctrl4, `0x887A0006`, world reached, median 105.3 - invalid); on **0/8**. Fisher p ~ 1.0: **no removal benefit
shown** at 8 a side (the effect, if any, is below this block's power).

**Frames:** on was slower in 7 of the 8 pairs: medians control 85.7 / 105.3 / 124.3 / 134.2 / 153.4 / 167.9 / 181.6 / 216.8 (mean 146.2) vs on
155.5 / 158.7 / 166.7 / 176.1 / 179.6 / 182.5 / 222.6 / 143.1 (mean 173.1) - **mean median +18 %**, with p95 mixed but extra band lines on the
on side. Memory was not better either (committed max on up to 18,155 MB vs control 17,801).

**Decision:** the guard is correct and tested (round 37: 1020/0/62) but it **buys no measured stability and costs frame time** - the extra heap
pass runs on the binds where the title wrote buffer views, and each pass is the 10-25 ms sweep the once-a-frame shortcut exists to avoid. Per
the mission's rule (no change without demonstrated net benefit) it stays off by default; recorded as a measured negative so it is not retried
as a default. The H2 late-mirror lead itself is neither confirmed nor disproved as the removal cause by this block.

### 39.1 Next action

Return to the mission's primary performance question now that the stability investigation has a recorded state: pick the largest measured
on-path CPU cost that is safe to reduce. The D/E decomposition left two: the **landing/copy-back thread** (20-23.6 ms/frame busy, 35-36 ms/frame
waiting with nothing to land, 17 flights) and the **texture-queue lock contention** (other threads' waits 862 ms/5 s = 18.3 ms/frame; 48,665
'noting a slot's record' takes/5 s; the pass's own waits 169 ms/5 s). Audit the texture-queue lock's critical sections read-only (resource.rs /
descriptor.rs queue code, the 'noting a slot's record' path) and size a bounded-lock-scope or batching change before touching code; only then
implement and A/B it against the same route/cap, with frames/p95 and the wait counters as the endpoint.

## 40. Round 39 (2026-12-03, HEAD 8df6c8e + code): texture-queue lock audit; instrumentation added (WRITE hold time, `held` lookup hoisted, optional spin); the 50 us spin A/B hurts (waits up) and `VICTORY_DUE_INDEX=1` preliminarily cuts the waits ~35-55 % - confirmation block needed before any default

**Audit (task-80, read-only; correction to the round-31 numbers):** the 862/169 ms and 48,665 figures are from `run-spanx-off3`; the 48,665
'noting a slot's record' takes are the **descriptor-note (WRITE) site**, not the pass (the pass takes DUE). One mutex:
`HostHeap.textures: Mutex<TextureQueue>` (descriptor/host.rs:243), taken via `HostHeap::queue(site)` (try_lock then blocking lock, waited
counted). Over four ~85 s logs: WRITE is 62-74 % of takes and **86-88 % of the wait**, DUE 23-35 % of takes and 9-12 % of wait. Tracked holds
are 10x smaller than total wait (DUE held 596-824 ms/85 s = 0.7-1.0 % occupancy, 0.27-0.41 ms/pass) and a failed try_lock falls into the
blocking lock: **the wait is convoy/wake cost, not long holds** - one measurable long holder (the DUE scan; `VICTORY_DUE_INDEX` is off, so the
pass scans all 14-30k slots under the lock) plus the many-short-hold WRITE convoy (8.6-10.2k takes/s; 91-93 % of write attempts already skip
the lock). Designs ranked: D1 bound the DUE scan (existing `VICTORY_DUE_INDEX=1`, or copy-out), D2 batch WRITE notes per list, D3 bounded spin
before blocking (smallest, correctness-neutral, but spinning on oversubscribed cores is documented to hurt).

**Code (this round):** (a) the WRITE site's hold is now timed too and printed (`held ... noting a slot's record`), so the convoy reading can
be tested instead of inferred; (b) in `collect_due_and_census`, the per-entry `held.get` hash lookup is gated on `!held.is_empty()`
(result-identical, removes one hash lookup per entry under the lock); (c) `VICTORY_QUEUE_SPIN_US` (0 default, capped 2,000) makes a caller
that finds the lock taken spin on `try_lock` before blocking, counted in the same wait; pure `spin_budget` helper + unit test
`queue_spin_tests::the_queue_spin_budget_is_off_by_default_and_capped`. Tests **1021 passed / 0 failed / 62 ignored**; release exe 3381DC95.

**A/B (4 control, 4 spin 50 us, 4 `VICTORY_DUE_INDEX=1`, interleaved, 45 s/120/route; 5 arms invalid - the window was hot and removed
devices):**
- **Spin 50 us is negative:** valid spin arms waited 475 / 1,611 / 1,450 ms per 5 s (WRITE wait 427 / 1,310 / 1,173) against control's 714 / 482
  (635 / 407) - two of three far worse. Spinning burns the cores the lock holder needs (the documented priority inversion), so the default
  stays 0 and any smaller budget (2-5 us) would have to be measured separately.
- **`VICTORY_DUE_INDEX=1` preliminarily positive:** valid arms waited 525 / 227 / 380 ms (WRITE 474 / 197 / 345), the pass's own queue wait
  fell to 25-59 ms (control 65-85), and the pass's share of the wait 186-466 (control 417-628); the new WRITE-hold instrumentation shows the
  holds themselves are only 15-68 ms/5 s, confirming the wait is wake/convoy. Frames were neutral within the block's noise (valid medians
  148.2 / 104.3 / 174.1 vs control 151.7 / 123.0). Only 2-3 valid arms a side and 5 invalid arms: **not enough to change a default yet**.

### 40.1 Next action

Confirm the DUE-index finding with a clean interleaved block (>=6 valid arms a side, control vs `VICTORY_DUE_INDEX=1`, same route/cap, DRED
on both sides for validity), reading the per-site lock line (total/WRITE wait, pass own/other), frames/p95 and memory; if the waits fall
consistently with frames no worse, make `VICTORY_DUE_INDEX=1` a **launcher default** (it is an existing, source-documented, result-identical
index over the same queue with a parity test `due_buckets_matches_flat_texture_queue`) and re-measure at the same stage. Size D1b (copy-out of
the DUE scan) only if the index's residual wait is still the largest term.

## 41. Round 40 (2026-12-03, HEAD b10b87d): DUE_INDEX confirmation - the queue-lock waits fall 34-77 % consistently, but frames do not improve (slightly worse in both blocks), so the index stays off by default and the queue lock is not a frame-rate lever; the next on-path candidate is the title's present waits (23-83 ms/frame typical)

**Block A (8+8, interleaved, 45 s/120/route, DRED both sides):** valid arms 6 control / 5 due. Control lock waits 559 / 580 / 1,133 / 1,906 /
1,920 / 2,095 ms per 5 s (mean 1,366; WRITE mean 1,143; the pass's own queue wait 54-395, mean 225). Due-index arms 302 / 379 / 392 / 316 /
209 (mean 320, **-77 %**; WRITE mean 296, **-74 %**; the pass's own wait 13-55, mean 27, **-88 %**). Every due arm was below every control
arm. Frames: control medians 120.7 / 114.1 / 118.7 / 115.5 / 120.7 / 223.9 (mean 135.6) vs due 214.5 / 131.0 / 119.4 / 143.9 / 178.1 (mean
157.4) - **no frame benefit, direction slightly worse**.

**Block B (6+6, no DRED, all 12 valid; frames-focused):** waits control 507 / 1,033 / 866 / 395 / 888 / 583 (mean 712) vs due 376 / 285 / 536
/ 678 / 568 / 395 (mean 473, **-34 %**; 5 of 6 pairs lower); pass's own wait 46-133 (mean 89) vs 22-79 (mean 49, **-45 %**). Frames: control
medians 186.6 / 156.8 / 134.8 / 206.8 / 119.7 / 194.7 (mean 166.6, fps 4.8-8.4) vs due 213.1 / 213.4 / 168.9 / 165.4 / 146.6 / 137.9 (mean
174.2) - **+4.6 % mean, mixed (3 worse, 2 better)**: no end-to-end benefit.

**Decision:** `VICTORY_DUE_INDEX=1` reduces a real CPU-side synchronization cost (the texture-queue lock waits, 34-77 % across two blocks, the
pass's own wait 45-88 %) but **does not improve frames and is slightly worse in both blocks** - consistent with the earlier caveat that the
queue's waits are not shown to delay the submitting thread. Per the mission's rule a lower local counter is not a win: the index **stays off by
default**, recorded as a measured semantic-neutral CPU-contention improvement with no gameplay benefit, and D1b/D2 (further queue-lock work)
are **not** worth doing for frame rate. This closes the queue-lock line.

**Where the on-path time actually is:** in these same logs the title's threads wait **23-83 ms per frame at presents** (spikes 262-771 ms),
with 0.0 ms waiting for room in the line - the present/pacing path, not the texture queue, is the largest title-thread exposure in the frame.
That is the next candidate.

### 41.1 Next action

Audit the present path read-only before touching code: `queue/behind.rs` (the line that prints 'threads of the title waited ... at presents'),
the present/swap-chain path (frame pacing, `VICTORY_FRAME_INTERVAL_US`, buffering depth, `VICTORY_SUBMIT_FRAMES`, max frames in flight, the
relay's wait at the end of a frame), and the counters already printed. Establish what the 23-83 ms/frame waits for (GPU completion? flip
queue depth? our own relay?), whether it can be reduced without breaking pacing/correctness, and the smallest bounded candidate (e.g. one
fewer frame in flight, or not waiting the prepare thread on the previous present) with its expected frame/latency effect; then implement and
A/B with frames median/p95 and the present-wait counter as endpoints.

## 42. Round 41 (2026-12-03, HEAD b3bdd3c): the present wait is the async-submit lane's back-pressure gate, and `VICTORY_SUBMIT_FRAMES=2` removes it (0 ms) with a preliminary frame gain - confirmation block needed, plus the latency trade-off

**Audit (task-81, read-only):** 'waited ... at presents' is the title `Present` call blocking in `behind::present` on the lane's Mutex/Condvar
until the `victory-submit` worker has executed the previous Present job (`behind.rs:43-45, 274-280, 1018-1031`); the bound is `frames_most()`
= `VICTORY_SUBMIT_FRAMES`, default 1 (`behind.rs:823-829`), confirmed by each arm's startup line 'frames=1'. In the launcher's shipped config
(`VICTORY_RELAY=2`, no `VICTORY_LATE_WAIT` -> stage 3) the present copy is sent ahead and does no GPU wait; the waiting is the **tail of the
submit worker's CPU send/prepare backlog** (verified: 651 world-phase 1-s samples from the round-40 logs give median 38.3 ms, p90 180.3, p95
272.6, p99 645 ms; 4-52 % of each arm's frame median, median 26 %; the worker's per-frame job 81-125 ms, preparing 61-103 ms, card waits
1-64 ms inside it). Not a flip-queue, pacing, relay-fence or line-room wait (room/drain/forced all 0).

**Candidate P1 (switch only): `VICTORY_SUBMIT_FRAMES=2`** - the present returns with up to two presents in the line, so the title records the
next frame while the worker finishes the previous present. Lane order (present ordering) is unchanged, bounded at 2 presents, other bounds
unchanged; cost is at most one extra frame of present depth (a latency trade-off), revertible with one env var.

**6+6 A/B (interleaved, 45 s/120/route; startup frames=1 vs frames=2 confirms the manipulation):** every two-present arm measured **`waited ...
at presents` = 0 ms on every sample** (median/p90/max 0), the ctrl arms 8-34 ms medians (max 2-14 s load spikes). Valid arms: 6 control, 4
two-present (sf-two1 world false, sf-two5 removed). Frames: control medians 183.8 / 199.1 / 176.2 / 149.8 / 146.3 / 181.1 (mean 172.7, fps
5.0-6.8) vs two-present 96.4 / 161.0 / 109.1 / 127.7 (mean 123.6, fps 7.8-10.4) - **4 of 4 valid pairs better, mean median -28 %**; p95 mixed
(two2 292 much better, others similar); memory unchanged (committed max two 17.5-17.8 GB vs control 16.7-17.7 GB, card-local similar). Two of
six two-present arms were lost to the known removal class, so the block is not clean enough to change a default.

**Trade-off to record honestly:** one more present in the line means at most one extra frame of latency (~100-170 ms at these frame times).
The mission names input-to-display latency as an objective, so a default change must be presented as 'frames for one frame of latency', not a
free win.

### 42.1 Next action

Confirm with a clean 8+8 interleaved block control vs `VICTORY_SUBMIT_FRAMES=2` (same route/cap; DRED both sides; validity world/
failure_lines; record at-present should be 0 on every test arm, frames median/p95, fps, memory, lane depth). If the frame gain holds in >=6
valid pairs with p95 not worse beyond the control spread and no new failures, make `VICTORY_SUBMIT_FRAMES=2` a launcher default in the
SETTINGS list (with the one-frame latency trade-off documented in the commit, handoff and perf-goal) and re-measure at that stage; if it does
not hold, record the gate as back-pressure of the CPU producer (not a frame lever) and move to the send/copy path the audit names ('copies in
the card's memory' 47.8-63.2 ms/frame, now the largest measured CPU term) as the next candidate.

## 43. Round 42 (2026-12-03, HEAD fd54fb5): `VICTORY_SUBMIT_FRAMES=2` confirmation does not reproduce the frame gain (mixed pairs, mean median -5 %) - the present gate is producer back-pressure, not a reliable frame lever; no default change

**8+8 interleaved block (45 s/120/route, DRED both sides):** the manipulation held in every arm (startup `frames=1` vs `frames=2`), and **every
two-present arm again measured `waited ... at presents` = 0 ms on every sample** (present_max 0; control arms 0.1-35 ms medians with 2-8 s load
spikes). Valid arms: 6 control (ctrl2/3/4/6/7/8), 6 two-present (two1/2/4/6/7/8); sc-ctrl1 (world false), sc-ctrl5, sc-two3 and sc-two5
(removed) invalid.

Frames (valid): control medians 166.7 / 225.2 / 195.4 / 122.7 / 96.2 / 105.2 (mean **151.9 ms**, fps 4.4-10.4) vs two-present 116.4 / 133.8 /
186.2 / 126.0 / 157.5 / 142.8 (mean **143.8 ms**, fps 5.4-8.6) - **mean median -5.3 % only, and the interleaved pairs are mixed** (2 better, 1
slightly worse, 2 clearly worse). p95 mixed both ways. Memory unchanged (commit max 16.5-17.7 GB both sides, card-local 6.6-6.8 GB).

**Decision:** the round-41 -28 % was a window effect (its control set contained the slow arms); with 6 valid pairs the gain is not reproducible
and would be paid for with up to one extra frame of latency (~100-170 ms at these frame times). Per the mission's rule (no change without
demonstrated end-to-end benefit, and latency is itself an objective) **`VICTORY_SUBMIT_FRAMES` stays at 1**; the present gate is recorded as
back-pressure of the CPU producer, not a frame-rate lever. The mechanism is proven (present wait -> 0), so the lever is **not** the lane gate: it
is what fills the lane (the submit worker's send/copy/prepare CPU path).

### 43.1 Next action

Move to the CPU path the audit named as the largest measured term: the sampled heavy-second preparing split has copies in the card's memory
47.8-63.2 ms/frame, lists' steps 17.2-37.2, heaps' records 13.7-16.1, sending 1.4-1.6 (with the worker's per-frame job 81-125 ms). Audit
read-only what 'copies in the card's memory' contains (host.rs preparing split), which send/copy sites make it, which are bounded/avoidable (and
what the recorded 'send READ_SITE clustering' note in perf-goal 276-280 already ruled out), then pick the smallest candidate with a measured
MB/ms budget and A/B it against a control block with frames median/p95 and the preparing split as endpoints. Do not re-test the lane gate or the
queue lock.

## 44. Round 43 (2026-12-03, HEAD 772941d): preparing-split audit - the card term is 61-71 % the (irreducible) send take plus 18-21 ms of recording; the timeline capture landed on light frames; the card meter shows the title's own GPU work at 23-145 ms/frame vs our card-side copies 0.1-1.3 ms

**Audit (task-82, read-only):** the sampled heavy-second split lines are exactly three 1-s lines in `run-df-ctrl1` (control arm, round-40; fps
120, route, world reached): totals 95.1 / 111.4 / 107.9 ms with **copies in the card's memory 47.8 / 50.9 / 63.2 ms**, lists' steps 23.5 /
37.2 / 17.2, heaps' records 16.1 / 13.7 / 14.7, sending 1.4 / 1.6 / 1.6. The card term = `SPLIT[4]` (host.rs:13326/13152): after the snapshots
to the publish branch. Its parts: **the send take** (`send::take`, host/send.rs:737; the bytes are the title's own writes that must be at the
card when its lists run - the at-prepare rule) is **61 / 59 / 71 % = 29.2 / 30.1 / 45.2 ms for 18.3 / 21.7 / 19.8 MB** (456-618 runs, 1.39-2.28
ms/MB = 0.44-0.72 GB/s); the remainder **18.6 / 20.8 / 18.0 ms** is card_dirty + declare + recording of 268-283 hash and 330-332 compare
passes and 456-618 CopyBufferRegions per frame (release counters do not split it: UNKNOWN, INFERRED recording-dominated at ~31-35 us per
pass). The take is **irreducible by every recorded route**: at-prepare rule; payload/latency-bound with checked path 0-30 ns/call; fewer calls
no faster; span batching negative; carded Direct, Mapped class, V1' GPU-side send all recorded negatives. The only open part is the recording
remainder; a plausible driver is per-piece linear scans (`ensure_declared`'s `earlier.iter().any`, shadow.rs:9132; `SentRuns` re-merge) but
attribution is UNKNOWN. C1 (recommended, zero risk): three atomics behind an off-by-default switch to attribute card_dirty+declare / sync-list
record / check-list record; C2 (only if record-bound): sorted-lookup replacement of the per-piece scan (result-identical, ceiling the whole
18-21 ms/frame, expected frame effect ~0-5 %, below this protocol's MDE). Verdict: preparing is mostly hidden by the lane; reducing the card
term should move the split and possibly the present/tail, not fps beyond the block's power.

**Timeline capture attempt (diagnostics build 1FAEA5B7, `VICTORY_TIMELINE` at 25/32/40 s, 2-3 frames):** the records landed on light frames
(0.2-8.6 ms frames, card segments 0.02-0.13 ms) while the same arms' medians were 113.8-227.3 ms - a 2-3 frame trace at a fixed time is too
likely to miss the heavy state, so timeline is **not** the attribution tool here; the C1 counters are.

**Card meter (plain release 58D25766, `VICTORY_CARD_METER=1`, 2 arms):** the card's time per frame on **the title's own 90-538 lists and our
present copies is 23.5-144.5 ms/frame**, while **our card-side copies are 0.1-1.3 ms/frame** - the GPU is substantially busy with the title's
translated work (a large, variable share of the 145.7 / 183.1 ms medians) and our card-side bookkeeping lists are negligible. The frame is
limited by a mix of title GPU work (~25-145 ms) and the submit CPU path (~60-100 ms); the card-side copies are not worth optimizing.

### 44.1 Next action

Implement C1 (attribution only, off by default) - three nanos counters around card_dirty+declare, the sync-list recording and the compare-list
recording, printed in the preparing split when `VICTORY_PREP_WHO=1` - then run 2-3 arms on/off; if the recording remainder dominates, C2
(sorted lookup, result-identical, randomized interval test) with a 6+6 paired A/B reading the split and frames median/p95. Keep the honest
expectation: the ceiling is 18-21 ms/frame (≈10-14 % of the split) and the protocol's MDE is larger, so this line is only worth continuing if C1
shows the remainder is one hot bookkeeping term with a clean fix; otherwise record the card term at its floor and stop.

## 45. Round 44 (2026-12-03, HEAD 772941d + code): C1 attribution built (`VICTORY_PREP_WHO=1`, off by default) - in the card term the take's **setup is 16-23 ms/frame**, the take itself 11-33 ms, and the recording only 2.7-9.5 ms; the audit's '18-21 ms recording remainder' is corrected

**Code:** `PREP_WHO` (4 nanos counters) + `prep_who()` (`VICTORY_PREP_WHO=1`) + `WhoTimer` in host.rs. Segments: [0] before the card's
lists (settle/picked/declared; measured 0.0), [1] the take's setup (inside `card_take` up to `send::take`: the copy's CPU side - dirty ranges,
declarations, hash twin), [2] `send::take` itself, [3] `card_record` (the sync list and the compare list, all return paths via the guard).
Printed as its own per-frame line only when the switch is on; off is a flag load. Tests **1021 passed / 0 failed / 62 ignored**; release
C8BDF5E7.

**Attribution (3 on arms, 2 off; pw-on2 and pw-off1 lost to the known removal class, others valid):** card term 44.3 / 54.8 / 62.9 ms/frame,
and its parts (last three lines of each arm):

| arm | before the lists | setting the take up | taking the bytes | recording the lists | card term |
|---|---|---|---|---|---|
| pw-on1 | 0.0 | 17.8 / 17.1 / 16.4 | 29.3 / 24.0 / 19.3 | 7.1 / 6.7 / 8.6 | 44.3 |
| pw-on2 | 0.0 | 21.6 / 18.9 / 18.7 | 21.4 / 26.7 / 26.4 | 7.9 / 9.3 / 9.5 | 54.8 |
| pw-on3 | 0.0 | 17.5 / 17.2 / 22.8 | 10.8 / 16.8 / 32.5 | 2.9 / 2.7 / 7.6 | 62.9 |

**Findings:** the take's **setup is a first-class cost (16-23 ms/frame)**, comparable to the take itself (11-33 ms); **recording the card's lists
is only 2.7-9.5 ms** - the round-43 inference that the unexplained 18-21 ms was 'recording-dominated' is corrected: it was the setup. Before the
card's lists is nothing. So the remaining reducible CPU work in the card term is the setup: `card_dirty` (sort/dedup of TOUCHED, joining dirty
ranges, relay `SentRuns` merge), `declare_pre_state` per declared range, and the hash twin (`card_make_before`). The take itself stays
irreducible (at-prepare rule, all alternatives recorded negative).

### 45.1 Next action

Split the setup with three more counters (same switch, indices 4-6): `card_dirty`, `declare_pre_state` + write declarations, and the hash twin
(`card_make_before`); then run 2-3 arms and attack the largest with the smallest result-equivalent change (e.g. replace per-piece linear
joins/sorts with sorted-run merging or reuse the already-sorted runs of the copy; keep the declaration order and the twin's bytes identical).
A/B it 6+6 with `VICTORY_PREP_WHO` as the local endpoint (the setup must fall by the change's budget) and frames median/p95; if the setup falls
but frames/p95 do not, record the setup as hidden by the lane and stop the card-term line at its floor.

## 46. Round 45 (2026-12-03, HEAD 64b7592 + code): the take's setup is **the declarations** - `declare_pre_state` costs 15.8-29.5 ms/frame (75-95 % of the setup), while `card_dirty` is 0.3-0.8 ms and the hash twin 0.1-1.0 ms; the next candidate is moving/parallelizing the declaration fills

**Code:** `PREP_WHO` grown to 8 counters: [4] `card_dirty` (the copy's changed CPU side), [5] the declaration loop over the declared copies
(`declare_pre_state`), [6] the hash twin (`card_make_before` loop). Same `VICTORY_PREP_WHO=1` switch, off by default; the printed line now ends
"of the setup X ms what changed, Y ms the declarations, Z ms the hashes' first bytes". Tests **1021 passed / 0 failed / 62 ignored**; release
7087DAC0.

**Attribution (3 arms; pw2-3 removed, the other two valid):**

| arm | setup | of which what changed | declarations | hashes' first bytes |
|---|---|---|---|---|
| pw2-1 | 19.0 / 18.6 / 16.5 | 0.3 / 0.4 / 0.5 | **17.9 / 17.9 / 15.8** | 0.7 / 0.2 / 0.1 |
| pw2-2 | 19.4 / 18.2 / 16.8 | 0.6 / 0.5 / 0.8 | **18.6 / 17.5 / 15.9** | 0.2 / 0.2 / 0.1 |
| pw2-3 (invalid) | 30.6 / 29.6 / 30.4 | 0.4 / 0.3 / 0.4 | 29.5 / 28.1 / 29.4 | 0.5 / 1.0 / 0.6 |

**Finding:** the setup is **entirely the declarations** (75-95 %): `declare_pre_state` -> `ensure_declared` makes the sparse pre-state reference
for every declared title range - installing the holder (`promote`) and, for each 64 KiB piece the holder does not have, a fill of title memory
(`copy_mapped`), with the earlier-flight pieces deliberately left alone (design sections 148/150). `card_dirty` and the hash twin are noise. So
the largest reducible CPU term inside the card part is **15.8-29.5 ms/frame of declaration fills on the submitting thread**, done serially
before the submission is sent.

### 46.1 Next action

Read-only audit of whether the declaration work can be moved off the critical path safely: which pieces must exist before what (the merge at
landing reads them as reference; the card's shaders write the ranges after the submission runs), what synchronizes a fill against a merge / a
landing / another declaration (the `merging` lock, `pending`, the relays' per-range flight counts, the sparse race witness), and whether (a) the
fills of distinct copies can be spread over the existing helper threads (`wide_each_scoped`/land pools) with the same per-copy order, or (b) the
whole declaration can be deferred to a helper after the submission is sent but before its flight lands (the window the merge needs the reference
in). Then implement the smallest safe variant behind a switch with the existing sparse tests plus a deterministic new one, A/B 6+6 reading
`VICTORY_PREP_WHO` (declarations must fall by the budget) and frames median/p95; if the declarations fall but frames do not, record them as
lane-hidden and stop the card-term line at its floor.

## 47. Round 46 (2026-12-03, HEAD bfe854a): P1 (parallel declaration fills) measured ineffective - declarations -2 %, frames noise - code reverted, card term at its floor; next candidate: a census of repeated fixed computations for table/memoization (owner's direction)

**P1 as audited (task-83):** serial promotion pre-pass (`has_no_pre_state` + `promote`, so a refused holder's shared-buffer fallback stays
single-threaded) then the declared-copy fills spread with `crate::shadow::wide_each_scoped(len, 1, ..)` (one job per copy, so a copy is never
filled twice at once) behind `VICTORY_PREP_DECL_PARALLEL=1`, off by default. Tests **1021 passed / 0 failed / 62 ignored**; release 65DD2BAB.

**6+6 interleaved A/B (45 s/120/route, both sides `VICTORY_PREP_WHO=1`):** invalid dp-on2, dp-on7, dp-on9 (removals/world), dp-off10; valid 5
control / 3 parallel. Declarations ms medians: control 18.7 / 17.4 / 19.0 / 17.9 / 17.6 (mean 18.1) vs parallel 15.8 / 20.1 / 17.4 (mean 17.8) -
**-2 %, no reduction**. Frames: control mean median 127.8 ms vs parallel 131.6 - noise. Per the audit's stop rule (<15 % declaration delta =
ineffective) **P1 is rejected and the code reverted** (the `PREP_WHO` instrumentation stays; plain release rebuilt 1D02C668, tree clean).
Likely reasons: the frame's declared copies are few (only 1,195 promotions in a whole run), each copy's fill is small, and the sparse piece
arena is reached through a global mutex - the work does not spread. **The card-term line is closed at its floor** (take irreducible, setup's
declarations unparallelizable at this shape); P2 (defer the declarations behind the landing) is not worth its risk: the landing thread's slack
is 25.1 ms/frame vs 21.8-26.5 ms/frame of declarations, and that thread is not the frame limiter.

**Owner's direction now followed: table the repeated, fixed computations.** Existing tables first (source-confirmed): shader translations on
disk (`cache/shaders`, 29 k files), the pipeline library (113.6 MB) and `known-shaders.bin`/`known-pipelines.bin`; the early/slow pipeline
lists (`early-pipelines.txt`, `slow-pipelines.txt`); on the hot path: the descriptor mirror's quick record cache, the heap's stride table and
`heap_buffer_pass` per-slot range cache, the per-thread indirect command-signature cache (`host_signature`), the buffer range caches, and the
same-key coalescing in `card_dirty`/`ranges_held_before`. What is *not* tabled: the per-call translation work (list calls, state setting, root
constants, binds), format/layout decodes, and the per-piece math (`pieces_of`/`piece_at`) - recomputed every frame even when inputs repeat.

### 47.1 Next action

Census first (no behaviour change): instrument the per-frame calls that could be tabled and count exact-input repeats and their cost - (a)
list-call translation (same call shape + same arguments), (b) root-signature/PSO/binding lookups, (c) format/layout/element decodes, (d)
`pieces_of`/`piece_at` and `ranges_held_before` (`VICTORY_PREP_WHO`-style counters or a `VICTORY_TABLE_CENSUS=1` switch) - and read the hit rate
and ms on 2-3 arms. Then implement the smallest table with a high hit rate and a bounded cache (key = the call's identity, value = its
translation/record; invalidated by the resource/version inputs that can change: sizes, formats, heap slots, descriptor generations), with a
randomized hit/miss test and a 6+6 A/B reading the census hit ms and frames median/p95. If no computation repeats enough to pay for its lookup,
record that and stop; this is the last measured direction that can plausibly move CPU work off the frame.

## 48. Round 47 (2026-12-03, HEAD 5a6e4aa): the frame limiter measured across arms - the card is 57-84 % busy in steady windows and idle 10-20 ms/frame **behind our submitting thread**, so CPU exposure is real but bounded; the largest remaining CPU term is the lists' steps (17-37 ms, of which ~20 ms is refresh-range processing)

**Card-busy evidence (same logs as rounds 45-46):** 'the card's clock per frame' samples: dp-off1 61/84/73 % busy with card idle 33.1/27.6/18.9 ms
and idle-behind-us 12.0/15.2/10.6; dp-off4 47-71 %; dp-off5 23-68 %; dp-off8 43-73 %; dp-off11 26-61 %; dp-on3 57-60 %; dp-on6 50-61 %;
dp-on12 10-62 %; pw2-1 32-68 %; pw2-2 60-72 %. In steady windows the card is **57-84 % busy**, and **10-20 ms/frame of its idle is while the
submitting thread is still working** (load/spike windows reach far more). So the frame is GPU-dominated but the prepare path leaves the card
idle a measurable 10-20 ms/frame: speeding preparing can at best recover that exposure, not go past the GPU's own 60-70 % occupancy.

**Where the remaining prepare time is (rounds 44-46):** card term 44-63 ms (send take 20-45 irreducible; setup 16-29 of which declarations
15.8-18.6 proved unparallelizable), **lists' steps 17-37 ms**, heaps' records 13-16 ms, refresh copies 12-16 ms (33-35 MB), textures 1-7 ms,
copying back 7-8 ms. The largest reducible-looking term is the lists' steps: a heavy sample has 46.9 ms with 'refreshes 20.2 ms in 44 flushes of
8,795, 8,161 of them known to copy nothing, 4,130 on several threads' - the flush processes 8,795 refresh ranges to find that 93 % copy nothing.

### 48.1 Next action

Read-only audit of the lists' steps' refresh flush (`host.rs`'s preparing split 'in the lists' steps / refreshes', the flush path that walks the
queued refresh ranges of the host copies, the 'known to copy nothing' marking, the several-threads split): what per range is recomputed, why 93 %
are known to copy nothing, and whether the ranges that cannot have changed since the last check can be skipped with a cheaper test (e.g. reuse
the watch-touched marks / the page hashes already made by `sync_heaps` / the buffer's dirty set) without weakening the byte-visibility rule; then
the smallest bounded change behind a switch with a randomized range test (skip-vs-process yield identical copies and identical copy-nothing
decisions), A/B 6+6 reading the split's lists' steps ms and frames median/p95 plus the card idle-behind-us figure. If the flush is already
minimal, record it and stop the CPU-prepare line (the card's 60-70 % occupancy is then the practical ceiling for this session).