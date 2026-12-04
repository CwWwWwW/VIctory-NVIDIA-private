# VIctory-NVIDIA — Deep Performance Audit and Evidence-Driven Optimization: Final Report

Revision of record: HEAD aa00d3b (branch feat/pc-native-memory, owner fork; mirror cd038e7). All work below was done in this objective
(2026-12-04) on this session's repository state; the detailed append-only evidence is in docs/perf-audit-phase-a.md
(A.1-A.22) and the earlier docs it cites. Classification uses: Correctness verified / Generated-code or mechanism verified /
CPU-time verified / GPU or frame-time verified / Performance unverified / Deferred / Rejected.

## 1. Repository and branch audit

- Working tree C:\work\victory, branch feat/pc-native-memory, HEAD aa00d3b (clean); main 829188e and
  userfork/feat/gpu-memory-copy-bridges 56dd8d8 are ancestors of HEAD (the copy-bridge work is already in this lineage).
- private/feat/copy-bridge-elimination 32b0748 and private/feat/gpu-memory-separation 4fb7197 have NO merge base with HEAD
  (unrelated histories) and are content-identical (tree da958428); the real port was the content-adaptation commits
  c9887c4/53094eb/56dd8d8 on top of 829188e, after which HEAD has 755 later commits. All private mechanisms survive and are
  extended in HEAD; nothing was lost in the port.
- Current HEAD defaults relevant to performance: Direct class ON (VICTORY_INPLACE=3), sparse/file-backed pre-state shipping,
  64 KiB window grid opt-in, send-cluster Tier-1 via the launcher; 0x887A0006 device-removal class still OPEN.
- Code size that shaped the audit: victory-gpu host.rs 915 KB, shadow.rs 615 KB, draw.rs 412 KB, resource.rs 312 KB, plus
  list.rs 183 KB, inplace.rs 175 KB, queue.rs 93 KB; audit therefore used parallel read-only subagents (section 4).

## 2. Historical findings mapped to the current implementation

- The frame line prints every 5 s but its numbers are the last ~1 s window (host.rs:15849-15905); `frame times:` and the card
  clock line are true 1 s lines. `ms/frame` is present-to-present, `on the GPU` is SUBMISSION_US[1] = waiting, not GPU time;
  the sound GPU signal is the card clock line (CARD_CLOCK_US idle/behind/stood, busy%). The ~5x divisor trap on read-stat/
  send-census lines and the small-sample p95/p99 traps are real.
- Card term = SPLIT[4] 'for copies in the card's memory' (host.rs:10404): measured 46.4 ms in the diagnostic window; setup
  19.9-27+ ms of which declarations 17.5-31 ms (PREP_WHO[5]); take 15.2, record 6.3.
- Declarations' earlier-flight scan measured 0.1 ms/frame (PREP_WHO[7], new), so the historical bin-search idea is dead.
- Lists' steps = SPLIT[2] 21.9 ms; refresh = SPLIT[6] 12.5 ms (about 16k ranges/frame in 41 flushes, 92-93% known to copy
  nothing); copies/fills 3.5 ms. Descriptor heap record sync = the descriptor line: 273.8 changed pages, 335k slots looked,
  15k mirrored, 22.6 ms on the sync thread but only 1.1 ms waited on the submitting thread.
- Copy back/landing: frame-line COPY_BACK ~0.8-1.3 MB/frame; relay landing 35.2 ms all-in with 26 ms waited; the new CARD
  line shows 6.9-8.7 MB/frame fetched from the card for the changed pieces and 2.3-3.1 ms/frame of copy-queue round trips.
- The historical shader '8 wave64 compute programs = 11.55% emitted IR at 8.98x' is a STALE-ARTIFACT measurement (2026-12-01
  saved .dxil files); at HEAD the same programs are 289,142 IR = 3.70% at 2.20x, HEAD wave64 programs average 2.28x (below
  wave32 2.32x), guard_select is 68,368 = 0.87% IR. v_movreld is real but bounded (4edee813: 1,929 IR, 959 selects, 24 sites).

## 3. Ranked bottleneck list (code locations, measurements, confidence, risk)

