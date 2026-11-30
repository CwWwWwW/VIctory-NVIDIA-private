# Pre-state and one host buffer: the phase-4 audit (read-only analysis, 2026-11-30)

> **Status.** Planning material, not the design of record: `docs/pc-native-memory.md`
> sections 21-22 are. It was written as a read-only analysis of the tree at `e153b5c`, after the
> take-mode negative result (commit `e153b5c`) and beside the measurement counters of commit
> `39daffd`; nothing in the repository was changed for it. Working-environment paths that appear in
> it (`C:\\work\\...`, `E:\\...`) are not part of the repository. Fold what stands into the design
> document when the phase starts; the handoff names the staged plan.

# Phase 4 (re-scoped): one host buffer — complete removal audit, and the pre-state the merge needs

Status: read-only audit and plan for C:/work/victory, branch feat/pc-native-memory, HEAD e153b5c
("GPU memory: the take-mode merge is withdrawn - the CPU side is the reference, not a bridge"),
tree clean, 2026-11-30. It is the audit docs/pc-native-memory.md section 21 phase 4 calls for,
re-scoped by that same commit's negative result: the CPU side cannot become null, it becomes
the pre-state holder. Section 1 states the negative result and the pre-state options; section 2
fixes the semantics; section 3 is the grep-exhaustive site audit with each site's role and
disposition; sections 4-10 are failure modes, staged commits, test plan, rollback, the
ledger and diagnostics afterwards, open questions, and the searches that reproduce the audit.
Read section 1 first, then section 3.2 (the roles table), then the rest.

Evidence base: docs/pc-native-memory.md sections 11, 18, 21, 22 (the design of record, section 21
rewritten by e153b5c), docs/pc-native-memory-handoff.md (state at lines 21-58), the tree at
e153b5c, and the earlier measurements quoted in section 21 (copies 14.7-20.2 ms of a 69 ms
frame, sends 22.2 MB a frame in 19,667 ranges, 5,569 pieces compared and 321 fetched a frame,
mirrors alive 797-980 MB in file pages). No new measurement was taken for this document; no
cargo command was run for it (another agent holds the build).

What changed since the first draft of this audit (this matters for the plan):

- HEAD 6cb837b..e153b5c withdrew take-mode. safecopy::take, VICTORY_LAND_TAKE, land::take_mode
  and the two take-mode tests are removed; safecopy::merge is the only landing primitive again;
  land::piece calls it unconditionally (land.rs:662-663 in the new numbering); the two land
  tests that had been made mode-aware are restored to their unconditional expectations, and
  land::tests::a_landing_keeps_a_title_write_the_card_did_not_write (land/tests.rs:259) pins the
  rule that broke take-mode.
- docs/pc-native-memory.md section 21 phase 2 is now "Pre-state budget and decision", phase 3 is
  still "sends from title memory", and phase 4 is "One host buffer, re-scoped: the CPU side
  becomes the chosen pre-state holder rather than null; Card::staging, the file arena and the
  mirror accounting are replaced by it... with the pre-state's bytes reported as its own line."
- The handoff lists this document as an analysis in progress (handoff lines 55-58) and says the
  take-mode shortcut must not be re-landed without a byte-level pre-state (lines 60-63).

So phase 4's headline ("remove the mirror") is now two separate questions that must not be
conflated:

Q-A. Can the mirror stop being the *send source*? Yes. That is phase 3 (sends read title
     memory at prepare); the CPU side then supplies only the merge's reference.
Q-B. Can the CPU side stop being a *full-size copy mirror*? This is phase 4: replace it with
     the chosen *pre-state holder*. It cannot be removed outright.

## 1. The pre-state after the negative result

### 1.1 Why the CPU side cannot be null

safecopy::merge (safecopy.rs:239 at e153b5c) is a three-way rule over three byte ranges: title
memory now (the destination), the card's bytes now (fetched), and "held", the bytes the copy
sent / last observed the card holding. The rule: a fetched byte replaces the title's byte only
where it differs from held; where the card did not write a byte (fetched equals held), the
title's current byte stays, whatever it is.

A two-way take has only the title's current bytes and the fetched bytes: it stores every
fetched byte that differs from title memory. It cannot distinguish "the card wrote this newer
byte" from "the card did not write; this fetched byte is the older sent byte; the title has a
newer one". The negative result (design section 21, commits de84575..6cb837b) found two
independent loss cases in the tree's own tests:

1. A title CPU thread writes a byte after the send and before the landing. The byte is not in
   Card::dirty/Card::sent (those are filled at the next prepare, by merge_under_writes), so it
   is not in land_card's skip set (shadow.rs:7572-7589); a take writes the older sent byte
   over it. The tests are safecopy::tests::a_merge_puts_what_the_card_changed_and_nothing_else
   (safecopy.rs:571 at e153b5c) and merges_undo_no_write_of_other_threads (safecopy.rs:667);
   the failure report is land::tests::landings_beside_the_title_and_its_refreshes_lose_nothing
   and the new land::tests::a_landing_keeps_a_title_write_the_card_did_not_write
   (land/tests.rs:259); the whole-system case is
   host::refresh_tests::landings_title_writes_and_light_refreshes_at_once (host.rs:16920).
