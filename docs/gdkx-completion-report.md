# Report A — Existing GDKX Work Completion

Revision of record: `73db588` on `feat/pc-native-memory` (this report commits after it; every test/measurement below was run at
the stated revision or is explicitly labelled as a cited prior record). Read-only audits that fed this report: task-85 (GDKX
completion), plus the cross-cutting task-88 benchmark audit. Nothing in this report is a performance claim.

## 1. Original scope reviewed

`docs/research/gdkx-start-plan.md` (552 lines, written at `8866d77`) commits to: **G1** official-header ABI calibration of the
Xbox tables/constants (first task G1a: queue/list layouts, device version, descriptor storage, root flags), **G2** FSSM/XDAT
record-field calibration on the 2,010 saved containers, **G3** remaining FSSM flag bits, **G4** the `xg_xs` oracle grid
(size/alignment/planes/mips/tiling, D1-D13), **G5** (a) re-run of the 225-shader baseline, (b) GDK `dxil.dll` validator pairing,
(c) HASH cross-check, (d) GS/HS/DS/lib corpus coverage + shortcut audit, **G6** BCPack oracle (closed, no new work); later
design extensions: GFX10 instruction census R1-R15, D2 metadata planes, mesh-link, D10/D11 acceptance classes. Binding
boundaries: no NDA material in the repo, no E:/corpus writes, no GDK in build/CI, no wholesale translator replacement, no
table reorder on header evidence alone, owner fork only, no unverified 'closed' claim.

Compliance spot-check (this task): `git ls-files` = 478 files, no GDK header/CSV/DLL/title container tracked; the only tracked
binary is the pre-existing `crates/victory-formats/src/bcpack-tables.bin` exception; only `docs/research/gdkx-*.md` match GDKX
names. **No unrelated GDKX scope was introduced.**

## 2. Work already completed before this task

Last GDKX round = design 228 (`79fdd2c`). Completed then (source-confirmed at HEAD, with design sections): G1a ABI calibration
with tests (queue/list/device/object slot tables, descriptor increments 32/16/112/128, root flags bits 24/25; design 169/171);
D1 RTV increment fix, D8 barrier width, D2 heap type 4, D3-D7 record corrections (design 172/178); D12 title never calls
`XGSetHardwareVersion` (design 182); G2 FSSM/XDAT calibration with V1-V14 (design 170/174); G3 flag word (bit 5 wave32, bits
16-25 user SGPR, bits 2/26 fetch shader; design 173/184, U1/U4 settled); G4 XG oracle D1/D3-D10(partial)/D13 fixed with
deterministic + env-gated tests, R1-R7 acceptance, 2,214-row accounting (design 180/186/188/189/197-199/204); G5a offline
26,180/26,180; G5b PSV0 fix + GDK validator 2,009/2,010 (design 175/176); G5c HASH 2,010/2,010; G5d/G5e merged-stage and
shortcut pins; mesh-link default ON with CPU pins (design 183/184); R2 wave64 measured/decided as documented approximation
(design 194/208-218); R8 complete (design 219-228); XMem header layouts; G6 BCPack 37/37 (worklist round 64).

## 3. Work completed during this task

1. **HEAD evidence box closed (Item 0 of the completion audit).** At the start revision (`2605d7d`):
   `victory-gpu` **1021 passed / 0 failed / 62 ignored**; `victory-hle` **432/0/6**; `victory-shader` **519/0/9**;
   `victory-formats` **90/0/9**; `XG_ORACLE_DIR`-gated `external_layout_oracle` **passed**: 2,214 rows, 918 layout rows in 122
   cases, 10 copy rows, **deferred 19**, **reported mismatches 0** (was 27). This closed the evidence debt created by the later
   A-F edits (`xmem.rs`) and the absent post-revert run.
2. **c19 decision (XG oracle).** The official library answers a degenerate HTILE layout (total size 0, alignment 16,384) for a
   colour format with the depth/stencil bind; the layer keeps its normal Series layout. Now an **asserted intentional
   divergence** in `grid_layout_case` (`crates/victory-hle/src/modules/xg.rs`): both signatures are asserted, so a change on
   either side fails the oracle test and reopens design 190/203 instead of printing 25 silent mismatch lines. `grid_deferred`
   no longer owns the c19 class.
3. **D11 decision (VAR modes 28/31).** The official lays them out (size 4,194,304 / align 131,072); the layer refuses them by
   decision (address arithmetic unmeasured; no title call observed). Now **asserted** in `grid_swizzle_enum`: the recorded
   official geometry and the layer's refusal are pinned, so a change on either side reopens D11. Modelling stays deferred until
   the out-of-tree VAR probe grid exists.