| Rank | Bottleneck | Location | Measured | Confidence | Risk of change |
|---|---|---|---|---|---|
| 1 | Card-side compare/fetch granularity | host.rs relay_card_back 8961-9236, CARD_COMPARE 4280-4460, shadow card_hash_bytes/CardSpan 2162-2167/2824-2856 | fetch 6.9-8.7 MB/frame for ~215-250 changed 64KiB pieces; M0 says 4KiB granularity would fetch 2.5-2.6 MB (-64%), 1KiB 1.4-1.5 MB (-79%) | SOURCE + M0 measured | high (GPU shader/layout change), but switchable |
| 2 | Copy-queue fetch round trips | host.rs 9112-9146 (relay), 9517-9530 (fallback) | 8-11 round trips/frame = 2.3-3.1 ms/frame wait; 0.24-0.30 ms each | SOURCE + measured | medium (relay landing ordering) |
| 3 | Declarations refill | shadow.rs 9040-9210 (declare_pre_state/ensure_declared) | 20.1-31.2 ms/frame total; scan 0.1 ms; real cost = per-piece probes + copy_mapped refill | SOURCE + measured | high (piece ownership/flight merge rules) |
| 4 | Descriptor heap sync over-read | descriptor.rs 629-867 | 17-20 MB read and 290-440k slots looked for ~14k changed records; 22.6 ms sync thread, 1.1 ms wait | SOURCE + measured | high (exact journal needs loader hooks; off today) |
| 5 | Bindless heap pass span over-approximation | draw.rs 1676-1900, 3287-3367 | ~1 pass 10-16.7 ms/frame; 1.3-1.5 GB min/max spans requested while exact per-slot ranges are held | SOURCE + measured | low-medium (use exact ranges) |
| 6 | v_movreld M0-bound narrowing | lower.rs 9115-9160 | 4edee813: -34% program IR if bound provable; whole class <0.05% corpus | SOURCE + audit | medium (new range analysis) |
| 7 | Refresh request volume (after AHEAD_SCOPED) | host.rs 4698-4714, 14097-14101 | ranges can be cut -37% but no wall-time gain; sift already cheap | measured | low (archived switch) |
| 8 | Window/pipeline warm-up and persistence | pipeline/library.rs save gates; window grid 64KiB | 98.5% PSO work pre-world; library save skipped by force-kill -> 337-398 re-creations/run; frame effect ~0 | documented + measured earlier | low |

## 4. Subagent investigations and independently verified conclusions

- task-92 (branch/copy-bridge): ref topology, port lineage, private mechanisms all survive, docs stale by 755 commits; recorded the
  current HEAD defaults and the full positive/negative memory ledger (used in sections 2/10).
- task-93 (CPU critical path): exact counter mapping/nesting (PREP_WHO inside SPLIT[4], SPLIT[6] inside SPLIT[2], never add them),
  declarations hot path, refresh sift ceiling ~1.5-3 ms, heap sync split, existing switches to A/B.
- task-94 (shader lowering): disproved the stale 11.55%/8.98x premise from the saved .dxil artifacts (HEAD 3.70%/2.20x),
  measured v_movreld (959 selects in 1,929 IR) and gave the minimal M0-bound prototype with tests and the exact hotness recipe.
- task-95 (memory/copy path): refresh request inflation (23k requests / 11.8 GB spans for 30-43 MB copied), descriptor sync
  over-read, bindless pass spans, persistent copy-back snapshots (no per-frame view rebuild), and the AHEAD_SCOPED prototype
  with invalidation-lifecycle gaps.
- task-96 (benchmark): unified timing definitions, the 5 s/1 s and 5x traps, harness defects (failure_lines not gated, cache
  dir accounting only, etc.), one-run diagnostic recipe, counter additions (CARD_STATS was the first).
- task-97 (correctness review of AHEAD_SCOPED): NEEDS CHANGES - join path missed invalidation, aliased pages break the
  disjoint-range premise, textures first-use drift, gpu_written handling, tests not on the scoped branch; all fixed before the A/B.
- task-98 (card readback): the 7-8 MB is the changed pieces' bytes (not hashes; GPU compares already), 16B hashes never fetched,
  counter labels were swapped, the wait is copy-queue round trips, and the real lever is sub-piece hashes (4KiB -63%, 1KiB -73-83%).
- Earlier tasks 89/90/91 (IR opportunities, A/B method, HOIST wiring diagnosis) are cited in docs/shader-perf-optimization.md.

## 5. Implemented prototypes and measurement changes

1) VICTORY_AHEAD_SCOPED (Phase B prototype, default off) - host.rs: title writes of known extent invalidate only refresh answers
   whose title range they touch (title_written_at_scoped with alias fallback via inplace::shown_elsewhere_in /
   shown_in_too_many_views_in and the lock-free ANY_TWICE; gpu_written still cleared whole; textures untouched; join path fixed).
   Tests: a_scoped_title_write_drops_only_the_refresh_answers_it_touches, the_off_path_still_clears_everything_but_first_use_keys,
   a_title_write_touches_only_the_ranges_it_overlaps, a_scoped_write_keeps_the_refreshed_ahead_answers_beside_it, plus the existing
   refreshed_ranges_hold_title_memory / unchanged_ranges_are_known / landings_title_writes_and_light_refreshes_at_once /
   only_what_the_title_wrote_goes_up.