2. Two copies of the same title memory land in one job (land.rs:21-23: "two copies may hold the
   same title memory"). The second copy's fetch predates the first copy's landing; a take
   writes the first copy's landed bytes back to the older fetched bytes wherever the card did
   not write. Only a reference tells those bytes apart.

Design section 21's new invariant, quoted: "every fetched byte is merged against the state the
copy sent. The CPU side is the byte-level pre-state of the card's side. Any replacement must
supply that pre-state; a two-way compare cannot."

Therefore phase 4 does not delete a buffer; it decides who holds the pre-state, how large it
is, when it is created and updated, and what happens when it cannot be held. The audit in
section 3 classifies every current use of the CPU side into: send source (phase 3 removes),
pre-state (must survive in some holder), copy maintenance (shrinks with the holder), or
diagnostics/size accounting (must be re-derived to stay honest).

### 1.2 The four holders of the pre-state

The design of record lists three (section 21 "What this means for the migration"); the fourth
is the tree's status quo and the fallback of every other. Columns: what supplies the bytes,
when it is created, its size, how the merge's ordering rule is preserved, its fallback, and
its cost/risk.

H1. Transient per-submission pre-state of the declared ranges.
    Supplies: the copy's bytes as the submission starts, for the union of the ranges that
    submission declares its shaders write (Card::pending / Batch::take_declared, host.rs:12446),
    copied out before its lists run (CPU copy from title memory, or a GPU copy from the card
    into a per-flight buffer). Size: the union of declared ranges per submission in flight, not
    the copy size; the design's estimate is "several hundred MB of VRAM per submission on a
    small card", which is why it was rejected once; as system memory (file-backed) it is a
    per-flight allocation of the same bytes. Created: at prepare, after the send, before the
    lists are submitted; dropped when the flight lands (CardPlan lifetime). Ordering: each
    in-flight submission owns its immutable pre-state, so another flight's landing cannot
    change it; the merge reads it under the flight's own lifetime. Fallback when allocation
    fails: settle the flights and land before sending, or fall back to H4 for that flight.
    Cost/risk: an allocation and one copy of the declared bytes per submission per frame
    (declared ranges are the ones the merge fetches from, so this copy is pure overhead), and
    a VRAM/commit budget that scales with how much the title declares. Verdict: the honest
    long-term replacement for a CPU-side mirror, but it needs the declared-range measurement
    and a fallback; not the first step.

H2. Sparse persistent pre-state: the CPU side kept only for the 64 KiB pieces a copy ever
    declares as shader-written.
    Supplies: the same bytes the CPU side holds today, but only for declared pieces; a piece's
    entry is created at the first submission that declares a write over it, from the bytes the
    card holds then (equivalently: the bytes the send last put there, which are title memory's
    bytes at that prepare, since outside the write-watch's dirty set title memory and the card
    agree - the invariant the merge already relies on). Updated on the same events that update
    Card::staging today: a send (the sent bytes), a landing (the merged bytes, merge_piece's
    held update), and merge_under_writes (title bytes put in under a flight). Dropped: with
    the copy (no cheaper point is needed; keeping pieces once declared bounds the work). Size:
    the union of declared pieces over each carded copy's life, stored at 64 KiB granularity in
    the file-backed arena of sections 11/18; bounded by VICTORY_PRE_STATE_MB, with H4 (the
    stock D3D12 mirror) as the per-copy fallback when the arena is full. Created: lazily, per
    piece, at first declaration. Ordering: unchanged - the merge reads the pre-state under the
    same merging/before locks as today (shadow.rs:73-75, 7456, and merge_under_writes' lock
    order), and sends write it before the lists run, exactly where the current take writes
    Card::staging. Cost/risk: the full-copy mirror's *size* falls to the declared pieces; the
    CPU-side copy of the sent bytes remains for declared pieces only (the phase-3 change makes
    the send read title memory, so for declared pieces the pre-state update can copy from the
    same bytes, one pass); the copy that never declares writes gets no pre-state at all, which
    is the memory and time win the migration is after. Risk: a piece whose declaration is
    withdrawn and re-declared must be re-created (small), and the arena's failure path must
    land in H4, not in a take.

H3. GPU-side snapshot plus an exact per-dword diff (no CPU pre-state).
    Supplies: at prepare, the declared pieces are copied, on the card, into a per-flight
    snapshot; after the lists, a compare pass compares the card's current bytes against the
    snapshot and writes an exact changed-dword mask (not the 64 KiB piece hash that
    Card::before holds today, card_hash_bytes shadow.rs:788). The merge then has no pre-state
    to read: for each dword mask 1 it takes the card's word, mask 0 leaves the title's; the
    words to fetch are the flagged runs only (smaller than today's whole-piece fetches). Size:
    the snapshot is the declared pieces in VRAM per flight (H1's size in VRAM, plus the mask
    buffers); no CPU memory. Created: GPU copies at prepare; ordered with the lists; dropped
    with the flight. Fallback: no VRAM for the snapshot: settle or H4. Cost/risk: a compare
    rewrite (mask instead of hash, exact instead of piece), a per-flight VRAM budget, and the
    fetch/merge path changes more than H1/H2; it is the only option that actually reaches the
    "Shadow::data null" destination of the original phase 4, so it should be the option the
    ledger measures H2 against. Verdict: the target for after phase 4, not phase 4 itself.

H4. The file-backed full mirror as it is (sections 11/18).
    Supplies: exactly today's Card::staging; created at copy creation, file pages on a small
    host; ordering as today; fallback when a file cannot be made: the stock D3D12 system-
    memory mirror (shadow.rs:339-355). Cost: the copy's full size again, refreshed from title
    memory on every write-watched page (the 14.7-20.2 ms of copies a frame are dominated by
    this and by the landings), and the file arena's accounting. Verdict: not the destination;
    it is the fallback inside H2 and the A/B baseline.

### 1.3 Recommendation

Recommend H2 as phase 4's holder, with H4 as its per-copy fallback and H1/H3 as the later
steps that shrink it further. Reasons, in order:

1. It preserves the exact contract the negative result restored: every fetched byte is merged
   against a pre-state that is updated on send, landing and merge_under_writes, under the
   locks the merge already takes. The five tests in 1.1 stay as acceptance tests, unmodified.
2. It answers "what supplies the pre-state, when, how big": declared pieces only, lazily at
   first declaration, 64 KiB granularity, in the existing file-backed arena; bounded by
   VICTORY_PRE_STATE_MB, with the stock mirror as the per-copy fallback (so no card or host
   loses a path).
3. It is the smallest change from today's tree: the merge code (card_merge,
   card_merge_relay, land_card, safecopy::merge, merge_piece, merge_under_writes) keeps its
   shape and its locks; only the storage behind "held" changes from a dense mapping to a
   piece-indexed pre-state with a fall-back to the dense one. The audit's "join" table
   (3.2) is exactly the list of call sites to adapt.
4. It is A/B-able on hardware without risking corruption: at every point the switch selects
   between H2 and H4, both carry a complete pre-state, so the picture should be identical and
   the A/B reads the ledger and frame line, not the pixels.
5. H1 and H3 stay open as design work with the measurement phase 2 (design section 21 phase 2,
   handoff lines 39-53) will produce: the union/overlap of a frame's declared ranges and the
   fetched-piece footprint. H1 becomes attractive if the declared union is small beside the
   copies; H3 is the only route to a true single host buffer.

What phase 4 does not claim after this: the title's "one host buffer" is not attained for
shader-written copies. It is attained (a) for copies that never declare shader writes, which
need no pre-state at all: the read-only mapped class (shadow.rs:420), write-combined copies
whose shader writes stay on the card (wc_bar, shadow.rs:4234, 5672-5775), and windows no shader
writes (windows_by_use already counts shader-written windows separately); and (b) for the
by-address arenas, which have no compare and no merge by design (section 3.9), so they can
drop the mirror now. Those two are real, measurable wins and should ship in phase 4 alongside
H2; the rest keeps a pre-state.

## 2. Semantics after phase 4

I1. One host buffer per copy, plus at most one pre-state. Shadow.buffer is the copy's GPU-side
    host buffer (device-local for a Device copy, CPU-mapped for Mapped, shared for System,
    placed for Direct). A Device copy additionally has a pre-state (H2), which is not a second
    host buffer in the sense of the design: it is sparse, piece-granular, holds only declared
    pieces, and is the merge's reference. A copy that never declares writes has no pre-state.

I2. Shadow.data for a carded copy is not a dense mapping of the whole copy after phase 4. The
    recommended shape is that Shadow.data goes away as a raw pointer field and the copy's CPU
    side is reached through a PreState handle: pre_state.piece(offset) -> Option<bytes>,
    pre_state.put(offset, bytes), pre_state.take(offset, len) with the dense fallback (H4)
    behind the same API. That keeps every use site in section 3.5 compiler-checked: a site
    that wants the whole copy's bytes is a site that must be re-derived (the audit lists them),
    and a site that wants a piece's bytes is a merge site that keeps working.

I3. Title memory remains the CPU's authority for the copy's contents. The pre-state is the
    card's authority for "what the card held when the submission started", and it is updated
    by exactly the events that can change the card side without a landing: the send (the sent
    bytes), the landing (the merged bytes), and the title bytes put in under a flight
    (merge_under_writes). Nothing else writes it.

I4. The merge rule is unchanged: a fetched byte replaces the title's byte only where it
    differs from the pre-state; where it does not, the title's byte stays. Equivalently, the
    pre-state is updated to the merged result as merge_piece/card_merge do today
    (safecopy.rs:239-303, shadow.rs:7399-7424, 7477-7495). The negative result is the reason
    this invariant is stated as an invariant and not as an implementation detail.

I5. Sends (phase 3) read title memory at prepare; the pre-state is written from the same
    bytes where the range is declared (one pass may fill both), and from title memory for the
    declared pieces a send does not touch. No send reads the pre-state after phase 4; the
    pre-state is read by the merge only.

I6. Ordering is unchanged (design section 2, handoff): what shaders wrote reaches title CPU
    readers only after the landing; what the title wrote reaches shaders only after the send.
    The pre-state's locks are the existing merging RwLock and before Mutex (shadow.rs:73-75,
    5571, 6310, 7456); the send runs behind the flights it ran behind (QUEUE_ORDER,
    host.rs:4264; relay_fetched, shadow.rs:1970). Phase 4 changes storage, not order.

I7. Failure degrades to H4, never to a take. If the sparse pre-state cannot be created (arena
    full, temp file refused, no commit), the copy takes the stock D3D12 mirror exactly as
    today (shadow.rs:339-355's Shared path), the event is counted in the ledger as a pre-state
    fallback, and the merge is unchanged. There must be no code path where a fetched byte is
    stored without a pre-state comparison; a debug assertion in the merge entry enforces it.

I8. Diagnostics stay honest: the pre-state's bytes and the fallback bytes are reported on their
    own line; the old mirror line is replaced, not deleted silently; every counter that today
    counts "mirror bytes" is renamed and re-derived; at-rest checks that read the CPU side
    become checks that read the pre-state (which is what the merge uses), and carded copies no
    longer appear in the CPU-side duplicate census (section 8).

## 3. The audit

### 3.1 Roles

Every current use of Card::staging, CardCpu, the file arena and Shadow.data is classified by
what it does, because the negative result splits the old "remove" list into several
dispositions. The role of a site is one of:

- S, send source: reads the CPU side as the bytes to put on the card. Phase 3 removes this
  role (sends read title memory); phase 4 deletes the last sites once phase 3 is default.

In the phase-4 language asked for by the task: S and X are removed (S by phase 3, then

deleted), P is kept (reshaped to the pre-state holder), M is changed, N is kept unchanged,
D is changed, Z is changed (reused and renamed).
- P, pre-state: reads or writes the bytes the merge compares against. Survives phase 4 in H2;
  its storage changes from a dense mapping to a piece-indexed pre-state (with the H4 dense
  fallback behind the same call). Deleting a P site is a correctness regression - these are
  the sites the negative result is about.
- M, mirror maintenance: copies title memory into the CPU side, or sizes or allocates it.
  Under H2 it shrinks: only declared pieces are stored, lazily, instead of every write-watched
  page eagerly at copy creation.
- N, not mirror: data of a one-sided (System/Mapped/Direct/exact) copy. Keep as it is.
- D, mirror diagnostic: reads the CPU side to report on the two-sided machinery. Re-derived to
  the pre-state or to the card (section 8); it cannot just be deleted, or the ledger lies.
- Z, size/accounting: allocates, counts or frees the mirror. Replaced by the pre-state's own
  accounting; the file arena's implementation is reused (H2's storage), so the code is not
  deleted wholesale.
- X, delete with no counterpart: mechanisms that exist only because the CPU side was a dense
  mapping of the whole copy (the late-window CPU-side hand-over; the second system-memory
  side experiments).

### 3.2 Roles at a glance (the join table the plan is built from)

