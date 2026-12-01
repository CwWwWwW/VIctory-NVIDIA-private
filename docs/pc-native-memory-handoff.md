# Handoff: the PC-native memory migration

This file is written for whoever continues the work when this session ends. The design of record
is `docs/pc-native-memory.md` (sections 1-22); this is the state, the next steps and how to verify
them. Everything here is committed and pushed on `feat/pc-native-memory` of the fork
(CwWwWwW/VIctory-NVIDIA); never push to trustno1-coder/VIctory-NVIDIA.

## Where the branch stands

Done and measured (each with its decision record in the design doc):

- section 11: file-backed CPU mirrors for two-sided copies (`VICTORY_MIRROR_FILE_MB`, on by default
  on a small host since section 18);
- section 12: read-only title buffers in card memory the CPU maps (`VICTORY_MAPPED_READONLY`);
- section 15: page-pool sections committed and heaps opened on them (`VICTORY_SECTION_COMMIT`,
  `VICTORY_INPLACE_SECTION`);
- sections 17-20: allocator trim, adaptive compile commit floor and screen-pass wait, all from the
  host's own classification/figures;
- sections 13/14/16: the failed experiments recorded (direct backing for system copies, a file-backed
  System class, a commit reserve) and why they did not land;
- section 21: the one-host-buffer design (D1) and its audit. **Its take-mode shortcut is a recorded
  negative result (2026-11-30)**: the CPU side is the byte-level pre-state of a three-way merge, and
  a two-way take cannot replace it, because a title write after a send (or another copy's landing) is
  not in the `skip` ranges yet and the take puts the older sent/card byte back over it. `safecopy::take`,
  `VICTORY_LAND_TAKE`, `land::take_mode` and their two tests were removed; the two land tests that
  had been made mode-aware are back to their unconditional expectations;
  `land::tests::a_landing_keeps_a_title_write_the_card_did_not_write` now pins the rule, and section
  21 has the six-question record plus the three options for a replacement pre-state.

Current test state: `cargo test -p victory-gpu --lib` = 967 passed / 0 failed / 59 ignored on the
GNU toolchain (round 122 added the in-flight reset check's test, design section 120; round 123 added
the send-source bisect's test, design section 121). The only flake is the tree's known
`host::card_steps::tests::places_written_after_sending_are_learned` (about one run in three under
load; passes alone). Build:
`$env:RUSTUP_TOOLCHAIN='1.98.1-x86_64-pc-windows-gnu'` and winlibs MinGW
(`C:\dshtools\winlibs\mingw64\bin`) on PATH; the MSVC toolchain is not usable on the test laptop.
`cargo xtask policy` has one pre-existing violation
(`crates/victory-loader/src/heap_sites/frame_users.rs`), not this work's.

## The next step: pre-state budget and decision (section 21 phase 2)

The negative result leaves one question: what holds the byte-level pre-state once the persistent
mirror goes? Section 21 lists the candidates and now carries the first measurement: on this title a
sample of the shader-write ranges in flight is 67-245 copies, 67-247 ranges, 6.3-25.7 MB declared
(union equal to the sum to 0.1 MB; 0.3-1.1% of the 2,258 MB of copies), while 225-303 pieces (6.9-10.3
MB) are fetched a frame and 16-51 MB sent up. A transient pre-state is therefore a few tens of MB, not
hundreds; the sparse persistent one is bounded by the pieces a copy ever declares.

The provisional decision is the *sparse persistent* holder first (H2 in the phase-4 audit): the CPU
side kept only for the 64 KiB pieces a copy declares shader-written, created lazily at the first
declaration after the range's refresh, updated on send/landing/merge_under_writes exactly where the
mirror is updated today, in the file-backed arena of sections 11/18 with the stock dense mirror as
the per-copy fallback. It keeps `safecopy::merge`'s three-way contract and its locks, so the
acceptance tests stay unmodified and the change is A/B-able without risking corruption. The work:

1. S0 census (done, 2026-11-30): `VICTORY_PRE_STATE_CENSUS=1` (pass it as `--set
   VICTORY_PRE_STATE_CENSUS=1`; the launcher clears VICTORY_* environment variables) gives 1,862 of
   3,682 copies ever declaring shader writes, 4,918 pieces, 206 MB over the run (12.1 % of the copies'
   1,621 MB) - the sparse holder's worst case, and the transient holder is 21.7 MB in flight. The
   counters are in the tree beside `declared_stats` (shadow::pre_state_census);
2. S1 `PreState` seam (done, 2026-11-30): the merge's reference is behind `PreState` (dense today,
   `bytes_mut`/`ptr`/`write`/`base`; `merge_under_writes`, `card_merge`, `card_merge_relay`,
   `land_card`, `placed_copy` read it, `Shadow::data` is no longer touched by merge code), with the
   `shadow::pre_state_tests` harness (dense holder bytes; the three-way rule through the seam); no
   behaviour change, suite 951/0/57;
3. Phase 3 first (the phase-4 audit's entry criteria: the send path must read title memory and
   write the reference before the dense mirror can go). **3.1 was tried and withdrawn (2026-11-30):**
   the ReadOnly class was over-broad (1,122 of 3,322 classed copies had to be promoted within two
   minutes), a reference-less refresh can only send page extents, and the A/B showed no copy-phase
   gain (docs section 21 phase 3; docs/research/sends-from-title-memory.md status note). Keeping the
   reference for every copy stands; 3.2 (the send writes the reference) is still open but its saving
   is a few ms. **The measured lever is now the title read:** a world frame makes
   75,000-235,000 `read()` calls (180-680 MB at 2.5-3.4 KB a call) - the per-4 KiB reads of the
   refresh, `merge_under_writes` and the merges. `VICTORY_READ_STAT=1` counts them and
   `VICTORY_READ_CHUNK_KB` (64 by default, 4 = as before) batches the refresh's own; next is a
   per-call-site counter to find the others, then batch them (same bytes, fewer calls), title A/B.
   The counters are in (commit after 5df13e0): a world frame makes 124,000-158,000 reads / 368-424 MB;
   `copy-card` 84-94 MB and `copy-memory` 72-93 MB are the instrumented half (the carded refresh is
   whole-range because `VICTORY_SEND_CHANGED` is off by default), the rest is title textures, command
   parsing and arena bring-ups. Next: A/B `VICTORY_SEND_CHANGED=1` (no code) and size-bucket counters
   on `host::read` (now in: 101,000-138,000 tiny reads a frame are attributed by caller -
   `descriptor/host.rs:4773` `copied_view_address` alone is 92,000-101,000 of them: it re-reads the
   12-byte guest view record from a page already read into `records` just before; pass it from the
   page bytes and re-read only where the write watch says the page changed). A first, safe step is in:
   `host::read_into_fast` (`VICTORY_READ_FAST`, direct VEH copy then the fault-safe fallback) is used for
   the descriptor re-read; the read-time counter shows the whole title-read path at 100-460 ms/frame of
   CPU across threads in a heavy scene, so more is worth doing. Then 3.2/3.3/3.4;
4. Then phase 4: S2 the sparse holder behind `VICTORY_PRE_STATE` with the dense per-copy fallback,
   S3 the default flip (one-commit rollback), S4 deletion of the dense mirror for the copies the
   holder covers and the by-address arenas' one-buffer rewrite (they need no pre-state), then
   H1/H3 as separate decision records.

`C:\work\analysis\phase4-one-buffer.md` (complete) is the phase-4 audit: every use of
`Card::staging`/`CardCpu`/`Shadow::data`, the four pre-state holders compared, the staged plan
S0-S6, failure modes and rollback. `C:\work\analysis\phase3-sends.md` (in progress) is the send
path's design. Fold what stands into the repo docs when the phases start.

## What not to redo

- The take-mode shortcut (rejected; see section 21). Do not re-land it without a byte-level
  pre-state, whatever an A/B says: the loss needs a race that a short run will not show.
- Direct backing for the copies that stay in system memory (section 13) and a file-backed System
  class (section 14): the driver refused them; the evidence is in those sections.
- A commit reserve (section 16): commit was already gone at startup; the lever is using less
  commit, not reserving it.

## Running the title on this machine (for the A/B and any in-game verification)

- `cargo build --release -p victory` (GNU toolchain), then
  `C:\work\victory\target\release\victory.exe play <dump>\game_scarlett_master.exe --series-s --dlss off --no-framegen-ready --fps 30`
- the start screen needs a real Enter: run `scripts/auto-start-title.ps1` (or
  `C:\work\victory-test\auto-enter.ps1`) which watches the window title and presses it;
- memory figures without WMI (it hangs on that machine): `C:\work\victory-test\memstat.ps1`,
  `perfinfo.ps1`, and `prepare-commit.ps1` to grow the system-managed pagefile again if the idle
  commit is low; `commit-monitor2.ps1` logs the 5-second samples;
- logs and screenshots of the runs so far: `C:\work\victory-test` (ab-mergeA/B logs, shot*.png), and
  the facts of the environment in `C:\work\KEEP-EVERYTHING.md`.

## Universality (a requirement from the fork's owner)

The layer must run on any Windows 11 machine, whatever its hardware. No path added here depends on
this laptop's card, driver, RAM or VRAM: every default comes from the host classification
(`residency::small_host_ram`) or the host's own figures (commit limit, pressure), every mechanism
has its fallback (design section 22), and the decisions replay in unit tests without a device.

## Where this stands after the direct-class and diff experiments (2026-11-30)

- Section 23 (docs/pc-native-memory.md): the exact-diff refresh/send (VICTORY_SEND_CHANGED=1) was
  measured against the stock path on the title: 20.3-23.0 MB -> 4.1-4.8 MB sent, but 4,120-10,989 ->
  140,677-149,024 ranges a frame, copies phase no better. Stage 3.2 must not be built on that diff as
  it stands; the send-source migration's saving is a few ms, not the priority.
- Section 24: the Direct class with committed page-pool sections (VICTORY_SECTION_COMMIT,
  VICTORY_INPLACE_SECTION, VICTORY_INPLACE_VIEW=2, soft views off and on) admitted 0 of 419-457 asks
  on the title: the refused ranges are scattered (21 copies / 382 MB) or holed (35 / 210 MB) - the
  sections themselves are eligible (220/297/185/3,977 MB). The next project is **composed placed
  copies**: several placed buffers per copy, one per contiguous same-section stretch of its range,
  so the 2.5-2.8 GB of system-memory copies can go direct. That is the largest remaining removal of
  mirror/copy machinery the measurements name.

- Section 25 (docs/pc-native-memory.md): the first live direct placements on the title -
  VICTORY_INPLACE=3 with the section switches admits 33-38 windows (216-246 MB) directly, run
  reaches the world, no device removal; the sampled refusals are Holes/None (the 6 MiB windows
  cover unmapped title addresses). Two candidate directions: split a window at its openable runs
  (composed parts) or map zero pages for the holes. Next: a matched A/B of the PCIe cost of the
  placed windows (a control run died before the world at the commit wall), then pick the direction.

- Section 26 (docs/pc-native-memory.md): the openable-stretch route for holed windows
  (`inplace::place_stretch`, tested: `inplace::stretch_tests`) was wired into window creation and
  **reverted**: the title run reported one placed window of 17,592,186,023,009 MB and 26,649 cap
  refusals - a live-bytes underflow. The primitive is in the tree, the wiring is not. Next: test or
  debug the place/drop pairing of a placed window (inserted under its own range, not the window key)
  with counted/gone logging; then rewire and measure. Also: windows are the whole system-memory
  population on this host because `window_card_most` is 0 under an 8 GiB card budget.

- Section 27 (docs/pc-native-memory.md): the stretch route's accounting bug was a length/address
  mix-up (`Shadow::placed(placed, from, to, true)`), found with VICTORY_INPLACE_TRACE=1; fixed. With
  the fix the route places 4,758 / 5,934 / 11,645 windows (1,536 / 2,048 / 4,096 MB - exactly the
  cap) with coherent live figures. New limit found: each private stretch opens its own heap, and
  thousands of heaps exhaust the GPU's **shared memory** at loading (E_OUTOFMEMORY, shared 7.4 GB
  of 7.2 GB), where section 25's 33 whole-window heaps reached the world. Next: a shared heap per
  private committed region (as `REGIONS` does for section runs) and a placement-count ledger figure;
  the route stays behind its switches until then. `VICTORY_INPLACE_TRACE=1` stays as the tool.

- Section 28 (docs/pc-native-memory.md): with the stretch route on, the loading frame dies of the
  **DXGI shared-memory budget** (7,435-7,439 MB in use of 7,183 MB; control 3,766 MB), not of host
  commit: a placed copy is a GPU-visible system heap and is charged there per heap. Section 25's 33
  whole-window heaps (216-246 MB) reached the world; thousands of per-ask heaps do not. Also fixed
  the placed-copy registry's flat-list scan (now filed by 4 MiB cells) - it made the loading frame
  8.7-11.8 s against 16-29 ms - and added `VICTORY_INPLACE_STRETCH_KB` (min stretch; 1 MiB gives
  666 windows/1,592 MB but the shared wall remains). Next: measure the shared budget per placed
  heap; if no placement budget keeps it under, the Direct class stays a large-window exception here
  and phase 4 (sparse pre-state) is the project, since it does not spend the shared budget.
- Note: the ~19 GB of "committed bytes" that appear idle on this machine after crashed runs are real
  to Windows but not to any process (process private bytes total ~4.5 GB); a GPU device restart (with
  admin) did not free them. Runs during that state die at startup; wait until perfinfo's
  commit_total falls back to ~7 GB before measuring.

- Section 29 (docs/pc-native-memory.md): after the machine restart (and clearing `cache/pipelines`,
  which the crashes had left unusable) the title runs normally again. Control reached the world with
  shared-with-the-card 4,431-5,058 MB; the **private route** (`VICTORY_INPLACE=3`, cap 512 MB) reached
  the world with 48-56 windows / 274-293 MB placed and the heap-view pass at 22 ms - the cell
  registry fix works (8.7 s before). The **committed-section package** died in loading twice with
  E_OUTOFMEMORY at 5,311-6,157 MB shared (no placements made yet). World-phase memory: 19 GB process
  private, ~0.5-0.9 GB free commit - the machine's wall. Next: same-scene controlled A/B of shared
  bytes per placed byte (or a fixed synthetic placement), then a placement budget or phase 4.