2) Measurement infrastructure (accepted, no behaviour change when unused):
   - CARD_STATS per-frame line (host.rs): 16.6-20 MB sent/frame, 2.8-3.6k pieces compared on the card, 211-250 fetched for
     merging (6.9-8.7 MB in 8-11 fetches, 2.3-3.1 ms waiting), card-resident copies/bytes; labels corrected after task-98.
   - PREP_WHO[7]: declaration earlier-flight scan timing (0.1 ms/frame), printed in the card-term split.
   - VICTORY_LAND_GRANULAR=1: read-only sub-piece fetch estimate at 1 KiB/256B in land.rs (and a pointer-offset bug found and
     fixed before the numbers were believed; sanity check 1 KiB blocks >= changed 4 KiB pages).
   - SCOPED_GATE counters + ANY_TWICE: measured the alias guard at 0.04-0.07 ms/frame, 0 alias fallbacks.
3) No default behaviour changed and no performance gain was claimed; all new switches default off.

## 6. Correctness and regression tests

- cargo test -p victory-gpu --lib: 1025 passed / 0 failed / 62 ignored (26.69 s) after all changes in this objective.
- The AHEAD_SCOPED unit tests above plus the four existing refresh/landing tests pass; task-97's three defects were fixed and
  covered before the A/B was rerun.
- The shader-side corrections (P3 stale artifact, HOIST wiring) were verified in the previous objective's work (full shader suite
  526/0/9 at 02C71620-era head); no shader change was made in this objective.

## 7. Measurements, uncertainty, invalid-run exclusions

- Phase A diagnostic (one valid arm): world reached, failure_lines=0, warm_gate=PASS, window 50.6 s/348 frames/draws 3,791;
  6.88 fps weighted, 120.4 ms frame_ms_weighted, p95 323.3, prep 83.3, gpu-wait 106.2; card busy 40%, idle-behind-us 39.3 ms;
  card term 46.4 (setup 19.9, declarations 17.5, take 15.2, record 6.3); lists 21.9 (refresh 12.5); descriptor sync 22.6 ms on
  its thread (1.1 ms waited). Memory pressure: PC free median 1,627 MB, min 650; process commit median 30.9 GB (max 32.9 of
  ~37) => pressure-degraded, descriptive only.
- AHEAD_SCOPED A/B (fixed binary B95F687E, warm cache, 6 interleaved pairs, per-arm warm gate): 3 pairs fully valid; on arms cut
  refresh ranges/frame -37% (13.6k -> 8.5k) and flushes/frame -43% (48 -> 27), asking 3.5 -> 3.4 ms, refresh 12.6 -> 11.0 ms
  (noise); submission total 95.2 -> 96.4 ms (no gain); frame comparison confounded by workload drift (draws 4,509-4,668 off vs
  2,403-2,848 on; on arms 4.29-5.75 fps vs 5.22-6.74) and below the MDE. Excluded arms: off2 (4 new shader files), off3
  (device removal), on6 (1 new shader file); all on-arms showed the switch in the layer header, so the setting was active.
- Alias-guard probe: 56-73 title writes asked/frame, all alias walks (aliased pages exist), 0.04-0.07 ms/frame total, 56-73
  scopes taken, 0 alias fallbacks -> the alias-cost hypothesis is rejected.
- M0 granular probe (valid arm): current 64 KiB fetch 6.9-7.3 MB/frame (215-223 pieces); 4 KiB granularity 2.5-2.6 MB
  (641-666 pages, -64%); 1 KiB 1.4-1.5 MB (1,407-1,581 sub-blocks, -79%); 256B 0.9-1.0 MB (-86%).
- No valid A/B frame evidence for any candidate in this objective; no FPS claim is made. The harness MDE (24-59% at 6-8 arms,
  historical 15-20% for 8+8) is far above the expected effects.

## 8. Retain / revise / revert decisions