| Area | Role | Site count (section) | What phase 4 does |
|---|---|---|---|
| CardCpu (Shared/Private/File), MirrorArena, MIRROR_* statics, mirror_line, VICTORY_CARD_CPU_HEAP, VICTORY_MIRROR_FILE_* | Z | 3.3 (about 40) | Renamed and narrowed to the pre-state store; File arena reused for H2; Shared path becomes the per-copy H4 fallback; Private path kept as its fallback. The full-size eager allocation goes away (lazy pieces). |
| Card::staging, Card construction sites, buffer_sides | Z + M | 3.4/3.10 (7 construction sites, 1 field) | Card keeps only before/before_lock/size (hash twin); staging becomes a PreState handle; buffer_sides splits into one host buffer plus lazy pre-state creation. |
| Shadow.data writes/reads in refresh, take/take_landed/copy, card_changed/dirty/sent | S + M | 3.5/3.6 (about 25) | Send role removed by phase 3; maintenance shrinks to declared pieces; dirty/sent/TOUCHED bookkeeping removed with phase 3. |
| merge_under_writes carded branch, placed_copy carded write | P + M | 3.5 | Keep the pre-state write (P); drop the dirty push (S) once phase 3 is in. |
| card_merge, card_merge_relay, land_card held, safecopy::merge, merge_piece, land::piece merge call | P | 3.8 (about 15) | Kept, unchanged in contract; held comes from pre_state.piece(...) instead of self.data. These survive the negative result. |
| upcheck, refresh_check, stale_pages, same_bytes, card_held/card_data/card_sides | D | 3.11 (about 30) | Re-derived; the at-rest check becomes pre-state vs card vs title; stale_pages/same_bytes exclude or use pre-state pieces. |
| residency placement_line/mirror_line, frame-line card counters, procmem, compilemem, copystat | D + Z | 3.11 (about 20) | Pre-state line and pre-state bytes by storage; heap-class counts unchanged; procmem bytes split. |
| by_address arenas (Arena enum, changes_only, keep_stores, resend, ARENA_*_BYTES) | X (a send-side mirror, no merge) | 3.9 (about 20) | The one clean one-host-buffer win: Mapped (BAR) or System (shared) single buffer, no send, no pre-state; counters move to the ledger. |
| card_late/card_late_windows, VICTORY_CARD_ALL, VICTORY_WINDOWS_OWN second sides, windows_own | X | 3.4/3.10 | Deleted: each exists only to give a copy a second CPU-mapped side or a late dense CPU side; H2 has no dense side to share. |
| Tests and docs | - | 3.12/3.13 | Re-derived from the merge rule, not migrated blindly; the five pinning tests stay. |

### 3.3 Mirror storage and accounting (role Z, reshaped not deleted)

| Site | Today | Disposition |
|---|---|---|
| shadow.rs:141-148 CardCpu {Shared, Private, File} | the mirror type: stock D3D12 system buffer, private pages, or file-arena view | Rename PreStateStore; Shared = per-copy H4 fallback; Private = its fallback; File = H2 piece storage. Add piece indexing. Keep VICTORY_CARD_CPU_HEAP and VICTORY_MIRROR_FILE_MB as the fallback switches for the A/B. |
| shadow.rs:150-155 PRIVATE_CPU_BYTES, MIRROR_SHARED_BYTES, MIRROR_FILE_BYTES, MIRROR_FILE_REFUSED, MIRROR_FILE_CAPACITY | live mirror bytes by storage | Rename PRE_STATE_*; same counters counting pre-state bytes (declared pieces plus H4 fallbacks); add PRE_STATE_PIECES and PRE_STATE_FULL_COPIES for section 8. |
| shadow.rs:157-159 MIRROR_PAGE | 64 KiB arena unit | Keep (also the pre-state piece unit). |
| shadow.rs:161-187 MirrorArena, MIRROR_ARENA, unsafe impl Send | one sparse file with a range allocator | Keep as the pre-state arena. |
| shadow.rs:189-226 mirror_arena() | lazy arena creation, VICTORY_MIRROR_FILE_MB/DIR, small-host default (6144 MB), cfg(test) guard, log | Keep; log becomes the copies' pre-state is file-backed; the small-host default stays until the pre-state size is measured; VICTORY_MIRROR_FILE_MB becomes VICTORY_PRE_STATE_MB in the deletion stage (one-commit alias for the A/B). |
| shadow.rs:229-256 mirror_budget_mb + mirror_budget_tests | budget resolution | Keep, rename pre_state_budget_mb; test renamed. |
| shadow.rs:258-284 mirror_arena_make | sparse file create/map | Keep unchanged (H2 storage). |
| shadow.rs:286-319 mirror_take; 321-332 mirror_give | first-fit range take/give | Keep; a copy's declared pieces are contiguous in practice, so the piece map can allocate runs (fewer, larger arena takes). |
| shadow.rs:334-363 impl CardCpu | file first, then private pages, then stock shared buffer | Split: allocate_piece for a 64 KiB pre-state piece (File/Private/Shared); shared() serves the H4 fallback; dense allocate() stays only for H4. |
| shadow.rs:365-380 Drop for CardCpu | gives storage back | Keep, renamed. |
| shadow.rs:382-392 mirror_line | the ledger's mirror line | Replace with pre_state_line: pieces, bytes, storage split, H4 full-copy fallbacks, refusals; residency.rs:746 prints it (variable renamed), residency.rs:758 format slot. |
| shadow.rs:459-477 buffer_sides | allocates both sides or the one-sided fallback | Split: buffer_sides(size, make_card) allocates only the one host buffer for the class (card_for -> uav_buffer, else shared_buffer) and records the Fallback when the card refused; the pre-state is created lazily on first declaration (new Shadow::pre_state_for(piece)). The path where the mirror allocation failed and the card side was given back disappears. |
| shadow.rs:481-513 Card fields | staging + before + before_lock + dirty + sent + touched + me + size + arena | Keep before (hash twin), before_lock, size (+ a PreState handle, on Card or Shadow); dirty/sent/touched/me go with phase 3; arena goes with 3.9. |
| shadow.rs:665-673 CARD_BYTES | card side bytes and before-twin bytes | Keep; document CARD_BYTES[1] as pre-state pieces + hash-twin bytes. |
| shadow.rs:4858-4872 Drop accounting | subs counters by arena/window/card and the hash twin | Keep card/hash parts; delete Arena::Spilled/OnCard branches with 3.9. |
| shadow.rs:5275 let_go_idle staging.shared condition | keeps a window alive while a slot shows the old CPU side | Delete with card_late (3.4). |
| host.rs:6320 PRIVATE_CPU_BYTES log | per-frame CPU mirrors in pageable process memory | Rename to pre-state in private pages; print when nonzero. |

### 3.4 Card construction sites, Card fields, late-window and second-side experiments

