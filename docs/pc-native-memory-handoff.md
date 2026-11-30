# Handoff: the PC-native memory migration at `3c96528`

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
- sections 13/14/16: the failed experiments recorded (direct backing for system copies, a commit
  reserve) and why they did not land;
- section 21: the one-host-buffer design and its phases; take-mode is implemented
  (`safecopy::take`, chosen by `land::piece` under `VICTORY_LAND_TAKE=1`, opt-in) and A/B-tested
  in the title (both paths: no device removal, comparable frame times, correct picture).

Current test state: `cargo test -p victory-gpu --lib` = 948 passed / 0 failed / 57 ignored with the
switch off (the GNU toolchain is the only one buildable on the test laptop:
`RUSTUP_TOOLCHAIN=1.98.1-x86_64-pc-windows-gnu`, winlibs MinGW on PATH). `cargo xtask policy` has
one pre-existing violation (`crates/victory-loader/src/heap_sites/frame_users.rs`), not this work's.

## The next step: finish phase 2 (make take-mode the default)

Flipping `land::take_mode()`'s default fails four tests (a fifth is the known
`host::card_steps` flake). Two are already mode-aware (`land/tests.rs`'s
`a_piece_lands_what_the_card_wrote_in_its_parts`, `a_piece_waits_for_a_change_of_mapping`). The rest:

1. `land/tests.rs::landings_beside_the_title_and_its_refreshes_lose_nothing`: its title threads
   write the dwords `(w..LEN/4).step_by(4*97)` in even blocks; pass them out of the parts (they are
   the production `skip` set) and expect: `held == now` outside those dwords, the writers' values
   kept, and the landing's dwords (`(3..LEN/4).step_by(4*61)`, minus the writers') equal to `now`.
2. `shadow::land_tests::pieces_land_as_the_merge_one_by_one_lands_them`: it compares `land_card`
   with `card_merge_relay`; under take-mode assert the expected directly: title and CPU side = the
   card's bytes over the parts minus the dirty ranges and the sent-after-`after` ranges.
3. `host::refresh_tests::landings_title_writes_and_light_refreshes_at_once` (host.rs ~16930-17100):
   same re-derivation against `skip` (the title writes under flights are in the CPU side and dirty).

Then: flip `take_mode()` (keep `VICTORY_LAND_TAKE=0` as the rollback for one commit), run the suite,
delete `safecopy::merge` and its asm (`victory_safe_merge*` in safecopy.rs, the fault-map entry in
`failing_exit`, and the tests of the compare), run the title A/B once more, commit and push.

## Phases 3 and 4 (after phase 2)

3. Sends from title memory: `Shadow::take`/`copy`/`placed_copy`/`merge_under_writes` no longer
   write the CPU side; what a submission sends is read from title memory at prepare time (the
   write-watch ranges), keeping the ordering rules (`Card::dirty`/`sent`, the relay's flights).
4. One host buffer: remove `Card::staging`, `CardCpu`, the file arena (sections 11/18), the mirror
   accounting and the upcheck's use of it; `Shadow::data` is null for a carded copy; the audit in
   design section 21 lists every site that must handle it.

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