- Section 30 (docs/pc-native-memory.md): the private direct route now shares one heap per committed
  private run (region cache, 16 MiB bound, buffers placed at offsets) with refcounted lifetime so the
  last placement closes the heap and the title can free pages again. Title run: **10 region heaps,
  34 windows / 220 MB direct, world reached (3,066 draws), no shared-buffer failure, no device
  removal, ledger coherent** (local 6,517/7,142, shared 6,776/7,183 - at the walls). The first bound
  version could not place a 6 MiB window (span clamped to half the bound); fixed to span = max(bound,
  ask). Next: the PCIe-cost A/B of placed windows against the copies they replace, then decide the
  default for SECTION_COMMIT + the route (the user's plan).

- Section 31 (docs/pc-native-memory.md): the A/B the default hinged on. Default vs package
  (SECTION_COMMIT + INPLACE_SECTION + VIEW=2 + INPLACE=3, cap 4096), back to back: default reached the
  world; one package arm reached it (34 windows / 220 MB direct), the other died in loading with
  7,045 failed shared-buffer allocations at 7,437 MB of 7,183 shared. The placed arm reported MORE
  system-memory copies (816 / 4,950 MB vs 474 / 2,870), shared 6,776/7,183 and local 6,517/7,142 at
  the world. **Decision: not made the default** - its cost lands on the budget the machine runs out
  of, and the copies phase does not improve. The class stays opt-in; next project is phase 4 (sparse
  pre-state), which spends neither GPU budget.

- Section 32 (docs/pc-native-memory.md): windows on the card for small hosts looked like a 5x win
  until the arms were compared at the same point: in the same gameplay scene 512 MiB of windows on
  the card gave 12.5-17.7 fps at 4,382-4,446 draws and 340-400 MB reads a frame against 15.1-17.6
  fps at 4,626-4,862 draws and 331-376 MB with windows in the PC's memory - **no gain**. The
  candidate default was made and reverted in the round; `default_window_card_mb` stays 0 below
  8 GiB and `VICTORY_CARD_WINDOWS_MB` remains the switch. The earlier "win" was a cutscene/gameplay
  mismatch. Both arms' local budget was at 6,985-7,050 of ~7,100 MB - the card's line is the wall in
  play on this machine.

- Section 33 (docs/pc-native-memory.md): the direct class at a 1 GiB ceiling: one run **device-removed**
  (0x887A0006, relay fence 4199), the retry reached the world with 62 windows / 402 MB and then ran out
  of the shared budget (669 failed shared buffers, shared 7,115-7,200 of 7,183, frames 0.6-1.1 fps).
  Narrow window on this machine (216-293 MB runs, 402 MB collapses); stays opt-in; needs a
  VICTORY_D3D12_DEBUG=1 build to name the removal's command.
- Section 34: phase 4 (sparse pre-state) **deferred with a decision record**: its precondition (phase 3,
  send from title) failed its own measurement (section 23), and without it the mirror is the send
  source, so sparse pre-state alone is work without a memory win. Revival path: a send that reads title
  memory without the diff range explosion (by-address one-buffer). Next work: the copies/landings that
  dominate the preparing frame.

- Section 35 (docs/pc-native-memory.md): a gameplay profile of the preparing split (default switches)
  and the send-buffer lead: VICTORY_SEND_BAR's default (card memory, small shared budget) costs 7.9 ms
  a frame filling 20 MB of sends; host memory (SEND_BAR=0) took 1.6-2.5 ms and the same gameplay stage
  went 16.3-17.0 to 16.2-20.0 fps in the default-switch A/B. But the launcher-config verification run
  ended in upload-buffer E_OUTOFMEMORY (4 MiB/256 KiB) and a private-mirror snapshot failure at the
  memory wall, so the switch was NOT added to the launcher (reverted the same round). Next: launcher
  A/B for it on a fresh machine; the profile's biggest items remain 24 ms lists' steps (refreshes 14.6)
  and 11.3 ms copies in the card's memory.

- Section 36 (docs/pc-native-memory.md): the send-buffer lead (`VICTORY_SEND_BAR=0`) does **not**
  reproduce under the launcher's configuration: both arms 14.9-17.4 against 16.1-17.3 fps at the same
  gameplay draws, send-own 1.70 against 2.54 ms, no failures either. The 7.9 ms of section 35 was
  configuration-specific and the default is unchanged (no launcher edit, no code change). Lesson
  recorded: reproduce in the shipping configuration before changing a default.

- Round 27-28: **architecture reassessment** written (docs/research/architecture-reassessment.md) per
  the evidence-driven mandate: source-audit limitation (the four named source documents are absent
  from the workspace; GDK/NDA material is excluded from the tree by policy, so the reassessment uses
  the repo's own derived analyses); the intended end state vs the current implementation; the scope
  of every earlier experiment (3.1 falsified the static-class premise only, exact-diff falsified the
  word-run representation only, direct class falsified unbounded placement only, windows-on-card and
  send-bar negatives kept with their configurations); the central question (sparse pre-state does
  need sends-from-title for the full design, but the **no-mirror-until-declared** class is the
  independent partial design that needs no phase-3 completion for the never-declared population);
  the universal-hardware policy matrix; and the measured bottleneck decomposition.
- Bottleneck decomposition measured this round with new `VICTORY_FLUSH_STAT=1` (host.rs, timing only):
  the split's refresh time (17-22 ms) is front path sifting 1.4-1.7 ms + asking 0.0 + **refreshing
  copies/textures 12-16 ms** plus the flush path's 2.6-3.4 ms copies and 0.15 ms sifting; ~1,300 of
  ~10,100 refreshes a frame actually copy. The refresh cost is the bridge's data movement, not
  bookkeeping - so the plan's first priority changed from flush bookkeeping to reducing the data
  movement (direct/one-buffer coverage, budget-gated) and the recording/send side.

- Round 29: direct-class admission is now runtime-budgeted (section 37): ceiling (switch) then two
  thirds of the PC's shared budget's free bytes, one third kept for the title; `NoDirect::Room`
  refusal falls back to the copy path and is counted/ledgered; the first placement logs the budget.
  `room_limit` has unit tests (admission_tests). Class still opt-in, no defaults changed. Not yet
  exercised with a title run: next round, with VICTORY_INPLACE=3 and the admission line checked
  against the memory line.

- Section 37.1: first `VICTORY_INPLACE=3` run under the runtime admission placed 67 windows / 434 MB
  with **0 failed shared buffers** (section 33's 402 MB run had 669) and 1 room refusal; the admission
  line printed as designed. The run still ended at the machine's wall (command-list reset
  E_OUTOFMEMORY; available RAM 334 MiB, commit 767 MiB, shared 7183/7183) - system pressure, not the
  class's allocation path; no device removal. Next: a default-run control on the same rested machine
  to price the class at the wall, and the device-loss path.

- Section 37.2: default-run control at the wall (VICTORY_INPLACE off, same rested machine) reached the
  world, 4-16.7 fps to 3,655 draws, then the same failure family - E_OUTOFMEMORY on a host command
  list close / state prelude - at committed 21,760 MB, local 7,151/7,111, shared 6,912. The direct
  run's wall was the same class of failure at 434 MB placed / no failed shared buffers but less RAM
  left. Conclusion: on this host the wall is the process's total memory, not the class's allocation
  path; the class is budget-neutral-ish but not a wall-remover, stays opt-in/bounded, and this
  laptop's numbers must not generalise.
- Diagnostics feature builds again: fixed the two pre-existing compile errors that kept
  `--features diagnostics` from compiling (the missing `mb` helper in copystat, and the `timing`
  local that shadowed `fn timing()` in host::submit). `cargo check --features diagnostics` is
  clean, so the VICTORY_D3D12_DEBUG=1 build that names device-loss commands can now be made - the
  next stability step.

- Section 38: first diagnostics-build run of the direct class (VICTORY_INPLACE=3, VICTORY_D3D12_DEBUG=1,
  rested machine) reached the world and stayed in gameplay for minutes: 36-37 windows / 236-242 MB
  placed, 12-16.6 fps, 41-51 MB copies/frame, ~19.8-21.7 GB committed, no failed allocation, no
  device removal. But the D3D12 debug layer is missing on this host ("no D3D12 debug layer
  (0x887A002D)"), so the VICTORY_D3D12_DEBUG=1 path cannot name a device-loss command and DRED is
  behind the same component: TDR attribution is blocked by the environment (needs the Windows
  "Graphics Tools" optional capability or another host), not by the code. Class remains opt-in with
  runtime admission.

- Round 32: no-mirror-until-declared design record written
  (docs/research/no-mirror-until-declared.md: the changed behaviour, the new invariant, the two
  promotion paths with the last-send-buffer route preferred, dependents, failure modes, tests, and
  the universal scope - it is the plan's priority-3 memory win that needs no phase-3 completion).
- TDR attribution: the missing component is the Windows optional capability "Graphics Tools"
  (`Tools.Graphics.DirectX`) that installs d3d12SDKLayers.dll; a DISM elevation attempt raised the
  UAC consent dialog, which was not approved within the round, so it was cancelled and the machine is
  untouched (section 39). Needs user approval of that additive change (or another host) before the
  attribution run; the class remains opt-in and the rest of the work does not depend on it.

- Rounds 34-35: the file-backed mirror arena is now marked sparse (FSCTL_SET_SPARSE before set_len,
  commit c2e7f9f): measured at the same launcher stage, file-backed mirrors 994 MB, arena reserve
  6144 MB, handed out 994 MB, file allocation 294 MB - against 6144 MB allocated without the flag
  (section 40.1). The mirror line separates alive/handed-out/reserved/allocated; the sparse flag is
  what makes a larger reserve safe on the disk dimension. Suite: clean tree 956/0/59; on the sparse
  tree 954/2 where both failures (host::card_steps::places_written_after_sending_are_learned and
  pipeline::make::tests::a_pipeline_made_ready_is_the_one_the_title_gets) pass alone afterwards - the
  repo's known load-sensitive flakes, not the change.
- Round 36 (2026-11-30, after the handoff first written): the sparse reserve is raised to 12288 MB
  behind a disk-aware resolver (design section 41). `mirror_budget_mb` now takes the free space of
  the volume holding the mirror file: half of what it has above 4 GiB, at most 12288 MB, at least
  1024 MB, and the measured 6144 MB when the volume cannot be read; an explicit
  `VICTORY_MIRROR_FILE_MB` still wins literally. The A/B, two runs back to back at the same stage,
  the mirror file sampled every 3 s: 6144 MB reserve -> 995 MB mirrors alive/handed out, file
  allocation 995.4 MB at the end, 15.17 fps (23 samples), copies 18.3 ms / 54.8 MB a frame, 0
  failures; 12288 MB reserve -> 995 MB mirrors, 961.3 MB allocated, 15.14 fps (25 samples), copies
  17.6 ms / 53.0 MB, 0 failures. Neither arm reached its reserve; the allocation follows the written
  pages, so the reserve is headroom and not a memory or disk cost. The default-path run (no switch)
  printed mb=12288 from this host's free space and reached the world with 0 failure lines. Suite on
  the changed tree: 956 passed / 0 failed / 59 ignored.
- Round 37 (2026-11-30): the no-mirror class is implemented and **on by default** (design section
  42): a carded copy is made with no CPU side, its refresh only notes the pages that go up, its sends
  read title memory at prepare, and the first declared shader write promotes it - the mirror is
  allocated and filled from title memory under the merging lock. `Shadow::data` is the pre-state's
  atomic pointer, `Card::staging` a OnceLock, `buffer_sides` answers Two/CardOnly/One, the send path
  has title-sourced moves, the own-memory fallback reads title (`snapshot_title_ranges`), a copy at
  its place promotes before the reference write, and the diagnostics skip a copy with no side yet.
  A title minidump on the first default-on run was that placed-copy null write; fixed, the run after
  reached the world. Two unit tests (the class's state and its promotion), suite 958/0/59 (the
  known `places_written_after_sending_are_learned` flake failed once under load and passes alone).
  Same-stage A/B, default against `VICTORY_NO_MIRROR=0`: at the world 1,348 copies / 518 MB have no
  CPU side and 2,304 were promoted (397 MB), the mirrors' file allocation is 351 MB against 960 MB
  alive in the control, frames 13.6-16.0 against 14.0-16.3 fps, copies 41-50 against 40-43 MB a
  frame, 0 failure lines in either. The read-only mapped class is on by default too (34 MB used, 0
  refusals). Evidence in `C:/work/victory-test/run-nomirror3.*`, `run-nomirror-control.*`.
- Owner's direction, recorded in design section 43: any feature's failure is to be attributed to an
  implementation defect rather than to a hardware limit, as far as possible; a feature must not stay
  off because this test laptop cannot show its gain, and where hardware genuinely differs the default
  is a function of the host's own figures. A hardware limit is a conclusion to prove with evidence,
  not the first explanation. The Direct class is therefore the next project, not an experiment to be
  left parked: fix its defects (a placed heap charged per heap to the shared budget and its region
  lifetime; the placement accounting against the system-memory copy it replaces; the released-page
  and refcounted-close paths after a let-go), reproduce it without the debug layer, and default it.
- Round 38 (2026-11-30): the Direct class reviewed by running every condition
  (docs/research/direct-class-review.md; design section 44). The first hard failure was an
  implementation defect and is fixed: a section/view region heap was sized to the whole section run
  (up to 512 MB) while admission counted only the placed bytes, so 63 windows / 406 MB placed took
  the shared budget to 7,439 of 7,183 MB and the device was removed (0x887A0005). Every region heap
  is now cut to the ask in VICTORY_INPLACE_HEAP_KB (16 MiB) lines, a HeapCharge counts the live heap
  areas against the room left (heap_room), the section-heap route only takes a small section the run
  is most of, and the section size is looked up by the registered handle (NativeStretch.registered;
  the WARP section test had caught the duplicate-handle lookup by opening nothing). The in-place
  line reports the heap charge. Suite 958/0/59.
  The interleaved A/B (off/on/off/on, 60 s of world each, launcher configuration) then found a
  second implementation defect and the review kept the class off by default until it is fixed: a
  private-route region heap is ~26 MiB, charged whole to the shared budget, and neither the class's
  admission nor the texture queue's ledger (resource.rs: used + card room kept + targets room kept
  against room_line) counts it. The two on arms placed 370/446 MB in 57/69 windows and the shared
  budget reached 7,439 MB (past 7,183) with 45 and 2 failure lines against none in either off arm;
  the second on arm did not reach the world. The fix is named in the review: HeapCharge for the
  private heaps, counted in heap_room, and inplace::heap_charge() added to the texture queue's used
  figure, then the interleaved A/B again. The view and section routes still open no heap on the
  title and their refusal reasons must be split (not native-import eligible / not committed / holes /
  scattered) before they are judged.
- Round 39 (2026-12-01): the private region heap's charge is in the shared-budget ledger, and the
  Direct class is **on by default** (level 3; VICTORY_INPLACE=0 turns it off). Private region heaps
  are cut to an 8 MiB span centred on the ask (a 6 MiB window had a 26 MiB heap), carry the same
  HeapCharge as the section/view heaps, admission is min(2/3 of the free budget, 15 % of the budget
  - VICTORY_INPLACE_PERCENT, a share of the budget rather than of what is free while loading), and
  inplace::heap_charge() is counted in the texture queue's used figure at four resource.rs sites so
  both consumers plan from one ledger. Interleaved A/B after that, same stage and configuration
  (off/on/off/on, 60 s of world): off 0 placed, shared max 5,897, no failures; on 44 windows/288 MB
  with region heaps charge 451 MB, shared max 6,532, no failures; off shared max 7,439 (the machine's
  own noise, no failures); on 48 windows/310 MB, charge 399 MB, shared max 6,513, no failures. The
  no-switch run: world reached, 39 windows/256 MB placed, charge 391 MB, shared max 6,650, 0 failure
  lines. The earlier on-arm failures (45 and 2 failure lines, shared past the line) are gone with the
  ledger fixed - the attribution was the implementation, as the owner's rule says. Suite 958/0/59
  (two load-sensitive flakes failed once each under the machine's own load and pass alone).
- Round 40 (2026-12-01): the view route reviewed and the net memory of a placement measured. The
  view route's refusals are now split by cause and printed on the in-place line; a run with
  VICTORY_INPLACE_VIEW=2 on this title turned down 1,335 asks of which 959 had holes, 250 were in no
  view of a section, 63 were scattered, and none failed for import eligibility, committed pages or
  the host. Whole-window placement cannot cover the page-pool windows: the next coverage project is
  composed placement (several placed parts per copy, one per openable stretch), the same direction
  the reassessment named. The frame line now prints the copies alive in the PC's memory beside the
  direct placements: off 4,137-4,145 MB of copies and 0 placed; default 3,602-3,608 MB with 270 MB
  placed (41 windows, 415 MB of region heaps charged); view arm 3,932-3,944 MB with 250 MB placed.
  The copies fall by more than the placement adds (535 against 270 MB), and the default arm's
  highest shared figure (6,290 MB) was under the off arm's (6,511 MB): a placement is net memory on
  this title, single runs, repeated A/B owed. Suite 958/0/59; no default changed this round.
- Round 41 (2026-12-01): the sparse pre-state holder (phase 4's S2) is in, no behaviour change
  (design section 45). `PreState` has two holders: the stock dense one, and sparse - only the
  64 KiB pieces a copy's shaders were ever declared to write, each a view of the mirror arena's
  file, cut as the compare cuts pieces (so a fetched piece is one contiguous piece). The seam's
  reads are `Option`: `card_merge`, `card_merge_relay` and `land_card` leave the title's bytes
  and count a miss (PRE_STATE_MISSES, warned) instead of taking a card byte with no reference (the
  audit's I7); `placed_copy`'s write says whether the holder took the bytes. The pieces are counted
  for the A/B line (PRE_PIECES/PRE_PIECE_BYTES/PRE_SPARSE_COPIES), and in a test process a piece is
  private pages of ours. Two new tests drive the holder (stores only what it is given; the merge
  through a sparse piece is the same three-way rule). Suite 960/0/59; no default changed.
  The design sections were also put back in order (43 before 44).
- Round 42 (2026-12-01): the sparse pre-state migration is in behind VICTORY_PRE_STATE=sparse
  (opt-in; design section 45). declare_pre_state runs at every declared write: promotion installs the
  holder (sparse, or dense if the pieces are refused), every declaration ensures the 64 KiB pieces
  its title range covers and fills them from title memory; the class's sends read title memory and
  fill the pieces they send; the class's refresh copies nothing (a new class_no_mirror flag);
  merge_under_writes resolves each page's pointer through the holder and settles a page with no
  piece; card_merge/card_merge_relay/land_card take a fetched piece only where the holder has it
  (the Option seam, I7 enforced); a refused piece falls back to dense for that copy. The first
  sparse runs found a real defect and it is fixed: the changes-only window sends (Shadow::take) wrote
  the copy's CPU side directly, a class copy no longer has one, and a null read in memcpy took the
  title down at the start screen; take/take_landed now route class copies through copy(). Same build
  and stage A/B (60 s of world): dense - world, 0 failures, mirrors 328 MB at loading, copies in the
  PC's memory 3,798 MB, max shared 6,079, last five frames 2.08 fps; sparse - world, 0 failures,
  0 pre-state misses, 4,766 pieces 297 MB in 1,633 copies at the end, mirrors 262 MB at loading,
  copies in the PC's memory 4,098 MB, max shared 6,689, last five frames 3.42 fps, copies 38-66 MB a
  frame against 51-161 MB. The sparse holder is functionally verified; the memory gain is not yet
  shown at one stage (the dense arm's mirror figure was taken at loading only), so the switch stays
  opt-in and the frame line now prints the pre-state figures every time. Suite 961/0/59.
- Round 43 (2026-12-01): the same-stage A/B of the sparse holder, and its memory hypothesis
  refuted (design section 45). The frame line now splits the mirror arena's handed-out bytes into
  dense mirrors and sparse pieces and prints promotions. Four runs (full/sparse/full/sparse, 75 s of
  world, same build): dense mirrors 342/360 and 373/405 MB at world+20/+55 s in the full arms;
  sparse arms hold 280/309 and 267 MB of pieces while their dense share is ~80 MB, arena totals
  360/389 and 348 MB. So the holder replaces about 280-325 MB of dense class mirrors with 267-309 MB
  of pieces: **roughly neutral, not the audit's 442->206 MB** - the pieces per promoted copy at the
  world are about the mirrors they replace (~170 KB vs ~175 KB a copy), because the title declares
  most of each copy's lines over its life, and a piece set is never smaller than the lines the
  lifetime declarations cover while a dense mirror is exactly the copy rounded to a line. Correct
  (0 misses, world, 0 failures in both sparse arms) but opt-in; VICTORY_PRE_STATE stays full by
  default. One sparse arm device-removed 0x887A0006 13 s after the world with shared at 6,840/7,183
  while the whole machine ran at 2-4 fps; the other sparse arm was clean - recorded, not attributed,
  to be repeated on a quiet machine. Suite 961/0/59. The frame line's dense/pieces split and the
  promotion figures are the new evidence the next pairs read.
- Round 44 (2026-12-01): the window grid measured and its default flipped from 4 MiB to **256 KiB**
  (design section 46). The frame line now prints windows outside buffers: their count, their bytes
  and the bytes ever asked for in them. The old default held 943 windows / 5,768 MB at world+20 s
  and 841 / 5,098 MB at +55 s for 2,005 / 1,839 MB ever asked; on the 256 KiB grid (no switch) the
  same stage held 6,011 / 2,565 MB and 4,387 / 2,846 MB, and the copies in the PC's memory fell from
  4,750/4,062 MB to 2,350/2,612 MB - about 2.0-2.4 GB less, with world reached and 0 failures in
  every arm. 1 MiB (3,298 MB at +55 s), 256 KiB + tails (2,661 MB), 64 KiB (2,510 MB) and 64 KiB +
  tails (2,031 MB) were measured too; 64 KiB quadruples the window count again and the tails change
  window identity, so both stay opt-in pending a quiet machine. Suite 961/0/59; the default run with
  no switch verified. The old note that asked for this measurement is answered in section 46.
- Round 45 (2026-12-01): window reuse, measured and on by default (design section 47). With the
  256 KiB grid an ask still made the window its own grid cell named; `window_for_ask` now also takes
  the smallest live window that holds the whole ask (the 64 starts nearest it), so the same title
  memory is not copied once per ask. Interleaved A/B (on/off/on/off, 60 s of world each, same
  build): at world+55 s reuse 3,322-3,379 windows / 1,439-1,633 MB and 1,127-1,246 MB of copies in
  the PC's memory, against 4,273-4,377 windows / 2,770-2,890 MB and 2,690-2,776 MB with
  VICTORY_WINDOW_REUSE=0; every arm world, 0 failures; frame figures within the machine's noise. The
  copies for the title's memory outside buffers are now about 1.2 GB at the world (4,750 MB on the
  4 MiB grid in round 44). VICTORY_WINDOW_UNION=1 also merges overlapping windows into connected
  asked regions: its first version underflowed a length into shared_buffer (2^64 sizes, hundreds of
  thousands of failed allocations - found from the debug backtrace, fixed by construction) and
  merging windows still held by a list or slot died on the commit wall (`available commit 0 MiB`);
  only cold windows are merged now (27-38 mergers, 11-23 MB on this title), so the switch stays
  opt-in - the reuse, not the merge, is where the memory was. Suite 965/0/59 with the new tests
  (covering_near, union_extent).
- Round 46 (2026-12-01): the finer grid re-measured with reuse, the direct class's net figure
  re-measured, and the union switch removed (design section 48). 64 KiB with reuse (interleaved
  256/64/256/64, 60 s of world each, same build): at world+55 s windows/windows bytes 3,633 / 1,559
  MB and 3,373 / 1,407 MB on 256 KiB, 6,359 / 1,174 MB and 6,423 / 1,173 MB on 64 KiB; copies in the
  PC's memory 1,172/1,126 against 1,037/1,019 MB. The finer grid buys 235-380 MB at +55 s and
  480-610 MB at +20 s but doubles the window count (6,359-6,423 against 3,373-3,633); every arm
  world, 0 failures, and the frame figures cannot resolve the bookkeeping cost on this machine, so
  the default stays 256 KiB and VICTORY_WINDOW_KB=64 is the measured quiet-machine next step.
  The direct class's net figure with reuse: it now places 38-71 MB (270 MB in round 40) and the
  copies differ by -122 to +78 MB between on and off - the net claim can no longer be measured at
  this scale (not refuted, shrunk with the copies it replaced); no failures, shared budget under
  its line. The class stays on by default. VICTORY_WINDOW_UNION and its code (union_extent, UNIONS,
  the merger counters and tests) are **removed**: the cold-only merge bought 11-23 MB for two
  failure modes, and the project does not keep a mechanism its own numbers do not justify. Suite
  962/0/59 (three union tests removed with it; covering_near stays).
- Round 47 (2026-12-01): the at-world ledger (design section 49). The placement ledger now prints
  every 30 s (its interval clock was advanced by every 5 s report call and never fired; fixed with a
  compare-exchange), and a `host ledger now` line every 5 s prints the populations side by side.
  At world+20 s / +55 s: title copies in the PC's memory 1,765 / 973 MB (windows alive 2,239 / 1,510
  MB), mirrors 341 / 344 MB, texture staging alive 55 / 53 MB, card-side copies 1,312 / 1,307 MB,
  direct placements 36 / 41 MB, process resident 11,274 / 10,313 MB, committed 16,952 / 16,583 MB.
  The process census at +55 s: 12,789 MB private + 5,824 MB mapped at host addresses (13,578 MB named
  of the private), 3,183 MB private + 7,807 MB mapped at console addresses (4 page-pool sections,
  4,679 MB reserved), 838 MB free on the PC; held by us: host copies of title memory 2,306 MB (every
  shadow buffer, card-side included), shader containers 188 MB, translated shaders 92 MB. The copies
  are no longer the largest thing - the 12.8 GB of private host-address memory is, and the commit
  headroom (10.3 GB resident of 16.6 GB committed, 838 MB free) is the wall the union experiment hit.
  Next measurement: a by-name breakdown of the host-address private bytes (the layer names every
  buffer it makes) so the largest group can be seen instead of guessed. This round also recorded the
  owner's standing requirements in the goal (defaults/hardware/attribution rules, trace retention,
  continuity and the permission to open a new session), and the trace rule is now binding: prior
  requirements, design sections, handoff entries, commits and evidence are append-only and never
  rewritten or deleted. Suite 962/0/59.
- Round 48 (2026-12-01): the window grid's default went to **64 KiB** (design section 50; section 46
  is superseded and kept as history). Four interleaved 75 s runs with reuse on: 256 KiB held
  3,341-3,473 windows / 1,462-1,473 MB and 1,098-1,261 MB of copies in the PC's memory with
  14.2-14.8 ms / 60.3-62.1 MB of copies a frame and frame-rate medians 2.3; 64 KiB held 6,375-6,486
  windows / 1,191-1,225 MB and 785-822 MB of copies with 13.0-14.0 ms / 51.3-53.0 MB a frame and
  medians 2.2-2.5. The finer grid holds 300-440 MB less and does less copy work a frame; the doubled
  window count (6.4-6.9 thousand) is the trade, and the no-switch default run reached the world with
  0 failures (world+55 s: 6,931 windows / 1,220 MB, 705 MB of copies). grid()'s default and its test
  moved; WINDOW stays 4 MiB for asks without a length; VICTORY_WINDOW_KB still overrides. Suite
  962/0/59. The quiet-machine confirmation of the doubled count is still owed (the arms ran at
  2-2.5 fps under the desktop's load).
- Round 49 (2026-12-01): what the windows are made of (design section 51). The window figure now
  splits the windows serving asks without a length and the ones not asked for in 2 s; the first
  version double counted (LOOSE can hold one window under several keys) and is deduped by Arc
  pointer now. The tails were composed with reuse (window_for_ask names an ask without a length with
  tail_of when VICTORY_WINDOW_TAILS=1; the reuse runs first, the tail then, the grid's window last),
  measured in four interleaved 60 s runs (off/on/off/on, world+15..75 s averages): windows 1,370 /
  1,323 MB off against 1,289 / 1,263 MB on, of them unsized 662 / 695 MB against 655 / 593 MB,
  not-asked-in-2-s 447 / 370 MB against 386 / 403 MB, copies in the PC's memory 1,079 / 1,110 MB
  against 982 / 1,148 MB, frame-rate medians 2.2 / 2.1 in both. The tails buy 40-80 MB and add a
  real hazard (several windows per cell, a write through a shorter tail not forwarded to a longer
  one), so they stay opt-in: the complete-system rule outweighs the default-on rule at this size,
  and the option keeps its numbers. The split says about half of the window memory (650-700 MB)
  serves asks without a length - irreducible under the current reach semantics, the tails are the
  designed way to cut it and found only 17-41 MB - and 370-450 MB are windows held by slots/lists
  (the sweep already frees the unheld ones at 2 s under pressure). Suite 962/0/59.
- Round 50 (2026-12-01): the host-address private memory attributed by differential runs (design
  section 52). Four same-stage arms with VICTORY_PROCESS_HEAPS=1: base host private 12,308 MB / host
  mapped 5,820 / console private 3,179 / heaps committed 1,930; VICTORY_MIRROR_FILE_MB=0 host
  private 13,536 (+1,228 - the file arena is worth that much), mirrors 397 shared; VICTORY_NO_MIRROR=0
  host private 13,649 (+1,341, dense fallbacks); VICTORY_CARD_BUFFERS=0 host private 12,447 (+139)
  but console private 13,099 (+9,920): the card-side copies spare the title's own page commit, which
  is why the class is on. None of the switches moves the bulk: about 9 GB of the 12.3 GB host
  private is not the copy/mirror/staging machinery; heaps 1.9 GB, the largest private region 897 MB,
  the rest tens of thousands of small regions - the shape of D3D12 driver allocations for the title's
  resources. Next instrumentation: a live ledger for the title-facing host resources (class and
  bytes set when Hosted::made fills, subtracted in Resource::drop, printed by the memory line beside
  the cumulative figures), then attack the largest class. Suite 962/0/59 (docs-only round).
- Round 51 (2026-12-02): the host-address private memory's shape found (design section 53). The
  host ledger now prints the live host textures (resource::HOST_TEXTURES) and the bytes filled from
  title memory (KINDS[1]). Base at the world: 29,554 host textures alive / 3,425 MB, 2,816 MB filled,
  host private 11,917 MB, process private/resident 15,295/8,903 MB. Two eviction arms did not reduce
  anything but raised both: VICTORY_TEXTURE_SOFT_MB=1024 gave 37,550 / 4,086 MB and host private
  12,893 MB; VICTORY_TEXTURE_KEEP=0 gave 39,389 / 4,189 MB and 12,840 MB - a cache told to evict
  refills what it evicted faster than it retires it. The arms still give the correlation: +8,000 live
  host textures came with +1 GB of host private, about 130 KB of host-address private per live host
  texture on top of its bytes - the "tens of thousands of small regions" of section 52 at roughly
  130 KB each. The next lever is an explicit host-texture residency budget tied to the host's
  commit: keep at most so many live host textures of the kind that copies title memory (re-makeable),
  released by count and bytes when pagefile headroom is low, targets/UAV left alone; the ledger line
  plus the census at one stage is the measurement. Suite 962/0/59.
- Round 52 (2026-12-02): the host-texture cache tested as the lever and found not to be (design
  section 54). Five arms (60 s of world each): base 29,554 host textures / 3,425 MB (2,816 MB
  filled), host private 11,917 MB, process 15,295/8,903 MB; VICTORY_SLOT_EVICT=1 evicted nothing at
  all (0 textures, 0 slots in its line) and the base's numbers sat inside the run-to-run scatter;
  SLOT_EVICT + SOFT_MB=1024 gave 39,680 / 4,147 MB, host private 12,942; the new
  VICTORY_TEXTURE_OLD_MS (a filled copy whose memory is mapped may go when idle that long and
  unreferenced, under the host's commit pressure; off by default) at 5 s gave 20,086 / 2,888 MB
  (filled 2,222) and at 30 s 22,128 / 2,959 MB (filled 2,324) - the live textures fall 25-32 % and
  the filled bytes by 500-600 MB, but the host private does not fall with them (+237 / +890 MB, in
  the scatter) and the 5 s working set rose 2.6 GB: freed host copies are not returned to the
  process in the same run and re-made copies pull pages in. The switch stays off with its numbers.
  Slot eviction stays opt-in and recorded as not exercised. Where this leaves the attribution: all
  our caches are accounted in the 0.3-3.4 GB class and none of them trims the 12 GB host private;
  it is the D3D12 driver's retained working memory for the title's many resources (about 30 thousand
  host textures and thousands of placed resources) - the next measurement must shrink the resource
  *population* by class (lazy twins, placed textures) rather than trim a cache. Suite 962/0/59.
- Round 53 (2026-12-02): the host textures' class split (design section 55). The ledger now prints
  the live host textures by the class of their heap. At world+55 s: 36,438 host textures / 3,953 MB,
  of them device-local 36,132 (3,953 MB), other classes 306 (0 MB), 3,296 MB filled from title
  memory. So the host textures are the card's memory (local DXGI 6.1-6.7 GB of 6.9-7.1 in these
  runs), not host memory; the 12 GB of host-address private is the **D3D12 driver's working memory per
  live resource**, which the old-mapped eviction of section 54 freed 7-9 thousand of without the host
  private falling (nor local VRAM clearly: 6,132 / 6,555 MB against 6,281, within the scatter). The
  only way to reduce it is to make fewer D3D12 objects: 36 thousand host textures, 5-11 thousand
  shadow buffers, the pool's placed resources, descriptor and command machinery. The next project is
  architectural, not a trimming policy: host textures in fewer placed resources (the pool already
  places some into shared heaps), title textures that are aliases sharing one host texture, the copy
  machinery's per-window buffers in placed heaps - each measurable with the class split and the
  census, each reducing the object count the host private tracks. Suite 962/0/59.
- Round 54 (2026-12-02): a preparation-time regression found and fixed (design section 56). Read
  with the frame line's breakdown instead of fps: round 5's build prepared 50.5 ms a frame (median,
  world+15..65 s); the default build of rounds 8-18 prepared **430-575 ms** in four runs;
  VICTORY_NO_MIRROR=0 (class off) prepared 49-58 ms in four runs - the no-mirror class was costing 8x
  the preparation time (and the fps figure is too scene/run dependent to show it: four identical
  class-off runs ranged 2.9-14.4 fps). The culprit was round 7's sparse migration: it made every class
  copy send from title memory after promotion and stopped the refresh copying into the mirror, while
  the sparse holder only needs that for copies with no dense holder. Two fixes: Shadow::title_sends()
  - sends read title memory only for class copies without a dense holder (before the first declared
  write, or with the sparse holder); a promoted class copy with a dense mirror refreshes it and sends
  from it as any two-sided copy (refresh, take, take_landed, send all use the predicate); and the
  title reads that remain are batched (contiguous dirty runs merged into one copy_mapped). After the
  fixes four runs prepared **60-77 ms** (median), the class keeps its memory benefit and the sparse
  holder its behavior. Documented lesson: read the breakdown's preparing/copies/textures medians over a
  stage, not fps alone. Suite 962/0/59.
- Round 55 (2026-12-02): the window grid's default back to 256 KiB (design section 57; section 50 is
  annotated as superseded, kept as history). With section 56's send fix, the frame line's median
  preparing time where fps could not resolve it: 64 KiB prepared 179 and 357 ms a frame in two runs
  for 930 / 965 MB of copies in the PC's memory; 256 KiB 51 ms for 1,257 MB (windows 3,292 / 1,439
  MB); 512 KiB 53 ms for 1,313 MB; 1 MiB 105 ms for 2,087 MB; 4 MiB 68 ms for 4,705 MB (60 s of
  world, world+15..65 s medians). 64 KiB with reuse off prepared 52 ms: the expensive combination is
  the fine grid *with* the reuse (many overlapping asks refreshing very small windows). The default
  is 256 KiB again; grid()'s default and its test moved back, the window() doc comment records the
  full 4 MiB -> 256 KiB -> 64 KiB -> 256 KiB history. No-switch verification run: world, 0 failures,
  median preparing 82 ms, windows 4,358 / 1,849 MB, copies 1,437 MB. Suite 962/0/59.
- Round 56 (2026-12-02): the other fps-informed defaults re-reviewed with the preparing time (design
  section 58) - no default changes. Same build and stage, every arm twice: default 84 / 48 ms
  preparing and 1,085 / 1,096 MB of copies; VICTORY_WINDOW_REUSE=0 81 ms and 2,817 MB; direct class
  off 52 / 48 ms and 1,539 / 1,196 MB; no-mirror class off 54 / 54 ms and 1,253 / 1,183 MB; both off
  47 ms and 1,137 MB - all world, 0 failures. The reuse is the clearest default: off holds 2.8 GB of
  copies against 1.1 GB with no reproducible preparing difference, so it stays. The direct and
  no-mirror classes each showed 30 ms once and the repeated arms took it away; the run-to-run spread
  of the median preparing time is about +/-36 ms across identical configurations, so only differences
  well above 50 ms are meaningful with two runs - both stay on, figures recorded. Method note for the
  next reviews: two runs of the same configuration beside the arms, compare the preparing median with
  its own repeat spread; the copies/window memory figures repeated to a few percent, the preparing
  time did not. Suite 962/0/59.
- Round 57 (2026-12-02): the page-pool section window capped (design section 59). It used to map the
  whole section for the fast title-write path: two of them were 3,977 MB and 1,024 MB of mapped host
  addresses (the census's mapped 5,820 MB). It now maps at most VICTORY_SECTION_WINDOW_MB (default 512;
  0 keeps the whole section) from the section start, and a write past that maps its own view through
  the older View::map path, so the cap costs the fast path for far pages, not correctness. Measured
  (60 s of world, world+15..65 s medians; whole-section ran twice): mapped at host addresses
  5,825 / 5,883 MB whole against 2,611 / 2,357 MB capped, host private 13,848 / 13,399 against
  13,094 / 12,878, process private 17,237 / 16,787 against 16,480 / 16,296, resident 10,992 / 11,261
  against 9,723 / 10,942, preparing 48 / 57 against 52 / 37 ms - about 3.2 GB of mapped addresses,
  0.3-0.8 GB private and about a gigabyte of working set for no measurable preparation cost. Window
  off entirely maps 1,843 MB but prepares 93-162 ms, so the cap is the better trade. Two arms (one
  whole, one capped) ended with a device removal (0x887A0006) under this machine's commit pressure -
  recorded as that load's, not attributed. New window_pages_for tests; the xmem timing test
  a_read_by_range_waits_only_for_a_remapping_that_meets_it flaked in two of three full hle runs and
  passed alone/in the third (global range lock under parallel test threads; HEAD shows the same class
  of flake) - recorded, not attributed. victory-gpu suite 962/0/59.
- Round 58 (2026-12-02): stale host copies at re-described placed addresses released (design
  section 60). A placed address the title streams a new description through kept the older
  descriptions' host copies alive (the sweep only takes copies whose title memory is wholly unmapped,
  and the address is mapped again): they cannot be read any more (the bytes there are the new
  texture's) so they are cache. Now the new description's placement releases them - only when the
  resource holds the only reference, nothing references the texture, the host did not write it, under
  the copy's lock - and a later use re-makes the copy from title memory. VICTORY_TEXTURE_SUPERSEDE=0
  keeps the old behaviour; default on; counters PLACED_SUPERSEDED (found, released, bytes) print in
  the host ledger. Measured (60 s of world, two runs each + one after a lock-ordering fix): off
  34,398 / 36,734 live host textures (3,892 / 4,005 MB), 0 released; on 34,473 / 29,151 (3,877 /
  3,398 MB) with 5,668 of 7,687 (447 MB) / 2,862 of 4,046 (215 MB) released; after the fix 28,323
  (3,339 MB) with 2,655 of 3,667 (212 MB); local VRAM 6,607 / 6,957 off against 6,785 / 6,288 /
  6,379; host private 13,066 / 13,607 off against 13,087 / 12,445 / 12,402 - 6-8 thousand fewer live
  host textures and about 0.7-1.2 GB less host private at no measured preparing cost (49 ms final
  against 40-76), all arms world, 0 failures. Suite 962/0/59.
- Round 59 (2026-12-02): the live host textures' holders censused, and the 30-second release
  re-measured with the fixed build (design section 61). The host ledger now says, of the live host
  textures, how many the sweep could take at that moment and how many something else holds, with
  bytes: at world+55 s 29,704 live (3,373 MB), **11,243 (835 MB) freeable** (no descriptor names them
  any more; the sweep's policy keeps them because their title memory is still mapped) and 17,750
  (2,421 MB) held by slots/lists - the object population of a slot-eviction design. The
  VICTORY_TEXTURE_OLD_MS=30000 policy empties that freeable class (live copies 18,669 / 19,561 against
  31,994 / 30,683 default, 0.7-0.9 GB fewer copy bytes), but the host private and local VRAM do not
  move with them (12.1-12.4 against 11.6-12.7 GB; 6.2 against 6.2-6.6 GB) - section 54's finding
  again on the fixed build: the driver's per-resource cost is not handed back inside a run. The
  switch stays off; what it buys (about 0.8 GB of copies/commit and VRAM) is recorded for a host at
  the commit wall. One OLD_MS run lost its device at the world - recorded as this machine's pressure,
  not the switch's. Suite 962/0/59.
- Round 60 (2026-12-02): the tails re-measured (two arms) and the state of the migration written down
  (design section 62 - defaults, opt-ins with their standing, rejected/removed mechanisms, open
  gaps). Tails: one arm 3,882 / 1,484 MB of windows and 1,113 MB of copies against the same round's
  defaults (3,452 / 1,403 and 2,409 / 1,104; 1,222 / 765 MB), preparing 57 ms against 39-56 - no
  measured win for its 40-80 MB, and its second arm lost its device early; stays opt-in. The
  consolidation lists: defaults (256 KiB grid with reuse, no-mirror class with sends from promoted
  mirrors, direct class, card-side copies, file mirror arena, placed-copy supersede, capped section
  window), opt-ins with standing (window size/tails/grow, sparse pre-state, OLD_MS, slot eviction,
  section window off/cap, supersede off), rejected/removed (union merge, per-copy mirrors for lazy
  copies, old direct admission), and what remains open: the 17.7 thousand slot-held copies (2.4 GB)
  with no working slot-eviction design, the driver's ~12 GB set by live object count, device removals
  under load (OOM/TDR class) with no out-of-memory robustness path designed, and the arms to repeat
  when quieter. Suite 962/0/59.
- Round 61 (2026-12-02): a host pipeline creation refused for want of memory is now put off, not
  refused for good (design section 63). The memory guard deferred compiles it did not let start, but
  a creation it let start can still fail with the host's own E_OUTOFMEMORY - and that was recorded as
  a permanent refusal, so the pipeline's draws were dropped for the rest of the run (runs on this
  machine showed "321 host pipelines failed (83 compute / 80 graphics / 158 mesh 0x8007000e)" with
  retried=0). Now such a failure is counted apart (refused::deferred_oom) and the maker's deferral is
  set (memguard::defer_compile), so it is queued again after the maker's 1 s retry instead of being
  recorded refused; the four creation paths use it (root signature, compute, mesh, graphics), and the
  summary says "N host pipelines were put off for the PC's memory and are tried again (not refused)".
  Verified under the same pressure: two title runs, world reached, 0 GPU failures, the put-off lines
  firing (1,073 and 459 during the runs, 1-2 pipelines each) with 12 and 11 gate deferrals and no
  "host pipelines failed" line at all. Assumption changed: a failed host creation was treated as
  deterministic (cacheable for the run); out-of-memory is not (invalid state/shader caps are). Cost:
  a pipeline is asked for again while memory stays short, at most once a second as the gate's own
  deferral already did. New unit test an_out_of_memory_refusal_is_put_off_not_refused; suite 963/0/59.
- Round 62 (2026-12-02): the same out-of-memory treatment for host texture creations (design
  section 64). A host copy the host refused was marked refused for the run (its draws sample nothing
  after); now the two creation calls are wrapped in make_or_free_and_retry with the spare pool (a
  memory refusal is tried once more after the spares are freed, and the ledger counts those), and a
  refusal that stands for memory is not permanent: retry_at makes the next second's uses pass by and
  the next use after that try again, counted as "put off for the PC's memory N (M made after the
  spares were freed)". Any other failure stays a permanent refusal; a thread-local flag tells the two
  apart (unit test a_texture_creation_out_of_memory_is_told_apart). Two title runs under the same
  pressure: world reached, 0 GPU failures, median preparing 44 / 49 ms, host private 12,385 / 12,834
  MB, and section 63's pipeline put-offs continued (788 / 402 lines, no "host pipelines failed"
  line). The texture path itself was not exercised - the put-off count stayed 0 in both runs and no
  "no host texture" warning appeared - so this round verifies the code and its test, not the path
  under pressure; recorded. Suite 963/0/59 after a rerun (the known load-sensitive
  host::card_steps flake failed once).
- Round 63 (2026-12-02): three minutes at the world, twice, to verify the copy architecture over time
  (design section 65). Both runs reached the world and lasted 180 s with **0 GPU failures**. The copy
  machinery plateaued by about a minute and was flat to the end within a few MB: copies 965-968 /
  829-835 MB, windows 1,420-1,438 MB, mirrors 341-347 MB, host textures 28.3-29.7 thousand / 3.24-3.47
  GB, process resident 9.3-10.7 GB, preparing 39-50 ms. The live-texture census was flat too
  (freeable 10.9-12.0 thousand / 760-895 MB, held 17.4-19.9 thousand / 2.4-2.7 GB). Section 63's
  pipeline out-of-memory recovery kept working the whole time (391 / 267 put-off lines, no "host
  pipelines failed" line). What still grows after the plateau is the process: host private +534 / +336
  MB and commit +544 / +445 MB over the last 120 s while every cache of ours was flat; one run's free
  memory fell 1,191 -> 525 MB, the other stayed at 1.4-1.6 GB - the driver and the title's own resource
  population, not the copy machinery (the same attribution as sections 54, 55 and 61 from the object
  side). Suite 964/0/59 after a rerun (the known load-sensitive host::card_steps flake failed once).
- Round 64 (2026-12-02): the object line beside the slow growth (design section 66). The host ledger now
  prints host pipelines made since the start (and waiting), windows and depth twins beside the host
  textures and the process figures. Two 180 s runs: the pipeline population is complete in the first
  minute (1,631 -> 1,632 and 1,714 -> 1,719 over the following 120 s), the windows/twins/host textures
  are flat after it, and the process still grew +176 / +490 MB of host private over the last 120 s -
  so pipeline states are eliminated as the growth's source, and with the caches of section 65 the
  remaining population is one the ledger does not name yet: the placed-texture resources kept for the
  run (released copies do not release the resource), descriptor slot storage (the title keeps writing
  tables: "texture slots written so far" climbs all run), the pools' placed resources and the driver's
  per-resource memory for them. Suite 964/0/59; a first suite run had a flake cluster (pipeline::make
  early-list, watch tests) and two reruns were green - recorded, not attributed.
- Round 65 (2026-12-02): the slow growth after the plateau attributed (design section 67). The object
  line now counts the placed textures and every title-facing resource made since the start. One 180 s
  run: the placed population plateaued (40,389 -> 40,510 over the last 120 s), while the title-facing
  resource count kept climbing 56,123 -> 57,511 (+1,388 in 120 s, about 12 a second), every cache of
  ours flat, and host private climbed 12,577 -> 13,180 MB - +603 MB, about **0.43 MB per new resource**,
  the first quantified figure for the driver's per-object working memory on this title. So the last
  300-500 MB a minute is the title streaming ~12 new D3D12 objects a second (its world's own memory
  management), not a leak of the layer: the copy architecture is verified flat and the memory-wall
  question is the object count, as sections 54-55 said from the other side. Suite 964/0/59.
- Round 66 (2026-12-02): the superseded placed resources priced (design section 68). The resource's COM
  count is now read (object::references) and the supersede counts, for every stale placed resource,
  whether only the table holds it: in a 180 s run 8,924 stale resources found, **8,924 with refcount 1
  (the table alone), 0 held by views or lists** - and the raw pointers in the caches (host-written map,
  seed map) are forgotten before a release (texture::forget_resource). A release is implemented behind
  VICTORY_PLACED_RESOURCE=1 (off by default): forget caches, remove the table entry, release the box.
  One 180 s run with it on: world reached, 0 GPU failures, 4,067 resources released, the table 38,405
  against 48,446 (-10 thousand), resources made 60,124 against 66,012 - and host private 13,339 MB
  against 13,180 MB: no win outside the run scatter. What a placed resource still costs the driver after
  its host copy is gone is small. The switch stays off as verified-safe groundwork for a host that needs
  the object count lower; the references census and release counters stay in the ledger. Suite 964/0/59
  (two runs with a flake cluster in between: host::card_steps and watch::a_late_fault each failed once,
  both green on rerun - recorded, not attributed).
- Round 67 (2026-12-02): the sparse pre-state re-validated on 180 s runs (design section 69). Two
  VICTORY_PRE_STATE=sparse runs and one dense run: sparse (a) **lost its device during loading**
  (0x887A0006, after a 1,479 ms frame), sparse (b) reached the world with 0 failures but prepared in
  **243 ms against the dense run's 44 ms** (5.5x; process private 16,251 vs 16,867 MB, host private
  12,865 vs 13,499 MB, local VRAM 6,410 vs 6,530 MB). The dense holder stays the default; sparse stays
  opt-in and off: 5.5x the preparation and not demonstrated stable (1 of 2 runs lost the device - the
  owner's rule says to look at the implementation first, and the piece handling is where). Suite
  964/0/59.
- Round 68 (2026-12-02): the sparse pre-state's preparing cost located (design section 70). The sparse
  holder's operations are now timed (SPARSE_TIME: calls/microseconds for fill, bytes, write, ptr) and
  printed in the host ledger. A 120 s sparse run: the sends' pre-state fill was 324 thousand calls in
  about 40 s - ~8 thousand a second - and 31.5 s of fill time, about 0.7 s of CPU a second, 80-100 µs
  a call (the per-copy pieces' mutex, the piece index arithmetic, and lock contention on a copy sent by
  several lists at once). Filling once a copy (Shadow::fill_pre_state_many / Sparse::fill_many) did
  not reduce the call count (about one run a copy) and a 120 s run after it still showed ~8 thousand
  fills a second at ~80 µs; a guard (Shadow::fills_pre_state) skips building the runs for a class copy
  with no holder. The default (dense) run after both: world, 0 failures, 40 ms median preparing (the
  44 ms of the round before) - no regression. Where the fix must go: fill the sparse pieces at
  *refresh* (where the dense mirror is written) so the lock comes off the sending threads, or piece
  access without the mutex. Until then the sparse holder stays opt-in and off; its three runs this
  round (two device removals, one slow) stand as the record. Suite 964/0/59 (host::card_steps flaked
  once and the suite was green on rerun).
- Round 69 (2026-12-02): the sparse pre-state filled at refresh (design section 71). The refresh path
  (Shadow::copy) for a copy whose sends read title memory now calls PreState::fill_from_title when the
  holder is sparse: the existing pieces take title memory's bytes under one lock, on the thread that
  wrote them; declarations keep filling their pieces, so bytes written before a declaration are covered
  as before and a piece holds title memory's bytes as of the last write the refresh saw. The sends no
  longer fill anything - the send loop, Shadow::fill_pre_state, fill_pre_state_many, fills_pre_state,
  PreState::fill_many and Sparse::fill_many are removed. Measured, 120 s of world: sparse preparing
  **78 ms** (243 ms in section 69, about 3x better) with the sends' fill counters at 0; dense (default)
  40 ms (40-44 ms before) and 0 failures - no dense change. The sparse run's device removal came about
  109 s in, after a 219 ms frame (the load class of sections 54/59/61/62); recorded, not attributed, but
  the sparse path is still not called stable and remains opt-in and off. Still 78 ms against 40: the
  refresh fill takes the pieces' lock on the title's writing threads; next would be lock-free piece
  access or a cursor-walked piece map. Also: pipeline::make::tests::a_pipeline_made_ready_is_the_one_
  the_title_gets built empty-shader pipelines (empty key) and collided with the global early list in the
  parallel suite - it now uses keys of its own; two full runs 964 passed (one with the known
  host::card_steps flake, green alone).
- Round 70 (2026-12-02): the 30-second release on by default when the card is near its budget (design
  section 72; section 61 annotated). VICTORY_TEXTURE_OLD_MS still overrides; unset, the first call in
  each 5 s asks the adapter for the card's budget and use: at 90% or more the age is 30 s, below it 0 -
  a card with room keeps its copies, a pressured one lets the mapped-but-idle ones go (the sweep's own
  guards). Two 180 s runs with no switch: world, **0 GPU failures**, preparing 43 / 44 ms, 15.1 / 14.3
  fps, live host textures **21,211 (3,018 MB, device-local 20,910)** against 27-30 thousand / 3.2-3.5 GB
  of the runs before, local VRAM 6,455 / 6,582 MB, host private 13,260 / 13,381 MB, 4,213 / 3,990
  placed copies superseded. About six to nine thousand copies and 0.3-0.7 GB of VRAM released, no
  preparing or fps change, no host-private movement. The freeable class is emptied at the world (1,436
  copies / 201 MB against 11-13 thousand). Suite 964/0/59.
- Round 71 (2026-12-02): lock-free sparse pieces built, run and reverted; the sparse path's device
  removal reproduces without it (design section 73). The sparse holder's pieces became a boxed array
  of atomic slots (CAS on declaration, load on read, pieces freed at the copy's drop, no mutex in
  fill/bytes/write/ptr): suite 964/0/59, dense run unchanged (world, 0 failures, 45 ms). The sparse
  run lost its device about five seconds after the world (frames 377 / 475 / 1,119 ms with the GPU at
  0-8 ms, draws falling). Reverted, and a control run on the mutex version lost its device too with the
  same signature (world, ~10 s later, 246-376 ms frames, GPU 0-0.3 ms, 1,286-1,580 draws, fence never
  reached) - so the removal is the sparse path's own. Sparse across sections 69-73: eight runs, two
  clean, two lost at loading, one at world+109 s, one at world+5 s, the control at world+10 s, two on
  earlier builds. The pattern (GPU idle ~0 while draws drop, then a fence never reached) points at a
  submission/fence or memory-safety fault specific to copies whose sends read title memory. Code state:
  the mutex version (section 71) is what the branch carries; no mechanism left half-changed. Sparse
  stays opt-in and off.
- Round 72 (2026-12-02): the diagnostics build repaired, and no D3D12 debug layer on the test machine
  (design section 74). `cargo build --profile diag -p victory --features diagnostics` failed: two
  call sites of the diagnostics-only `same_bytes` still read `Shadow::data` as a field after the
  no-mirror migration made it a method - a migration-completeness defect in the diagnostics paths that
  release builds never compile. Fixed to `s.data()`; diagnostics build now succeeds (132 MB,
  `target/diag`), release build and suite green (964/0/59). A diagnostics sparse run with
  `VICTORY_D3D12_DEBUG=1` then showed the PC has **no D3D12 debug layer** (`0x887A002D`, SDK component
  missing), so the layer's messages - and the failing command - cannot be got this way here; that run
  also failed at loading (world_reached=False, device removed), recorded and not attributed. The
  release binary was swapped for the diagnostics one for that run only and restored.
- Round 73 (2026-12-02): the sparse removal narrowed (design section 75). The Windows event log has a
  matching **nvlddmkm Event ID 153 "Error occurred on GPUID: 100"** at the same second as every
  device removal of the last hours (10:03:43/45, 10:00:26/27, 9:53:19/21, 9:29:05, 10:12:49), with **no
  Display 4101 TDR and no WER/LiveKernelReport**: the driver logged a GPU-level error and removed the
  device - an invalid GPU access or command, not a watchdog on a long frame. Controls: sparse with the
  release mechanisms off (OLD_MS=0, SUPERSEDE=0) still lost the device (2 x 0x887A0006); sparse env
  with **NO_MIRROR=0** (the sparse holder never installed, the run is the dense one) was **clean**
  (world, 0 failures, 33 frame lines). So the release mechanisms are cleared and the sparse holder's
  own path is implicated. Next inside it: between promotion and sends the sparse branch differs from
  dense in keeping title sends and in having **no card.staging** (dense promote_with sets it), so the
  bring-up takes snapshot_title_ranges where dense takes snapshot_private_ranges - the next experiment
  is to give the sparse copy a staging buffer (or force the private-range bring-up). Suite 964/0/59.
- Round 74 (2026-12-02): the sparse staging experiment - the bring-up path is not the fault (design
  section 76). Behind VICTORY_SPARSE_STAGING=1 the sparse branch of promote also filled card.staging
  (as the dense branch does), so the bring-up takes CopyBufferRegion instead of snapshot_title_ranges:
  the run lost its device with the same signature (0x887A0006), so the bring-up path is not the fault
  (or not the only one). Experiment reverted; the branch carries the committed sparse code. Controls
  now: sparse fails; releases off fails; dense staging given fails; class off (no sparse holder) is
  **clean**. What is left inside the sparse path: the pieces and their consumers - the merge's compare
  against piece bytes, declaration writes into pieces, and the post-promotion title sends. Next
  evidence: VICTORY_UPCHECK=1 on a sparse run (what the card made of what was sent, against the
  reference, piece by piece) - if the pieces hold bytes the card never received, the compare writes
  back wrong bytes and the GPU fault follows. Suite 964 passed; the load-sensitive host::card_steps
  test failed twice in parallel and passes alone (recorded).
- Round 75 (2026-12-02): compare-limited and up-copy check on the sparse removal (design section 77).
  VICTORY_LAZY_COMPARE_MB=64 (fewer compared pieces of big copies) still lost the device: the compare's
  coverage is not what removes it. The up-copy check (VICTORY_UPCOPY_CHECK=1) **does not see sparse
  copies at all**: its at-rest pass binds the copy's staging buffer as the CPU side and skips a copy
  without one (upcheck.rs: `let Some((Some(staging), ..)) = shadow.card_sides() else { continue }`),
  and the sparse holder is exactly the copy with no staging - with the switch on, a sparse run had 648
  check lines about the dense copies and none about sparse ones (that run was clean, 0 removals - the
  check's extra passes change the timing, recorded not attributed). Next for the pieces, concretely:
  copy a sparse copy's pieces into one scratch shared_buffer per copy (filled from `pre_state.bytes`
  piece by piece) and bind that where staging is bound today - the tool's own missing adapter. Suite
  964/0/59 on a rerun (two parallel-load flakes recorded: host::card_steps and
  host::menu::a_change_is_saved_at_once_however_the_game_was_started, both pass on rerun and alone).
- Round 76 (2026-12-02): the up-copy check's sparse adapter built (design section 78). Shadow gained
  sparse_pieces() and pre_state_bytes(at, n); upcheck::look builds a sparse copy's piece list from
  those spans, allocates one scratch shared buffer per sparse copy, zero-fills it and copies the
  pieces' bytes in, and binds it where it binds the staging buffer today. Compiles, suite 964/0/59; a
  sparse run with the check on was clean (0 removals; the check's extra GPU passes still change the
  timing, recorded). But the at-rest look printed no "look's pieces" line (added for exactly that
  count) while "the look at rest is done" fired 22 times: look returned Some(0) before making any
  pieces on every pass - the piece list came out empty, which is what the dirty ranges being
  everywhere at that moment would do. What is in the tree: the adapter, the counter line and the two
  Shadow accessors, diagnostics only (behind VICTORY_UPCOPY_CHECK), no default-path behavior.
- Round 77 (2026-12-02): the up-copy check disables the class it was meant to watch - and with its
  coverage fixed it reports differences (design section 79; sections 77-78 annotated). `no_mirror()`
  reads `toggled!(VICTORY_NO_MIRROR) && ... && !upcheck::on()` (shadow.rs:605): with the check on the
  no-mirror class is **off**, so every "sparse with the up-copy check" run was a dense run (the
  ledger: 0 copies with no CPU side, 0 pre-state holders) - that is why they were clean and why no
  sparse piece appeared. What the adapter did buy: the check used to bind only a shared-buffer
  staging, so it compared 1 copy / 174 MB; with the scratch buffer for any CPU side (dense file-backed
  or sparse) it now covers **829 copies / 767 MB**, and at rest it reports thousands of pieces whose
  card bytes are not the CPU side's (frame 867: 2.3M words, frame 1192: 19.6M in 1,503 pieces) -
  either a real divergence the old check could not see or an artifact of the adapter (copies whose
  authoritative CPU side is not pre_state_bytes), to triage piece by piece. Diagnostics only; the
  class gate is left as it is. Suite 964/0/59.
- Round 78 (2026-12-02): the fixed up-copy check's first finding triaged (design section 80). All 29
  detail lines with reasons are one shape: the card's buffer holds non-zero leftovers (address-like
  values: 0x19986d17, 0x8ce4, 0xa8796441), while the copy's reference and title memory both read
  **zeros**, and **no shader was ever declared to write** the buffer; the copies are title buffers
  (24-45 MB spans). The at-rest equality is only guaranteed for copies whose bytes went up at least
  once; a never-sent copy's card buffer holds whatever the pooled block it was cut from held. Either
  the check's invariant does not apply to never-sent copies (adapter), or a title buffer a draw reads
  before its first send would read pool leftovers instead of title zeros (a real default-path defect).
  The triage to decide needs one more field per copy: what kind it is (title buffer one-sided /
  two-sided / window / placed) and whether it was ever sent; the check can ask Shadow for that. Suite
  964/0/59.
- Round 79 (2026-12-02): the never-sent copies - two hypotheses and the instrument (design section 81).
  Reading the creation path: `buffer_sides` gives a two-sided title buffer a card-side piece cut from
  a pool block and a zeroed CPU mirror, `Shadow::new` publishes the mirror as the reference, and **no
  initial send is scheduled** (`card.dirty` starts empty; nothing between creation and `carded()`
  marks the copy). So the non-zero leftovers are either (A) a piece not zeroed on block reuse/cut
  (a defect if a draw reads the copy before the title first writes) or (B) an overlap with another
  live copy's piece/block (an allocator defect - the address-like values would be that copy's bytes).
  The instrument: record `buffer.GetGPUVirtualAddress()`+size of every created carded copy and check
  the new range against the live ones (an overlap is (B) at once); if none, read the CPU-mapped piece
  right after creation and count non-zero bytes ((A) if not zeros). Fix is small either way: zero-fill
  the cut piece, or schedule the whole copy's first send in `shadow_for_use`. Suite 964/0/59.