| Site | Today | Role | Disposition |
|---|---|---|---|
| shadow.rs:1294-1306 card_late_windows (Card staging = old buffer, Shadow::new(... old.data ...)) | a late card side whose CPU side is the old copy's buffer, so old slots see refreshed bytes | X | Delete the mechanism: card_late (1230), LATE_AT_ONCE (1243), card_late_windows (1256-1342), card_windows_idle_ms (1357), the CardLate copystat counters, and the windows_own half of its condition. H2 has no dense CPU side to hand over, and the switch is off by default. |
| shadow.rs:7510 test helper Card{Shared(none())} | unbacked test copies | - | Re-derived (3.12). |
| shadow.rs:7714 land_tests copy_of Card{Shared(buffer)} | test copy with dense CPU side | - | Re-derived (3.12): H4 dense helper so the merge tests keep their reference; a second H2 helper. |
| shadow.rs:8293-8310 lookup Card{staging} | production carded buffer copy | Z/M | Restructure: card_admission -> one uav_buffer (or ahead::card); pre-state lazy; no staging at construction; the mirror-refused one-sided branch disappears (System fallback still counted). |
| shadow.rs:8685-8721 by_address Card{staging} | arena copy CPU side | X | 3.9. |
| shadow.rs:8833-8849 made_window Card{staging} | production carded window | Z/M | Same restructure as lookup. |
| shadow.rs:497-507 dirty, sent, touched, me | send bookkeeping built on the CPU side | S | Phase 3 removes (card_dirty 1425, TOUCHED 738, SentRuns 1367, card_changed 7159, card_changed_runs 7164, take's send numbers). A phase-3 write journal replaces them, not duplicates them. |
| shadow.rs:820 card_all; 796-809 card_for shared fallback; 1096-1110 window_card_for; 1177 windows_own; host.rs:1344-1351 say_separation_switches | VICTORY_CARD_ALL / VICTORY_WINDOWS_OWN second system-memory sides | X | Delete (design D5 already lists both switches). A refused copy is a plain one-sided System copy. |
| shadow.rs:492 Card::before (16-byte hash per 64 KiB) | the compare change detector | P | Keep unchanged. |
| shadow.rs:509 Card::size | rounded card side size, hash coverage | P | Keep. |

### 3.5 Shadow.data and the dense CPU-side sites, one by one

Shadow.data is the field at shadow.rs:38, set by Shadow::new (5609) from its callers. The table
lists every read or write; a star means a carded copy can reach the site, which is why the
negative result matters. N sites never see a carded copy.

| Site | Today | Carded? | Disposition |
|---|---|---|---|
| shadow.rs:38 field; 5609-5653 Shadow::new | the dense mapping | yes | Replace with an enum CpuSide {Dense(ptr), Sparse(pre-state handle), None}: the N classes get Dense, carded copies Sparse (or None until first declaration), in-place None. A type change, not a null pointer, so every site below is compiler-checked. |
| shadow.rs:1294 card_late_windows old dense side | old CPU side | yes | Delete with 3.4. |
| shadow.rs:1499 stale_pages | compares a watched, non-place copy with title memory | yes | D: run only on N copies; carded copies are covered by the at-rest check (3.11). |
| shadow.rs:3397 find_all scan source | snapshot/held scan for non-carded | no | N: keep; debug_assert!(!shadow.carded()). |
| shadow.rs:5379 same_bytes filter and 5398 reads | census reads every copy | yes | D: read only Dense copies; report carded copies skipped and their pre-state pieces separately. |
| shadow.rs:5882/5896/5905 writing() snapshot | before bytes for non-carded shader writes | no | N: keep (carded returns before at 5825). |
| shadow.rs:5996 copy_back_with | compare and write for non-carded | no | N: keep; debug_assert. |
| shadow.rs:6073 relay_merge | non-carded relay merge | no | N: keep (carded returns 0 at 6060). |
| shadow.rs:6112 differing | scans data for non-carded | no | N: keep. |
| shadow.rs:6359 merge_under_writes held = data for carded | title bytes put in under a flight into the CPU side, marked to go up | yes | P + M: keep the pre-state write for the affected declared pieces (the merge must not later mistake them for shader writes); drop the dirty/sent push (S) with phase 3. |
| shadow.rs:6541/6551 merge_page_under_writes | per-page merge: carded writes held, non-carded writes data | yes | P + M: carded becomes pre_state.put(piece); non-carded unchanged. |
| shadow.rs:6831 refresh_check | title vs the copy after a trusted refresh | yes | D: for carded copies check only pieces with pre-state (the bytes the merge trusts); skip others and say so once. A non-declared piece need not be current because phase 3 sends read title memory. |
| shadow.rs:7040 take_landed data write | the landing-wrote-it echo stores title bytes | yes | M: the echo becomes the write journal's landing record (which the phase-3 send range choice needs); no dense store. note_landing stays. |
| shadow.rs:7083 take data write | the send source copy | yes | S/M: phase 3 deletes the send-source copy; for declared pieces take() may still update the pre-state from title memory (M). |
| shadow.rs:7117-7126 copy() | title -> data whole | yes | M: skip for carded copies (send reads title memory). |
| shadow.rs:7203 placed_copy carded write | title bytes into the CPU side so the compare does not take them | yes | P + M: keep as a pre-state write of the destination's declared pieces; drop the dirty push with phase 3. |
| shadow.rs:7212 card_data | exposes data to send::take | yes | Delete with phase 3 (S). |
| shadow.rs:7218 card_held | diagnostics read of the CPU side | yes | D: at-rest check reads the card instead, or pre_state.piece. |
| shadow.rs:7236 card_sides | staging + before + size | yes | D: pre-state handle + before + size; used by host.rs:7168 (send), 7344 (lazy sweep), upcheck.rs:560. |
| shadow.rs:7388 card_merge old = data | the pre-state comparison | yes | P: held = pre_state.piece(offset); function unchanged. |
| shadow.rs:7461 card_merge_relay held = data | the relay pre-state | yes | P: same. |
| shadow.rs:7598 land_card data.add(lo) as held | the landing's pre-state | yes | P: held = pre_state.piece(lo) (contiguous 64 KiB block). A missing pre-state for a fetched piece is a counted error, never a take. |
| shadow.rs:7633 land_back held (snapshot) | non-carded relay merge | no | N: keep. |
| shadow.rs:7794/7811/7868/7872 land tests | tests pass data buffers as held/CPU side | yes | Re-derived (3.12). |
| shadow.rs:9237 RecycledBuffer.data | exact pool (System copies) | no | N: keep. |
| host.rs:16896 Carded::send (test model) | copies the test CPU side to the test card | yes | Re-derived (3.12): H4 dense model for the acceptance test, plus an H2 model. |
| host.rs:17099-17126 (approx., landings test assertions) | a card copy CPU-side assertions | yes | Keep with the H4 model; add the H2 variant. |

### 3.6 The send path (role S, mostly phase 3)

| Site | Today | Disposition |
|---|---|---|
| shadow.rs:6562 update -> 6569 update_ranges -> 6738 update_free -> 6865 copy_stale -> 6948 take_all -> 7058 take | refreshes write-watched pages into the mirror, take() diffs them | Phase 3: update asks the watch, advances copied/ranged stamps, and for carded copies writes only declared pieces into the pre-state (M); the send-source copy goes. take_landed (6998), the send_changed path (7063), take's word-run diff and SEND stats are deleted or re-derived. |
| shadow.rs:1367 SentRuns, 1425 card_dirty, 738 TOUCHED, 7159 card_changed, 7164 card_changed_runs | the dirty/sent journal that numbers sends | Phase 3 removes; the write-watch journal replaces it. |
| host.rs:7046 card_take, 7107 card_record, 7167-7197 dirty -> staging -> CopyBufferRegion | the send list: CPU side -> card | Phase 3: the send source is the submission's own memory filled from title memory (host/send.rs take). The staging CopyBufferRegion branch (7172-7175) and the private-mirror fallback (7177-7179, snapshot_private_ranges 7554-7570) go. |
| host/send.rs:331 take, 381/389 card_data sources | copies the CPU side into the submission's memory | Phase 3: read title memory (safecopy::copy into own.memory); the pairs/scatter path keeps its shape; STATS text becomes out of title memory. |
| host.rs:1521 send_copied; host.rs:11543 send::own | after a title CopyBufferRegion, resend overlapping carded copies | With sends reading title memory the copy is already there; send_copied goes (or stays for System copies only). |
| host.rs:7181-7186 CARD_STATS[0..1], traffic::moved(UP) | counts mirror bytes sent | Keep, re-labelled read from title memory. |
| host.rs:7186-7196 before-twin transitions on sent copies | state transitions for the compare | Keep. |

### 3.7 Refresh maintenance on a carded copy (role M)

| Site | Today | Disposition |
|---|---|---|
| shadow.rs:5609 / lookup / made_window allocation | eager full-size mirror | Lazy: no CPU side until a shader write is declared. |
| shadow.rs:5807 writing() carded branch (5825) | pending range, no snapshot | Keep; create the pre-state pieces for the range here (first declaration is where they are born). |
| shadow.rs:6303 merge_under_writes / 6502 merge_page_under_writes | title bytes into the CPU side under flights | P/M: pre-state only, no dirty. |
| shadow.rs:6738 update_free / 6865 copy_stale | write-watched pages into the CPU side | M: for carded copies copy only pieces with pre-state (declared); skip the rest; copied/ranged stamps unchanged (they drive the send set). |
| shadow.rs:6865 copy_stale / 6998 take_landed / 6948 take_all | full-copy copies; landing-echo re-sends | Keep the stamps; the landing echo stays useful for the send range choice; no dense data writes. |
| shadow.rs:1112-1170 window_mapped classes | one host buffer, data = mapping | N: keep. |
| shadow.rs:420 mapped_readonly; 4234 wc_mapped_for | one host buffer, data = mapping | N: keep; these are the copies that attain one host buffer without a pre-state (1.3). |

### 3.8 Merge and land (role P - these survive the negative result)

| Site | Today | Disposition |
|---|---|---|
| safecopy.rs:239 merge | the three-way byte merge | Keep unchanged; it is the contract the negative result restored. Its tests (safecopy.rs:571, 667) stay. |
| safecopy.rs:363 differ, 405 put_changed, 213 Merged | the primitives | Keep. |
| safecopy.rs:316 take, 341 count_taken | take-mode | Deleted at e153b5c; do not re-add (handoff 60-63). |
| shadow.rs:2028 merge_piece; 7448 card_merge_relay; 7381 card_merge; 7651 landed | the merge implementations and the landing note | Keep; held comes from pre_state.piece. |
| shadow.rs:7564 land_card; 7613 land_back; land.rs piece/piece_at/merge call (land.rs:583-663 at e153b5c) | the landing entry points | Keep; carded held from the pre-state; land_back unchanged. |
| host.rs:7685 relay_card_back (fetch+land), 7942 card_merge_relay call | relay fetch and merge | Keep structure; merge reads the pre-state. |
| host.rs:8173 card_back, 8283/8300 card_merge calls | non-relay fetch and merge | Keep while VICTORY_RELAY=0/VICTORY_LAND=0 are supported; held from the pre-state. If those modes are retired, this goes with them (open question 9.8). |
| host.rs:6638 hand_back; 6129 relay_hand_back | non-carded copy-back | N: keep. |
| shadow.rs:6167 copy_back_done | snapshot lifetime | N: keep for non-carded; carded copies update the pre-state as part of the merge. |

### 3.9 By-address arenas: the clean one-host-buffer win

The arenas differ from every other carded copy: their CPU side is a send source for the
layer's own reserved range (memory.rs:918 take, 825/936 resend, 732 opens/keep_stores,
399/536/604 by_address), and their shader writes are never brought back (shadow.rs:8663-8676:
what shaders write there by address is not brought back, so the copy is the only place that has
it). There is no compare and no merge for them, so they need no pre-state. They can lose the
second host buffer now, independently of the negative result.

