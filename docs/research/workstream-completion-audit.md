# Workstream 1-2 completion audit (pre-GDKX)

**Status:** read-only audit, 2026-12-02 15:2x Asia/Shanghai, by `workstream-completion-auditor`
(shared task `task-13`). Repository `C:\work\victory`, branch `feat/pc-native-memory`,
**HEAD `975c076`** ("design 164 + research note: fs0 forensics ..."; design/handoff through
design 164 / handoff round 158). The code tree at this anchor is identical to `61704bf` (commit
`975c076` changes docs only, `git show --stat`: `docs/pc-native-memory.md`,
`docs/research/fs0-removal-forensics.md`), so every `file:line` below is the committed tree's.

**Working-tree state at read time (not part of the HEAD reading):** dirty with the in-flight S4
cleanup (shared task `task-12`, `s4-cleanup-implementer`: `crates/victory-gpu/src/host.rs`,
`host/place.rs`, `host/send.rs`, `shadow.rs` modified; at the first read +91/-420 in three of
the four files). A release-timing capture block `cla-fs0-1 / cla-def-1 / cla-fs0-2 / cla-def-2`
(design 164) is running; no `summary-cla-*` existed when this audit read. `target\release\victory.exe`
= 108,332,919 B, sha256 `6587B577...` (the round-157 shipping census release).