4. **v5 metadata recorded as an explicit deferral (corrects the audit's 'hidden gap' reading).** `d2_skip` skips `hw != 4` rows
   with the reason 'version 5 (the layer models the version 4 rules)' (`xg.rs:3533-3535`); 85/606 D2 rows are v5 and were
   counted as deferred, not silently compared. The `XGSetHardwareVersion` comment now states that both bank tables are
   implemented (`xg.rs:413`) while the metadata rules are v4 and v5 metadata is deferred by the D2 test.
5. **ABI O1 confirmed unmet, not broken:** `C:\work\gdkx-tools\abi\` does not exist, so the plan's G1a acceptance criterion
   2 (persistent parser + byte-identical JSON diff) remains an evidence debt (process artefact, no code).
6. **PSV0 single source of truth (item 5).** The all-ones input-to-output dependency masks were written twice (PSV0 table in
   `emit/container.rs` and `dx.viewIdState` in `emit/shader.rs`); the official validator regenerates PSV0 from the module and
   byte-compares it (design 178 decision: one source plus byte-literal pins). Now `emit::container::dependency_word` is the
   single implementation and both serializations call it; `psv()` keeps its exact bytes (all-ones for input rows with declared
   outputs, zero past them). Added two tests: the mask table (0/1/31/32/33/64/65, past-the-end) and a PSV0 byte pin for one
   input x one output = `[1, 0, 0, 0]`. Deterministic Stage 0 over the 2,010-container corpus is **byte-identical to the
   archived anchor** (4,020 containers/291 duplicates, 1,970/1,970 programs, 3,392,076 IR, sorted `--list` SHA256
   `565067d5…`); full `victory-shader` suite **521/0/9**. Correctness verified, no performance claim (none intended).
7. **Traceability record:** `docs/gdkx-shader-perf.md` carries the four audit summaries, the metric/protocol notes, the Stage 0
   anchors and every decision above with revision/evidence labels.

## 4. Correctness tests and results (this task)

| suite | result | where recorded |
|---|---|---|
| `cargo test -p victory-gpu --lib` | 1021 passed / 0 failed / 62 ignored | docs/gdkx-shader-perf.md §10 |
| `cargo test -p victory-hle --lib -- --test-threads=1` | 432 / 0 / 6 (re-run after the c19/D11 test edits: same) | §10 |
| `cargo test -p victory-shader --lib` | 519 / 0 / 9 (before this task's changes); **521 / 0 / 9** after the PSV0 refactor | §10/§13 |
| `cargo test -p victory-formats --lib` | 90 / 0 / 9 | §10 |
| `XG_ORACLE_DIR`-gated `external_layout_oracle` | 1 passed; 2,214 rows; deferred 19; **reported mismatches 0** | §10 |
| new PSV0 tests | `dependency_masks_are_all_ones_for_the_output_scalars`, `the_psv0_dependency_block_is_pinned_for_one_scalar` | §13 |
| deterministic translate identity after the PSV0 refactor | identical tally + sorted `--list` SHA256 `565067d5…` | §13 |

## 5. Remaining deferred issues / blockers (documented, not hidden)

1. **MODE/f16 coverage (DEC+TEST, largest correctness surface).** Tracker `emit/lower/round16.rs` covers part of the sites;
   design 205 lists the uncovered ones (`v_fma_mixlo/hi_f16`, packed `v_pk_*_f16`, f16 interpolation results, d16
   load/sample/buffer conversions, wave f16 sum), modes 1/2 and the no-write default, two stale comments. Remaining work is a
   decision (documented approximation + pins vs extend the tracker site-by-site behind a switch) plus the owed
   `VICTORY_F16_NEAREST` A/B. **Blocker: a correctness decision, not evidence of a defect in the measured windows.**
2. **mesh-link residual (CODE/TEST).** Link failures are warn + `None` (`pipeline/host.rs:749-792`) and are not counted in
   `pipeline::refused`; the PSO-level depth-only/no-pixel case has no test (design 183 owed item). Small, bounded; open.
3. **Translation-guard pins (TEST):** env-gated corpus instruction census T1, opcode class inventory T2, first-lane switch pin
   T5, MODE/dropped contract T7, fused-FMA emitted-form R4. Test-only; open.
4. **ABI record items:** O1 parser + JSON diff (unmet evidence debt, directory absent); O6 console root-signature flag bits
   24/25 are dropped with a DEBUG log only (`root.rs:29-34,92-103`) and whether the title sets them is UNKNOWN - needs one INFO
   census + a title run to decide; O4/O5 keep (older header/title-stub slots above the title's level unverified); O7
   missing-slot stub warns once per slot.
5. **Record-only unknowns (no layer consumer):** D2 heap type 4 leftovers (unbounded semantics, slot 0x58 border-colour
   table), 0x38 `GetTexelCoordinate` contract, G2 U1-U10/G3 U1-U8 residual field meanings, and the docs index gap
   (`docs/engineering-worklist.md` indexes GDKX rounds 166-185 only; design 186-228 live in pc-native-memory.md/handoff).
6. **Out of scope by decision (not blockers):** MSAA/DCC metadata planes (documented-degraded with revisit triggers, design
   190), Xbox One layouts (Scarlett only), GS/HS/DS/lib containers (refused by design), R2 lowering approximation by hash, R5
   reciprocal ~1-ULP approximation, v5 pipe selection for the title-facing computer (0 title calls).

## 6. What may and may not be claimed

**May be claimed:** the completed items above with their design sections and test locations; the current XG surface is live and
clean in the measured windows (a current-binary log re-read shows 7 XG census lines, 2 v4 one-mip layout lines, 0 'no texture
layout' refusals, failure_lines=0, world_reached=True); no known GDKX title-correctness defect is open in the measured windows.
**May not be claimed:** full XG oracle parity (27 mismatches now asserted-but-divergent in two deferred classes), v5 metadata
parity, heap-type-4 title use beyond the measured 60 s window, GS/HS/DS/lib coverage, exact f16 rounding inside MODE scopes, or
'the whole GDKX workstream is complete' without the decisions in §5 being taken. No GDKX result in this report is a
performance claim; the OPEN device-removal class belongs to the memory workstream and is not attributed to GDKX.