| Site | Today | Disposition |
|---|---|---|
| shadow.rs:8677 by_address; 8685 CardCpu::allocate; 8695-8702 Arena::OnCard/Spilled; 8711-8721 Card{staging, arena} | a two-sided copy of a layer-owned range | One host buffer: GPU_UPLOAD mapped (BAR and room) or a shared buffer (system) whose mapping is the arena's CPU pointer; no Card, no send, no changes_only. The address key can stay the reserved range or become the mapping address. |
| shadow.rs:517-524 Arena enum; 1063-1083 ARENA_*_BYTES/arena_bytes/arena_card_most; 4860-4862 Drop; memory.rs:1061 report | arena accounting | Move to the placement ledger (Mapped/System bytes) and the fallback reason; the memory.rs report line prints those classes. VICTORY_MEMORY_CARD_MB becomes the mapped/system budget for arenas. |
| shadow.rs:7142 keep_stores / 7148 stores_kept; host/place.rs:441/459/478 owned() | shaders store by address here changes how a copy source is treated | Delete with changes_only: with one buffer there is nothing to send, so a source in an arena is just a buffer. |
| shadow.rs:7063 take changes_only branch; 7058 take; 4296-4310 send stats | word-level send diff | Delete; the CPU writes into the shared/mapped buffer; no send exists. |
| shadow.rs:7153 resend | note the CPU wrote a page to go up | Delete. |
| memory.rs:730-751 opens/keep_stores; 768-829 bring; 848-894 land; 899-937 place/take; 918-938 take/resend | writes the reserved CPU range and notes pages to go up | ours becomes the single buffer's mapping; the bring/take dword merge keeps its job (title memory into the arena); resend calls go. The read of ours in merge (memory.rs:815, 929-931) would be a CPU read of mapped VRAM on a BAR host (0.04 GB/s): the memory.rs report line already prints pages looked at, KB changed and ms in bring-ups, and the A/B must read it; if material, write unconditionally (the watch says which pages the title wrote) or keep a 4 KiB-per-page CPU journal (open question 9.7). |
| memory.rs:536/1023-1038 small() | a small title buffer may store by address and its results do come back (ordinary two-sided copy) | Keep as a normal copy (N for its data, P for its pre-state when declared). |
| docs (section 3.13) | unified-memory-audit section 3.2 row: structure-builder arenas 64 MiB title + 64 MiB L0 + 64 MiB card | Must change to the one buffer. |

### 3.10 host.rs and submodules outside the send/merge paths

| Site | Today | Role | Disposition |
|---|---|---|---|
| host.rs:7034 card_before, 7046 card_take, 7107 card_record, 7391-7395 plan/check lists | per-submission card work | P/S | Keep; send source changes with phase 3; compare and hash twin unchanged. |
| host.rs:7079-7088 card_make_before/whole | first declaration sends the whole copy and makes the hash twin | P | Keep; this is also where H2 creates the pre-state pieces for the declared ranges (the whole-copy send gives the bytes). |
| host.rs:7161/7164 own/upq send path | sends from the submission's own memory | S | Keep; source becomes title memory. |
| host.rs:7344 lazy sweep condition card_sides() | needs the before twin | P | Change to card_has_before(). |
| host.rs:7396-7545 compare lists | hash compare | P | Keep unchanged. |
| host.rs:7587-7614 card_done | plan lifetime | P | Keep; pre-state pieces live with the copy, not the plan (H2). |
| host.rs:9128 two_queues::place(... card.is_some() ...) | stats | - | Keep. |
| host.rs:9133-9135 placed copy loop | see 3.5/3.8 | P | Keep with the pre-state write. |
| host/upcheck.rs:536 card_dirty_now, 560 staging in look, 620 card_held | diagnostics | D | 3.11. |
| host/card_steps.rs:512 (!shadow.carded() and ...), 897 cut_for | ordering planner: a refresh of a PC-memory copy reads title memory | N/S | Re-derive: under phase 3 a Device copy's send reads title memory at prepare, so the planner's reads-title-memory set must include carded sends, not refreshes (host.rs:5191 stale_under_flights and callers are the same question; phase 3). |
| host/place.rs:501 place_copy, 522 to.refresh, 233 Placed, 261 prepare, 245 waits | title copies at their place; the destination reference takes the bytes | P | Keep the shape; placed_copy writes the pre-state; prepare's title write unchanged; ordering argument unchanged. |
| host/place.rs:441/459/478 owned/stores_kept | arena source handling | X | Delete with 3.9. |
| memory.rs:399/536/604 by_address; 732 opens | see 3.9 | X | 3.9. |
| picked.rs:247 carded + card_run | declared picked writes | P | Keep (spans, not data). |
| descriptor/host.rs:2600-2644 exact/grow, 5619/5838/6057/6164/6506 find/gpu/buffer copy | views bind shadow.buffer and shadow.gpu | N | Keep; no CPU-side dependence. |
| host/lazy.rs:154/170 card_run | compare laziness | P | Keep. |
| host/torn.rs:103/106 card_piece_of/card_hashed | fetch-while-flying check | P | Keep. |
| replay/play/upcopies.rs:1-60, merge.rs:1-113 | replay checks that identify the CPU side of a card buffer by matching a Cached resource to the card copy, then re-run the merge | D | Adapt: the CPU side is now a pre-state piece arena, and the recording's CopyBufferRegion from a Cached resource may no longer exist. Re-derive the detection to the new send source, or document the check as not applying rather than letting it silently no-op. Open question 9.9. |

### 3.11 Diagnostics (role D)

| Site | Today | Disposition |
|---|---|---|
| residency.rs:746 mirror_line; 758 format string | the mirror line | Replace with pre_state_line (pieces, bytes by storage, H4 fallbacks, refusals); keep the rest of the placement line (heap classes, fallbacks, direct, DXGI, placement, mapped_readonly, allocator trims). |
| residency.rs:314 buffer_mirror_span_mib; compilemem.rs:357 buffer mirror span | names for live_span_bytes (shadow.rs:762) | Rename host-copy span (it sums GPU-side spans, never was mirror bytes). |
| host.rs:14096 card_stats; 14362-14378 host copies in the card's memory frame line | copies, bytes, before-hash bytes; per frame sent/compared/fetched/waits | Keep; re-label their pre-state X MB of declared pieces; the sent counter reads title memory. |
| host.rs:14007-14018 CARD_PASSES/WC_LEFT/GPU_RO_LEFT | compare passes, no-back, read-only clipping | Keep. |
| host.rs:13938 placement_line caller | once per 5 s | Keep. |
| shadow.rs:771 card_stats; 762 live_span_bytes; 5299 live_copies; 5307 memory | copy counters | Keep; split live_copies into CPU-visible bytes and device bytes (procmem.rs:226/235 uses copies[1] as process memory; after H2 the pre-state file pages are not process commit, so count only bytes that are). |
| shadow.rs:5363 same_bytes (VICTORY_DUP_CENSUS) | reads every copy's data | Read only Dense copies; report carded copies skipped and their pre-state pieces' bytes separately. A device copy's bytes need a fetch to read (open question 9.6). |
| shadow.rs:1464 stale_pages; upcheck.rs:471-497 look_for_stale | compares copies held for unchanged with title memory | N copies only; carded copies are covered by the at-rest card check (next row). |
| upcheck.rs:522-670 look (at rest) | compares the card with the CPU side | Re-derive: card vs a staged copy of title memory for carded copies (read title memory into an upload buffer, GPU-compare), excluding ranges the title wrote and has not sent (the write journal says which) and pieces with pending flights. This is the direct check of I4; keep MOST=128 MB and the 4 s cadence. |
| upcheck.rs:109-239 note/record/read (send-time check) | compares what a send takes with what the card holds, using the CPU side as was | With sends from title memory the was reference is gone; retire this half (ordering is pinned by the land tests and watched by the at-rest check) or keep it under the switch using the pre-state as was for declared pieces. Open question 9.5. |
| upcheck.rs:560 staging in look; 620 card_held | reads the CPU side | D: pre_state.piece; card_held becomes a card readback only in the at-rest check. |
| shadow.rs:6814 refresh_check | title vs copy after a refresh | Carded: check pre-state pieces only (the bytes the merge trusts); skip and say so once for the rest. |
| facewatch.rs:288-341 looked | already returns early for side.card | No change; asked/landed unchanged. |
| cardmeter.rs, traffic.rs, copystat counters | card work and traffic | Keep; relabel mirror -> pre-state where the log text says CPU side. |
| shadow.rs:1562 carded_copies; 7136 carded() | the CARDED list for diagnostics | Keep. |

### 3.12 Tests

Acceptance tests that must stay unmodified and pass (the negative result pins):
safecopy.rs:571 a_merge_puts_what_the_card_changed_and_nothing_else; safecopy.rs:667
merges_undo_no_write_of_other_threads; land/tests.rs:259
a_landing_keeps_a_title_write_the_card_did_not_write; plus the restored
land::tests::landings_beside_the_title_and_its_refreshes_lose_nothing and
host::refresh_tests::landings_title_writes_and_light_refreshes_at_once (host.rs:16920). Phase 4
must keep these green in both holder modes.

Tests that construct carded copies (re-derive, do not delete blindly):