**Constraints honoured:** no build, no title run, no commit, no binary copy; `C:\work\victory-test`
and `E:\` opened read-only; the only file written is this one.

**Mandate source.** The live goal text was not readable from this subagent session (`get_goal`
returns null), so the criterion set is taken from (a) the handoff's own summary of the goal's
four workstreams (`docs/pc-native-memory-handoff.md:1189-1219`), which the handoff records as
committed with the goal (`0b04d7d`, goal revision 4), and (b) the criterion list in this task's
brief. They agree; the handoff text is quoted verbatim below. **Caveat:** if the live goal text
carries wording beyond the handoff summary, this audit has not seen it.

**Evidence labels** (project convention): **EXPERIMENTALLY-VERIFIED** = re-read in a saved run
artefact; **SOURCE-CONFIRMED** = read in the committed tree; **DOCUMENT-SUPPORTED** = the
committed record states it (not re-measured here); **INFERRED**; **UNKNOWN**.

**One-line answer.** Workstream 1 is implemented, default-ON, deterministically tested and A/B-backed
on earlier same stages; workstream 2's migration is complete and its identified defects are fixed,
but two of its "Done means" criteria are still open: **obsolete-path cleanup** (F2-F8, in flight as
uncommitted work) and the **final A/B / failure-counting record** (the plan exists, the record does
not). Verdict: **NO-GO for GDKX today, GO after those two cheap blockers plus one post-cleanup
default confirmation run**; the open descriptor/non-record device-removal class does not block the
start, provided the record scopes it (section 4).

## 0. The mandate as recorded

`docs/pc-native-memory-handoff.md:1191-1219`:

- The order is binding: **the two memory workstreams are completed first; the GDKX workstream
  starts only after both are done.** The supporting workstream (4) may be touched whenever it
  unblocks a memory item and must not delay them.
- **Workstream 1 - memory architecture mainline, mechanisms** (design 11-20, 42, 44, 46-60, 72,
  machinery of 79-95): allocation/ownership, host<->GPU relationship, mapping, residency,
  transfer, synchronization, cleanup. *Done means: implemented, correct, default-ON per the
  universality rule, deterministic tests, same-stage runs.* Recorded estimate at the time:
  ~85-90%.
- **Workstream 2 - complete migration and verification** (design 21, 34, 45, 79-95): phase 4 S3,
  S4 (dense-mirror deletion, by-address one-buffer rewrite), the divergent card-side copy's
  writer, the class gate as its own switch, the adaptive-default review under a quiet machine and
  a heavy world, the held-copy slot-eviction design, the final A/B and failure counting, and
  removal of the obsolete paths, tests and diagnostics. *Done means: old paths removed, every
  default backed by A/B, no unresolved divergence, old and new semantics never mixed.* Recorded
  estimate: ~60-70%.
- Completion order **1 -> 2 -> 3**, with 4 as support; any exception (a GDKX item needed to verify
  a memory decision) recorded at the time it is taken (`handoff:1218-1219`).

The universality rule is design 22 (`docs/pc-native-memory.md:917-954`): the layer must run on
any Windows 11 system; the test laptop may evidence a default but never require it; every mechanism
this branch adds has a fallback where the hardware differs; defaults may follow the host's own
**measured** figures (one host classification: `residency::small_host_ram`), never one machine's
limitations.

## 1. Workstream 1 - mechanism implementation: criterion table

| # | criterion (handoff:1195-1199) | status | evidence (design section / commit / run / test) | what is still missing |
|---|---|---|---|---|
| A1 | **Mechanism implemented** | **met** | Families landed and present at HEAD: card-side copies/windows/direct class (design 11-20, 42, 44, 46-50, 57, 59-60); `PreState` holder with sparse default (`shadow.rs:744-758`, commit `5a64a2c`, design 45/154) and lazy dense fallback (`shadow.rs:13034`, commit `e2ba312`, design 155 S4.2); by-address arenas one host buffer (`shadow.rs:792-801`, commits `2761c4e`/`1a0e36e`, design 155 S4.1); title-only sends + unmapped-send skip (`host.rs:14518-14541`, `host.rs:8744`, `host/send.rs:785`, commit `f316bb1`); clamp sanity rules (`indirect.rs:173-174,541,565`, `indirect/batch.rs:132-133,177-178`, commits `3d95f21`/`45964cd`/`efbe158`/`3545f3a`, design 151/153); F1 window routing (`memory.rs:555` -> `shadow.rs:11170`, commit `bb10173`, design 159); adaptive defaults inventory (design 156.1). Phase-4 stages S1-S3 done, S4.1/S4.2 done, S4.3 cleanup in flight, 156.2 closed with no mechanism (design 163/164). | none in implementation; the cleanup of obsolete mechanics is B1 below |
| A2 | **Correct** | **partly** | Defects found by the project were fixed and are tested: S3 validated `s3v-sparse-1..3` 0/3 vs `s3v-dense-1..3` 0/3 (design 154); S4.1 `s41-off-1/2` 0/2 vs `s41-on-1/2` 0/2 and `c41-def-1/2`, `c41-off-1` clean (design 155); S4.2 refuted then fixed: `s42c-new-2` fence 4542 / `s42d-new-3` fence 8187 against a clean parent arm, fix `f316bb1`, then 16 clean fixed-arm runs (`s42e` 6, `s42f` 4, `s42g` 6, zero fixed-arm removals; handoff round 149); three clamp classes captured/emptied (`corr3-3`, `res5-1`, `res7-1`; controls 3/7 removals vs fixed 0/12 valid, design 151/153); F1 - the audit's only correctness-class residual (design 157/5142) - fixed `bb10173`, pinned by `shadow::window_page_device_tests::a_title_window_keeps_the_title_page_while_the_arena_gives_the_buffer_address` (`shadow.rs:13410`), title run `q156-f1-1` clean, `windows=3`, exe `BD680FF3...`. Default-shape clean record since the fix: `fab-def-1/2`, `q156-f1-1`, `census-1`, `census-heavy-1` (verified in `summary-*.txt`), `q156-base-1/3` (design 156.1/162). | the open non-record/descriptor removal class is not attributed to any mechanism defect (section 4); the upstream send-path question stays open (design 151:4954). Neither is a known implementation defect in a mechanism. |
| A3 | **Default-ON per the universality rule** | **met** | Defaults and their evidence: sparse pre-state (`shadow.rs:744-758`; `5a64a2c`; design 154); arena one-buffer on unless `VICTORY_ARENA_ONE=0` (`shadow.rs:792-801`; `1a0e36e`); `SEND_UNMAPPED` on (`host.rs:14518-14526`, `toggled!`; `f316bb1`); clamp *empty-absurd* on (`indirect.rs:541,565`; `45964cd`/`efbe158`/`3545f3a`); pre-state file budget 12,288 MB small host (`shadow.rs:232-315`; design 18/41; row 1 kept, design 162/164); allocator trim 5 s small host (design 17; row 2); upload pool 128 MB small host (row 3); buffer pool off on a small host (row 4; `pool.rs`); mapped read-only 4,096 / mapped window 4,096-shared-small / arena card 4,096 (rows 5-7, design 5130-5133); window grid 256 KiB (design 57, five-grid same-stage A/B); direct class on (design 44, "on by default"); 30 s adaptive release near the card budget (design 72); stale placed-copy release (design 60); page-pool section window cap (design 59); F1 routing under `arena_one()` (`bb10173`). Fallback table for absent hardware and the one host classification: design 22; every refusal counted. The record-consistency audit re-verified the 156.1 inventory values at HEAD (SOURCE-CONFIRMED, `record-consistency-audit.md:104`). | row 8 (small-host classification) has no alternative arm on this 16 GiB host (final-ab-plan R16, "X": SOURCE-CONFIRMED + observational only - inherent, not a defect); the larger-host branch of the buffer pool is untested here by the universality rule's own allowance. |
| A4 | **Deterministic tests** | **met** (2 hygiene gaps) | Suite **1000 passed / 0 failed / 59 ignored** at `d9c4442` (design 5210). The only code change after it is the diagnostics-gated 156.2 census predicate (`resource.rs:3810`, `#[cfg(all(windows, feature = "diagnostics"))]`; `git diff d9c4442..HEAD -- crates/`), so the suite state carries at HEAD (SOURCE-CONFIRMED diff; not re-run here). Named pins: `pre_state_switch_tests::the_pre_state_default_is_sparse_with_full_and_dense_as_opt_outs` (`shadow.rs:768`); `the_arena_one_switch_is_on_unless_zero` (`shadow.rs:830`); `a_refused_sparse_pre_state_falls_back_whole_to_the_lazy_dense_side` (`shadow.rs:13034`); `the_dense_and_sparse_holders_take_the_same_bytes` (`shadow.rs:12932`); `a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against`; WARP tests for both clamp arms and both clamp paths (design 151/153); `send_unmapped_tests` (`host.rs:14544`); the F1 pin above; the H2 sparse model + `Holder::{Dense,Sparse}` merge differential (`d9c4442`). | test-invariant item 10 (no test calls `pre_state_line()` - SOURCE-CONFIRMED: only `residency.rs:816` and the definition `shadow.rs:564`); items 5/7/8/9 (stale-shape test, `Shadow::no_mirror` name, alias-expiry note, `place.rs` dead-arm decision) - test-only, ride B1. |
| A5 | **Same-stage title-run backed** | **partly** | Per mechanism, same-stage runs exist: `s3v-*` (S3), `s41-*`/`c41-*` (S4.1), `s42b-*`..`s42g-*` (S4.2 parent/old/fixed), `q156-f1-1` (F1), EA/EC/V1/V2/WC/RB/W2 (clamp rules), `q156-base-*`/`q156-hv-*`/`fab-*` (156.1 quiet+heavy, P-Q1), `census-1`/`census-heavy-1` (156.2). The P-Q1 quiet block (`fab-def-1/2`, `fab-dense-1/2`, `fab-arena0-1`, `fab-fs0-1/2` on `8C6AF953...`; design 162) measured R3/R4/R9/R10/R11's clauses at that stage. | the same-stage re-confirmation on the final shipping build of: the three clamp rules vs `VICTORY_INDIRECT_EMPTY_ABSURD=0` (final-ab-plan R5/P-H2), `SEND_UNMAPPED=0` causality (R8/P-H4), old-S4.2 vs fixed discrimination (R6/P-H3), descriptor probe second window (R2/P-H1) - all hot-window (a control arm must remove), opportunistic, not schedulable; plus the post-cleanup default confirmation run (B3). The running `cla-*` block is a class capture, not a default A/B. |