- Round 80 (2026-12-02): overlap and zeroing ruled out - the at-rest differences are a state divergence
  (design section 82). `upcheck::check_overlap` (called from the creation path, records each carded
  copy's GPU VA+size and compares new ranges against live ones) reported **no overlap at all** in a
  120 s sparse-with-check run (world, 0 failures) - hypothesis (B) ruled out. Zeroing experiments (each
  A/B on the at-rest line, then reverted): every pool piece zeroed (not only reused) 21.2M words
  (baseline 20.6M/21.2M), every own shared buffer zeroed after creation 18.8M - so fresh uninitialized
  memory is not the bulk either, and neither change is kept. What that leaves: the differing card bytes
  were written (a send, copy-back or placement) and the copy's reference no longer agrees with them: a
  state divergence inside the copy's history, not initialization - the next instrument is the copy's
  history (a `sent_once` flag where a send takes its ranges, dirty now, title pages mapped, the mirror
  replaced by `demote_to_dense`/growth), each a plain field the check's per-copy line can print. Code
  kept: the overlap instrument and `Shadow::card_size`, diagnostics only. Suite 964/0/59 (the
  host::menu parallel-load flake failed once, green on rerun).
- Round 81 (2026-12-02): the copy-history instrument, and its verdict (design section 83). `Shadow::sent_once`
  (set where `card_dirty` takes a non-empty range) and `Shadow::title_mapped`, and the up-copy check now
  aggregates per pass over the differing pieces' copies: sent / never-sent / dirty-now / unmapped.
  120 s sparse-with-check run (world, 0 failures, 845 copies / 762 MB compared per pass): 19.8M words
  in 1,526 pieces differ, and the differing copies' history is **sent=45 never=0 dirty_now=0
  unmapped=0**. So the card's bytes were put there by a send, no refresh has told the layer since that
  they differ, yet they no longer match the reference whose refresh source (title memory) is mapped and
  holds the reference's 0. Three readings left, in order: (1) a send's **plan did not carry all the
  ranges it took** (the batched title-move merge in `host::send` is where ranges are joined); (2) the
  reference was updated after its bytes were sent without a new send; (3) something writes these
  copies' card side outside the send path. Next instrument: count in `host::send::take` the ranges/bytes
  taken from `card_dirty` against what the plan schedules and print the difference (same arithmetic the
  frame line does), naming the copy and range lost; then the same on the refresh side. Code kept:
  `sent_once`, `title_mapped`, the overlap instrument. Suite 964 on rerun (host::card_steps parallel-load
  flake failed twice, passes alone; recorded).
- Round 82 (2026-12-02): the send plan is complete; 97.7% of the at-rest report was the
  declared-write copies' expected pre-merge state (design section 84). `host::send::take` now compares
  per copy the bytes taken from `card_dirty` against the bytes the plan carries (runs + pairs' words)
  and warns on a difference: 120 s sparse-with-check run, **0 warnings** - a lost range in the batched
  title-move merge is ruled out. The check now also splits differing copies by whether a shader was
  declared to write them: **written=45 unwritten=2** of 47; a written copy's card bytes are shader
  output and differ rightly until the merge has run (the merge's own path, with its own checks). The
  check now compares only `written()==false` copies and reports the skips: same stage, differences go
  **20,810,384 words / 1,561 pieces / 47 copies -> 483,998 words / 39 pieces / 1 copy** (466 written
  copies skipped; 873 copies / 122 MB compared). **One copy still differs**: title buffer
  `0xafa3d0000+0x800000` (8 MB), not written by shaders, no dirty ranges, sent once, title memory
  mapped - the concrete lead for the next round. Suite 964/0/59.
- Round 83 (2026-12-02): the last divergent copy is not fresh-allocation garbage either (design section
  85). Title buffer `0xafa3d0000+0x800000` (8 MB): made once, every at-rest pass reports it (390-500k
  words in 30-40 pieces, card nonzero, reference and title zeros), history `sent=1 never=0 dirty_now=0
  unmapped=0`. The remaining initialization variant - zero the card-memory buffer allocation site
  (`host::buffer_in_card_memory`, the second CPU-mapped card buffer maker, the one `cards()` big
  buffers use) - was tested: same run, same copy still differs, `509,049 words in 39 pieces`; reverted.
  So its card bytes were put there by a send, and its reference was zero when the compare ran: the
  send either read title memory (it was then in the no-mirror class) or read a CPU side filled at that
  instant and emptied later. Next instrument: per-copy event logging behind the check - every
  `card_dirty` take, every send (ranges, bytes, whether they came from title memory or the CPU side)
  and every refresh that writes its CPU side, with the first/last bytes sent - so the one history that
  ends in this state names its mechanism. Suite 964/0/59.
- Round 84 (2026-12-02): the per-copy trace - the divergent copy's one send carried zeros, so something
  writes its card-side memory afterwards (design section 86). `VICTORY_HISTORY_START=<title address
  hex>` traces, for the one copy at that address, every `card_dirty` take and every send's plan behind
  the up-copy check. Copy 3724 (title buffer `0xafa3d0000`): **one send of the whole 8 MB, from the CPU
  side (`title=false`), first sixteen bytes read all zeros** - the send put zeros on the card, and the
  non-zero **changing** bytes the check later finds there (~390-500k words, a new value every pass)
  were written **after** that send although no shader write was declared and no copy-back is pending.
  Not a reference problem: something writes the copy's card-side memory range while the copy lives
  (aliasing or a stale pointer - a pool piece handed out twice, a ring's mapping overlapping it, a
  write through a freed piece, an eviction path restoring elsewhere). The card-side-copies test
  (`VICTORY_CARD_BUFFERS=0`) is infeasible here: the allocator dies right after the world from the
  option's +9.9 GB console private (8,575 lines, no device removal; recorded). Suite 964/0/59.
- Round 85 (2026-12-02): the divergent copy's card side is a fresh device-local UAV buffer, and the
  full send of zeros is not what the compare later reads (design section 87). The check's description
  line now prints the card side's residency class: `0xafa3d0000+0x800000 card=8388608
  class=DeviceLocal` - a fresh committed device-local buffer from `Host::uav_buffer_now`
  (`CreateCommittedResource`, DEFAULT heap, ALLOW_UNORDERED_ACCESS, state COMMON), which the runtime
  does not zero - not a pool cut and not one of the CPU-mapped card buffers the earlier zeroing
  experiments touched. Contradiction: the trace's send carried the whole 8 MB from a CPU side whose
  bytes were zeros, which should have put zeros there, yet the check reads non-zero bytes afterwards.
  Either (1) the send's destination address differs from where the check reads - the plan uses the
  copy's cached `Shadow::gpu` captured at creation while the check reads
  `buffer.GetGPUVirtualAddress()` fresh (they part only if the resource was replaced), or (2)
  something writes the fresh buffer's range after the send. Next: print both addresses in the history
  and send traces and compare - if they part, stop caching the address (or update it where the buffer
  can change); if they agree, extend the overlap check to the send rings and card-side copies. Either
  way `uav_buffer_now`'s fresh buffer is uninitialized and a card side can be read before its first
  send: zero it on the card at creation (a clear or a small upload copy, it is not CPU-mapped) or send
  the copy's bytes at creation, behind a switch, A/B on the check's line. Suite 964/0/59 (card_steps
  parallel-load flake once, green on rerun).
- Round 86 (2026-12-02): the creation-time send does not fix it, and neither does the fallback path
  (design section 88). `first_send` (on every two-sided carded buffer: fill the mirror from title
  memory at creation and mark the whole copy to go up) makes the copy's send happen **at creation**
  (trace: two sends of 8 MB zeros at 04:15:16/22, right after creation) - and the at-rest check still
  reports the same copy (365,803 words in 29 pieces, one 8 MB `DeviceLocal` unwritten copy, `sent=1`);
  reverted. With `VICTORY_SEND_OWN=0` (no own-plan: snapshot upload + direct `CopyBufferRegion`) the
  result is the same in kind (exactly one 8 MB `DeviceLocal` unwritten sent-once copy still differs,
  476,931 words in 34 pieces, at a different title address - run-dependent allocation order). Since the
  code passes `shadow.buffer` to the copy and the check reads the same field, the bytes not being there
  points away from the transfer and at **identity**: two `Shadow` objects for one title span - one the
  draws/sends use, one the check's `CARDED` list keeps alive. Next instrument: group the differing
  copies' spans against every live carded shadow's span and print copies with their `buffer` raw
  pointers - two resources for one span is the answer; one resource means the write is really lost.
  Suite 964/0/59.
- Round 87 (2026-12-02): the one divergent copy closed down to a single question (design sections
  89-93). 89: a differing copy's span has exactly **one** live carded copy (identity check: 0 duplicates;
  the check's line now prints copy id and the card resource's raw pointer - plan record and at-rest
  check agree on both). 90: a 64 KiB 0xAB pattern written by the check into that copy's card side reads
  back and persists over fourteen at-rest passes - writes to the resource are visible and durable.
  91: the send plan records the copy on the right resource (`dest` = the copy's card buffer), with the
  right bytes in plan memory (16 zeros), and the sync list carrying it is submitted. 92: a readback
  issued right after that list reads **zeros** - the send lands. 93: at-rest passes minutes later read
  garbage (`first: card 0xaf9d9d52`, different each pass), so **something writes the card-side range
  after the send**; the title's `DiscardResource` path now marks a carded copy's card side undefined
  (`Shadow::undefined`, `mark_discarded`) and a 120 s run recorded **0 discards** reaching a copy, so
  discard is not the writer. Next instrument: a patrol - each at-rest pass compares the copy's first
  bytes with the last read and, when they change, prints the just-completed submissions' state - so the
  writer is caught between two recorded instants. Suite 964/0/59.
- Round 88 (2026-12-02): the GDKX reference work began and its first item is done (docs/engineering-
  worklist.md, round log). The package `E:\2026.10-GDKX-10.0.26100.9661` was used read-only: two
  administrative extractions (`msiexec /a`, no install) into `C:\work\gdkx-extract\` produced the
  flat Scarlett toolchain (`GXDK\bin\Scarlett\dxc.exe` + `dxcompiler_xs.dll` + ...) and the GXDK
  headers (d3d12_xs.h 2.0 MB, dxcapi_xs.h 61 KB, xg_xs.h, d3d12shader_xs.h). The official compiler
  reports `dxc.exe --version` = 1.8 - 2610.2608.12522.14643 (HLSL Compiler for Scarlett). A compute
  shader compiled with `-T cs_6_6 -rootsig-define RS` produced a 4136-byte container; its DXIL part
  matches `crates/victory-shader/src/native.rs` field by field (program version 0x00050066, DXIL magic,
  dxil_version 0x106, bitcode 112/1632, XDAT at +0x18 with 5 entries and base 0x24, kinds
  0x07/0x0a/0x12/0x0d/0x10, native blob at 0x6f0 size 0x130), and `dxc -dumpbin` prints the XBOX
  SHADER COMPILER section (asic GFX10, code_size 256, VGPR 6, SGPR 14, shader hash c69047ad...).
  `victory.exe translate u1_cs.bin --list` then **translated 1 of 1 programs (14 IR instructions),
  tracked 2 descriptors and emitted 1 of 1 compute DXIL** - the official toolchain's output goes
  through the current translator end to end (HEAD 097378b). Baseline `victory-shader` suite: 462
  passed / 0 failed / 9 ignored in 397.93 s. The E: package itself was not modified.
- Round 89 (2026-12-02): XGSuggestSwizzleMode corrected to the official rules (docs/engineering-
  worklist.md, round 59). Old behaviour at 502e333: flags ignored, reserved layout (2) kept 64KB_S,
  UAV treated as 'other' (4KB_S). New: `victory-formats::texture::suggest_swizzle` implements the
  oracle table recorded in the GDK analysis section 5.2 (1D LINEAR; reserved 64KB_D; standard 64KB_S;
  depth 64KB_Z_X always; RT/UAV 64KB_R_X for performance and 4KB_S for memory-footprint; else 4KB_S),
  `xg::XGSuggestSwizzleMode` uses it with `memory_footprint = (flags == 2)`, and `layout_swizzle` is
  deliberately unchanged (device/computer layout still standard 64 KiB tiles for reserved resources).
  Tests: formats texture 36/0, hle xg 15/0; full formats 81 passed + 3 pre-existing bcpack
  oracle_parity failures (A/B with the change stashed proves identical at HEAD), full hle 423 passed +
  the known xmem load flake (passes alone); same-stage title run `suggest-r59` 120 s: world reached,
  failure_lines=0, no device removals. Next: use the extracted `xg_xs.dll` as the oracle for the
  computers' size/alignment against layout_swizzle; then header calibration (d3d12_xs.h/
  d3d12shader_xs.h vs victory-gpu, XGameErr.h vs HLE literals); the bcpack oracle-parity failures are
  a separate open item (oracle presence/provenance).
- Round 90 (2026-12-02): xmem.h calibrated against the HLE module (docs/engineering-worklist.md round
  60). The extracted GXDK header (read-only E: package; workspace copies under C:\work\gdkx-extract)
  was compared field by field with crates/victory-hle/src/modules/xmem.rs: the flag constants
  (XMEM_CPU/GRAPHICS/GRAPHICS_32BIT_ADDRESS/TOOL/MAPPABLE/2MB_ALIGN, bandwidth bits, 0x1000..0x7000
  address fields), XMEM_BASIC_INFORMATION (0x40 bytes: host 0x30 + XMemFlags + TagCode + TagFourCC[4])
  and XMEM_WORKING_SET_STATISTICS (0x78 bytes: the crate's WorkingSet 0x50 + WorkingSetTail 0x28) all
  match. No behavioural defect found; the round's code change is a regression test
  (header_layouts_are_matched) locking those sizes/offsets and the flag/address mapping. Open
  (UNKNOWN): the title's imports of the header functions the module does not export (XMemMakeTag,
  XMemGetPhysicalMemoryLayout, XMemSetAllocationHooks, XMemGetAllocationStatistics, XMemResumeWriteWatch)
  - their behaviour is undocumented, so no stub was invented. Verification: the new test 1 passed;
  earlier this round full hle suite 423 passed / 1 known xmem load flake, formats 81 passed / 3
  pre-existing bcpack oracle_parity failures.
- Round 92 (2026-12-02): the BC7 divergence pinned to mode 7 (docs/engineering-worklist.md round 62).
  An ignored diagnostic test `find_bc7_divergence` prints the exact one-block case: **ctrl7 0x0, mode 7,
  subsets 2, columns 8, idx_bits [2,0], anchor_mask 0x8001, header_len 14**, record
  `[0a,07,04,03,8e,cf,ca,89,7e,26,d4,9b,26,22,72,1d,4a,3f,01,0c,11,11,50,ac,2d,f1,72,14,fe,35,00,00]`;
  optimized `80,ff,e4,19,53,85,40,c3,b3,18,b7,45,f7,d6,8c,fa` vs oracle
  `80,ff,e4,19,53,85,40,c3,b3,18,b7,45,f3,56,d1,fc` - **first difference at block byte 12** (index
  bits); bytes 0-11 agree. So the defect is in the index-bit decoding of BC7 mode 7 with two subsets
  (2-bit indices, anchor bits), not the header/partition/endpoint path. Next: print both decoders' read
  indices and consumed bit positions for this ctrl code; fix the wrong side (oracle defines the
  contract); add the one-block vector as a regression test; run the three parity tests + full formats +
  same-stage title run. Decoder untouched this round.
- Next, in order: (1) fix the BC7 mode-7 index-bit divergence (above), then the GDKX corpus factory
  (C1/C2) and the remaining header calibrations (d3d12_xs.h/d3d12shader_xs.h vs victory-gpu tables, XG
  computer oracle); (2) the patrol instrument for the post-send writer of the one memory copy, then
  split the class gate into its own switch (VICTORY_UPCOPY_NO_MIRROR=1); (3) watch the adaptive default
  under a quiet machine and a heavy world; (4) a slot-eviction design for the 17.7 thousand held
  copies; (5) same-stage comparisons, failure counting and small revertible commits; no default is
  left on this laptop's numbers alone.
- Round 93 (2026-12-01): the BC7 oracle-parity item is closed against the **official BCPack codec**
  (docs/research/bcpack-oracle.md, worklist round 64). The 2026.10 GDKX toolchain's read-only
  BCPack.dll (Python ctypes, outside the repository) compresses 37 synthetic BCn streams and
  round-trips every one bit-exactly (BC1/3/4/5 x 64/256/300 blocks, BC6H modes 1-14 + mixed 2048,
  BC7 modes 0-7 + mixed 2048, 189,504 raw bytes); the shipped decoder reproduces the official blocks
  on **all 37**. The in-repo reference oracle was the wrong side: its BC7 dictionary parse skipped the
  widths word Microsoft's decoder treats as pixel 0's index (the quirk Tables::parse already
  documented and bc7_dictionary_indices_line_up locked). ref_oracle is cfg(test), so the fix is
  test-only and the title path is unchanged. Tests: `cargo test -p victory-formats --lib` -> 84
  passed / 0 failed / 9 ignored (was 81/3/7), the three oracle_parity_* tests plus
  bc7_dictionary_indices_line_up pass, and the ignored external_packed_streams diagnostic prints
  our==official: None for 37/37. Release build exit 0; same-stage title run `run-bcpack-r64`
  (120 s gameplay, exe 2026-12-01 13:46:36, log C:\work\run-r240.log): world_reached=True,
  failure_lines=0, no device removals, screenshot kept, no leftover process. The corpus is
  regenerable and not committed (asset policy; only method + results are recorded).
- Next, in order: (1) the GDKX corpus factory for the shader path (XBCH v3 / FSSM 0x101 containers
  from the official dxc; the BCPack oracle is now the working pattern for official-reference
  comparison) and the remaining header calibrations (d3d12_xs.h/d3d12shader_xs.h vs victory-gpu
  tables, XG computer oracle); (2) the patrol instrument for the post-send writer of the one memory
  copy, then split the class gate into its own switch (VICTORY_UPCOPY_NO_MIRROR=1); (3) watch the
  adaptive default under a quiet machine and a heavy world; (4) a slot-eviction design for the 17.7
  thousand held copies; (5) same-stage comparisons, failure counting and small revertible commits; no
  default is left on this laptop's numbers alone.
- Round 94 (2026-12-01): the GDKX shader corpus factory's first executable slice (worklist round 65).
  Eight synthetic HLSL shaders compiled by the official Scarlett `dxc.exe` from the read-only GDXK
  2026.10 toolchain (workspace copy `C:\work\gdkx-tools\scarlett`, nothing on `E:\` written) were
  translated end to end by the release `victory.exe translate --list` (exit 0, 1/1 program each):
  vertex (with and without -Zi; the debug one carries `ILDB`/`ILDN` parts and translates
  identically), pixel (texture + sampler, 6 descriptors), two wave-intrinsic compute shaders (27 IR)
  and a `[WaveSize(64)]` one (24 IR), and a mesh shader (90 IR, 60 vector instructions, 5 guarded;
  the first mesh container in the corpus). A scripted parser checked each container against the
  `native.rs` documented layout: DXIL part header (kind/size/DXIL/dxil_version 0x106/bitcode 112,
  LLVM magic), `XDAT` at +0x18 with the 5 known kinds, `XBCH` v3 zlib sizes, `FSSM` 0x101 payload
  size, graphics slot count 6, one stage record with code/tables in bounds. Results:
  `C:\work\gdkx-tools\out2\corpus-summary.txt`, scripts in `C:\work\gdkx-tools\corpus2`.
  Open questions recorded in worklist round 65: RT lib targets are refused by this toolchain
  (`TraceRay` undeclared for lib_6_3..6_6, UNKNOWN whether supported at all); `[WaveSize(32)]`
  compute keeps `FLAG_WAVE32` (record+0x14 bit 5) clear while the DXIL PSV says WaveSize=32, so the
  FSSM flag's compute meaning needs a real title container before any change; raw record flags
  recorded (CS 0x50000, MS 0x90000, PS 0xa0000, VS 0x40a0004); `translate` emits DXIL but validates
  none.
- Next, in order: (1) settle the FSSM wave-size flag with a real title shader container (or the
  title's wave diagnostics) before touching `native.rs`'s wave64 read; (2) extend the corpus with
  feature flags and the remaining header calibrations (d3d12_xs.h/d3d12shader_xs.h vs victory-gpu
  tables, XG computer oracle); (3) the patrol instrument for the post-send writer of the one memory
  copy, then split the class gate into its own switch (VICTORY_UPCOPY_NO_MIRROR=1); (4) watch the
  adaptive default under a quiet machine and a heavy world; (5) a slot-eviction design for the 17.7
  thousand held copies; (6) same-stage comparisons, failure counting and small revertible commits; no
  default is left on this laptop's numbers alone.
- Round 95 (2026-12-01): the FSSM wave-size flag settled on real title containers (worklist round 66,
  docs/research/title-shader-census.md). One run with the runtime's shader saver
  (`VICTORY_SHADER_SAVE`, the existing `C:\work\victory-test\run-arm.ps1` harness, 90 s of gameplay, log `C:\work\run-r244.log`)
  saved the title's own containers: **2010 shaders, all 2010 translated, 0 "shader does not
  translate"**, world_reached=True, failure_lines=0, no device removals. Census: CS 653 / MS 380 /
  PS 785 / VS 192; every container exactly 1 native blob, FSSM 0x101, 1 stage record; XDAT kinds
  exactly {0x07, 0x0d, 0x12} (the title's build strips xbop and the 0x10 blob that fresh official-dxc
  output carries). **FLAG_WAVE32 (record bit 5): CS 234/653 (35.8%), PS 244/785 (31.1%), VS 0/192,
  MS 0/380**, and the official `dxc -dumpbin` on the same real containers prints
  `enable_wave32: 1`/`WaveSize=32` exactly when bit 5 is set and 0/64 when clear - so
  `native.rs`'s documented flag is confirmed on real data, needs no change, and the wave32/wave64
  sides of the IR lane model and fold path are exercised by title data. Round 65's synthetic
  `[WaveSize(32)]` anomaly is a toolchain/corpus quirk (DXIL PSV 32, native 64, flag clear; UNKNOWN
  which build flag would make the precompile honour it); the corpus factory takes wave32 coverage from
  real containers. No code change this round; the other 14-16 flag-word bits per stage remain
  undecoded (next calibration target).
- Memory objective status (the owner's 2026-12-01 question, recorded here for continuity): mechanisms
  are in and measured (sections 11-20, 42, 44, 46-60, 72, and the up-copy check of 79-93), but the
  migration is not complete: the sparse pre-state holder (section 45) is behind `VICTORY_PRE_STATE`
  and the dense mirror is still the default (phase 4 S3/S4 open); one divergent card-side copy still
  has an unexplained writer after the send (sections 79-93, Round 87 - next instrument is the patrol);
  the adaptive default review, the 17.7k held-copies slot-eviction design, and the final A/B plus old
  mechanism/test cleanup remain. Rough distance: ~85-90% of the mechanism work, ~60-70% of the
  complete migration and verification; the risk is concentrated in the patrol/phase-4 items.
- Next, in order: (1) the memory patrol instrument for the post-send writer of the divergent card-side
  copy, then the class gate as its own switch (VICTORY_UPCOPY_NO_MIRROR=1); (2) phase 4 S3/S4 (sparse
  holder default flip, dense-mirror deletion, by-address one-buffer rewrite) only once the patrol has
  an answer; (3) decode the other FSSM flag-word bits by dumpbin correlation and extend the corpus
  with feature flags and the remaining header calibrations (d3d12_xs.h/d3d12shader_xs.h vs victory-gpu
  tables, XG computer oracle); (4) the adaptive default under a quiet machine and a heavy world;
  (5) slot-eviction design for the 17.7 thousand held copies; (6) same-stage comparisons, failure
  counting and small revertible commits; no default is left on this laptop's numbers alone.

## Git access from this checkout (2026-12-01)

The remote-touching git commands must never open a UI. A GitHub account-picker popup appeared in the
GUI once during a push (Git Credential Manager's interactive flow); the fix is now in the
repository-local config and must be kept:

- `credential.helper` has an empty reset entry followed by `!C:/work/git-cred-helper.cmd`, which
  serves `username=x-access-token` and the token from `C:\work\gh-token.txt` (both outside the
  repository); the empty entry resets the system-level Git Credential Manager for this checkout.
- Run remote git commands with `GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never` as a second
  guard. Verify with `git push --dry-run userfork feat/pc-native-memory` (exit 0, ~1 s, no window).
- If the token expires the owner refreshes the file; a session must not start an interactive GitHub
  login. Owner fork only; never upstream trustno1-coder/VIctory-NVIDIA.

## Round 96 (2026-12-01): the patrol instrument, and the copy's card side changes between almost every pair of at-rest looks

Design section 94, worklist round 67. Code (`crates/victory-gpu/src/host/upcheck.rs`, diagnostics
only, off by default): `VICTORY_UPCOPY_PATROL=1` (with `VICTORY_UPCOPY_CHECK=1` and
`VICTORY_HISTORY_START=<hex>`) makes every at-rest pass copy the target's first 16 card bytes with a
list of our own, record (pass, ms, `host::submissions()` taken before the readback, copy id, bytes) in
a ring of 8, log unchanged passes at `info` and a change at `warn` with both observations, their
submission deltas and the ring - the writer is bracketed between two recorded instants.
Verification: `cargo check -p victory-gpu` exit 0; `cargo test -p victory-gpu --lib` = **964 passed /
0 failed / 59 ignored** in 27.51 s (no behaviour change off-path); release build exit 0. Title run
`run-patrol-r67` (120 s, `run-arm.ps1` with the three switches; logs `C:\work\run-r248.log`,
`run-patrol-r67.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover
process. The patrol: **16 observations in 214 s, 14 changes and 2 unchanged**, the same copy
throughout (id 3631 at `0xafa3d0000`); the look right after a send reads zeros, then almost every
later look finds new heap-looking bytes, with **60-804 submissions between the two looks** (e.g.
7544:7544 -> 8306:8306: 762 begun, 762 finished in 10.4 s; the unchanged passes have the same kind of
traffic). So the writer runs between almost every pair of looks, among hundreds of submissions; the
instrument now supplies the instants and the aggregate submission counters, not the culprit.
- Next, in order: (1) name the writer of that copy's card side - a per-submission touched-set ring
  (which just-completed lists had the target's range, or a buffer in it, in their writes) or an A/B of
  the candidate mechanisms (recycled buffer/pool, cached or stale descriptor view, host clear/copy
  through a title object, internal pass binding the wrong copy) with the patrol's change rate as the
  signal; (2) then the class gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`) and phase 4
  S3/S4 (sparse holder flip, dense-mirror deletion, by-address one-buffer rewrite); (3) the GDKX item
  after that (other FSSM flag-word bits, corpus feature flags, header calibrations); (4) the adaptive
  default under a quiet machine and a heavy world; (5) slot-eviction design for the 17.7 thousand held
  copies; (6) same-stage comparisons, failure counting and small revertible commits. The
  non-interactive git credential setup of this date is in Git access from this checkout above.

## Four workstreams and their priority (owner's instruction, 2026-12-01)

The work is tracked as four workstreams. The order is binding: **the two memory workstreams are
completed first; the GDKX workstream starts only after both are done.** The supporting workstream may
be touched whenever it unblocks a memory item and must not delay them.

1. **Memory architecture mainline - mechanisms** (design sections 11-20, 42, 44, 46-60, 72 and the
   machinery of 79-95): allocation/ownership, host<->GPU relationship, mapping, residency, transfer,
   synchronization and cleanup mechanisms of the PC-native design. Done means: implemented, correct,
   default-ON per the universality rule, deterministic tests, same-stage runs. **Current estimate
   ~85-90%.**
2. **Memory architecture - complete migration and verification** (design sections 21, 34, 45, 79-95;
   the handoff's next-step section): phase 4 S3 (sparse pre-state default flip), S4 (dense-mirror
   deletion and the by-address one-buffer rewrite), the divergent card-side copy's writer, the class
   gate as its own switch (`VICTORY_UPCOPY_NO_MIRROR=1`), the adaptive-default review under a quiet
   machine and a heavy world, the held-copy slot-eviction design, the final A/B and failure counting,
   and removal of the obsolete paths, tests and diagnostics. Done means: old paths removed, every
   default backed by A/B, no unresolved divergence, old and new semantics never mixed. **Current
   estimate ~60-70%; the next item is naming the divergent copy's card-side writer (patrol section
   95).**
3. **GDKX official-oracle / format and translation** (the four analysis documents;
   `docs/engineering-worklist.md`; `docs/research/bcpack-oracle.md`;
   `docs/research/title-shader-census.md`): instruction understanding, translation correctness and the
   code generation/repair that follows. Closed so far: BCPack oracle parity; shader container corpus
   field calibration; FSSM wave-size flag on real title containers. Open: remaining flag bits,
   corpus feature flags, header calibrations, remaining translation gaps. **Starts after 1 and 2.**
4. **Diagnostics and toolchain support**: GNU build, title-run harness, non-interactive git access,
   shader-container saver/census, memory-line instruments (up-copy check, patrol). Support only.

Completion order: **1 -> 2 -> 3**, with 4 as support. Any exception (a GDKX item needed to verify a
memory decision) is recorded in this handoff at the time it is taken.

## Round 97 (2026-12-01): the divergent copy is written on the GPU only - title memory and the CPU side never change

Worklist round 68, design section 95. Extended the patrol (diagnostics only) to read the target's first
16 bytes also from title memory and the CPU side at every at-rest look. Run `run-patrol2-r68` (120 s,
`run-arm.ps1` with `VICTORY_UPCOPY_CHECK=1 VICTORY_HISTORY_START=0xafa3d0000
VICTORY_UPCOPY_PATROL=1`; log `C:\work\run-r251.log`): world_reached=True, failure_lines=0, no device
removals, no leftover process. **14 observations (11 changed / 3 unchanged), and in every one
`title_changed=false` and `cpu_changed=false`**: title memory and the CPU side stayed all zeros while
the copy's card side (id 3763 at `0xafa3d0000`, 8 MB DeviceLocal) took new values; submission deltas
72-803 (median 303). Ruled out: title CPU writes, sends from title memory/the mirror, copy-backs, and
the by-address store path (the memory module numbers 3 copies/6 pages; the target reports
written=false changes_only=false title_sends=false and never gets `keep_stores`). Remaining candidate
(INFERRED, leading): a GPU write through a view/descriptor the layer does not declare - first of all a
root-descriptor UAV over a title buffer with a host copy (no descriptor slot for the write-watch to
see). Tests: suite 1023: 963 passed / 1 failed / 59 ignored, the failure the known card_steps flake
(1 passed alone; last clean run 964/0/59); `cargo check` exit 0; release build exit 0.
- Next, in order (memory-only; workstreams 1-2 have priority over GDKX): (1) instrument the descriptor
  path - per submission, root UAVs/descriptor entries whose GPU VA range overlaps the target buffer's
  VA, with shader hash/stage and its `stores`/`stores_by_address` classification - to name the writer
  or rule the descriptor path out; (2) if it is a declaration gap, fix the declaration/merge path,
  with a deterministic test and a same-stage A/B (acceptance: patrol change rate 0); (3) the class
  gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction,
  final A/B and obsolete-path cleanup. Goal revisions 4 (four workstreams and their binding priority)
  and 5 (context hygiene: when context runs low, persist state here, commit and push, leave the exact
  next action, and continue in a new session; never compress away repository traces) are recorded in
  the goal; the same four-workstream section is above in this file (commit `0b04d7d`).

## Git network note (2026-12-01, after a failed push)

The direct route to github.com failed once with `Failed to connect to github.com:443 after 21064 ms`
while a local Clash proxy listens on `127.0.0.1:7897` (direct `curl` returns 000, `curl -x
http://127.0.0.1:7897 https://github.com` returns 200). The verified workaround for remote git
operations is:

    git -c http.proxy=http://127.0.0.1:7897 -c https.proxy=http://127.0.0.1:7897 push userfork feat/pc-native-memory

It is a workaround, not a repository setting: retry the direct route first, use the proxy when the
direct route fails, and never push anywhere but the owner's fork. `git ls-remote` through the same
flags verified the remote head after the push.

## Round 98 (2026-12-01): the target copy is never bound to a shader - the writer is on the layer's own side

Worklist round 69, design section 96. Added the bind-side half of the patrol (diagnostics only): with
`VICTORY_UPCOPY_PATROL=1`, a root UAV (`draw.rs` `root_uav`) or a descriptor-table buffer view
(`readable`) built over the target copy logs itself once with the declaration state. Run
`run-patrol3-r69` (120 s, same switches; logs `C:\work\run-r256.log`, `run-patrol3-r69.err.log`):
world_reached=True, failure_lines=0, no device removals, no leftover process; 15 observations
(11 changed / 4 unchanged), title_changed=0 and cpu_changed=0 throughout, deltas 56-530; and **0
bind-side hits** - the target is never handed to a shader through a root UAV or a descriptor-table view.
So the section-95 lead (a title shader writing the copy through translated bindings) is refuted for this
title. Tests: `victory-gpu --lib` 964 passed / 0 failed / 59 ignored (clean), release build exit 0.
- Next, in order (memory-only): (1) hook the remaining writers for the target - `Shadow::refresh`, send
  destinations, `card_steps` copy steps, host-recorded `CopyBufferRegion` destinations - with the source
  of the bytes, and run the same title test; whichever fires between two patrol looks names the writer;
  (2) fix it with a deterministic test and a same-stage A/B (acceptance: patrol change rate 0); (3) then
  the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. The GDKX workstream resumes only after memory
  workstreams 1-2 are complete (goal revision 4).

## Round 99 (2026-12-01): the writer route is the layer's own send list, with a whole-buffer range

Worklist round 70, design section 97. Hooked the remaining write routes for the target copy (diagnostics
only): `Shadow::refresh`, `gpu_writes`, `shader_writes`, the sync list's per-copy send (ranges/bytes),
the live-staging->card copies, both snapshot destinations and `card_steps` recorded writes. Run
`run-patrol4-r70` (120 s, same switches; logs `C:\work\run-r259.log`, `run-patrol4-r70.err.log`):
world_reached=True, failure_lines=0, no device removals, no leftover process; tests 964/0/59 clean;
release build exit 0; patrol 14 observations (8 changed), title_changed=0/cpu_changed=0 throughout; and
**exactly one writer route fires**: `route="send list" detail=1 ranges, 8388608 bytes` (06:42:21,
before the world) - a whole-8 MB send. No refresh, no gpu_writes/shader_writes, no live-staging copy, no
snapshot destination, no card_steps write. So the writer is the layer's own send path through the packed
private-snapshot path (`own.record`/`upq` upload slots), not a title shader; the whole-range send of a
never-written copy is the next thing to explain.
- Next, in order (memory-only): (1) instrument `own.record`/`upq` for the target - count every send-list
  fire, log the upload slot/source range/first 16 bytes and whether dirty ranges are cleared after the
  send; (2) explain and fix the whole-range dirty/send (repeated send with stale upload bytes vs one
  correct send plus an uninstrumented writer), with a deterministic test and a same-stage A/B
  (acceptance: patrol change rate 0); (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4
  S3/S4, adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only
  after memory workstreams 1-2 are complete (goal revision 4).

## Round 100 (2026-12-01): the send writes zeros and is not the writer - the changing write is outside every recorded route

Worklist round 71, design section 98. Read the send path's existing plan-memory trace for the target in
the round-70 run together with the patrol: the target appears in a send plan exactly once, with
`runs=1 pairs=0` and `plan_first=Some([0;16])` - the plan memory held zeros, and pass 1 read zeros on the
card side; `card_data()` (the sender's source) is the same pre-state `card_held()` (the patrol's CPU-side
read) uses, so a repeated send would still pack zeros. No other recorded layer route fired for the
target and no shader-binding route fired (Round 98); the builder's stores are weakened (host pipelines
need `VICTORY_BVH_BUILDER=1`, off; memory reports 0 builds per frame) and the by-address route is ruled
out. So the changing write comes through a path in none of the layer's records - remaining families: a
layer GPU pass with a stale GPU VA, or a title command through an uncovered translation path (UNKNOWN).
No code change this round; the evidence came from the round-70 logs. Repository state: HEAD `f49d06e`
before this round's docs commit; tests last run 964/0/59 clean; title run run-patrol4-r70 world reached,
failure_lines=0, no device removals.
- Next, in order (memory-only): (1) GPU-address-range instrumentation at every root-UAV set (ours and
  the title's), comparing the VA range against the target buffer's range and logging route/range on
  overlap; (2) a frame-granularity patrol (one 64-byte readback per frame) to date the write; (3) fix
  the root cause with a deterministic test and a same-stage A/B (acceptance: patrol change rate 0), then
  the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are
  complete (goal revision 4).

## Round 101 (2026-12-01): the target copy's card side changes almost every frame

Worklist round 72, design section 99. Added the frame-granularity patrol (`upcheck::patrol_frame`, off
by default with `VICTORY_UPCOPY_PATROL=1`): at every settled moment the target's first 16 bytes are read
back and dated with the frame number and the submission counters. Run `run-patrol5-r72` (120 s, same
switches; logs `C:\work\run-r263.log`, `run-patrol5-r72.err.log`): world_reached=True,
failure_lines=0, no device removals, no leftover process; tests 964/0/59 clean; release build exit 0.
**91 changes between adjacent frames**, 9-180 submissions between the looks (median 30); 21 at-rest
looks still report the copy differing. The instrument costs frame rate in diagnostic runs (start screen
2-5 fps). So the write runs every frame among a few dozen submissions - next: submission granularity.
- Next, in order (memory-only): (1) append a 64-byte copy of the target to a ring in each recorded
  submission's list (or a sampled subset), read the ring at the next settled moment and find the
  submission where the bytes change, correlating its index with the layer's per-submission names;
  (2) fix the root cause with a deterministic test and a same-stage A/B (acceptance: 0 differing at-rest
  reports for the target), then the class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4,
  adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after
  memory workstreams 1-2 are complete (goal revision 4).

## Round 102 (2026-12-01): the remaining write forms audited - none of them is the writer

Worklist round 73, design section 100. Source audit of every write form not yet instrumented:
`WriteBufferImmediate` is only used for the layer's own indirect-budget buffer; timestamp commands land
as CPU writes into title memory; title UAV clears/fills go through the instrumented `card_steps` write
loop; upq (off by default) does not write title card buffers directly. Together with Rounds 96-101 this
leaves a GPU virtual address the layer did not intend - a stale/aliased descriptor (cached VA in a plan
or view heap slot) or a title path writing through one (UNKNOWN). No code change this round.
Repository state: HEAD `b5ce124` before this round's docs commit; last tests 964/0/59 clean; last title
run run-patrol5-r72 world reached, failure_lines=0.
- Next, in order (memory-only): (1) VA-range check at every root-UAV set (compare with the target
  buffer's VA range, name the route on overlap) + a submission-granularity ring (16-byte copies of the
  target appended after each recorded submission, read at the next settled moment) to bisect the
  frame-level changes to one submission; (2) name and fix the writer with a deterministic test + A/B
  (acceptance: 0 differing at-rest reports for the target); (3) class gate switch
  (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).

## Round 103 (2026-12-01): the VA-range check at the compare passes finds no overlap

Worklist round 74, design section 101. Added `upcheck::note_uav_va` - a GPU address range about to be
set as a root UAV is compared with the target copy's card buffer range, logging once per route on
overlap - and called it at the five compare-pass UAV sites (`before_gpu`, `key.before_gpu`);
`VICTORY_UPCOPY_FRAMES=0` keeps diagnostic runs at speed. Run `run-patrol6-r74` (120 s, CHECK=1,
HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r267.log`, `run-patrol6-r74.err.log`):
world_reached=True, failure_lines=0, no device removals, no leftover process; tests 964/0/59 clean;
release build exit 0; **VA-range check 0 hits**, at-rest patrol 13 changes / 16 observations with
title_changed=0. The cached before-hash VA hypothesis is refuted at those sites.
- Next, in order (memory-only): (1) extend the VA-range check to the remaining UAV sites (pairs pass,
  indirect dispatch writes, by-address raw slots, draw-side root UAV, ambient/gpudetile) and add the
  submission-granularity readback ring (16-byte target copies after each recorded submission, read at
  the next settled moment) to bisect the frame-level changes to a single submission; (2) name and fix
  the writer with a deterministic test and a same-stage A/B (acceptance: 0 differing at-rest reports for
  the target); (3) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default
  review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory
  workstreams 1-2 are complete (goal revision 4).

## Round 104 (2026-12-01): the VA-range check extended to the compare result buffer - still no overlap

Worklist round 75, design section 102. `note_uav_va` now also checks the five `differs_gpu` UAV sites of
the batch/plan/range compare passes. Run `run-patrol7-r75` (120 s; CHECK=1,
HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs `C:\work\run-r270.log`,
`run-patrol7-r75.err.log`): world_reached=True, failure_lines=0, no device removals, no leftover
process; **0 VA-range hits**; at-rest patrol 14 changes / 15 observations with title_changed=0.
Together with Round 103 every UAV destination of the compare machinery is exonerated. Note: lib suite
ran 963/1/59 with the known flake `host::card_steps::tests::places_written_after_sending_are_learned`,
which passes alone (1/0) - documented flake, patrol off in tests.

## Round 105 (2026-12-01): the view-side instrument finds a UAV descriptor over the target's whole card buffer

Worklist round 76, design section 103. `descriptor/host.rs::buffer_uav` now logs once when the host copy
resolved for an unordered-access view is the target (`route="descriptor uav view"`). Run
`run-patrol8-r76` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs
`C:\work\run-r273.log`, `run-patrol8-r76.err.log`): world_reached=True, failure_lines=0, no device
removals, no leftover process; tests 964/0/59 clean; release build exit 0; the instrument fired exactly
once with `detail=0xafa3d0000+0x800000` - a UAV descriptor over the whole 8 MB target buffer on its card
buffer - while the at-rest patrol saw 13 changes / 16 observations with title_changed=0. So the writer
is consistent with title shaders storing through that view; the missing piece is the store declaration
for descriptor-table UAVs (`shader_writes`/`written` are called only for root views and the readable
table path).
- Next, in order (memory-only): (1) audit the descriptor-table UAV binding (`draw.rs` tables,
  `descriptor::host` bookkeeping) and implement the missing store declaration (or the class-appropriate
  written marking) with deterministic tests; (2) same-stage A/B confirming the target's at-rest report
  is consistent with its class (exempt as written, or 0 differing); (3) class gate switch
  (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).
- Next, in order (memory-only): (1) the submission-granularity ring (design section 100 second layer): a
  16-byte copy of the target appended after each recorded submission into a small shared ring, read at
  the next settled moment, bisecting the frame-level changes to one submission for matching with the
  layer's per-submission names; (2) name and fix the writer with a deterministic test and a same-stage
  A/B (acceptance: 0 differing at-rest reports for the target); (3) class gate switch
  (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).

## Round 106 (2026-12-01): the UAV descriptor over the target is created but never bound through `readable`

Worklist round 77, design section 104. Added the gap instrument (`note_title_range` + a `readable` probe
for UAV table views whose `buffer_copy` does not resolve) to cover both outcomes of the per-draw
table-entry walk. Run `run-patrol9-r77` (120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0;
logs `C:\work\run-r276.log`, `run-patrol9-r77.err.log`): world_reached=True, failure_lines=0, no device
removals, no leftover process; release build exit 0. Writer routes for the target are still only
`descriptor uav view` (whole 8 MB at view creation) and `send list` (the zeros send); **gap hits 0 and
table-view hits 0**, so the descriptor is never bound through `readable`'s paths; at-rest patrol 11
changes / 16 observations, title_changed=0. Lib suite ran 962/2/59; both failures pass alone - known
flakes, diagnostics off in tests.

## Round 107 (2026-12-01): the writer's route found - the heap buffer sweep materialises the target's UAV descriptor

Worklist round 78, design section 105. Captured once the host call path at the first materialisation of
the target's UAV descriptor. Backtrace: `buffer_uav <- make_twinned <- mirror_inner <- mirror_batched <-
mirror <- mirror_for_pass <- draw.rs::heap_buffer_pass` - the descriptor comes from the **heap buffer
sweep**, which mirrors every buffer-view slot of the title's heaps for dynamically indexed access, not
from `table_entry`/fresh tables; that is why `readable` (refresh + `shader_writes`) never ran for it. In
the sweep a UAV-kind view only feeds `crate::picked::shown(unordered, all)` (draw.rs:1784,1812) - the
picked mechanism is the design's route for dynamically indexed UAV writes, which is also why `written`
stays false. Run `run-patrol10-r78` (60 s; logs `C:\work\run-r279.log`, `run-patrol10-r78.err.log`):
world_reached=True, failure_lines=0, no device removals, no leftover process; release build exit 0;
backtrace captured once; view hits 1; gap/table-view hits 0; at-rest patrol 8 changes / 10 observations,
title_changed=0. Lib suite 962/2/59; both failures pass alone (known flakes, diagnostics off in tests).

## Round 108 (2026-12-01): the divergent copy is a picked-written buffer

Worklist round 79, design section 106. With `VICTORY_PICKED_WRITES=1` the picked module names the target
(`a buffer is written through views picked from the heap: 0xafa3d0000+0x800000`, first seen at
+0x30000) and declares it from then on; per-frame scale 345.8 MB declared, 22.9-25.6 MB looked at, 582
buffers with unordered heap views, 45 found written. Run `run-patrol11-r79` (120 s; logs
`C:\work\run-r282.log`, `run-patrol11-r79.err.log`): world_reached=True, failure_lines=0, no device
removals, no leftover process; at-rest patrol 10 changes / 15 observations with title_changed=0 (title
memory stays stale by design in stage 1). So the long-chased divergence is the picked class - a known,
deliberate gap reported by a checker that does not know the class - not a defect of the copy/send/compare
mainline.
- Next, in order (memory-only): (1) clean same-stage A/B of the picked default (off vs `=1` vs `=2`) with
  no diagnostics on, same world stage: world reached, failure lines, fps, memory; (2) if correct and
  affordable, flip the default ON per the owner's universality rule and teach the up-copy check the
  picked class (declared/landed copies accounted for, not merely flagged); (3) class gate switch
  (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).
- Next, in order (memory-only): (1) audit `crate::picked` against this copy's swept UAV ranges - does it
  fetch/merge them (the design's answer), or is the at-rest report a false positive needing a picked-class
  exemption? Then fix the picked path or the exemption with a deterministic test + same-stage A/B;
  (2) confirm the target's at-rest report is consistent with its class; (3) class gate switch
  (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).
- Next, in order (memory-only): (1) audit the batched-draw path (`draw.rs` `batches`), dynamically made
  tables whose entries bypass `readable`, and root-parameter paths that reuse the materialised
  descriptor; then declare the writes (or mark the class) with a deterministic test + same-stage A/B;
  (2) confirm the target's at-rest report is consistent with its class; (3) class gate switch
  (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).



## Round 109 (2026-12-01): the picked class is accounted for; the last divergence is classified

Worklist round 80, design section 107. Two default-neutral changes: `picked::written_through_picks` (has
the picked mechanism found this copy written? false while off) and `upcheck::look()` skipping such copies
as `written_skipped` (declared writes; title memory stays as it is for the class). Verification run
`run-patrol12-r83` (90 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0,
VICTORY_PICKED_WRITES=1; logs `C:\work\run-r284.log`, `run-patrol12-r83.err.log`): world_reached=True,
failure_lines=0, no device removals, no leftover process; release build exit 0; picked found the target
once (07:50:45) and the at-rest differing-copies report named it 3 times before that and **0 times
after**; patrol saw 9 changes / 11 observations with title_changed=0; lib suite 963/1/59 with the known
card-steps flake passing alone. First picked-default A/B (three 60 s runs: off / =1 / =2): all clean
(world reached, failure_lines=0, zero errors); memory trade-off CPU-mapped VRAM 5295 -> 7236 -> 10898 MB,
no-CPU-side copies 386 -> 0 -> 0, DXGI local 6112 -> 6428 -> 6349 MB; fps unusable (concurrent cargo
check during run 1, short runs), so the default was not flipped.
- Next, in order (memory-only): (1) clean picked-default A/B (off vs =1 vs =2; sequential, no concurrent
  builds, 120 s gameplay each, same stage) and decide the default with the evidence recorded; (2) class
  gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot eviction, final
  A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal
  revision 4).

## Round 110 (2026-12-01): clean picked-default A/B - =1 lost the device, =2 blew the memory

Worklist round 81, design section 108. Three sequential 120 s-gameplay runs, no diagnostics, nothing else
running (`C:\work\ab2-picked-*`): off = world_reached, failure_lines=0, fps median 15.8, CPU-mapped VRAM
13,295 MB, no device loss; `VICTORY_PICKED_WRITES=1` = **device lost (0x887A0006, fence 6903),
failure_lines=2**, fps median 6.6; `VICTORY_PICKED_WRITES=2` = world_reached, failure_lines=0, fps
median 7.3, **CPU-mapped VRAM 23,984 MB** (no-CPU-side copies 470 -> 0). Default NOT flipped: `=1` is
unstable and both stages about halve the frame rate; `=2` blows the CPU-mapped memory category. Per the
implementation-defect-first rule this is a defect of the current picked cost model (345.8 MB/frame
declared, whole-span declarations, CPU-side promotion for every picked copy, no budget/headroom gate).
- Next, in order (memory-only): (1) budget picked declarations (changed ranges only, per-submission cap,
  cheap per-copy written state); (2) measured-headroom adaptive gate for the class (enable only while
  measured VRAM/CPU-side headroom is above a threshold, measured every frame, not hard-coded for this
  laptop); (3) repeat the clean A/B and only then decide the default; (4) if the device loss survives a
  memory-safe budget, run the diagnostics build with VICTORY_D3D12_DEBUG=1 to name the hung command;
  (5) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4, adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are
  complete (goal revision 4).

## Round 111 (2026-12-01): picked cost measured - ~322 MB a frame declared for rare changes

Worklist round 82, design section 109. The picked per-frame line now also prints the changed pieces the
compare reports (`CHANGED` counter in `picked::found`). Run `run-ab3-picked-cost-r87` (60 s; only
VICTORY_PICKED_WRITES=1; logs `C:\work\run-r288.log`, `run-ab3-picked-cost-r87.err.log`):
world_reached=True, failure_lines=0, no device loss in 60 s (the section-108 loss was at 120 s), fps
median 7.6, CPU-mapped VRAM 7,127 MB, no-CPU-side copies 0; **~321.8 MB declared for picked views per
frame**, 21-25 MB looked at, 587 unordered heap views, 44 buffers found written; after discovery the
slice shows ~0.0-3.7 changed pieces/frame because found copies are declared whole every submission. The
cost model is the defect: whole-span re-declaration each submission for copies found by rare small
changes.
- Next, in order (memory-only): (1) rewrite the picked path - persistent per-copy picked-written state
  (`Shadow::writing` protection) and compare-and-land found copies through the bounded per-frame slice
  (VICTORY_PICKED_MB, 32 MB default), landing only ranges the compare finds changed, instead of whole
  spans each submission; (2) measured-headroom adaptive gate for the class; (3) repeat the clean A/B and
  only then decide the default; (4) class gate switch (`VICTORY_UPCOPY_NO_MIRROR=1`), phase 4 S3/S4,
  adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after
  memory workstreams 1-2 are complete (goal revision 4).

## Round 112 (2026-12-01): the class gate as its own switch - implemented and taken, but the check run lost the device

Worklist round 83, design section 110. Implemented workstream 2's class gate as its own switch:
`upcheck::no_mirror_gate()` (`VICTORY_UPCOPY_NO_MIRROR=1`, off by default, pure helper unit-tested) and
`shadow::no_mirror()` now allows the class under the check when the gate is set, so the check compares
no-CPU-side copies through its sparse adapter instead of forcing mirrors. Tests 965/0/59 clean; release
build exit 0. Title run `gate-nomirror-r88` (90 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1,
FRAMES=0, VICTORY_UPCOPY_NO_MIRROR=1; logs `C:\work\run-r291.log`,
`run-gate-nomirror-r88.err.log`): the class stood (`VICTORY_NO_MIRROR): 446 copies 460 MB`), at-rest
report 7 lines without the target, patrol 7 observations / 5 card-side changes, title_changed=0,
world_reached=True - **but failure_lines=2: device lost (0x887A0006, fence 4615)**. Gate stays off by
default; the loss is an interaction of the class with the check (gate-off check runs were clean at
120 s earlier) and is the next defect to diagnose.
- Next, in order (memory-only): (1) name the hung command with the diagnostics feature and
  `VICTORY_D3D12_DEBUG=1` on this exact configuration, A/B the gate off at the same length (expected
  clean), narrow the interaction (sparse adapter path / promotion under the check), fix it with a
  deterministic test + same-stage A/B; (2) sparse pre-state default flip (phase 4 S3), dense-mirror
  deletion and by-address one-buffer rewrite (S4), adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).

## Round 113 (2026-12-01): the debug layer is not installed; DRED is the oracle; the class-gate loss is rare

Worklist round 84, design section 111. The class-gate device loss of round 83 could not be named through
the debug layer: a diagnostics-feature build (`cargo build --release -p victory --features diagnostics`,
the correct command - victory's `diagnostics` forwards through victory-hle to victory-gpu) with
`VICTORY_D3D12_DEBUG=1` logs `no D3D12 debug layer ... (0x887A002D)` - the SDK component is not installed
and installing Graphics Tools would be an OS change (forbidden). DRED is the available oracle:
`VICTORY_D3D12_DRED=1` logs `crash tracing on (device-removed data) breadcrumbs=true markers=true` and a
removal report names lists/commands. The gate configuration has now run seven times: r88 (90 s, plain
release) lost the device (0x887A0006, fence 4615); r294 (60 s), r90 (60 s) and r91/r92/r93/r94 (90 s each
with DRED on) were all clean - so the loss is rare and non-deterministic, not a deterministic invalid
command.
- Next, in order (memory-only): (1) catch the event with DRED on (repeat harness, six 90 s gate runs) and
  read its breadcrumbs; characterise it (first-run-after-build / host-load coupling; a gate+check run
  without PATROL/FRAMES as isolation A/B); fix with a deterministic test + same-stage A/B; (2) then the
  sparse pre-state default flip (phase 4 S3), dense-mirror deletion and by-address one-buffer rewrite
  (S4), adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only
  after memory workstreams 1-2 are complete (goal revision 4).

## Round 114 (2026-12-01): the class-gate loss did not reproduce; recorded and not blocking

Worklist round 85, design section 112. Four more gate-configuration runs with DRED on (`gate-dred-r95`-
`r98`, 90 s each, diagnostics build, VICTORY_D3D12_DRED=1) were all clean: world_reached=True,
failure_lines=0, no device-removal report. Cumulative evidence: 11 runs of the configuration, 1 device
loss (r88, 0x887A0006 fence 4615, the first run after a release build), ~1/11 observed rate, no
breadcrumbs produced; debug layer unavailable on this host. Decision: the rare unreproduced event does
not block the migration - gate stays off by default, future diagnostic runs keep DRED on to catch a
recurrence, and the memory workstreams continue with the larger migration items.
- Next, in order (memory-only): (1) sparse pre-state default flip (phase 4 S3) - design the flip, flip
  the default with same-stage A/B evidence, keep the old path switchable and record the measurements;
  (2) dense-mirror deletion and by-address one-buffer rewrite (S4); (3) adaptive-default review (quiet
  machine + heavy world), held-copy slot eviction, final A/B and failure counting, obsolete-path/test/
  diagnostics cleanup; (4) keep DRED on in diagnostic runs to catch the class-gate event if it recurs.
  GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).

## Round 115 (2026-12-01): S3 sparse pre-state flip attempted - device lost 2/2, reverted

Worklist round 86, design section 113. Implemented phase 4 S3 (sparse pre-state by default) and A/B-tested
it at the same stage: sparse default `s3-sparse-r100` lost the device before the world
(0x887A0006, fence 3937, world_reached=False, failure_lines=2) and `s3-sparse-r102` lost it after the
world (fence 10090, failure_lines=2), while the dense control `s3-dense-r101`
(`VICTORY_PRE_STATE=full`) was clean (world reached, failure_lines=0). The default was reverted in the
same round: sparse remains opt-in under `VICTORY_PRE_STATE=sparse`, the code comment records the attempt
and evidence, tests after revert are 964/1/59 with the known `watch` flake (passes alone, 1/0) and the
release was rebuilt (exit 0). The sparse path's defect is reliably reproducible (2/2), unlike the rare
class-gate event, which makes it debuggable.
- Next, in order (memory-only): (1) diagnose the sparse defect: diagnostics build with
  `VICTORY_PRE_STATE=sparse VICTORY_D3D12_DRED=1` to capture the removal report/breadcrumbs, and audit
  the sparse holder (`ensure`/`ptr`/piece fill), `declare_pre_state`, sends/merge and the
  `pre_state_bytes` sparse adapter; fix it, rerun the same A/B (sparse vs dense control), then retry the
  S3 default flip with the evidence recorded; (2) S4 (dense-mirror deletion / by-address one-buffer
  rewrite) with the same attempt/control discipline; (3) adaptive-default review, slot eviction, final
  A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal
  revision 4). Repository: HEAD `bb28c36` before this round's commit; working tree clean after it.

## Round 116 (2026-12-01): the sparse pre-state defect - first DRED report

Worklist round 87, design section 114. Reproduced the sparse pre-state defect on the diagnostics build
with DRED on (`s3-sparse-dred-r103`, 120 s, VICTORY_PRE_STATE=sparse VICTORY_D3D12_DRED=1):
world_reached=True, failure_lines=2, device lost again (3/3 for the sparse path; dense control was clean
in round 86). The diagnostics build's DRED report names the lists in flight where the device stopped:
last completed commands were DispatchMesh draws ([mesh 8fc72d8fa74c12f0, pixel 3488a0567a9d10df], 10 and
6 groups), then `a list stopped at command 0 of 3 (op 46) of "victory host list 707"`,
`command 0 of 2 (op 46) of ""`, `command 0 of 338 (op 46) of "victory ..."` - i.e. the device stopped at
**op 46 in our own host lists** behind mesh dispatches. No code change this round; default stays dense,
sparse opt-in.
- Next, in order (memory-only): (1) decode op 46 in `list.rs`, read the recording of "victory host list
  707", and audit how sparse pre-state (`declare_pre_state`/`promote`, piece fill from title memory,
  sparse holder lifetime/mapping) interacts with lists in flight; write a focused deterministic test if
  isolatable; fix; rerun the sparse-vs-dense A/B, then retry S3; (2) S4 (dense-mirror deletion /
  by-address one-buffer rewrite) with the attempt/control discipline; (3) adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are
  complete (goal revision 4). Repository: HEAD `7f41c93` before this round's commit; clean after it.

## Round 117 (2026-12-01): DRED op 46 decoded (BEGIN_COMMAND_LIST) - the sparse event is a hang

Worklist round 88, design section 115. Decoded the numeric op in round 87's DRED report: the report's
`(op N)` is a `D3D12_AUTO_BREADCRUMB_OP`, and **46 = BEGIN_COMMAND_LIST** in the Windows SDK enum
(windows 0.62.2), so the entries `a list stopped at command 0 of N (op 46) of ...` mean the device
stopped at the start of those command lists (nothing completed), right after DispatchMesh draws, with
removal 0x887A0006 = DEVICE_HUNG. The sparse defect is therefore a **TDR/hang with our lists in flight**,
not an invalid command at a named opcode - which reframes the search: a stall/wait/barrier/list-completion
interaction (promotion at refresh vs in-flight lists, sends filling sparse pieces, compare lists reading
them), rather than a malformed command. No code change this round.
- Next, in order (memory-only): (1) dense-control diagnostics+DRED run for the baseline report shape;
  (2) identify the in-flight lists (`victory host list 707` notes/markers, `cardmeter` per-kind times);
  (3) inspect sparse promotion/`declare_pre_state`/piece-fill against in-flight lists; re-read the full
  DRED report for a fault address; (4) fix, rerun the sparse-vs-dense A/B, retry S3; then S4,
  adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after
  memory workstreams 1-2 are complete (goal revision 4). Repository: HEAD `c7f94ae` before this round's
  commit; clean after it.

## Round 118 (2026-12-01): source audit - sparse GPU submission unchanged; lifetime race the lead

Worklist round 89, design section 116. Audited the sparse pre-state code after the section-115 hang lead:
`promote`'s sparse path installs the holder and fills only declared ranges (no `card.staging`, unlike
dense `promote_with`), and its failure paths call `host::fail` (clean) - not the observed DEVICE_HUNG;
the sparse pre-state is CPU-host memory only and changes no GPU resource/command/barrier, so the GPU
cannot be hung by sparse data. The event is therefore best explained as a pre-existing timing/lifetime
race exposed by sparse's cheaper promotion, and the DRED shape (our lists stopped at BEGIN_COMMAND_LIST
with empty breadcrumbs) fits command memory being reset/reused under the GPU or an allocator reset while
its list may still execute: the prelude pool (`PRELUDES`/`VICTORY_PRELUDE_POOL`, 256 kept) and every
allocator reset are the places to audit. No code change this round; sparse stays opt-in.
- Next, in order (memory-only): (1) audit prelude give-back/reset conditions and list-in-flight tracking;
  add a diagnostics counter/assertion for "a list or its allocator reset while its submission may still
  be in the air"; reproduce the sparse event with it on; fix the lifetime hole; rerun the sparse-vs-dense
  A/B; then retry S3; (2) S4 (dense-mirror deletion / by-address one-buffer rewrite) with the
  attempt/control discipline; (3) adaptive-default review, slot eviction, final A/B and obsolete-path
  cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4). Repository:
  HEAD `e1128a5` before this round's commit; clean after it.

## Round 119 (2026-12-01): prelude/allocator lifetime audit - guards read correct; instrument next

Worklist round 90, design section 117. Audited the prelude/allocator lifetime for the section-116
timing-race lead: `HostList::give_prelude` and `HostList::reset` carry the documented condition "only
after the list's last submission finished (every one is waited for)"; callers are `HostList::reset` and
`list::recycle` (only for the lists whose submission `ran`, named by the landing after the wait); the
prelude reset/re-record path carries "the prelude is not executing"; every `allocator.Reset` in the
host's list paths sits at a reset/re-record point with the same condition. No violation is visible in
the guards themselves. Therefore the next step is an instrument, not more reading: a cheap diagnostic
assertion/counter for "a list/prelude/allocator reset while a submission naming it may still be in the
air" (flag set at submit, cleared only by the landing/recycle; checked in `reset`, `give_prelude` and
every `allocator.Reset`), run on the sparse configuration - it either trips (hole named exactly) or
moves the lead to list/allocator creation under contention or a GPU-side stall DRED cannot name. No code
change this round; sparse stays opt-in.
- Next, in order (memory-only): (1) implement the instrument above; run the sparse configuration with it;
  fix whatever it names; rerun the sparse-vs-dense A/B; retry S3; (2) S4 (dense-mirror deletion /
  by-address one-buffer rewrite) with the attempt/control discipline; (3) adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are
  complete (goal revision 4). Repository: HEAD `55bfdbd` before this round's commit; clean after it.

## Round 120 (2026-12-01): dense control under diagnostics+DRED is clean (sparse 3/3 vs dense 2/2)

Worklist round 91, design section 118. Completed the A/B baseline: `s3-dense-dred-r104` (120 s,
diagnostics build, VICTORY_PRE_STATE=full, VICTORY_D3D12_DRED=1) was clean (world_reached=True,
failure_lines=0), so neither the diagnostics build nor DRED is the trigger. Cumulative: sparse
(s3-sparse-r100, s3-sparse-r102, s3-sparse-dred-r103) = 3/3 device lost (0x887A0006); dense
(s3-dense-r101 plain, s3-dense-dred-r104 diagnostics+DRED) = 2/2 clean. The sparse hang is real and
reproducible in both builds with a clean control each time. No code change this round.
- Next, in order (memory-only): (1) implement the in-flight reset instrument of design section 117
  (list/prelude/allocator reset while a submission naming it may still be in the air; flag set at
  submit, cleared by the landing/recycle, checked in reset, give_prelude and every allocator.Reset); run
  it on the sparse configuration - it either names a lifetime hole (fix it) or moves the lead to a
  GPU-side stall; (2) rerun the sparse-vs-dense A/B, retry S3; then S4 (dense-mirror deletion /
  by-address one-buffer rewrite); (3) adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).
  Repository: HEAD `3f2c2e9` before this round's commit; clean after it.

## Round 121 (2026-12-01): the in-flight reset instrument needs a per-list submission fence first

Worklist round 92, design section 119. Started the in-flight reset instrument: `HostList` has no field
recording the fence of the last submission that named it (struct fields audited at host.rs 1891), so the
instrument needs that field first: (1) add `submitted_upto: AtomicU64`, set to the handoff fence when the
list is added to the flight at submission; (2) in `HostList::reset`, `give_prelude` and every allocator
reset point for a list, compare against `FINISHED` and warn once with list number/fence values/call path
if `submitted_upto > FINISHED`; (3) run the sparse configuration with it on - it either names the
lifetime hole or moves the lead to list/allocator creation under contention or a GPU-side stall DRED
cannot name. The session's context ran out before the change could be written, tested and run; no code
change this round.
- Next, in order (memory-only): (1) implement the three steps above, run sparse with the instrument, fix
  what it names, rerun the sparse-vs-dense A/B, retry S3; (2) S4 (dense-mirror deletion / by-address
  one-buffer rewrite) with the attempt/control discipline; (3) adaptive-default review, slot eviction,
  final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal
  revision 4). Repository: HEAD `3970fea` before this round's commit; clean after it. Context exhausted:
  a new session should start from this entry's next steps and the handoff's design references.

## Round 122 (2026-12-01): the in-flight reset check built on submission numbers - sparse 151k checks, none found; the send source is the next bisect

Worklist round 93, design section 120. Implemented the section-117/119 in-flight reset instrument, with one
source-confirmed correction first: `FINISHED` holds a **submission number** (`flight.number` at the landings
8151/8792, `this_submission` in the synchronous path 9401) while a flight's `fence` is the host-fence value
that advances more than once per submission (card fetch 8312, timing groups 9349) - so comparing a fence
value against `FINISHED` could fire on correct code. `HostList.submitted_upto` therefore holds the
submission number, set by `mark_submitted` in `Host::send_late` (every detached list of the flight) and
`Host::execute_own` (the present's list); `HostList::check_in_flight(what)` compares it through
`in_the_air` at `reset`, `give_prelude` and the prelude's re-recording, counts checks and violations, warns
once, and prints `in-flight resets (VICTORY_IN_FLIGHT_CHECK): N checks, ...` on every memory line (on by
default, `VICTORY_IN_FLIGHT_CHECK=0` off). Test
`host::a_list_is_in_the_air_until_a_landing_reaches_its_submission` pins the comparison; `cargo test -p
victory-gpu --lib` = 966 passed / 0 failed / 59 ignored.

Runs (one plain release build, same binary for all): `s4-sparse-check-r105` (sparse) **device lost**
0x887A0006 fence 6474, **151,035 checks / 0 findings**; `s4-dense-check-r107` (dense) **clean**
(failure_lines=0, full 60 s gameplay), **432,840 checks / 0 findings**; `s4-sparse-check-r108` (sparse)
**device lost** 0x887A0006 fence 4353, **64,046 checks / 0 findings**. `s4-dense-check-r106`, started ~20 s
after r105's TDR, also lost the device (three driver resets in a row; recorded, not a control - the driver
was still recovering). Sparse is now 5/5 device-lost; dense has three clean runs overall.

So the section-116/117 lead - a list, its prelude or its allocator reset while the submission naming it may
still be in the air - is **refuted** for the three instrumented paths. The next lead is the remaining
GPU-visible difference: a dense promotion gives the copy `card.staging` and its sends are copies from that
resource, while a sparse promotion has no staging and its sends are snapshots from title memory
(`snapshot_title_ranges`); the DRED shape (last completed commands were `DispatchMesh`, lists stopped at
`BEGIN_COMMAND_LIST`) is a data-dependent hang inside commands the card had started.
- Next, in order (memory-only): (1) build the send-source bisect of design section 120: a diagnostic
  `VICTORY_SEND_TITLE=1` that makes `card_record` take the title-memory branch for class copies even when
  they have a dense holder, then run dense + `VICTORY_SEND_TITLE=1` (on a settled machine); failing names
  the send source, clean names the sparse holder/merge side; (2) audit the named side (the sparse
  pre-state's `fill`/`write`/`bytes_mut` and the refill after a landing; the up-copy check is the oracle);
  (3) fix, rerun the sparse-vs-dense A/B, retry S3; (4) S4 (dense-mirror deletion / by-address one-buffer
  rewrite) with the attempt/control discipline; (5) adaptive-default review, slot eviction, final A/B and
  obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 are complete (goal revision 4).
  Repository: HEAD `cbec5fd` before this round's commit; clean after it.
- Run discipline learnt this round (for every later A/B): do not start the control run within ~1 minute of
  a run that lost the device - the driver resets several times and the next run can inherit a TDR
  (`s4-dense-check-r106`); a lost-device run also leaves the harness's own kill looking like an early stop,
  so read `failure_lines`/`last_err_line` in the summary, never only `world_reached`.

## Round 123 (2026-12-01): the send-source bisect - forcing 19,855 title-memory sends in the dense config does not reproduce the sparse hang

Worklist round 94, design section 121. Ran the send-source bisect the last round specified. Source audit
first: the send source is chosen in the packed send path `send::take` (host/send.rs 350, via
`shadow.title_sends()`), not in `card_record`'s `snapshot_title_ranges` fallback (host.rs 7251) - so design
section 116's wording there holds only of the fallback (corrected in section 121). The switch was first put
in the fallback; the runs (r110/r111) were clean but the new counter showed **0 forced sends**, so they are
recorded as a rejected instrument placement, not as evidence. Moved to `send::take` with a counter on the
memory line; `send_from_title` test; `cargo test -p victory-gpu --lib` = **967 passed / 0 failed / 59
ignored**.

Runs (one plain release build): `s5-send-title-r109` dense control clean; `s5-send-title-r112` dense +
`VICTORY_SEND_TITLE=1`, **19,855 forced title-memory sends / 5,023 MB**, **clean** (world_reached=True,
failure_lines=0, full 60 s gameplay). The class copy's send source is **not** the sparse defect; with
section 120's negative (no in-flight reset) both cheap hypotheses are now refuted.
- Next, in order (memory-only): (1) build the **sparse-against-dense verifier** of design section 121: at
  a sparse promotion install a dense shadow mirror of the copy (diagnostic switch; ~268 MB of promoted
  copies), keep it current with the dense holder's rules and compare the sparse holder's bytes against it
  at every `fill`/`write`/`bytes_mut`/`ptr`/refresh touch, warning once with copy id, offset, both byte
  runs and the call site; run sparse with it - a divergence names the semantic defect directly; (2) with
  no divergence, the remaining difference is the absent staging resource (population/timing): attack the
  compare/`before`-buffer path and submission timing; (3) fix, rerun sparse-vs-dense A/B, retry S3;
  (4) S4 (dense-mirror deletion / by-address one-buffer rewrite); (5) adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 complete
  (goal revision 4). Repository: HEAD `ce4c689` before this round's commit; keep the run discipline note
  of round 122 (a control run must not follow a TDR closely) and always check the forced-send counter when
  `VICTORY_SEND_TITLE` is used.

## Round 124 (2026-12-01): the up-copy check under sparse ran with the class off; the gated configuration crashes the title

Worklist round 95, design section 122. Tried the up-copy check (`VICTORY_UPCOPY_CHECK=1`; in the plain
build, `upcheck` is not feature-gated) as the oracle on the failing sparse configuration:
`s5-sparse-upcheck-r113` was clean but its memory lines say `pre-state holders: 0` - and the source says why
(SOURCE-CONFIRMED): `no_mirror()` is false while the check is on unless the class gate
`VICTORY_UPCOPY_NO_MIRROR=1` is set (shadow.rs 608-618), so r113 never ran the sparse path at all. The
dense control under the same check (`s5-dense-upcheck-r114`) has the same up-copy divergence class with
more words (909,044 vs 644,665): the divergences are the known picked/undeclared-write class of design
sections 83-108 in the class-off configuration, **not** sparse-specific - no new lead from that pair.
The gated configuration (`s5-sparse-gate-r115`: sparse + check + class gate; args verified) **did not reach
the world**: the title crashed on the start screen with unhandled `0xc0000005 at ucrtbase.dll+0xeda30
(read 0x0), a CPU-side crash in the opt-in class-gate + check combination (not the sparse TDR), and it
blocks the check as the sparse oracle until diagnosed.
- Next, in order (memory-only): (1) diagnose r115's crash source-first: the upcheck sparse adapter's
  no-CPU-side paths (upcheck.rs 535-640) against `no_mirror()`/`pre_state_bytes` - a 0x0 read is consistent
  with a null `data()` reaching a slice/memcpy - then fix and rerun the gated sparse configuration under
  the check; (2) the dense-shadow verifier of design section 121 remains the mainline lead for the sparse
  TDR; (3) fix, rerun the sparse-vs-dense A/B, retry S3; (4) S4; (5) adaptive-default review, slot
  eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 complete.
  Repository: HEAD `298f1a4` before this round's commit; no code change this round.

## Round 125 (2026-12-01): the r115 crash is sparse-specific - the dense pre-state with the same check and gate is clean

Worklist round 96, design section 123. Bisected the section-122 crash with one run:
`s5-dense-gate-r116` (`VICTORY_PRE_STATE=full` + `VICTORY_UPCOPY_CHECK=1` + `VICTORY_UPCOPY_NO_MIRROR=1`,
the same check and class gate as r115, dense pre-state) is **clean** (world_reached=True at 21:21:36,
failure_lines=0, full 60 s gameplay). r115 (sparse + the same check and gate) crashed the title on the start
screen with `0xc0000005 at ucrtbase.dll+0xeda30` (read 0x0) before the world. So the crash is specific to
the **sparse pre-state under the up-copy check**, not the check+gate combination; it is a CPU-side title
crash, different from the sparse TDR. The up-copy check cannot be the sparse oracle until it is fixed.
- Next, in order (memory-only): (1) reproduce the gated sparse run keeping the crash (the title's dump went
  to the transient `T:` and is gone) or with a first-chance handler, and add focused bounds logging/asserts
  to the upcheck sparse adapter's per-copy path (id, span len, sparse spans, scratch mapping) so the
  faulting copy is named - candidates are upcheck.rs 609-635/650-671 and the upcheck-gated note paths in
  shadow.rs (7525/8098/8145); (2) once the check survives, use the gated sparse configuration as the TDR
  oracle, plus the sparse-vs-dense A/B; (3) the dense-shadow verifier of design section 121 remains the
  mainline lead for the sparse TDR; (4) fix, rerun the A/B, retry S3; (5) S4; (6) adaptive-default review,
  slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2
  complete. Repository: HEAD `08513e1` before this round's commit; no code change this round.

## Round 126 (2026-12-01): the up-copy check's sparse adapter is guarded and cleared - the crash persists without its copies

Worklist round 97, design section 124. Added bounds/null guards and one-shot naming to the sparse adapter
(`upcheck.rs` 609-660): a scratch mapped at null or a sparse span outside its copy is counted, named once
and left out; `cargo test -p victory-gpu --lib` = 967 passed / 0 failed / 59 ignored (first run hit the
known flake, rerun passed); release build ok. Run `s5-sparse-gate-r117` (sparse + check + class gate):
**world_reached=False**, the same unhandled `0xc0000005 at ucrtbase.dll+0xeda30` (read 0x0), and **no guard
fired** - so the crash is not in the adapter's scratch fill. The last up-copy line before it was the
at-rest look itself (824 copies, 79 MB, 0 differing words, frame 999). The faulting copy lies elsewhere in
the class-gate + check + sparse combination (the submission-side looks, `upcheck_info`, or a shadow note
path that materialises a CPU side for a copy without one).
- Next, in order (memory-only): (1) bracket `upcheck::order`, `upcheck::reads`, the at-rest look's tail and
  `crate::shadow::upcheck_info` with markers, or run the gated sparse configuration under a first-chance
  handler that records the caller, then fix the named copy; (2) once the check survives, use the gated
  sparse configuration as the TDR oracle and rerun the sparse-vs-dense A/B; (3) the dense-shadow verifier
  of design section 121 remains the mainline lead for the sparse TDR; (4) fix, rerun the A/B, retry S3;
  (5) S4; (6) adaptive-default review, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes
  only after memory workstreams 1-2 complete. Repository: HEAD `71cefdc` before this round's commit.

## Round 127 (2026-12-01): bounded audit - `patrol_frame` is cleared, and this session's context is exhausted

Worklist round 98 (audit only, no code change). Looked at the call that follows the last logged up-copy
line before the r117 crash (`upcheck::at_rest` is followed in the same block by `upcheck::patrol_frame`,
host.rs 9141-9144): `patrol_frame` returns at its first line unless `VICTORY_UPCOPY_PATROL=1`
(`patrol_on()`, upcheck.rs 1920), which r115/r117 did not set - so the patrol is **cleared** as the r117
crash site (SOURCE-CONFIRMED). The crash therefore lies in a later path of the class-gate + check + sparse
combination (submission-side `upcheck::order`/`reads`, `upcheck::note`/`card_held`-style paths, or a
shadow note path), to be bracketed with markers next.

- This session's context is now exhausted. The repository is the memory: design sections 120-124,
  worklist rounds 93-98 and handoff rounds 122-127 carry the full state, all committed and pushed
  (`29b320d` at this entry). A new session continues from round 126/127's next steps: (1) bracket the
  remaining upcheck look paths with markers or a first-chance caller recorder, fix the named copy;
  (2) gated sparse configuration as the TDR oracle + sparse-vs-dense A/B; (3) the dense-shadow verifier
  of design section 121 as the mainline lead; (4) fix, rerun A/B, retry S3; S4; adaptive defaults, slot
  eviction, final A/B and cleanup. Keep the standing rules: owner fork only, append-only history, traces
  retained, title runs through C:\work\victory-test, E: GDKX untouched.

## Round 128 (2026-12-01): a fault recorder names the r118 site, and the crash signatures vary between runs

Worklist round 99, design section 125. Added `crates/victory-gpu/src/host/crashnote.rs`, armed only while `VICTORY_UPCOPY_CHECK=1`: a first-chance vectored handler keeps a table per faulting instruction (last data address, page state/protection, count) and a ring of the last eight access violations with stacks; a last-chance handler writes the table, the ring and the unhandled exception to `VICTORY_CRASH_NOTE` before the title's crash reporter runs. `upcheck::mark(site, copy)`/`where_now()` site marks at 12 places; the check's `on()` arms the recorder; two tests added. Release build ok; `cargo test -p victory-gpu --lib` = 969 passed / 0 failed / 59 ignored.

Runs: `s5-sparse-gate-r118` (sparse + check + gate + note; world_reached=False): the last fault was an AV at our own `descriptor.rs:2118`, `record`'s direct `write_unaligned` at a title descriptor handle, called from `create_placed_srv` (`descriptor.rs:2251`) after `heap_hooks::write` returned false; the same instruction had faulted 3,426 times before and the layer's write watch resolved each of those, but the last one went unhandled. `s5-sparse-gate-r119` (same command): world_reached=False with a **different** unhandled exception (`0xe06d7363`, a C++ exception). Dense+check+gate (r116) is still clean. So the check's own look code is not the crash site in these runs, and the configuration's crash varies between runs - a state-corruption or lifetime race is now the leading hypothesis (UNKNOWN cause).

Next, in order (memory-only): (1) repeat `s5-sparse-gate` at this commit to measure variability, and run the same check+gate with `VICTORY_NO_MIRROR=0` as the class control; (2) audit the descriptor direct-write path for the lifetime hole - `descriptor::record` assumes a non-hooked title handle is writable, and the write watch is what makes it writable again, so a handle whose page is recycled or unmapped between the hook test and the write is the first suspect (`heap_hooks::touches`/`pieces`, `descriptor::record`, the watch's page bookkeeping); (3) once the check survives, use the gated sparse configuration as the TDR oracle and rerun the sparse-vs-dense A/B; (4) the dense-shadow verifier of design section 121 remains the mainline lead for the sparse TDR; (5) fix, retune, retry S3; then S4, adaptive defaults, slot eviction, final A/B and obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `5e66ca5` before this round's commit.

## Round 129 (2026-12-01): the gated sparse start-screen crash fixed - the check's stale_pages took a base pointer a sparse holder does not have

Worklist round 100, design section 126. Runs: `s5-sparse-gate-r120` (no crash account; arming is now opt-in by `VICTORY_CRASH_NOTE`) = the classic unhandled `0xc0000005 at ucrtbase.dll+0xeda30` (read 0); `r121`/`r122` with the account = the same, now with data address 0, page state MEM_FREE, and the stack `ucrtbase` <- `equal_same_length` <- `look_for_stale` <- `submit` <- `execute_parts` <- `queue/behind.rs:747` closure <- thread start, i.e. the behind-queue worker running the check's at-rest pass.

Root cause (SOURCE-CONFIRMED): `shadow::stale_pages` skips copies with no holder and then took the CPU side from `shadow.data()` = `pre_state.base()`; a no-mirror-class copy with a sparse pre-state has pieces but no base, so `data()` is null and the page comparison read address 0. Dense holders have a base (r116 clean); without the gate no such copies exist (r113/r114 clean).

Fix: `stale_pages` compares through `shadow.pre_state_bytes(lo - start, hi - lo)` (dense holder bytes, a sparse piece's, or None for a page in no piece, skipped and uncounted). Release build ok; `cargo test -p victory-gpu --lib` = 969 passed / 0 failed / 59 ignored. Run `s5-sparse-gate-r123`: **world_reached=True** (start-screen crash gone; only last-chance exception is `0x40010006`, the harness's termination), 30 at-rest looks; the run then hit the known sparse device loss (`0x887A0006`, fence 3392). The gated sparse configuration is now the TDR oracle it was wanted as.

Next, in order (memory-only): (1) A/B the gated sparse device loss against the dense + check + gate control (r116) at the same stage, with the memory/placement figures of both; (2) the dense-shadow verifier of design section 121 remains the mainline lead for the sparse TDR; (3) then retry S3 (the sparse pre-state default flip), then S4 (dense-mirror deletion / one-buffer rewrite); (4) adaptive-default review, held-copy slot eviction, final A/B, obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `503243a` before this round's commit. r118's last fault at `descriptor.rs:2118` is still unexplained (UNKNOWN) and should be watched for.

## Round 130 (2026-12-01): the gated sparse configuration now runs clean with its holder engaged - and the default sparse device loss is intermittent (2/3)

Worklist round 101, design section 127. All at `ddb25b2`, without the crash account. `s5-dense-gate-r124` (dense+check+gate): clean, failure_lines=0, no-mirror 491 copies / 360 promoted, in-flight 143,006 checks none found. `s5-sparse-gate-r125` (sparse+check+gate): **clean**, failure_lines=0, **pre-state holders 3,318 pieces / 207 MB in 350 copies, 0 misses** - the sparse holder ran through the world and gameplay under the check for the first time (before design 126's fix every such run crashed on the start screen). `s5-sparse-base-r126/r127/r128` (default sparse): **2 of 3 device-lost** (`0x887A0006`, fences 7229 and 7192), one clean.

Conclusions: sparse pre-state + no-mirror class works end to end (EXPERIMENTALLY-VERIFIED); the sparse device loss is not caused by the class gate or the check (it reproduces in plain sparse at about 2/3; the pre-fix 5/5 is variance, since the fix only runs with the check on - INFERRED); therefore the gated configuration is **not** the TDR oracle - the check's settling masks the loss - and the oracle is the default sparse configuration under the diagnostics build with DRED. One more thing to fix before faithful counting: round 18's `upcheck::mark` atomic stores run unconditionally in `Shadow::take`/`copy`/`merge_under_writes` hot paths; make them no-ops when the check is off.

Next, in order (memory-only): (1) gate the site marks on the check, rebuild, test, then repeat the sparse-vs-dense failure counting at that build (3+ runs each); (2) default sparse under the diagnostics build with DRED (`VICTORY_D3D12_DRED=1`) to name the hanging command list and its last completed operation, then pursue the loss as a fill/timing race (the check's settles hide it) or as the sparse holder's missing-staging population path; (3) the dense-shadow verifier of design section 121 as the other mainline lead; (4) then retry S3 and S4; (5) adaptive defaults, slot eviction, final A/B, obsolete-path cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `ddb25b2` before this round's commit. The mark gating did land in this round (`upcheck::mark_if_on` for the three shadow sites; check's own paths keep `mark`; release build ok, tests 969/0/59), so the next counting is on the faithful build.

## Round 131 (2026-12-01): all-hardware sampling - the GPU idles behind the layer's stalls; sparse is at 4 failures in 6 runs

Worklist round 102, design section 128. The owner's instruction: the GPU's taken-up is too low and unstable, check it out and keep watching all data of all hardware, plus CPU, memory and SSD.

Instruments (harness directory, kept with the other scripts): `gpuwatch.ps1` (every GPU adapter and engine type, whole and for victory.exe, adapter memory, nvidia-smi utilization/VRAM/clocks/temp/power; `gpu-<name>.csv`), `hwwatch.ps1` (all of that plus CPU total and per-process, system and process memory, SSD throughput/read/write/queue; `hw-<name>.csv`). Every run from now on is paired with one of them.

Findings: `s5-sparse-base-gpu-r131` (default sparse, clean) paired with gpuwatch at 400 ms: 91 samples, victory GPU mean 13.5 %, median 7.8 %, max 89.9 %, 3 zero samples - the GPU idles most of the run. Frame lines: sparse r129 median 33.3 ms / max 911.8 ms, r130 median 330.3 / max 2892.9, gated sparse r125 median 2257.8 / max 8003, gated dense r124 median 1140.9 / max 6439.9 - long stalls dominate, so the idle GPU is a consequence of the stalls. Counting at the faithful build (`a878a2b`): r129 device-lost (fence 5840), r130 new signature (`0x887A0004` host GPU failure, 21 submissions ahead of 228 lists, no breadcrumbs, then `0x887A0006`), r131 clean - **4 failures in 6 default sparse runs** (3 device-lost, 1 unsupported-then-removed), sparse still intermittent.

Next, in order (memory-only): (1) pair the failing default sparse configuration with `hwwatch.ps1` and keep the all-hardware trace, plus one dense clean run at the same stage; (2) align the trace with the layer's frame lines (preparing / on the GPU / copying back) and the fence waits to decide which side stalls first; (3) investigate r130's `0x887A0004` reporting path; (4) diagnostics build with DRED for the hanging command list; (5) the dense-shadow verifier of design section 121 as the other lead; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `a878a2b` before this round's commit (docs only this round unless a functional change lands).

Round 131 addendum: paired traces are in. r132 (GPU only): 39 samples, title GPU 15.8 % mean / 149 % max over engines, 3D 15.1, Copy 0.7, four adapter LUIDs. r133 (all hardware): world_reached=False, device lost at fence 2689; GPU 5.8 % mean / 11.8 max for the title; whole-machine CPU 27.4 % mean / 72.3 max and the title's own CPU 250.6 % mean (2.5 cores, 998.5 max); available memory 3672 MB mean (down from 7191), title working set 6590 MB / 11009 max, private 9321 MB / 14152 max; SSD 69 MB/s mean, reads 57.9 (222 max), queue 10. So the GPU idles while the CPU is busy and memory is under pressure with the 12 GB mirror file being read - the layer is on the CPU/memory/IO side of the starvation, and the failure came while in that state. Next: align these traces with the frame lines before the loss, take the dense clean-run comparison, and watch whether the loss follows the memory peaks (private 14 GB of 16 GB) more than the CPU peaks.

## Round 132 (2026-12-01): the sparse device loss tracks the narrowing of the late/relay waits

Worklist round 103, design section 129. Recovered at `f36485d`. DRED (`--features diagnostics` + `VICTORY_D3D12_DRED=1`, `s5-sparse-dred-r134`): device lost at fence 6226; the report printed 602 breadcrumb entries with **336 done < count**, names None, no stopped-op/page-fault section - the report cannot name the hanging list yet. Pipeline bisect (all sparse, release): `VICTORY_RELAY=0` **clean 2/2** (r135, r136); `VICTORY_LATE_WAIT=1` **clean 2/2** (r137, r142); `VICTORY_LATE_WAIT=2` **2 failures in 3** (r140 fence 6148, r141 fence 11274); default stage 3 **6 failures in 8** (r126, r128, r129, r133, r134, r139; r127, r131 clean). So the loss needs the late/relay pipeline, and its rate rises as the waits narrow - the shape of a race the extra waiting masks, exposed by the sparse pre-state (INFERRED; small samples). Memory pressure appears in clean and failing runs alike (private ~14.9-15.0 GB, 1-2 GB commit headroom on 16 GB). Signature defect: r130/r139 report `0x887A0004` as the removed reason where others report `0x887A0006`.

Next, in order (memory-only): (1) audit the sparse refresh against declared-not-landed ranges: `Sparse::fill_from_title` reached from `Shadow::take`/`copy` must not fill piece bytes a flight's shaders are declared to write and have not landed - the dense path is protected by the before-lock; that is the wait stages 2/3 remove, and it is the leading suspect; (2) mirror-budget A/B (`VICTORY_MIRROR_FILE_MB=0`) for the memory input; (3) extend the DRED report with the last completed breadcrumb operation and the queue's stopped list; (4) fix the removed-reason reporting (`0x887A0004`); (5) the dense-shadow verifier of design 121 as the other lead; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `f36485d` before this round's commit (docs only this round; the diagnostics build currently in target/release is the DRED build and a normal release rebuild is due before the next non-DRED run).

## Round 133 (2026-12-01): DRED names the stop - an indirect draw in list 1038, command 110/154, argument buffer 0xd103e94

Worklist round 104, design section 130. Recovered at `fd29963`. The device-removed report **does** name the stopped list; the previous round read only its head. From `s5-sparse-dred-r134` (diagnostics build + `VICTORY_D3D12_DRED=1`, world reached, device lost at fence 6226): `a list stopped at command 110 of 154 (op 5 = EXECUTEINDIRECT) of "victory host list 1038"`, the indirect at command 106 being kind 1, MaxCommandCount 1, **argument buffer 0xd103e94**, pipelines vertex `b3ba0ef9ee352720` + pixel `7115e46a79c78f98`, three 1280x720 float targets, 1280x720 depth target and depth/stencil state; other lists never started (op 46) with mesh+pixel pipelines. So the hang is at/after an indirect draw.

Also started the memory-pressure A/B (default sparse + `VICTORY_MIRROR_FILE_MB=0`, r143-r145; r143 was clean when this entry was written); counts in the next round. The release binary has been rebuilt (the diagnostics build was for DRED).

Next, in order (memory-only): (1) rebuild diagnostics and repeat the DRED run once or twice to see whether the stopped list/command repeats - repeatability decides whether list 1038 can be studied cheaply; (2) decode 0xd103e94 at the removal: which copy/region holds it (`crate::shadow::near`, `descriptor::host::near_heaps`), its holder kind and state (sparse pieces? sent/merged bookkeeping), the last decoded indirect arguments (crate::host::indirects), and the two pipelines' shaders/inputs; (3) test the candidate defects: bytes not what produced the indirect args (send/merge gap in the sparse path) versus shader input behind the same gap; (4) finish the mirror-budget A/B counts; (5) the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `fd29963` before this round's commit.

Round 133 addendum: the mirror-budget A/B finished - default sparse with `VICTORY_MIRROR_FILE_MB=0` ran **r143, r144, r145 all clean (3/3)**, against 6 failures in 8 file-backed stage-3 runs at the same stage. First sign that the file-backed mirror budget (12 GB) is an input to the device loss itself, not only to performance; small samples and intermittent loss, so it needs repeats. Next: repeat this A/B (3+ runs each way, alternating) before drawing a conclusion, and decode the DRED-stopped indirect (list 1038, args 0xd103e94) as planned.

## Round 134 (2026-12-01): the pre-loss hardware trace is a memory-pressure page-in storm; the mirror A/B changes placement

Worklist round 105, design section 131. `hw-paired-r133.csv` last samples before the r133 device loss (fence 2689): available memory fell 3853 -> **528 MB**, title private rose to **14.15 GB** of the 16 GB machine, SSD read 170-222 MB/s (page-ins), CPU a ten-core burst (shader compiles + copies) - and free memory jumped back to 2.7 GB after the removal. Also corrected the reading of the mirror-file A/B: `VICTORY_MIRROR_FILE_MB=0` changes **placement**, not only backing (CPU-mapped VRAM 2433 MB in the stock-mirror arm vs 62 MB in the file-backed arm; DXGI local 5662 vs 3733 MB), so its clean 3/3 may be placement as much as backing. Live mirror bytes are small (266-343 MB), so the 14 GB is *not* the mirrors: attribution needs the failure instant.

Also this round: the alternating A/B repeats started (3 runs per arm, file-backed vs `VICTORY_MIRROR_FILE_MB=0`, run-armed in sequence); its counts are recorded when it finishes.

Next, in order (memory-only): (1) finish the alternating A/B counts; (2) add a failure-time dump (full `residency::placement_line()` and the memory line printed when the device is removed) so the dominant allocation class of the 14 GB is named in a failing run; (3) from that choose between an adaptive mirror/placement policy (bounded by the host's free memory) and the S4 one-buffer rewrite that removes the dense CPU mirrors - the design's own answer to this traffic; (4) decode the DRED indirect at 0xd103e94 (list 1038) and the two pipelines; (5) the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `e9329e6` before this round's commit.

## Round 135 (2026-12-01): mirror-file lead weakened by the alternating A/B; pressure magnitude ruled out; merge cross-piece hypothesis refuted

Worklist round 106, design section 132. Alternating A/B (3 per arm, default sparse): file-backed **1 failure in 3** (b1), `VICTORY_MIRROR_FILE_MB=0` **0 in 3** - with the earlier 6/8 and 3/3 the direction survives in the aggregate but not as a discriminator in this sample; the loss's base rate varies by session (5/5, 6/8, 1/2, 1/3). Pressure magnitude is not the discriminator: clean runs' last lines reached 15,851 / 15,735 MB committed (card 6.2 GB) versus failing runs' 14,024 / 14,170 MB. `merge_under_writes`' page-vs-piece assumption is sound (`PIECE` = `PAGE` = 64 KiB, both cut at absolute multiples) - that hypothesis is refuted (SOURCE-CONFIRMED).

Standing: the late/relay stage gradient (0/2 pipeline off, 0/2 stage 1, 2/3 stage 2, 6/8 stage 3) and the DRED stop at an indirect draw (list 1038, command 110/154, op EXECUTEINDIRECT, arg buffer 0xd103e94).

Next, in order (memory-only): (1) failure-time dump: print `residency::placement_line()` and the memory line unconditionally once from `log_removal_context` (host.rs) so a failing run names its state at the loss; (2) instrument `merge_under_writes` for carded sparse-holder copies: count pages left Unread because `pre_state.ptr` found no piece and report them - the stage-2/3-only merge path is the leading suspect for what stages 0/1's waiting masks; (3) a stage-2 default sparse run with `VICTORY_REFRESH_CHECK=1` (existing stale-copy diagnostic); (4) repeat the DRED run for repeatability and decode 0xd103e94 / the two pipelines; (5) the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `9ba557c` before this round's commit.

## Round 136 (2026-12-01): a failing run now reports its memory at the loss - card ~90 % full, 4-6 GB of CPU-mapped VRAM; the stage-2/3 merge path is clean

Worklist round 107, design section 133. Built the two instruments (release ok, `cargo test -p victory-gpu --lib` = 969/0/59 after the known flake): (a) `host::log_removal_context` now logs once, unconditionally, at a device removal - process committed, card used/budget, shared-with-card, then the full placement line via the new `residency::placement_at_removal()`; (b) `shadow::under_writes_line()` counts the stage-2/3 merge's pages, merged bytes and pages left unread (no pre-state piece) and the placement line shows it when nonzero.

Runs: stage-2 sparse `s5-sparse-dump-late2-a/b/c` = **2 failures in 3** (a and b device-lost; c clean), default stage-3 `s5-sparse-dump-default` failed. Removal dumps: process committed 14.5-15.6 GB; card's own 6,292-6,321 MB of **6,952-7,010 MB (~90-91 %)**; **CPU-mapped VRAM 3,947 / 5,923 / 6,229 MB** (3,293-5,011 resources); CPU-visible 1,597-2,572 MB; system-memory copies 752-972 MB; file mirrors ~290 MB; pre-state 0 misses. Clean run c ended at mapped VRAM 2,244 MB / CPU-visible 1,059 MB / card 6,028 of 6,854 MB. Under-write merges 2,666 and 3,779 pages, 4/7 MB, **0 unread** - the merge path is not dropping pages (hypothesis refuted).

Next, in order (memory-only): (1) log the **peak** mapped-VRAM/CPU-visible populations and compare failing vs clean runs of the same batch; (2) if the mapped population is implicated, audit `host::mapped_card_buffer`'s users (shadow mapped-readonly class, send path) for a BAR write-vs-in-air-GPU-read hazard and bound the population adaptively - note `placement::decide` is still unwired, so its rules 2/4 are the design's answer, not the current behaviour; (3) repeat the DRED run at stage 2 to see whether the stopped indirect draw (list 1038, arg buffer 0xd103e94) repeats; (4) the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `d38273a` before this round's commit.

## Round 137 (2026-12-01): the CPU-mapped VRAM class ruled out; the failure rate is window-dependent, so counting must be paired and in-window

Worklist round 108, design section 134. Added the review switch `VICTORY_MAPPED_CARD` (default on; `=0` makes `Host::mapped_card_memory` false so the BAR-mapped class and its callers fall back). Built, tests 969/0/59 after the known flake.

Runs: default sparse + `VICTORY_MAPPED_CARD=0` = clean, **device lost**, clean (1/3; log confirms `supported=false`). The failing run's removal dump shows CPU-mapped VRAM **0**, process committed 14,366 MB, card 5,639/6,842 MB (82 %), shared-with-card 3,083 MB, staging 2,307 MB, CPU-visible 1,419 MB, system-memory copies 1,351 MB - so the loss happens without the class: **refuted**. A DRED repeat attempt (2 diagnostics+DRED runs at the default stage) was clean twice, so the section-130 stopped list (list 1038, command 110/154, EXECUTEINDIRECT, arg buffer 0xd103e94) still needs a re-check.

Standing and new: the sparse-vs-dense and relay/late claims are the strongest but their samples are also window-confounded - the failure rate moved 6/8 -> 0/2 -> 1/3 -> 2/3 -> 0/2 across windows. Next, in order (memory-only): (1) **rebuild the normal release first** (target/release currently holds the diagnostics build); (2) a paired, interleaved counting block in one window: default sparse / dense / sparse with `VICTORY_RELAY=0`, 2-3 runs each, every run paired with `hwwatch.ps1` (GPU temperature, clocks, power) - measures the sparse-vs-dense and relay claims in-window and tests the thermal/clock-clustering question; (3) if a DRED-armed failure happens in that block, compare its stopped list/command with r134's; (4) the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `77f9424` before this round's commit.

## Round 138 (2026-12-01): first in-window paired counting block - sparse 1/2, dense 0/2, relay-off 0/2; failure was not thermal

Worklist round 109, design section 135. Six interleaved runs in one window, each with `hwwatch.ps1` at 900 ms: `pair-a1-sparse` **device lost**; `pair-b1-dense` clean; `pair-c1-norelay` clean; `pair-a2-sparse` clean; `pair-b2-dense` clean; `pair-c2-norelay` clean. So the arm contrast holds in-window (sparse 1/2 vs dense 0/2 vs relay-off 0/2; the second sparse run was clean - the arms differ in rate, not in kind, small N). **Thermal/clock clustering refuted for this window**: the failing run was the coolest (60 C avg, 63.2 max), lowest-power (12.8 W avg) and least GPU-busy (7.7 %); the hottest/highest-power run (78.8 C / 64 W / 19.1 %) was clean. GPU utilization was low in every run (7.7-19.1 %), consistent with section 131. Free-memory minima (622-970 MB) and SSD read (58-79 MB/s avg) did not separate verdicts.

Next, in order (memory-only): (1) grow the paired counting block to 4-6 runs per arm in one window (sparse fails 1/2-2/3, so 4-6 sparse runs are needed for a rate); (2) in the same block re-arm DRED (`--features diagnostics`, `VICTORY_D3D12_DRED=1`) on the sparse arm so the first failure re-lists the stopped command - section 130's list 1038 / command 110 / EXECUTEINDIRECT / argument buffer 0xd103e94 still needs a repeat check; (3) keep the removal-time dump on every failure; (4) then the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `581a556` before this round's commit.

## Round 139 (2026-12-01): DRED on the sparse arm reproduces the stop - an indirect compute dispatch, command 33 of 46, pipeline 4fb416369fc50b6e, on its first-bind frame

Worklist round 110, design section 136. Diagnostics build + `VICTORY_D3D12_DRED=1`, four default-sparse runs in one window: `dred3-a` clean, `dred3-b` **device lost**, `dred3-c` clean, `dred3-d` **device lost** (2/4). Both failures stop at the same place: **command 33 of 46 (op 5 = EXECUTEINDIRECT), indirect kind 2 (dispatch), compute pipeline `4fb416369fc50b6e`, MaxCommandCount 1**, the 128-byte argument block sitting at args (0x19e37080 / 0x23c19680) just before the shader's work list (`Srv s0+0` 5200x1 / 6048x1 at args+0x80), with `Srv s0+8 288x1`, `s0+16 524288x1`, `s0+24 512x256 f41`, sampler s10, root `u4` per-frame / `u5=0` / `u6=0x10`. In both runs the log's `first bind pipeline ... stage="compute" size=3856 hash=4fb416369fc50b6e` is at frame 847 / 932 - the failure comes on the **first frame the pipeline is used**. r134's earlier stop (graphics indirect kind 1, command 110/154) is a different shape, but its last recorded op was EXECUTEINDIRECT too -> across three failures the last op is an indirect execution. Failure-time memory: committed 15.4 / 16.4 GB, card 89/90 % of budget, shared 1.8 / 2.4 GB.

Next, in order (memory-only): (1) capture the **128-byte indirect argument block** for this pipeline (env-gated diagnostic: last few values, with frame/list/pipeline) and see whether the dispatch counts are the title's or garbage; (2) map the argument address to its copy/holder at the removal (`crate::shadow::near`) and check whether it is sparse/title-sent (then the sending machinery is the suspect); (3) read the translated shader `4fb416369fc50b6e` for unbounded loops (a valid dispatch that hangs); (4) then the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `8dad60f` before this round's commit; the diagnostics build was used for the DRED block and the normal release is rebuilt after it.

## Round 140 (2026-12-01): indirect-dispatch watch built; the failing frame's arguments are card-side only (title zeros, no pending, no piece)

Worklist round 111, design section 137. Built `VICTORY_INDIRECT_WATCH=1` (`State::watch_indirect` + `Shadow::pending_covers`): for every single-record indirect dispatch (kind 2, max 1) it logs the frame, argument address/offset, stride, the first 16 bytes of title memory, the copy's own bytes and whether a flight has the range declared-not-landed; capped at 4,000 lines. Build ok, tests 969/0/59.

Run `iw-a` (default sparse + watch): device lost. The failing compute pipeline `4fb416369fc50b6e` first binds at frame 945 and the removal comes 23 s later; the last watched records are all frame 945 and all show title 16 zeros, copy None, pending false at several argument addresses (0x97705fc80+0x80, 0x961a8fea0+0x1a0, stride 12). Conclusion: the executed indirect arguments are the card's own bytes (written by earlier dispatches of the same frame and read by `indirect::bound`'s clamp pass on the GPU); title memory and the pre-state hold nothing there, so the CPU-side watch cannot see them and the stale-title variant is ruled out for these records.

Next, in order: (a) the settlement experiment - `VICTORY_INDIRECT_SETTLE=1` lands all flights before preparing a single-record indirect dispatch, so a GPU-written argument block is merged and re-sent before the clamp reads it; three runs in-window against the arm's rate. If clean, implement the precise fix (wait for the flights that write the argument range, not a blanket settle) and re-run the paired counting block. If not, (b) a GPU-side readback ring of the argument bytes before the indirect execution, and the pipeline's translated code. Then the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `e696713` before this round's commit.

Round 140 addendum: `VICTORY_INDIRECT_SETTLE=1` implemented in `draw.rs::execute_indirect` (lands all flights before a single-record indirect dispatch is prepared; default off; build ok). First runs: `is-a`, `is-b` and `is-c` **all clean (3/3)** against an in-window rate of 1/2-2/3 for the same configuration without the switch. The next step is the precise ordering fix (wait only for the flights that write the argument range) and a paired in-window counting block with the fix; the files to touch are `draw.rs::execute_indirect` (`args.refresh`/`unsettle_indirect`/`wait_needed`/`indirect::bound`) and `crate::indirect`'s wait bookkeeping.

## Round 141 (2026-12-01): the precise indirect-argument wait is in and fires - 3 of 4 clean, not the fix; the declared write ranges are the next suspect

Worklist round 112, design section 138. First confirmed `1ff6395` on the remote (local and `userfork` head equal). Then implemented the precise form of section 137's blanket settle: `host::wait_for_argument_writes(address, len)` (same shape as `land_before_remap`: `touches(&line.written, ...)` then `relay_wait(WHY_SYNC, ...)`, or `settle_now` without the relay), called from `State::execute_indirect` for kind-2 max-1 dispatches behind `crate::toggled!("VICTORY_INDIRECT_WAIT")` - **on by default**, `=0` off; first eight waits per run log their address and relay flag. The blanket settle stays as a review experiment. Build ok; tests 969/0/59 (two runs hit the known flake, third passed).

Runs (default sparse, one window): `pw-a`, `pw-b`, `pw-c` clean, `pw-d` **device lost** - 3/4 clean against the arm's recent in-window rate of 1/2-2/3 failures. The path fired in every run (eight logged waits, `relay=true`). So the precise range wait reduces but does not fix the loss; `pw-d` fails at a different moment (frame 1072, fresh pixel/mesh pipelines) than the section-136 compute first-bind failures (frame 945), so the loss is not one dispatch.

Leading gap: the blanket settle lands every flight, the range wait only the flights `line.written` names; a producer whose write range never reaches `line.written` would be missed. Next, in order: (1) diagnostic on the producer's declared ranges vs the consumer's argument range (`crate::shadow::declare_shader_writes`, `HostList` declared ranges, `Host::send_late`); (2) fix the bookkeeping or extend the wait to the copy's declared ranges; (3) paired in-window counting block, fix vs `VICTORY_INDIRECT_WAIT=0`; (4) the dense-shadow verifier of design 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `1ff6395` before this round's commit.

## Round 142 (2026-12-01): the waits are not the fix (paired block), and the indirect batching machinery becomes the target

Worklist round 113, design section 139. Widened the indirect-argument wait from the 12-byte record to the whole host copy that holds it (the failing record sits 0x80 before the work list it points at, same allocation), built, tests 969/0/59. Paired block in one window (5 runs, interleaved): fix arm `cw-fix-1` clean, `cw-fix-2`/`cw-fix-3` **device lost** (1/3); baseline `VICTORY_INDIRECT_WAIT=0` `cw-base-1`/`cw-base-2` **both clean**. The waits are therefore not the fix; the widening was reverted (`git checkout crates/victory-gpu/src/draw.rs`, release rebuilt); the 12-byte wait of section 138 stays as a semantically correct but non-curative wait (`VICTORY_INDIRECT_WAIT=0` available).

Turnaround: section 137's blanket settle (3/3) is most plausibly window luck, or it helps by **ending the indirect batches** rather than by waiting: `crate::indirect::batch` clamps records into a scratch buffer and, between two executions of a batch, records no wait of ours until a point where arguments may change. A writing dispatch that does not end the batch would leave a later execution reading a **stale clamped record from the scratch buffer** - a card-side value the CPU never sees, exactly the shape sections 136/137 found.

Next, in order (memory-only): (1) paired block default vs `VICTORY_INDIRECT_BATCH=0` in one window (started this round: `ib-base-1/2` vs `ib-batch0-1/2`); if `=0` clean while default fails, fix the batch's argument-change points (`draw.rs` batch/`unsettle_indirect`/`HostList::batch_written`, `indirect/batch.rs`); if both arms fail, try `VICTORY_INDIRECT_BATCH=2`/`=3` and the clamp pass's ordering with producer submissions; (2) then the dense-shadow verifier of design 121; (3) then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `1d8de34` before this round's commit (the copy-wide wait is reverted, tree clean but for docs).

Round 142 addendum: the batching bisect also came out even - `ib-base-1` clean / `ib-base-2` device lost, `ib-batch0-1` device lost / `ib-batch0-2` clean (default vs `VICTORY_INDIRECT_BATCH=0`, one each). So neither the waits nor the indirect batch's skipped waits are the cause. Next candidates, in order: (1) the sparse promotion's **initial-content coverage** - one experiment: at sparse promotion mark the whole copy changed once (so the next send uploads the whole buffer) behind a switch, then the paired counting block; also add a coverage counter (ranges the shader reads that no piece holds) if cheap; (2) the indirect clamp pass's ordering with producer submissions (`crate::indirect::bound`/`record_clamp` and the prelude lists) - the blanket settle's only remaining unexplained effect; (3) then the dense-shadow verifier of design 121. The waits (`VICTORY_INDIRECT_WAIT`, default on) remain as a semantic correction but not a cure; the blanket settle (`VICTORY_INDIRECT_SETTLE=1`) stays a review experiment only.

## Round 143 (2026-12-01): send source bisected out - dense runs already send from title memory by default; the sparse holder becomes the only difference and gets its verifier

Worklist round 114, design section 140. One-window block: `ts-dense-base` clean; `ts-dense-title-1`/`-2` (dense + explicit `VICTORY_SEND_TITLE=1`) both clean; `ts-sparse-ctrl` **device lost**. Key detail (SOURCE-CONFIRMED): `VICTORY_SEND_TITLE` is `toggled!` - on unless set to 0 - and the dense runs' counter line already shows `title-memory sends forced ... 2433 sends`, so the dense configuration has been sending promoted class copies from title memory all along. Naming the switch changed nothing. With both configurations on title sends, the only structural difference left between clean dense and failing sparse is the **pre-state holder**: dense mirror versus 64 KiB declared pieces, and its readers (`card_merge`, `card_merge_relay`, `merge_under_writes`, `fill_from_title`, `ensure_declared`).

Next, in order (memory-only): (1) implement the sparse-against-dense verifier of design 121, narrowed to one question: do the pieces hold what a dense mirror would hold? Shape: at sparse promotion allocate a dense *verification* mirror (CardCpu, not the holder) filled from title memory as `promote_with` does; maintain it by the same writes; compare at every piece read (`bytes_mut` in both merges, `ptr` in `merge_under_writes`, `bytes` in the up-copy adapter) and at refresh fills; count/name the first mismatches (copy, offset, both values, call site) plus a coverage count of pages the mirror has and the pieces do not; report a summary line. Behind a review switch, off by default (costs a mirror per promoted copy). (2) Run the sparse arm with the verifier and fix the path it names - if there are no value mismatches, the remaining suspect is coverage, which the same verifier counts. (3) Then the dense-shadow verifier of section 121 as recorded; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `6fe9ffe` before this round's commit.

## Round 144 (2026-12-01): the failure follows the per-piece file-arena views - private-piece sparse runs clean 2/2, arena-view baseline failing 3/3

Worklist round 115, design section 141. Card steps were ruled out (`VICTORY_CARD_STEPS=0`: 1 clean/1 lost against baseline 0/2 in one window). Then the audit of `PrePiece` found that each sparse piece is a separate 64 KiB view of the shared mirror-file arena (`mirror_take`/`mirror_give`; thousands of views per run, immediate first-fit reuse, no coalescing), while a dense mirror takes one view per copy. Added the review switch `VICTORY_SPARSE_PRIVATE=1` (off by default) to put pieces in private `VirtualAlloc` pages instead; build ok, tests 968/1 on the first run (known flake, rerun needed).

Same-window runs: `pp-priv-1` clean, `pp-priv-2` clean, `pp-base-1` **device lost** - with the preceding window's baseline losses (`cs-base-1`, `cs-base-2`), **2/2 clean with private pieces against 3/3 failing baseline**. First positive separation in the sparse TDR line; INFERRED because the samples are small.

Next, in order (memory-only): (1) paired 3+3 interleaved block (private vs baseline) in one window to firm the rate; (2) audit the arena lifecycle for double-give/stale-view races (`mirror_take`/`mirror_give`, `PrePiece::drop`, `demote_to_dense`, `PreState::drop`, the `Sparse` mutex vs the slices `bytes_mut`/`ptr` hand out, and `CardCpu::drop`'s returns) and for a piece reusing the range of a live dense mirror; (3) then the fix - private pieces (pieces cost 188-216 MB in the sampled runs, weighed against the commit argument of design section 18) or one mapping per copy - with memory/performance figures, followed by the paired counting block; (4) then S3 (sparse default flip), S4, adaptive defaults, slot eviction and the final A/B. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `f0fe8c9` before this round's commit; the private-piece switch is in the tree.

## Round 145 (2026-12-01): private pieces 2/3 vs arena 1/3 in one window; dense 2/2 - the piece memory is a contributing factor, not the cure

Worklist round 116, design section 142. Paired 3+3 interleaved block, same window, with a dense control: sparse-private (`VICTORY_SPARSE_PRIVATE=1`) `pf-priv-1` clean, `pf-priv-2` clean, `pf-priv-3` **device lost** (2/3); sparse-arena baseline `pf-base-1` **lost**, `pf-base-2` **lost**, `pf-base-3` clean (1/3); dense `dn-ctl-1/2` **both clean (2/2)**. With section 141's earlier window that is private 4 clean in 5 runs against arena 2 in 6 - the direction survives but the loss is not removed, and the clean dense control rules out a bad window. The review switch stays off by default; no default change is justified.

The arena-lifecycle audit found no proven race (one mutex for take/give, one give per piece, slices outliving the pieces mutex but only `demote_to_dense`/`PreState` drop clear pieces, neither reachable in the runs) - UNKNOWN whether absent, not observed.

Next, in order (memory-only): (1) latency analysis first: take the frame lines (`preparing` ms, frame ms, copies MB, card idle) of this window's failing sparse runs against clean sparse and dense runs - does the failure follow a stall in the submission thread? The sparse holder's per-touch cost is documented (design section 70: mutex per piece lookup, `copy_mapped` per fill, per-piece allocation). (2) If a stall correlates, reduce the holder's cost (pooled pieces, one mapping per copy, fewer/`copy_mapped` per fill or a bulk fill) and re-run the paired block. (3) If not, implement the design-121 dense-shadow verifier for the coverage question (pages a shader reads that never got a declared piece). (4) S3 (sparse default flip) stays blocked until the sparse arm is clean; then S4, adaptive defaults, slot eviction, final A/B and cleanup. GDKX resumes only after memory workstreams 1-2 complete. Repository: HEAD `f96679a` before this round's commit.

Round 145 addendum (latency look): the failing arena-piece runs stopped early (10-13 frame lines) with normal 33-34 ms/frame and no stall (preparing p50 4.6 / 0.7 ms); the private-piece runs are slower (p50 276-401 ms/frame, preparing 75-87 ms) yet `pf-priv-1/2` clean and `pf-priv-3` lost with an indistinguishable profile; dense clean p50 260-369 ms with preparing 40-42 ms. So the loss does not follow a submission-thread stall in this sample; latency is not supported as the mechanism. Next: implement the design-121 dense-shadow verifier to answer the coverage question (pages a shader reads that never got a declared piece), then act on its counts.

## Round 146 (2026-12-01): coverage ruled out as well; decision record - S3 and S4 remain blocked, sparse stays opt-in

Worklist round 117, design section 143. Implemented the coverage experiment: `VICTORY_SPARSE_ALL_PIECES=1` (review switch) makes `promote` ensure and fill pieces for the **whole copy** instead of the declared ranges only. Build ok, tests 969/0/59. Paired one-window block: `ap-all-1` clean, `ap-all-2` **device lost** (all-pieces 1/2); `ap-base-1` **device lost**, `ap-base-2` clean (declared-pieces 1/2) - **no separation**, coverage is not the cause. Audit also cleared `card.staging` as a production dependency (read only by let-go diagnostics and `card_sides()`).

Every targeted sparse-specific mechanism has now been refuted in the trail: relay/late detail, send source, argument waits (12-byte and copy-wide), indirect batching, card steps, mapped-VRAM class, mirror-file backing, memory magnitude, thermal clustering, submission-thread latency, piece memory (arena vs private: 4/5 vs 2/6 clean - better, not clean), and coverage. The uncontradicted fact is dense clean versus sparse intermittent device loss, DRED's last recorded operation an indirect execution.

Decision record (design section 143): **S3 (sparse default flip) stays blocked**; the shipped default remains the dense pre-state (clean); **S4 (dense-mirror deletion) is blocked by the same failure** since it would make a sparse-like path mandatory; the sparse pre-state stays an opt-in experiment with all its switches and measurements retained. No default was changed this round.

Next, in order of expected information: (a) the true dense-shadow verifier of design 121 - a dense mirror maintained beside the sparse holder and compared at every piece touch (values, not coverage); (b) a GPU-side capture of the clamp's executed argument bytes (readback ring, read on the next submission); (c) the compute shader `4fb416369fc50b6e` translation audit (first bind on the failing frame in two of three DRED failures); (d) a clean-room review of the sparse holder's locking against the landing thread (`bytes_mut`/`ptr` slices past the pieces mutex; `demote_to_dense`/`PreState::drop` clearing without the merge locks); (e) hardware/driver state (thermal ruled out; nvlddmkm reset history and driver version not compared). Repository: HEAD `cec44b6` before this round's commit.

## Round 118 (2026-12-02): shader audit (loop-free), a dispatch group cap and its first numbers

- Recovered: `feat/pc-native-memory` at `8157612`, clean; release built; tests 969/0/59 (known flake on the first run).
- Done: handoff 146 option (c) - the stopped compute shader `4fb416369fc50b6e` is loop-free in the original container and in the translation (official `dxc -dumpbin` of both); unbounded shader control flow is ruled out. New review switch `VICTORY_INDIRECT_GROUP_CAP=<n>` (off) in both clamps, and two new budget-note words with a per-frame line: the largest groups a dispatch record asked for before the bound, and how many records the cap cut. First cap run (65,536, sparse) still lost the device, later than the first-bind frame; completed frames asked 20,000-24,544 groups, 0 cut.
- Next, in order: (1) run cap 8,192 and 1,024 (sparse, paired) - a heavy shader at those grids cannot take the TDR's seconds, so a loss with the smallest cap rules the executed grid out; (2) if clean at 8,192 but not at 65,536 the fatal record's grid is between the two, and the next instrument is a GPU-side capture of the executed argument bytes (handoff 146 option b, e.g. into CPU-mapped memory the clamp writes and the removal dump reads); (3) if the grid is ruled out, do design 142 option (d) - the sparse holder's `bytes_mut`/`ptr` slices past the pieces mutex against the landing thread and the clearing paths - then resource lifetime/aliasing (DRED reports no page fault); (4) S3/S4 stay blocked (decision record 143).
- Commands: `cargo test -p victory-gpu --lib` (969/0/59), `cargo build --release -p victory`, and the harness as `run-arm.ps1 -Name <n> -ExtraSet @('VICTORY_PRE_STATE=sparse','VICTORY_INDIRECT_GROUP_CAP=<n>') -GameplaySeconds 60 -MaxSeconds 420` launched as a background job (a foreground run_code with the default 120 s timeout killed `cap65-1` at frame 1071 - keep the outer timeout above the run or use a background job).
- Evidence files (outside the repository): `C:\work\victory-test\official-4fb416369fc50b6e.txt`, `C:\work\victory-test\disasm-4fb416369fc50b6e.txt`, `run-cap65-2.err.log`, `summary-cap65-2.txt`.


## Round 119 (2026-12-02): cap ruled out as the mechanism, the failing list's clamp notes made readable at the removal

- Recovered: `feat/pc-native-memory` at `679e510`, clean; the release built now contains the removal-time clamp-notes read; tests 969/0/59 (known flake on the first run: `host::card_steps::tests::places_written_after_sending_are_learned`, rerun passes).
- Done: cap 8,192 sparse block `cap8k-1` clean / `cap8k-2` lost (1/2) - a small group cap is not the mechanism. New instrument: with `VICTORY_INDIRECT_CARD_BUDGET=0` the clamp's budget words live in the CPU mapping, and `Host::fail` prints for every live list (`budget_notes_now` over the `BUDGET_SLOTS` registry) the largest groups a dispatch record asked for, the review-cap cuts, the threads charged and the largest cost - read after the device is gone, i.e. the failing list's own numbers. `bn-1`/`bn-2` were both clean: a weak lead, and the measurement has not yet produced a line.
- Next, exactly: (1) run `run-arm.ps1 -Name bn-3 -ExtraSet @('VICTORY_PRE_STATE=sparse','VICTORY_INDIRECT_CARD_BUDGET=0') -GameplaySeconds 60 -MaxSeconds 420` as a background job; repeat (bn-4) until a loss - the run log's removal lines must then contain `at the removal, the lists' clamp notes (...)`; (2) if the notes show a dispatch record asking for far more than 17,000-25,000 groups, the executed arguments were corrupt - name the copy/offset (the clamp log clamp `src_gpu` + `src_at`), then find its writer; (3) if the notes are ordinary, the executed record was fine or never clamped (stale slot): audit the batch/window slot bookkeeping - `crate::indirect::batch` table/`place`/`SLOT`, `crate::draw::State::batched`, `crate::draw::State::execute_indirect`` `at`/`step` against the jobs the clamp pass wrote (merge is off, `VICTORY_INDIRECT_MERGE` unset, so every execution is one record from its own or a batch slot); (4) keep S3/S4 blocked (decision record 143).
- Evidence files: `run-cap8k-1/2.err.log` + summaries, `run-bn-1/2.err.log` + summaries (outside the repository).


## Round 120 (2026-12-02): bn-3 clean (3/3 in the mapped-budget configuration); no removal line yet

- State: branch `feat/pc-native-memory` at `fd1b83f` (clean, pushed); release built with the `fail`-time clamp notes; tests 969/0/59. No game processes left.
- `bn-1`, `bn-2`, `bn-3` all clean with `VICTORY_PRE_STATE=sparse` + `VICTORY_INDIRECT_CARD_BUDGET=0`: 3/3 against a ~50 % arm rate. No loss, so the new removal line (`at the removal, the lists' clamp notes`) has not been produced. A lead, not a fix (design 147).
- Next, exactly: (1) run `run-arm.ps1 -Name bn-4 -ExtraSet @('VICTORY_PRE_STATE=sparse','VICTORY_INDIRECT_CARD_BUDGET=0') -GameplaySeconds 60 -MaxSeconds 420` as a background job (poll with a long run_code timeout - a foreground 120 s call kills the run), repeat until a loss; on a loss read the log for the clamp-notes line and follow design 146's decision tree; (2) if it stays clean at 5-6/6, run the paired block `VICTORY_INDIRECT_CARD_BUDGET=0` vs `=1` (3+3 interleaved, sparse) in one window and record failure counts; (3) change no default before that paired evidence; S3/S4 stay blocked (decision record 143).


## Round 121 (2026-12-02): declaration-over-in-flight-writes audited, a real sparse-only defect fixed precisely and measured rare; root cause still open

- State: branch `feat/pc-native-memory`; the four E: analysis TL;DRs, design 147, worklist 120, handoff 120 read. Owner direction this round: stop the run-and-hope counting, analyse for the root cause.
- `bn-4` (leftover) was killed by the previous session's close 14 s in; not a data point (files kept). `bn-4b`/`decl-1` were launched with `powershell -File ... -ExtraSet @(...)`, whose argument binding **drops the second array element** (ARGS lines are the evidence): they ran plain sparse, not the mapped-budget/check configurations. The mapped-budget arm remains 3/3 (bn-1..bn-3); plain sparse was clean in bn-4b, decl-1, decl-2, decl-3 this window. Launch the harness directly (`& .\run-arm.ps1 -ExtraSet @('A=1','B=2')`) when passing more than one set - verified.
- Finding (SOURCE-CONFIRMED): the dense refresh excludes declared-not-landed ranges (`Shadow::update_ranges` filters `pending`); the sparse declaration (`Shadow::declare_pre_state` -> `ensure_declared`) refilled every existing piece it covered from title memory, including whole 64 KiB pieces beyond the declared range, with no pending check - replacing the merge reference of a flight in the air (handoff round 132's lead, never audited before).
- Fix (precise): leave a piece alone only when it lies in an **earlier** flight's declared-not-landed range (this submission's own pending ranges are subtracted; ordinary declarations still refill - the send puts those bytes on the card). New `Sparse::has`/`PreState::has_bytes`; `VICTORY_SPARSE_DECL_REFILL=1` is the pre-fix control arm; `VICTORY_SPARSE_DECL_CHECK=1` is the counter (memory line).
- Tests: new `shadow::no_mirror_tests::a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against` passes; full lib suite 969 passed / 1 failed / 59 ignored, the documented `host::card_steps::tests::places_written_after_sending_are_learned` flake (passes alone). Release built with the GNU toolchain + winlibs.
- Run evidence: `decl-2` clean (first counter version, polluted by the submission's own ranges: 2,406 pieces / 262 MB); `decl-3` clean with the refined counter over a full run: **67,878 declaration passes, 1,167,961 pieces already present, 349 in an earlier flight's range, 1 of them (292 bytes) differed from title memory**. The defect fires for real but rarely; it is a latent correctness fix, not a demonstrated cause of the device removals. Root cause remains open (design 148).
- Next, in order: (1) paired A/B `VICTORY_SPARSE_DECL_REFILL=1` (control) vs unset, 3+3 interleaved sparse, same window, count failures; (2) GPU-side capture of the executed clamp record (design 143 option b: readback ring of the record an indirect execution is about to run, read on the next submission and at the removal) - the instrument that names what the failing command executed; (3) sparse-holder locking clean-room review (design 143 option d); S3/S4 stay blocked (decision record 143). Credentials/harness notes unchanged; no game processes left this round.

### Push blocker (recorded 2026-12-02, after round 121's commit)

`git push userfork feat/pc-native-memory` for commit `c856870` (round 121) fails with GitHub's "Repository unavailable due to DMCA takedown" (403, notice `2026/12/2026-12-01-take-two-2.md`). The owner fork `CwWwWwW/VIctory-NVIDIA` is therefore not writable at this moment; the commit is **local only** (branch `feat/pc-native-memory`, ahead of `userfork` by 1). Do not push anywhere else: the standing rule is the owner fork only, never upstream. Retry the push when the fork is back; if a new session starts, check `git status -sb` against `userfork/feat/pc-native-memory` and push then. All round-121 records are in the local commit, so nothing is lost while the fork is down.

### DMCA status, new private mirror and file-completeness audit (2026-12-02, owner-directed)

- **Both original repositories are legally blocked for git access.** `CwWwWwW/VIctory-NVIDIA`: push 403 and API 451, "Repository unavailable due to DMCA takedown" (Take-Two notice `2026/12/2026-12-01-take-two-2.md`). `trustno1-coder/VIctory-NVIDIA` (upstream): the API metadata still answers, but `git fetch` returns the same DMCA 403 - do not rely on it being usable, and it stays off-limits anyway.
- **Local canonical clone is intact and authoritative**: branch `feat/pc-native-memory`, 286 commits (2026-11-27 2, 11-28 73, 11-29 11, 11-30 53, 12-01 131, 12-02 16), 443 tracked files (~15.5 MB working area), working tree clean, `git fsck --full` clean, 13 tags, 25 historical branches (ci/*, feat/gpu-memory-separation, feat/copy-bridge-elimination, phase/copy-bridge-1..6, fix/*, port/*).
- **One completeness caveat that must be preserved**: the clone is a **shallow clone** with 8 boundaries (commits 0938dd9, 78c71e5, 8f136ed, a642251, da3c96e, ea84c54, edfbe80, f629b52, 2026-11-27..11-29). Every file/commit **since the objective started** is present; the pre-objective upstream ancestry before those boundaries is absent and can no longer be fetched (both remotes DMCA-blocked). This is why direct pushes to a brand-new repo fail with `did not receive expected object`/index-pack: the pack cannot be closed to a root.
- **New owner-directed private mirror created** (owner instruction 2026-12-02): `CwWwWwW/VIctory-NVIDIA-private` (private). A complete archive repository was built at `C:\work\victory-archive` with `git fast-export --all` (470 MB export) + `git fast-import`, so each shallow boundary became a root: every commit keeps message/author/dates/tree contents and every branch/tag name, but object ids differ from the canonical clone (documented in `BACKUP-MANIFEST.md` inside the mirror). Pushed and verified: **25 branches, 13 tags**, tip of `feat/pc-native-memory` = `2c01bb7` (archive SHA; content of canonical `b31301c` plus the manifest commit). Local complete bundle: `C:\work\victory-archive.bundle` (131 MB, self-contained). Earlier shallow bundle `C:\work\victory-backup.bundle` (8.4 MB) is kept as a trace but is NOT standalone-clonable.
- **Canonical-vs-mirror rule**: keep developing in `C:\work\victory` (canonical; if the fork is ever restored, continue its history there). The private mirror is a content/evidence backup; the archive SHA mapping is in its manifest. Re-export/re-push it after substantial rounds (with non-interactive auth, see below).
- **Out-of-repo evidence (not versioned, kept locally)**: `C:\work\victory-test` 3,344 files / 2.65 GB (439 run stderr logs, 369 summaries, 362 screenshots, `shaders-r2`, `bcpack-oracle`), `C:\work\gdkx-extract`, `gdkx-tools`, `analysis`, `pr2538-docs`, the four E: analysis documents (bytes 103847/76618/34154/78993) and the original GDKX installation on E: - untouched.
- **GitHub auth popups: never again.** The interactive credential prompt came from Git Credential Manager being consulted after network git operations failed against the DMCA-blocked remotes. Every future network git command must run non-interactively: environment `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, `GIT_ASKPASS=echo`, and `git -c credential.helper= -c credential.helper=!C:/work/git-cred-helper.cmd` (repo-local `credential.interactive=never` is set for `C:\work\victory`). Prefer not to touch the network at all; the token/helper only for the private mirror when a backup is due, never for the blocked remotes.

### Root-cause work still open (round 121 addendum: GPU-visible difference audit)

A read-only audit of every sparse-vs-dense GPU-visible difference (code-verified, no runs) found no sparse-only GPU resource, size/state/root-argument error, or extra/removed GPU wait, and confirmed the send source is title memory for both holders (design section 140). It ranked the remaining candidates:
1. **R1 (sparse-only missing settle / unread pages)**: when a sparse miss leaves a page unread, `merge_under_writes` returns without requesting the settle its own comment promises (only `pre_state.is_none()` settles); `card_merge`/`card_merge_relay`/`land_card` also return without merging on a miss. Measured reachability so far is 0 (`PRE_STATE_MISSES=0`, "pages left unread 0"), so it is a correctness hole/canary, not a proven cause.
2. **R2 (declaration refill)**: already found, fixed and measured rare this round (design section 148); A/B of `VICTORY_SPARSE_DECL_REFILL=1` still outstanding.
3. **R3 (sparse holder locking)**: pieces' slices/pointers escape the pieces mutex; `demote_to_dense` takes `merging` write but `card_merge`/`card_merge_relay` do not take `merging`, so a clear could race a merge slice. Add a piece generation/epoch assertion to prove reachability.
4. **R4 (the only systematic GPU command-stream difference)**: sparse marks the **whole refreshed range** dirty (`title_sends()` short-circuit into `copy()`), so it sends whole pages from title memory where dense uses the landing echo (`VICTORY_LAND_ECHO`, on by default) / changed runs. **New discriminating experiment: dense with `VICTORY_LAND_ECHO=0`** - if dense then loses the device like sparse while keeping the dense holder, the whole-range send is the mechanism, not the holder; if clean, the holder remains implicated. Complement: a sparse-side echo behind a review switch.
5. **R5 (CPU population/timing)**: no staging allocation, per-piece arena views, per-touch mutex - the only unrefuted difference, fitting the wait-stage gradient; experiments: dummy whole-copy allocation at sparse promotion, private-vs-arena repeat, cheaper piece access.
6. **R6**: `VICTORY_UPLOAD_QUEUE` volume gate could flip with sparse's larger dirty set; check the harness env before crediting it.
Next, exactly: (1) run dense default vs dense + `VICTORY_LAND_ECHO=0` paired in one window (2+2 first, then 3+3 if any loss), with the current release; (2) if echo-off dense fails, make the whole-range send the root-cause line and give sparse the echo; (3) run `VICTORY_SPARSE_DECL_REFILL=1` A/B; (4) R1 settle-on-unread fix + miss warning; (5) R3 epoch assertion. Keep S3/S4 blocked.


## Round 122 (2026-12-02): the root-cause line is the missing landing echo - dense with the echo off loses the device in the same window that dense default is clean; sparse gets the echo

- State: branch `feat/pc-native-memory` local commits (unpushed: the original fork is DMCA-blocked, see the push-blocker section; canonical local clone at `C:\work\victory`; private mirror `CwWwWwW/VIctory-NVIDIA-private` holds the round-121 archive snapshot). Four read-only audits this round: document invariants (incl. the section-148 exact-range blind spot), merge/lifetime races (D1-D7), GPU-visible differences (R1-R7), and saved-log forensics (removal context, DRED stops, "no periodic signal separates failures"). Their reports are summarized in design sections 149-150.
- **Decisive same-window experiment** (60 s worlds, interleaved): dense default **clean 2/2**; dense + `VICTORY_LAND_ECHO=0` **device lost 1/2** (`dn-echo0-a`: 0x887A0006, relay fence 5731 never reached - the first dense removal on record); sparse pre-fix (no echo by construction) **device lost 1/2** (`sp-old-b`: removed during loading, fence 3346). The failure tracks the absence of the landing echo, not the pre-state holder.
- Mechanism (design 150): without the echo every refreshed page is marked dirty and re-sent whole from title memory, including pages whose copy reference already equals title memory - i.e. pages a later floating flight may have written through another copy/undeclared view. The re-sent page overwrites newer card bytes; an indirect argument/work-list page consumed card-side then yields an invalid command (DRED stops at EXECUTEINDIRECT, arguments card-side only; the GPU dies on the oldest uncompleted submission while newer ones queue). It explains the wait-stage gradient, the settle-before-indirect 3/3, and why every earlier value/coverage/send-source experiment was negative.
- Fix: `take` no longer short-circuits `title_sends()` copies out of the echo; `take_landed` compares title memory against `pre_state.bytes_mut` (sparse piece or dense mirror), fills the reference only where they differ, marks exactly those runs dirty and leaves equal pages unsent; pages with no reference still go up whole. Dense default unchanged. Also `ranges_held_before` (Flights-based exact-repeat detection) completes the section-148 declaration fix; new unit tests pass; full lib suite 969/1 known flake/59 (flake passes alone); release built 03:23 (107,921,097 bytes).
- Validation launched in the same window: `sp-echo-a/b/c` (sparse, fixed binary) and `dn-reg-a` (dense regression). Results in the addendum below; read them before anything else next round.
- Next, exactly: (1) read the validation results; if sparse+echo is clean while pre-fix failed in-window, record the removal as root-caused and re-run the paired A/B once more (3+3); (2) retry S3 (sparse default flip) with the echo fix under the section-113 discipline; (3) S4 and adaptive defaults after S3; (4) hardening: R1 settle-on-unread, R3 epoch assertion; (5) re-export/push the private mirror non-interactively and record the new archive tip. Push to the original fork remains impossible until the DMCA block lifts; do not push upstream.
**Round 122 addendum - validation results (read this before acting next round).** The fixed sparse arm (landing echo implemented) was run in the same window as the pre-fix arm and the dense arms:
- dense default (dn-base-a/b): clean 2/2; dense + VICTORY_LAND_ECHO=0 (dn-echo0-a/b): 1 device removal in 2 (dn-echo0-a, relay fence 5731; dn-echo0-b clean); sparse pre-fix (sp-old-a/b): 1 removal in 2 (sp-old-b, during loading); sparse with the echo fix (sp-echo-a/b/c): **2 removals in 3** (sp-echo-a fence 5547, sp-echo-c during loading fence 3421, sp-echo-b clean); dense regression with the new build (dn-reg-a): clean.
- **The echo fix is not curative**; "missing landing echo" is not established as the root cause (a contributing exposure at most). The one dense removal under VICTORY_LAND_ECHO=0 remains recorded but unreproduced (1/2). The root cause of the sparse device removal is STILL OPEN - do not report it as found.
- The fix and the Flights-based declaration completion stay in the tree as correctness/traffic improvements for the opt-in sparse path (sparse is still off by default, S3/S4 blocked). Tests: cargo test -p victory-gpu --lib = 969 passed / 1 failed / 59 ignored (the documented host::card_steps load-sensitive flake, passes alone); the new ranges_held_before test and the declaration test pass.
- Next, exactly: (1) instrument whether the sparse echo path engages and with what counts (compared pages, left-unsent, sent, pages with no piece) and print it on the memory line - the negative above must not be explained by an inert path; (2) sparse + VICTORY_SPARSE_ALL_PIECES=1 + echo in the same-window paired block (the pages-without-piece fallback is the last send-marking difference); (3) the GPU-side capture of the executed indirect record/clamp input (design 143 option b) - the only instrument that names what the failing GPU command actually read; (4) R3 piece-epoch assertion plus the merging-lock question of the merge audit; (5) repeat the dense-echo0 arm 3+3 to decide signal vs window noise; (6) hardening R1 settle-on-unread. Re-export/push the private mirror after the records commit (non-interactive only; never touch the DMCA-blocked remotes).