| Test | Today | Disposition |
|---|---|---|
| shadow::land_tests::copy_of (7708) + pieces_land_as_the_merge_one_by_one_lands_them (7756) | carded copy with a dense CPU side; compares card_merge_relay with land_card | Keep with the H4 dense holder; add an H2 variant where copy_of creates pre-state pieces; the two paths must agree (differential test). |
| shadow::land_tests::landings_and_title_bytes_going_in_keep_each_others_bytes (7822) | carded copy + merge_under_writes + landings | Keep with H4; add the H2 case with pre-state only for the merged pieces. |
| shadow::land_tests::measure_cpu_mirror_nonlocal_usage (7678, ignored) | measures CardCpu::allocate | Keep; measures the pre-state store now; rename. |
| shadow::landing_tests::what_a_landing_wrote_is_not_sent_up_again (5049) | unbacked carded copy + take_landed + take_dirty | Re-derive: the landing-echo question becomes which title pages the next send can skip; assert via the write journal/update, not take_dirty. |
| host::refresh_tests::Carded (16860-16899) and landings_title_writes... (16920) | test model of a carded copy with a dense CPU side and its own send() | Keep the H4 model as the acceptance test; add an H2 model (piece pre-state) asserting the same end state and skip behaviour. |
| host::refresh_tests::only_what_differs_goes_up (17195) | pinned send_changed word diff | Re-derive for phase 3's whole-range sends: what goes up is the write-watched title bytes; keep a version asserting a piece outside the write journal is not sent. |
| host::refresh_tests::bytes_under_overlapping_ranges (17119), frame_of_refreshes (17239) | ignored benches using the dense side and take_dirty | Re-derive to the pre-state store (no take_dirty). |
| host::refresh_tests::refreshed_ranges_hold_title_memory, askings_of_other_threads_beside_a_submission, unchanged_ranges_are_known | N copies | Keep unchanged. |
| host::upcheck ignored rig tests (upcheck.rs:806-1256) | rig tests asserting carded copies, card_held, card_sides; two model the two-sided send | Re-derive to the pre-state/at-rest form; they are the strongest device-side evidence and should not be dropped. |
| host::card_steps tests (2550, 2899) | copies from shadow::find | Keep; they read title memory and GPU buffers, not Shadow.data. |
| land/tests.rs (all) | title/card byte level | Keep; a_landing_keeps... is new; what_landing_costs (ignored bench) keeps. |
| shadow::card_tests, piece_tests, difference_tests, stale_tests, relay_tests, exact pool tests | pure | Keep (relay_tests models the CPU side as the reference; still valid). |
| shadow::mirror_budget_tests (244) | mirror budget | Keep, renamed pre-state budget. |
| host.rs:16705/16772 non-carded refresh tests | N | Keep. |

### 3.13 Documents

| Document | Statements that change | When |
|---|---|---|
| docs/pc-native-memory.md | Section 21 phase 4 is already re-scoped by e153b5c (the CPU side becomes the chosen pre-state holder, not null); its three-option list gets the H1/H2/H3/H4 decision and measurements; section 22's fallback table (lines 833-842) gets a pre-state row; section 5's ledger sentence gets the pre-state line. | with the decision record (S1/S3). |
| docs/pc-native-memory-handoff.md | Lines 39-58 already describe the pre-state question and this document; update the next step after the decision. | during phase 4. |
| docs/memory-separation.md | Lines 18-19 (CardCpu in the heap classes), 44-60 (ownership: host mirrors of title memory), 116-122 (placed copies make no mirror, the mirror remains the fallback), 124-128 (two-sided contract). All say the CPU side is a full mirror; they become pre-state. | S5, with the code. |
| docs/copy-bridges.md | Lines 13-15 (two-sided definition), 24-26 (mirror as fallback), 59-69 (buffer inventory with CardCpu), 86-92 (by-address two-sided), 118-131 (second-side experiments), 194-203 (switch table). By-address rows move with 3.9. | same commit. |
| docs/unified-memory-audit.md | Section 3.2 table (lines 207-237: CPU side system memory, same size; committed three times), 3.6 U3/U4 (lines 471-491), section 6 commit table row CPU sides of carded copies: the copy's size again (line 721). These are the measurements the design cites; add a note that phase 4 re-scopes the CPU side to a pre-state rather than rewriting history. | with the decision record. |
| docs/replay.md | if the replay checks of 3.10 change, note it. | S5. |

## 4. Failure modes and how each is detected or avoided

F1. A density assumption survives the type change. A site still treats a carded copy's CPU side
    as a contiguous mapping of the whole copy (the merge's held pointer, a diagnostic, a test).
    Avoided by making Shadow.data an enum (Dense/Sparse/None) rather than a nullable pointer;
    every site in 3.5 is then a compile error until re-derived. Detected: the compiler, then the
    H4/H2 differential tests (3.12), then WARP.

F2. A fetched byte is merged with no pre-state (the take-mode failure). Avoided by contract: the
    landing's held comes only from pre_state.piece; if a fetched piece has no pre-state the
    landing counts an error and settles/leaves the title bytes, never takes. Detected: the five
    acceptance tests of 1.1 must pass in both modes; a new assertion in land_card (held Some);
    the at-rest check (8).

F3. The sparse pre-state misses a piece a merge reads. The fetch set is a subset of the
    compared set, and compares are recorded only for declared ranges (host.rs:7305-7337), so a
    missing piece can only mean a booking bug between writing() and pre_state creation.
    Avoided by creating the pieces in writing() itself (the same call that records the range)
    and by keeping the H4 dense fallback per copy when the arena refuses. Detected: a counted
    missing-piece diagnostic in land_card; the H4/H2 differential test where the same random
    declarations run through both holders; upcheck at rest.

F4. The pre-state is stale. Pre-state bytes must equal what the card held at flight start.
    Updated on send, landing and merge_under_writes only, under the merge's locks. Detected: the
    differential test compares the sparse holder's bytes with the dense holder's after every
    operation of a random workload (strongest unit evidence); the at-rest check compares card
    vs title memory and flags the pieces where the merge would take a wrong byte; the
    refresh_check carded variant compares pre-state pieces with title memory after a refresh.

F5. The pre-state arena is full or the file cannot be made. Falls back to the H4 stock mirror
    per copy (the existing Shared path, shadow.rs:352-355); counted in PRE_STATE_FULL_COPIES /
    MIRROR_FILE_REFUSED equivalents; the merge is unchanged. No correctness risk, only memory.
    Detected: the pre_state_line (8) and the refusal counter.

F6. A copy that needs no pre-state is given one anyway (memory and time wasted): read-only
    mapped copies, write-combined no-back copies, windows no shader writes, arenas. Avoided by
    creating pre-state only in writing()/shard-declaration paths; the ledger reports pieces by
    class so a regression is visible. Detected: PRE_STATE_PIECES vs carded copy count.

F7. The by-address one-buffer conversion loses ordering. The CPU now writes the GPU-visible
    buffer at prepare, so an in-flight submission can see the write where the two-sided send
    would have queued it behind the flights. This is accepted for the System class today (the
    layer's one-sided copies are refreshed the same way; the title's own fences order what it
    needs) and is console-faithful for an arena. Detected/limited: the memory.rs report line
    (pages looked at, KB changed, ms in bring-ups) in the A/B; a WARP test reads back what a
    shader saw after a CPU write; in-game RT/BVH scene. If a defect appears, the fallback is to
    keep the arena two-sided (H4) behind the same switch, or to keep a 4 KiB per-page CPU
    journal for the merge read (open question 9.7).

F8. A hidden consumer of the dense side (a title buffer copy source, a fill, a save-share
    export, a replay check) reads carded bytes. The audit lists all current data uses (3.5) and
    the compiler finds the rest after the type change. Detected: unit tests, WARP, and the
    in-game checks that the title's own reads (its fences, its save/screenshot paths) still see
    what shaders wrote; the known pre-existing shortcut (a host copy of the same bytes written
    through a different copy is not told) is unchanged and out of scope.

F9. Diagnostics stop seeing the merge's real state: the ledger reports pre-state bytes but the
    merge silently falls back to the dense mirror per copy (or the reverse). Avoided by making
    the holder a per-copy value reported in the pre_state_line and in card_stats; the frame line
    keeps sent/compared/fetched/waits so the traffic can be compared across modes.

F10. A carded copy's send still reads the mirror after phase 3 is claimed complete. Phase 3's
    own tests and this document's 3.6 are the checklist; a debug assertion in take (carded =>
    not called) until the deletion stage catches it.

## 5. Staged plan (each stage one commit, no mixed state)

Entry criteria for phase 4 as a whole: e153b5c (take-mode withdrawn) on the branch; the
pre-state decision (design section 21 phase 2) started, because its measurements size the
holder; phase 3 (sends from title memory) at least designed. Phase 4 cannot land its storage
change before phase 3 is default, or two overlapping migrations will share the send path.