**Workstream-1 reading:** implementation is complete and the shipping defaults are all implemented,
on, tested and A/B-backed at earlier same stages. What is *not* final is same-stage evidence on the
last stage for the two late behavioural changes (clamp rules, `SEND_UNMAPPED`) and the open
stability class - see section 3. Estimate: **~95%** (INFERRED from the table; the mandate's
~85-90% predates S3/S4/156.1).

## 2. Workstream 2 - complete migration and verification: criterion table

| # | criterion (handoff:1200-1208) | status | evidence | what is still missing |
|---|---|---|---|---|
| B1 | **Old paths removed** | **partly** | Major deletions landed: `e2ba312` (S4.2: eager dense mirror, `Sides::Two`, `VICTORY_NO_MIRROR` and the class, `CARD_ALL`, `WINDOWS_OWN`, `CARD_WINDOWS_LATE`/`card_late_windows`, `SEND_TITLE`/`send_from_title`, `SEND_CHANGED`, `take_landed`/`land_echo`), `f316bb1` (S4.3 renames `MIRROR_*`->pre-state family, `Card::dense_side`, retired `upcheck::no_mirror_gate`, dead echo consts). At HEAD only the deliberate one-release alias remains from that set (`shadow.rs:242-247,396`; the test-invariant audit's sweep: 0 hits for the removed names, `test-invariant-audit.md:19`; git-grep re-checked here). | **at HEAD** (SOURCE-CONFIRMED `git grep`): F2 `note_landing` writer with no reader (`shadow.rs:8551`, call `:9675`); F3 `keep_stores`/`stores_kept` + deferred `place.rs` sites (`shadow.rs:8709,8715`, `memory.rs:799`, `host/place.rs:441,459,478`); F4 six review switches still parsed: `VICTORY_SEND_FILL` (`host.rs:515`), `VICTORY_SEND_REF_DIFF` (`host/send.rs:381`), `VICTORY_SPARSE_ALL_PIECES` (`shadow.rs:8839`), `VICTORY_SPARSE_PRIVATE` (`shadow.rs:1015`), `VICTORY_SPARSE_ECHO_STATS` (`shadow.rs:5132`), `VICTORY_SPARSE_DECL_REFILL` (`shadow.rs:940`); F5 live comments citing deleted `send_changed`/echo mechanics; F6 `Shadow::no_mirror` (`shadow.rs:9108` + 4 tests); F7 aliases with no recorded removal boundary; F8 `VICTORY_CARD_CPU_HEAP` gated on the dense-send-era `own_sends()` (`shadow.rs:471`, `host.rs:7475`); test-invariant items 5,7,8,9,10; the rejected `VICTORY_VIEW_HEAP_CLAMP_FITTED` probe (`descriptor/host.rs:33-42`) needs its keep/delete decision recorded. **In flight:** task-12's uncommitted edits remove exactly this class (working tree at first read: `host.rs`, `host/send.rs`, `shadow.rs`, +91/-420; the F4 switch reads are already gone from the working copy). Not committed => not counted as done. |
| B2 | **Every default backed by A/B** | **partly** | 156.1 rows 1-7 have quiet + heavy arms and every default was kept: row 1 `q156-base-1/3` vs `q156-fs0-1/2` (design 156.1/160/162; **corrected by design 164: the two `=0` removals are not shown arm-causal; file-backed arms also removed; the default stands on the absence of any measured benefit from `=0` + design rationale**); rows 2-4 `q156-trim0-1/2`, `q156-up0-1/2`, `q156-buf1-1/2` + heavy `q156-hv-*`; rows 5-7 `q156-mro2-1`, `q156-win0-1`, `q156-arena1g-1` (no cap binds); S3 `s3v-*`; S4.1 `s41-*`/`c41-*`; F1 `q156-f1-1`; window grid design 57; direct class design 44; 30 s release design 72. P-Q1 re-measured the defaults/dense/arena0/fs0 arms at that stage (design 162; summaries verified). | final-ab-plan R5 (clamp rules same-stage on the final build), R8 (`SEND_UNMAPPED=0` control), R6 (S4.2-fixed discrimination) - all hot-window; R18 (declaration-refill A/B) needs a written waiver; row 8 is X on this host (A3). |
| B3 | **No unresolved divergence** | **met (scoped)** | The one divergent card-side copy (`0xafa3d00000` + 8 MB) is accounted for by `picked::written_through_picks` (`host/upcheck.rs:590-593`; design 105-107; consumed in design 155's audit correction 5017); the no-mirror class gate was implemented as its own switch (design 110, `4cb2882`) and then retired with the class it gated (`upcheck.rs:1711` comment; `f316bb1`; design 155 S4.2); S4.2 deleted the class entirely; the up-copy check remains a diagnostics-only instrument. The s4-residual audit's explicit "no finding" areas (carded copies never given CPU data, no staging/dense-mirror send path, merges use one holder and refuse a missing pre-state) close the divergence question for the migrated shapes. | one *related* upstream correctness question stays open and must not be called a divergence: why the card-side indirect argument page held `0x4dfa5a80` (design 151:4954, 153). It is defended by the clamp rules; a wrong-but-legal record would render wrong, not remove. |
| B4 | **No mixed old/new semantics** | **met (runtime semantics); residual cleanup caveat** | F1 was the audit's only correctness-class mixed-semantics residual ("the one item that blocks an 'old paths removed, no mixed semantics' claim", design 157/5142) and is fixed (`bb10173`, design 159; unit pin + `q156-f1-1` `windows=3` clean). The two-sided arena control path is a whole holder selected once per process (`arena_one()` `OnceLock`), the documented A/B control, not a mixed run (`s4-residual-audit.md:90`). Remaining F2-F8 are dead/hygiene code, F3 is a documented-unreachable deferred path, and the stale test models are test-only - none is mixed run-time semantics. | strictly, "old paths removed" itself is B1: the claim "old and new semantics never mixed" is now true at run time but sits next to dead old-era code until the cleanup commit lands. Write the claim only after B1. |
| B5 | **Final A/B and failure counting** | **missing** | The plan exists (`docs/research/final-ab-plan.md`, design 160: 20-row claim ledger R1-R20, historical failure table H1-H17, planned blocks P-Q1..P-CAP, counting rules, stage model); P-Q1 quiet block ran (design 162; `fab-*` summaries re-read here) and the diagnostics 1 s census / 240 s heavy run ran (design 163/164). No final record exists: R1-R20 are not adjudicated, there is no aggregate over >=2 windows with >=6 default runs and 0 removals, no scoped "class open" statement, no R18 waiver, no row-8 X record, no post-cleanup confirmation run, and the hot blocks P-H1..P-H4 have not run. The worklist still ends at rounds 151-156 (rounds 157/158 are in the handoff only). | everything in this row - it is the workstream's own named last item and its "Done means" criterion. |

### 2.1 Workstream-2 named items (handoff:1200-1208)

| item | status | evidence / remaining |
|---|---|---|
| Phase 4 S3 (sparse pre-state default flip) | **met** | `5a64a2c`, validated `s3v-sparse-1..3` 0/3 vs `s3v-dense-1..3` 0/3, tests, design 154 six-point decision record. |
| S4.1 by-address one host buffer | **met** | `2761c4e` -> default `1a0e36e`; `s41-*` A/B, `c41-*` confirmation; design 155 S4.1. |
| S4.2 dense-mirror deletion | **partly** | Implemented `e2ba312`, defect found (`s42c/s42d`) and fixed `f316bb1`; 16 clean fixed-arm runs; the stage's acceptance record is still owed (R7; closable from P-Q1 evidence) and the hot-window rate discrimination is owed (R6). |
| Divergent card-side copy's writer | **met** | picked-written accounting (`upcheck.rs:590-593`); design 105-107/110; design 155 audit correction 5017. |
| Class gate as its own switch | **met (then retired with its class)** | design 110 `4cb2882`; retired `f316bb1` with the comment at `upcheck.rs:1711`; design 155 S4.2. |
| Adaptive-default review (quiet + heavy) | **met** | design 156.1 rows 1-7 + heavy rows (design 5165-5175); every default kept; row 8 X (R16); row-1 wording corrected by design 164. |
| Held-copy slot-eviction design | **met on evidence (no mechanism landed)** | design 156.2 plan; `superseded-eviction-design.md`; diagnostics 1 s census = 0 candidates in 120 s and 240 s worlds (`census-1`, `census-heavy-1`); design 163/164 close it; the switch stays documented, not built. |
| Final A/B and failure counting | **missing** | B5 above. |
| Removal of obsolete paths, tests, diagnostics | **partly** | B1 above; in-flight cleanup; S4.3 final record must state which inventory items executed (s4-residual audit next action 6). |

**Workstream-2 reading:** the migration itself is complete on the default path and its identified
defects are fixed; what remains is cleanup plus the final verification record. Estimate: **~90%**
(INFERRED); the mandate's ~60-70% predates S3/S4/156.1/156.2.

## 3. Ranked remaining items (what blocks a defensible "workstreams 1-2 complete" claim)

| rank | item | blocks the claim? | why / evidence | effort |
|---|---|---|---|---|
| 1 | **Final verification record** (B5): adjudicate R1-R20 from the evidence already on file; fill the P-Q1 row and the aggregate; record S4.2-fixed acceptance (R7), the R18 waiver, row-8 X; write the scoped class statement ("open: non-record/descriptor removal class; no device-removal-closed claim"); list the owed hot blocks as carried-forward. | **YES** (explicit "Done means" criterion, and no closure may be claimed without it - design 160 flag 1) | final-ab-plan §3-§5; evidence on file: design 154, 155, 156.1, 160, 162, 163, 164; `s3v-*`, `s41-*`, `c41-*`, `s42b-*`..`s42g-*`, `q156-*`, `fab-*`, `census-1`, `census-heavy-1`. No new title heat needed. | one design section + handoff/worklist append (docs only) |
| 2 | **S4.3 cleanup commit** (B1): F2/F3/F4/F5-F8 + test-invariant items 5,7,8,9,10; record the F7 alias removal boundary and the probe keep/delete decision. | **YES** ("old paths removed") | s4-residual-audit F1-F8 and next actions 1-6; test-invariant audit items 5-10; SOURCE-CONFIRMED code anchors in B1; the cleanup is already in the working tree (task-12) - it needs review, suite, commit, not new design. | one code commit + `cargo check` both feature sets + full lib suite (expect 1000/0/59 modulo the test edits) |
| 3 | **Post-cleanup build + one quiet default confirmation run** | **YES** (the final-ab-plan's close-out step; the current shipping binary `6587B577` has no title run, and P-Q1 ran `8C6AF953`) | final-ab-plan §5.6 and R20; design 162/163; the run must show world reached, 0 removals, memory lines equal modulo names, `windows` 2-3, no `SEND_UNMAPPED` warning, `exe_sha256=` recorded (patched harness). | one build + one 60 s run |
| 4 | **Open descriptor/non-record stability class** | **NO** for starting GDKX; **YES** only for a "device-removal closed"/"0 removals" sentence | section 4. The goal does not require zero removals; the class is pre-existing (parent S4.1 default removed `s42b-parent-1` fence 3706) and not attributed to a migration mechanism; the class's capture path is retained and the `cla-*` block is running. Conditions in section 4. | carried as an open item; opportunistic captures |
| 5 | **Hot-window same-stage blocks** (R2 second window, R5 clamp rules vs `EMPTY_ABSURD=0`, R6 old-S4.2 vs fixed, R8 `SEND_UNMAPPED=0`) | **NO if scoped as owed/UNKNOWN**; they are verification-strengthening, and they cannot be scheduled (need a window where a control removes) | final-ab-plan §6 flags 1-5 and §5: a cool block is "inconclusive, never support". They must be carried in the final record exactly as owed, not quietly dropped. | opportunistic; the lead keeps the serial title slot |
| 6 | **Record completeness** (docs): worklist rounds 157-159 (it ends at 151-156), handoff top banner (record-consistency R14), tail headings/round-date collisions (R19), row-1 wording pointer (design 164 corrects design 162's "strengthened" reading), 156.2 second closure evidence in the worklist/handoff | **NO** | record-consistency-audit R1/R2/R14/R19; design 164 item 4. Append-only. | one docs commit |
| 7 | **Related open correctness question**: why the card-side indirect argument record held garbage (design 151:4954; 153) - and its send-side family | **NO** for completion, but it is the one correctness thread left from the migration | The clamp rules make it harmless for device loss; design 151 says the send-side correctness work "stays on the list", and section 149/150's landing-echo fix was not curative. Keep as open, not as a divergence (B3). | unknown; needs the class's next capture |

**Order of work:** 1 and 2 are independent and both can be done now; 3 needs 2; 6 rides the same
docs commit as 1; 4/5/7 are carried-forward monitoring, not prerequisites.

## 4. The open descriptor/non-record stability class

**Status: OPEN, UNKNOWN mechanism; pre-existing; not a migration regression.** Record anchors:
design 158 (`docs/pc-native-memory.md:5149-5157`), 160 flag 1 (`:5190-5199`), 163 (`:5233-5237`),
164 (`:5241-5250`); `docs/research/descriptor-heap-audit.md`; `docs/research/fs0-removal-forensics.md`
(committed `975c076`).

**What is established (EXPERIMENTALLY-VERIFIED / SOURCE-CONFIRMED):**

- The `res8-1` capture is an ordinary **DISPATCH 31x1x1** of compute pipeline `d3e44e754b3eb6aa`,
  list 695 command 77/187 (op 6), not an `EXECUTEINDIRECT` and not a clamp-record class; no DRED
  page-fault VA was printed; the run was the pre-round-137 diagnostics build (descriptor audit
  corrections 1-2; design 158).
- The stopped shader is loop-free in both the translation and the title container, and it selects
  descriptors with `dx.op.createHandleFromHeap` on a data-derived index
  (`UMin(mul(cb0[2],336),999999)`; design 5053-5057; design 144).
- Candidate 1 (capped-heap index aliasing into the layer's dynamic band) was **refuted as a
  prevention** by the switch's own A/B: probe arm removed at fence 4501 while stock stayed clean;
  pair 2 both clean; the shipping clamp stays at the null slot and the probe is a rejected arm
  (`q156-vh-probe-1`, `q156-vh-stock-1/2`; design 158.3/5201-5203).
- The zero-send candidate is weakened by construction: the round-137 fix leaves unmapped send
  chunks out (card keeps its bytes), so zeros cannot be sent; mechanism engagement is proven in two
  heavy runs (`q156-hv-fs0-1:8944`, `q156-hv-up0-1:9039`), causality is not proven (R8 owed).
- The fs0 arm is **not causal**: both fs0 removals are inside the historical stock-arm ranges and
  file-backed arms removed in the same window; the best-supported reading is the same open class
  (design 164; `fs0-removal-forensics.md` `0.`-verdict).
- The class **pre-dates the S4 migration**: the parent S4.1 build's default arm removed
  (`s42b-parent-1`, fence 3706), and removals appear across binaries in hot windows.
- The default shipping shape has **no recorded removal since `f316bb1`** in the runs on file
  (`fab-def-1/2`, `q156-base-1/3`, `q156-f1-1`, `census-1`, `census-heavy-1` clean); the
  recorded post-fix removals are in switch-off arms (`q156-fs0-1`, `fab-fs0-1`,
  `q156-up0-2`) or older binaries. This is a clean record, **not proof**: the class is bursty and
  the project's own rule says a cool sample is inconclusive.

**Can GDKX start with this class open? Yes - provided the closure wording is correct.** Reasons:

1. **The goal does not require zero removals.** The mandate's completion criteria are
   implementation/migration/verification criteria (section 0); the class is not one of the named
   workstream-2 items - the only criteria it touches are "no unresolved divergence"/"no mixed
   semantics", and neither requires zero removals - and its causal mechanisms have been investigated
   and the device-loss exposure narrowed/defended. The only sentence the class blocks is a "device
   removals closed"/"0 removals" claim - design 160 flag 1 explicitly forbids it.
2. **It is not a memory-migration regression**: it exists on the parent S4.1 build's default arm and
   across binaries; no S4/S3 mechanism is implicated by the captures (non-record stop; probe
   refuted; fs0 not causal).
3. **No workstream-1/2 item depends on it.** The remaining WS items are cleanup (B1) and the final
   record (B5); both can be completed with the class recorded as open.
4. **The capture path is retained and cheap to keep**: design 158's env set, the clamp ring/source
   check, and the running `cla-*` release-timing block. It can run in the GDKX period on the next
   hot window while the lead holds the title-run slot.

**Conditions on starting GDKX with the class open (all four must be recorded):**

- (a) the final record states "open: descriptor/non-record device-removal class; no
  device-removal-closed claim" and every zero-removal statement is scoped ("no recorded removal in
  default-shape runs to date"; never "closed");
- (b) the class's capture plan and instruments stay in the tree and the next hot window is still
  run (the plan's P-H1..P-H4, plus the class capture);
- (c) any GDKX change that alters **translated shader code generation or descriptor access**
  (`createHandleFromHeap`, view-heap emulation, binding lowerings) is treated as touching the class's
  surface: re-run the capture/validation for it before attributing anything to the class - GDKX's
  open items are exactly translation/format changes (workstream 3);
- (d) if a **default-shape** removal recurs, implementation-defect-first applies: capture that exact
  build first (design 158 env set), classify (clamp-record / non-record), fix a clamp-class defect
  before continuing GDKX, and do not let the class be re-labelled "pre-existing" without the capture.

**Contingency:** the running `cla-*` block (design 164: release binary + non-feature-gated clamp
ring + source check, 2+2 interleaved, stop on removal) is designed to distinguish a clamp-record
from a no-record loss at release timing. If it captures a clamp record, the class becomes a
**mechanism defect** and item 5 becomes blocking (fix first, then GDKX). If it is clean or captures a
no-record loss, this audit's ranking stands.

## 5. GO / NO-GO for starting GDKX

**NO-GO as of HEAD `975c076`.** Two explicit "Done means" criteria are not met truthfully today:
workstream-2 **"final A/B and failure counting"** (B5 - the record does not exist; the plan does) and
workstream-2 **"old paths removed"** (B1 - F2/F3/F4/F5-F8 and the test items are still in the
committed tree; the cleanup edits are uncommitted working-tree work). Also owed: the post-cleanup
default confirmation run on the final binary (B3 in section 3). Claiming "workstreams 1-2 complete"
now would be a false closure claim under the owner's own evidence rules.

**GO once the three blockers above close**, expected in one working session and **without a hot
window**: (1) commit the reviewed cleanup with suite green; (2) rebuild and run one quiet default
confirmation; (3) write the final verification record with the per-row adjudication and the scoped
open-class statement. The open descriptor/non-record class **does not block the GDKX start** (section
4); the hot-window blocks and the related upstream question do not block it either, provided the final
record carries them as owed/UNKNOWN and no zero-removal sentence is written. The binding order
("GDKX starts only after both memory workstreams are done") is therefore satisfied by closing the
three cheap blockers, not by waiting for heat.

## 6. Exact next five actions for the lead

1. **Review and land task-12's cleanup** (working tree, 4 files): F2 delete `note_landing`/
   `landings`/`landing` + `SPARSE_ECHO[2]/[3]` and the wording; F3 delete or re-document
   `keep_stores`/`stores_kept` + `host/place.rs` sites (record the decision); F4 delete
   `VICTORY_SEND_FILL`, `VICTORY_SEND_REF_DIFF`, `VICTORY_SPARSE_ALL_PIECES`,
   `VICTORY_SPARSE_PRIVATE`, `VICTORY_SPARSE_ECHO_STATS`, `VICTORY_SPARSE_DECL_REFILL` with their
   counters/lines (record the 148 refill control's removal and waive R18); F5-F8 comments/name/
   alias-boundary/`own_sends` gate; test-invariant items 5,7,8,9,10; decide the rejected probe
   switch. Then `cargo check` both feature sets, full `cargo test -p victory-gpu --lib` (0 failed),
   and commit - review the diff yourself; do not touch the design records.
2. **Rebuild the normal release from that commit and run one quiet default confirmation** (60 s, no
   switches): record `exe_sha256=` from the patched summary, world_reached, `last_err_line` (no
   removal), the placement/pre-state/frame lines (equal to `fab-def-1/2` modulo the renames),
   `windows` 2-3, and no `SEND_UNMAPPED` warning unless real. This is final-ab-plan R20's close-out
   run and replaces the untested-on-`6587B577` gap.
3. **Write the final verification record** (new design section 165, from `final-ab-plan.md`):
   adjudicate R1-R20 with the evidence on file; add the P-Q1 row and the aggregate (state the
   default-run count and that no "0 removals shipping" sentence is claimed); record S4.2-fixed
   acceptance (R7) from `s42e`/`s42f`/`s42g` + P-Q1 figures; record the R18 waiver and row-8 X;
   record the class as OPEN with the section-4 wording and the owed hot blocks as carried-forward.
4. **Append the records**: handoff round 159 (cleanup + final record + class status; preserve the
   running `cla-*` trace) and worklist rounds 157-159 (it currently ends at 151-156); add the
   record-consistency audit's remaining pointers (top banner R14, tail headings R19, row-1 wording
   pointer to design 164). Append-only; no old text rewritten.
5. **Close workstreams 1-2 in the record with the scoped wording** ("mechanisms implemented, migrated
   and A/B-backed; obsolete paths removed in commit <sha>; verification record written; descriptor/
   non-record device-removal class OPEN and carried") and start GDKX; keep the four class conditions
   of section 4, run the next hot-window block when it appears, and re-arm the design-158 capture if
   a GDKX change alters shader/descriptor lowering.

## 7. Limits of this audit

- The live goal text was not readable from this subagent session (`get_goal` = null); section 0 uses
  the handoff's summary, which the handoff says is the goal's own text. If the live goal adds
  criteria, they are unseen.
- The suite count 1000/0/59 is DOCUMENT-SUPPORTED (design 5210 + commit d9c4442) and its
  carry-forward to HEAD is SOURCE-CONFIRMED only via the diagnostics-gated diff; it was not re-run
  here (no builds allowed).
- The working tree changed while this audit read (task-12 edits; HEAD moved `61704bf` -> `975c076`);
  this file reads HEAD `975c076` and treats the working tree as in-flight. If task-12 commits before
  this is read, B1 is closable by inspection of that commit (suite still must be taken from the
  lead's run).
- Not every line of `crates/victory-gpu` was re-read; claims are anchored at the cited file:symbol
  and at the committed audit notes (`s4-residual-audit.md`, `test-invariant-audit.md`,
  `descriptor-heap-audit.md`, `record-consistency-audit.md`, `fs0-removal-forensics.md`).
- Run counts are as recorded; no run was made for this audit and no arm is re-counted beyond the
  summaries named.
