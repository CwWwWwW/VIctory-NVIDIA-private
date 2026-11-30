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

Current test state: `cargo test -p victory-gpu --lib` = 947 passed / 0 failed / 57 ignored on the
GNU toolchain. The only flake is the tree's known
`host::card_steps::tests::places_written_after_sending_are_learned` (about one run in three under
load; passes alone). Build:
`$env:RUSTUP_TOOLCHAIN='1.98.1-x86_64-pc-windows-gnu'` and winlibs MinGW
(`C:\dshtools\winlibs\mingw64\bin`) on PATH; the MSVC toolchain is not usable on the test laptop.
`cargo xtask policy` has one pre-existing violation
(`crates/victory-loader/src/heap_sites/frame_users.rs`), not this work's.

## The next step: pre-state budget and decision (section 21 phase 2)

The negative result leaves one question: what holds the byte-level pre-state once the persistent
mirror goes? Section 21 lists the three candidates (a transient per-submission pre-state of the
declared ranges; a sparse pre-state only where shaders write; the file-backed mirror of sections
11/18 as the fallback). The work:

1. measure a frame's declared shader-write ranges (union, overlap, bytes) and the fetched-piece
   footprint (the ledger counts copies and bytes; `VICTORY_WALLS_TRACE=1` prints the frame line);
2. write the decision record on the mandate's six questions for the chosen holder, including what
   happens where the hardware/driver differs;
3. implement the chosen holder behind a switch with unit tests that keep `safecopy::merge`'s
   three-way contract, and the WARP refresh tests; no behaviour change with the switch off;
4. A/B the title with it on, then start phase 3 (sends from title memory) and phase 4 (one host
   buffer, re-scoped: the CPU side becomes the pre-state holder instead of null).

Two analyses are in progress for the later phases: `C:\work\analysis\phase3-sends.md` (every
place a send reads the CPU side today, and the ordering rules it must keep) and
`C:\work\analysis\phase4-one-buffer.md` (every use of `Card::staging`/`CardCpu`/the file arena
and what replaces it). They are drafts; fold what stands into the repo docs when the phases start.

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