S0. Measurement and decision priming (no behaviour change; can be one commit).
    Audit instrumentation only: count per frame the union of declared shader-write ranges and
    their bytes (Batch::take_declared plus picked::with), the fetched-piece footprint
    (CARD_STATS[3..4]), and the current mirror bytes by class (pick up PRIVATE_CPU_BYTES,
    MIRROR_SHARED_BYTES, MIRROR_FILE_BYTES). Log one line every 5 s under the existing
    VICTORY_MEMORY_REPORT. This is the input H2's budget and H1/H3's decision need. Exit:
    cargo test -p victory-gpu --lib green (947/0/57 as at e153b5c); no behaviour change; the
    line appears in a run.
    Safe on hardware: yes, instrumentation only.

S1. The pre-state seam (no behaviour change).
    Introduce the PreState enum/handle over the current dense CardCpu mirror (the H4 holder):
    pre_state.piece(offset) -> Option<&mut [u8; PIECE]>, pre_state.put, pre_state.take, and a
    dense fallback implementation that is exactly today's Card::staging. Convert the P sites of
    3.5/3.8 (merge_under_writes, merge_page_under_writes, card_merge, card_merge_relay,
    land_card, placed_copy) to the handle; Shadow.data stops being touched by merge code.
    Exit: all five acceptance tests unmodified and green; the differential test harness exists
    but only runs the dense holder; no output change in a title run.
    Safe on hardware: yes (no path change), this is the commit to A/B as the A-side baseline.