| Prototype | Decision | Why |
|---|---|---|
| VICTORY_AHEAD_SCOPED | REVISE / archive, default off | mechanism verified (-37% ranges/-43% flushes) but no CPU or frame gain; alias guard measured at 0.04-0.07 ms (hypothesis rejected); missed-write-path classes fixed conservatively; not worth pursuing further |
| CARD_STATS per-frame line | RETAIN | zero-cost, exposes scan/compare/fetch/wait and enabled the card-readback finding |
| PREP_WHO declaration scan timing | RETAIN | killed the bin-search candidate with 0.1 ms evidence |
| VICTORY_LAND_GRANULAR counters | RETAIN (measurement only, default off) | supplied the M0 numbers that size P1/P2 |
| P1 4 KiB sub-hashes | DEFERRED (documented proposal) | measured -64% fetch expected, but needs a GPU shader + hash/differs layout + fetch/merge change; too broad for a low-risk step in this objective; plan, edit surface, tests and validation are in A.22 and task-98 |

## 9. Next highest-value opportunities (ranked by potential, critical-path impact, risk, validation cost)

1. P1 4 KiB sub-hashes (host.rs CARD_COMPARE/CARD_COMPARE_BATCH + make_card_work/differs + relay fetch/merge; shadow.rs card_hash_bytes/CardSpan):
   expected fetch 7.4 -> 2.5-2.6 MB/frame, merge input -63%, net ~0.5-1.5 ms/frame plus DMA/PCIe relief; risk high but switchable
   (VICTORY_CARD_SUBHASH_KB=4, off default, old layout on rollback); validation cost high (WARP compare tests, mirror/filter/merge/land
   tests, counter-based probe, replay --skip-hash-passes).
2. P3 copy-queue round-trip batching (relay host.rs 9112-9146): save ~1.0-1.5 of the 2.3-3.1 ms wait; risk medium (landing ordering);
   validation medium.
3. Declarations refill elimination (shadow.rs ensure_declared): target the 20-31 ms term; needs title-epoch/merge generation tracking;
   risk high; first step is fill byte/count instrumentation (no behaviour change).
4. Descriptor heap sync exact journal (descriptor.rs 629-867, heap_hooks off): remove most of the 17-20 MB read / 22.6 ms sync-thread
   work; risk high (loader-level heap store hooks); validation high.
5. Bindless heap-pass exact ranges instead of min/max spans (draw.rs 1826-1837): 1.3-1.5 GB spans -> per-slot ranges; risk low-medium.
6. v_movreld M0-bound narrowing (lower.rs 9115-9160) if the program proves GPU-hot; risk medium, corpus effect tiny.
7. P2 1 KiB sub-hashes only if the extra ~17 MB hash memory is acceptable; P0/P1 counters now exist to size it.
8. Warm-up/persistence items (library save C1, window grid 64 KiB) are startup/latency only; frame effect ~0.

## 10. Negative results (do not repeat without new evidence)

- Historical placement/copy strategies: carded Direct (7 frames / 7,438 ms), Mapped class (505/515 ms/frame), send-direct V1'
  (291 s to world), HEAP_SYNC_BUFFERS (+18% frame cost), SUBMIT_FRAMES=2 (-5.3% frames), send-span batching (take unchanged),
  DUE_INDEX (waits down, frames unchanged), SLOT_EVICT (launcher default, no frame benefit), present gate / queue lock not frame levers,
  parallel declaration fill (-2%, reverted).
- This objective: binary search over the declaration earlier-range scan (scan measured 0.1 ms); the alias-guard-cost hypothesis
  (0.04-0.07 ms); AHEAD_SCOPED even with correct invalidation (ranges/flushes down, no time/frame gain); 'hash-first' card fetch
  (already the design: GPU compares, hashes never fetched); twin bytes (399 MB, removed); fetch dedupe (0.0 MB); the 11.55%/8.98x
  wave64 IR premise (stale artifact; HEAD 3.70%/2.20x); wave64 control-flow rewrite as a worthwhile lever (no current IR headroom).
- Without the device-removal/OOM classes and with a quiet host, future work should use the warm-cache gate and banded statistics;
  effects below ~15-20% remain unverifiable with this harness.

## Evidence index

- docs/perf-audit-phase-a.md A.1-A.22 (append-only; all subagent reports, timing definitions, measurements, decisions).
- docs/shader-perf-optimization.md, docs/shader-perf-proposal.md (prior shader-line records and P3 correction).
- docs/copy-bridges.md, docs/memory-separation*.md, docs/unified-memory-audit.md, docs/pc-native-memory.md (memory history).
- Harness: C:\work\victory-test run-perf.ps1, perf-stats.ps1, arm-compare.ps1, ab*-protocol.ps1, phaseB*-probe.ps1 and the
  probe logs/summaries quoted above (phaseA-diag-1, phaseB2-*, phaseB4/5/6/7-probe).