S2. The sparse holder behind VICTORY_PRE_STATE=sparse (off).
    Implement H2 inside PreState: pieces created in writing() for declared ranges, stored in the
    file arena (reusing MirrorArena and CardCpu's File storage), updated from the send bytes and
    from the merge, H4 dense per copy when the arena refuses or the switch is off. Add the
    unit/differential tests (both holders over the same random workload) and the WARP
    cross-check. Exit: the suite green with the switch off and on; both holders pass the five
    acceptance tests; the switch-off run is byte-identical in the ledger to S1.
    This is the A/B stage on hardware: run the title twice (VICTORY_PRE_STATE=full and =sparse),
    same save, same scene, with VICTORY_WALLS_TRACE=1 and the ledger on; compare frames, copies
    ms/MB, the pre_state_line, commit, and the screenshot. Acceptance: picture identical, no
    stale/undo warnings, the pre-state bytes lower and the copies time not worse.

S3. Flip the default to sparse (VICTORY_PRE_STATE=full is the one-commit rollback).
    Exit: suite green both ways; a second short title run on the default; the handoff and design
    sections updated with the measurement. Safe on hardware: the same A/B as S2, now with the
    default.

S4. Deletion (the commit the original phase 4 was).
    Remove the send-source mirror path left by phase 3 (3.6), the late-window and second-side
    experiments (3.4), the full-size eager allocation (buffer_sides split final form), and the
    names: MIRROR_* -> PRE_STATE_*, mirror_line -> pre_state_line, VICTORY_MIRROR_FILE_MB ->
    VICTORY_PRE_STATE_MB (one release with an alias, or no alias and the docs updated; choose
    the alias for one commit so the S2/S3 logs remain readable). Shadow.data is gone as a raw
    field (3.5). Update the ledger, procmem split, same_bytes/stale_pages/upcheck/refresh_check
    (3.11), the tests (3.12) and the docs (3.13). Exit: cargo test -p victory-gpu --lib green
    and the acceptance tests unmodified; one confirmation title run; policy clean for this
    commit. Rollback: revert this commit only (returns to S3, which still has both holders).
    Cannot be A/B'd on hardware beyond revert; that is what S2/S3 are for.

S5. The by-address one host buffer (3.9). Can land before or after S4; it is independent of the
    merge. Its own A/B on hardware: VICTORY_ARENA_ONE=0/1 (name new), a run that reaches a
    ray-traced scene if the title exposes one, read the title-memory-by-address report line
    (pages looked at, KB changed, ms in bring-ups, arenas on the card vs spilled) and the
    ledger; picture and frames. Exit: suite green, memory report line's arena classes correct.

S6 (not phase 4; the design's next phase): H1 (transient per-flight pre-state) or H3 (GPU
    snapshot + exact mask) to remove the persistent pre-state and with it reach Shadow.data
    null for Device copies. Each needs its own six-question decision record with the S0
    measurements. Until then the branch does not claim one host buffer for shader-written
    copies; the design doc and the handoff say so.

No mixed state, per stage: every stage compiles and passes the suite; the holder is one choice
per copy, never both for one piece; the dense fallback is a complete holder for the copy it is
used by; the switch selects a complete holder for the whole run. The only temporary mixed
state is the S2/S3 duration where both holders exist behind a switch, which is the house style
for a hardware A/B and is removed in S4.

## 6. Test plan

Unit tests without a device (pure):
- PreState arena: allocate a piece, put, take, give back; first-fit reuse; arena full returns
  None (H4 fallback selected); piece indexing by offset across a copy's pieces; the 64 KiB
  alignment; no pieces for a copy that never declares.
- The H4/H2 differential: one random workload (title writes, sends, declared ranges, fetched
  pieces, landings, overlapping copies) applied to both holders; after every step compare the
  dense view and the sparse view byte for byte, and compare the final title memory and the
  merge's return counts. This is the strongest evidence that H2 preserves safecopy::merge's
  contract; it runs on any machine.
- Pre-state creation rules: first declaration creates the piece; a declaration later in the
  copy's life creates the missing pieces from the title bytes the first whole-send put on the
  card; a copy with no declaration has no pieces; merge_under_writes writes the pre-state.
- Deletion stage: the send no longer writes the CPU side (a carded copy's take is not called);
  carded refresh stores only pieces with pre-state (count).
- Keep unmodified: safecopy.rs:571, safecopy.rs:667, land/tests.rs:259, and the two restored
  land/host tests.

Adapter tests (the D3D12 device that CI's WARP provides; return early when host() is None):
- The existing shadow land_tests and host::refresh_tests re-derived as in 3.12: the H4 model
  keeps the acceptance test, the H2 model runs the same assertions with piece pre-state.
- A WARP test that a carded copy's merge with sparse pre-state equals the dense merge for the
  same fetched bytes and the same title bytes (differential on the adapter, not just in
  memory models).
- A WARP test that a landing whose fetched piece has no pre-state is refused and counted, and
  that title memory keeps the title's bytes.
- The by-address one-buffer test: a GPU_UPLOAD or shared buffer, CPU writes the mapping, a
  shader copy pass reads it, the CPU reads the result; skip when GPUUploadHeapSupported is
  false (modeled on inplace::tests::warp_a_committed_section_opens_as_a_heap_with_its_bytes).

Real-card ignored tests (the tree's existing rig style):
- upcheck's ignored rig tests re-derived to the at-rest form (one process with
  VICTORY_RELAY=2 VICTORY_RELAY_COPY=1 VICTORY_UPCOPY_CHECK=1).
- The dense-vs-sparse differential with a real device allocator (Shadow::unbacked copies,
  card sides from host.uav_buffer).
- measure_cpu_mirror_nonlocal_usage renamed to measure the pre-state store.
- host::bus unchanged.

In-game checks (the handoff's launcher, scripts/auto-start-title.ps1):
- S2/S3 A/B: victory play <dump>/game_scarlett_master.exe --series-s --dlss off
  --no-framegen-ready --fps 30, once per holder, same save, VICTORY_WALLS_TRACE=1 and
  VICTORY_MEMORY_REPORT=1; the auto-start script presses Enter; record frames, the frame line's
  copies ms/MB, the pre_state_line, commit figures (perfinfo.ps1 / commit-monitor2.ps1) and a
  screenshot of the opening cutscene and of the world. Acceptance: identical picture, no
  stale-after-refresh / undo warnings, the copies time not worse, the pre-state bytes below
  the mirror's, no device removal.
- A run with VICTORY_UPCOPY_CHECK=1 for the at-rest check (pre-state vs card vs title, zero
  stale words in the world) and one with VICTORY_FACE_WATCH=1 if the face programs are in the
  scene.
- S5 (by-address): a scene with ray tracing/BVH if the title exposes it; check the
  title-memory-by-address report line and the picture; if the scene does not exercise the
  builder, say so and rely on WARP plus the existing run reports.
- After S4: one confirmation run at defaults, no switches, the same three checks.
- Every run's log and screenshot kept in C:/work/victory-test as the handoff does.

## 7. Rollback

- S0/S1: revert the commit; no behaviour change either way.
- S2: switch off (VICTORY_PRE_STATE=full, default). The holder is chosen at copy creation, so a
  restart is required for a clean switch; a run does not switch mid-flight.
- S3: VICTORY_PRE_STATE=full for one commit; then revert the default flip if the A/B failed.
- S4: git revert the deletion commit; the tree returns to S3, which still has both holders and
  all tests. No in-process rollback is possible for a deletion, and none is needed: the revert
  is a build change.
- S5: switch off; the two-sided arena path is the S4 tree's path.
- Rollback safety argument: whichever holder is active, the merge contract is the same
  (fetched byte vs pre-state vs title); a revert changes which storage supplies the second
  term, not the rule. Title memory and the card's contents are untouched by a rollback, so no
  data migration is needed; the process restarts for every build change.

## 8. What the ledger and diagnostics report afterwards

- residency::placement_line keeps the host-buffer classes (device-local, CPU-visible, staging,
  readback, CPU-mapped VRAM, other), the fallback copies by reason, the direct-backed copies,
  DXGI local/shared, placement::line, mapped_readonly and allocator trims. The mirror line is
  replaced by one pre-state line:
  copies pre-state: X pieces (Y MB) of declared shader-write ranges held, Z MB file-backed,
  A MB private, B MB stock D3D12 (H4 fallbacks), C copies fell back whole, D arena refusals.
- residue: the frame line 'host copies in the card's memory' keeps count/bytes and the hash twin
  bytes ('their pre-state X MB of declared pieces' replaces 'their bytes from before'); per
  frame it keeps bytes sent in ranges (read from title memory), pieces compared, pieces fetched
  and bytes, fetch count and wait ms.
- shadow::card_stats / CARD_STATS: [0]=bytes sent (source now title memory), [1]=ranges sent,
  [2]=pieces compared, [3]=pieces fetched, [4]=bytes fetched, [5]=fetches, [6]=wait us,
  [7]=carded copies, [8]=card side bytes, [9]=hash-twin + pre-state bytes. Update the one
  doc comment; no consumer changes beyond that.
- procmem: 'host copies of title memory' counts Dense copies (System) and the pre-state's
  storage only where it is process memory (private pages); file pages are not process commit
  and are reported separately; the card copies' device bytes were never process memory and are
  not charged there.
- compilemem/residency pressure: buffer_mirror_span_mib and 'buffer mirror span' become
  'host-copy span' (it is the sum of GPU-side spans; it never was mirror bytes).
- upcheck: at rest, one line: N carded copies (X MB) compared on the card with title memory
  staged from the CPU, M words in P pieces differ (outside declared-flight ranges); per-copy
  lines with the pre-state's byte, the card's byte and title memory's byte. The send-time half
  retired or kept behind the switch (9.5), and if retired the docs say the ordering is now
  pinned by the five acceptance tests and the at-rest check.
- same_bytes census: the carded copies are reported as skipped (not read) with their count and
  pre-state piece bytes, so the census line stays honest instead of implying they are alike.
- refresh_check: carded variant counts pre-state pieces stale vs title memory, and say once how
  many pieces have no pre-state and are therefore not checked.
- facewatch unchanged (it already skips side.card); cardmeter/traffic unchanged but log text
  says pre-state where it said CPU side.
- The one line the release notes should carry: the mirrors are now the pre-state of the declared
  shader-write ranges; the send path reads title memory; the copies' time and the file-backed
  bytes in the ledger are the two numbers the A/B compares.

## 9. Open questions (file:line at e153b5c)

1. How large is the union of a frame's declared shader-write ranges, per copy and in all, and
   the fetched-piece footprint? This decides H1 vs H2 vs H3. Instrumentation: Batch's declared
   (host.rs:12446 take_declared) and CARD_STATS (shadow.rs:760). Not measurable read-only from
   here; it is the S0 work. Evidence the design quotes: 5,569 pieces compared and 321 fetched a
   frame, sends 22.2 MB in 19,667 ranges (design section 21.2/21.5).
2. Is H2's persistent sparse pre-state small enough on the test host (8 GB card, 16 GB PC) to
   beat the file mirror's 797-980 MB (design sections 11/18)? If declared pieces cover most of
   the carded copies (the big heap is declared heavily), H2 saves little and H1/H3 matter more.
   The S0 census answers it; the S2 A/B confirms on hardware.
3. What is the pre-state creation cost at the first declaration of a copy? The first-declaration
   path sends the whole copy (host.rs:7079-7088 whole); H2 must create the declared pieces with
   it. If a copy is declared for the first time late and large, this is a spike; measure it.
4. Does the merge ever need a dense view across a piece boundary? The merge works per 64 KiB
   piece (land.rs piece; CardSpan pieces), and each merge call's held is one piece's bytes;
   confirm no call needs two adjacent pieces (shadow.rs:7598 passes contiguous lo..hi within a
   piece; fine). If a future merge wants runs, the sparse holder needs a scatter-gather view.
5. Send-time upcheck: retire or reformulate (host/upcheck.rs:109-239)? With sends from title
   memory the 'was' reference is the pre-state for declared pieces only; the check as written
   compares the card with the CPU side. Recommendation: retire the send-time half and keep the
   at-rest half (which directly validates the merge's pre-state), noting in the docs that the
   ordering rules are now pinned by the five tests.
6. same_bytes census of a device copy (shadow.rs:5363): skip it (recommended) or read the card
   back on the at-rest path? Reading a device copy's bytes costs a fetch of its size; the census
   is one-off and diagnostic, so it could run only under VICTORY_DUP_CENSUS=card with a size
   cap. Not needed for phase 4.
7. By-address arena as a mapped buffer: the merge read of ours (memory.rs:815, 929-931) becomes
   a CPU read of mapped VRAM on a BAR host (0.04 GB/s, design section 1.3). The memory.rs report
   line already names the quantity (pages looked at, KB changed, ms in bring-ups); the S5 A/B
   reads it. If material, write unconditionally from the write journal, or keep a 4 KiB-per-page
   CPU journal of what was last brought. Which is the plan's one unmeasured cost; it is why S5
   is its own A/B.
8. The non-relay fallback paths: card_merge/card_back (host.rs:8173-8313) and the
   VICTORY_RELAY=0 / VICTORY_LAND=0 modes. After the negative result they still carry the
   pre-state; do they need to stay, or can the branch retire those switches (they are not the
   default and the relay/land path is the tested one)? If retired, host.rs:8173-8313 and the
   non-relay fetch list in card_before go, and the WARP tests lose a mode. Recommendation: keep
   for phase 4 (cheap), decide with the relay's A/B furniture in the next phase.
9. Where does the replay check find the CPU side after phase 3/4?
   replay/play/merge.rs:99-113 pairs a Cached resource with a card buffer by name and width;
   replay/play/upcopies.rs:1-4 then looks for copies of that CPU side up to the card. With sends
   from title memory the recorded CopyBufferRegions may be from a different resource (or none),
   so the checks could silently stop applying. Either detect the new send source in the
   recording or make the check say it does not apply. Needs a replay of a recorded frame to
   settle.
10. Does a carded copy need a pre-state before its first declaration at all? Today the eager
    mirror exists from copy creation; H2 creates it at first declaration. Confirm no code path
    reads the CPU side of a copy that has never declared (3.5's D sites: refresh_check, upcheck,
    same_bytes, card_held; they must handle the empty state). Recommendation: handle empty as
    'nothing to compare', not as zeros.
11. The file arena's fit: today each mirror is one arena range of the copy's size (shadow.rs:289
    mirror_take); H2's pieces are 64 KiB ranges. Either allocate a copy's declared pieces as
    runs (preferred; the declaration ranges are contiguous) or make the free list piece-granular
    with coalescing. The existing first-fit over (start, len) works for both if pieces are taken
    as runs; confirm the run length used per take (a whole declared range vs one piece) so a
    copy does not take thousands of separate arena entries.
12. VICTORY_SEND_OWN (host/send.rs:25 own) becomes the only send mode once sends read title
    memory (the submission's memory is the snapshot). Keep =0 as a rollback for one commit or
    remove with phase 3. Same for VICTORY_SEND_BAR (the send memory in card memory still makes
    sense and should stay).

## 10. Reproducing the audit (searches run at e153b5c)

Run from the repo root; each line lists what it finds (all results were read, not just counted):

- rg -n 'CardCpu|MIRROR_SHARED_BYTES|MIRROR_FILE_BYTES|MIRROR_FILE_|PRIVATE_CPU_BYTES|mirror_line|mirror_arena|mirror_budget' crates docs
- rg -n 'VICTORY_CARD_CPU_HEAP|VICTORY_CARD_ALL|VICTORY_WINDOWS_OWN|VICTORY_MIRROR_FILE' crates apps docs
- rg -n 'Card \{|staging:|card_sides|card_data|card_held|card_dirty_now|card_hash_bytes|card_stats|CARD_BYTES|ARENA_CARD_BYTES|ARENA_SPILLED_BYTES' crates/victory-gpu/src
- rg -n 'shadow\.data|\.data\.add|is_null\(\)|data as usize' crates/victory-gpu/src/shadow.rs crates/victory-gpu/src/host.rs
- rg -n 'take_landed|fn take\(|fn copy\(|fn placed_copy|merge_under_writes|card_merge|land_card|land_back|note_landing|fn landed' crates/victory-gpu/src
- rg -n 'by_address|keep_stores|stores_kept|changes_only|Arena::|arena_bytes|resend' crates/victory-gpu/src
- rg -n 'Shadow::unbacked|copy_of|struct Carded|carded\(' crates/victory-gpu/src
- rg -n 'upcheck|card_held|card_sides|refresh_check|same_bytes|stale_pages' crates/victory-gpu/src
- rg -n 'mirror|two-sided|CPU side|CPU.s side|CardCpu|Card::staging' docs/pc-native-memory.md docs/memory-separation.md docs/copy-bridges.md docs/unified-memory-audit.md
- rg -n 'CardCpu|CPU mirror|mirror' docs/replay.md docs/pc-native-memory-handoff.md

The two claims that need a build (not run here): the suite passes with each stage (the
handoff's baseline is 947 passed / 0 failed / 57 ignored at e153b5c, known flake
host::card_steps::tests::places_written_after_sending_are_learned), and the title A/B of S2/S3.
