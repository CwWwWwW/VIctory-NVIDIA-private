# Sends from title memory: the phase-3 design (read-only analysis, 2026-11-30)

> **Status.** Planning material, not the design of record: `docs/pc-native-memory.md`
> sections 21-22 are. It was written as a read-only analysis of the tree at `e153b5c`, after the
> take-mode negative result (commit `e153b5c`) and beside the measurement counters of commit
> `39daffd`; nothing in the repository was changed for it. Working-environment paths that appear in
> it (`C:\\work\\...`, `E:\\...`) are not part of the repository. Fold what stands into the design
> document when the phase starts; the handoff names the staged plan.

# Phase 3 design: sends from title memory

Status: analysis for the lead, 2026-11-30. Tree: C:/work/victory, branch feat/pc-native-memory,
HEAD e153b5c ("the take-mode merge is withdrawn") plus the lead's uncommitted phase-2 measurement
(`shadow.rs::declared_stats`, the declared-writes log line in `host.rs`). Line numbers are of
that working tree; they move with the lead's edits, so every site is also named by function. This
document does not modify the repo.

Design of record: `docs/pc-native-memory.md` sections 1, 3, 4, 11, 18, 21, 22. The phase plan in
section 21 was re-scoped by the negative result at `docs/pc-native-memory.md:748-823`: phase 2 is
now "pre-state budget and decision", phase 3 "sends from title memory", phase 4 "one host buffer,
re-scoped". This report assumes that re-scoping.

---

## 0. Tl;DR for the lead

1. **Phase 3 has no correctness dependency on the take-mode experiment.** Its send path is
   orthogonal to the merge: a send needs *the bytes the card is to receive*, not the pre-state;
   the merge needs the pre-state, which phase 2 chooses and this report does not remove.
2. **The mirror's byte source must disappear from the send path, and only that.** Concretely:
   `host/send::take` (send.rs:331-458, sources at 381/389, pairs at 394-410, copies at 446-453),
   `Host::snapshot_private_ranges` (host.rs:7554-7570, called host.rs:7177), and the staging
   `CopyBufferRegion` (host.rs:7167-7179) read `shadow.card_data()`. They are replaced by a
   fault-safe read of the title's own bytes through `host::copy_mapped` / `host::read_there`
   (host.rs:12942, 13099), under the same locks and in the same place in the submission
   (`Host::card_take`, host.rs:7046-7102, under the submission lock and the `QUEUE_ORDER` hold,
   `QUEUE_ORDER` host.rs:4264).
3. **The reference (CPU side) stays, and the send path writes it** for the copies that need a
   pre-state: one title read per range feeds both the submission-owned send memory and the
   reference, so the reference remains "the bytes the card side last received" exactly as today.
   This is the "pre-state after the negative result" answer, section 6.
4. **Classify the copies.** A copy whose resource cannot be shader-written and never declares a
   write (`Entry.writable` false, shadow.rs:7951/8277; no `gpu_writes`/`shader_writes`,
   shadow.rs:5730/5783) has no merge and therefore no pre-state: flush its refresh to dirty only,
   read title for its sends, write no reference. Copies that can/do declare writes keep the
   reference, written by the send, not by the refresh. By-address / `changes_only` copies keep
   today's word-level diff until their own commit (owner-told ranges, section 3.3).
5. **Ordering is unchanged**: the send number is reserved before the read (`card_take`,
   host.rs:7057-7063), `Card::sent`/`SentRuns` notes the ranges in the same lock
   (shadow.rs:1425-1463, 1483-1514), `skip` in `land_card` (shadow.rs:7630-7636) and
   `card_merge_relay` (shadow.rs:7506+) is untouched, `QUEUE_ORDER`/`fetched_after`
   (host.rs:4264, 7794-7805, 7836-7887) is untouched, `merge_under_writes` (shadow.rs:6361)
   still writes the reference, `Notes::flush`/`Shadow::landed` (land.rs:548-573,
   shadow.rs:7709) still suppress landing echoes. Invariants I1-I10 in section 4.
6. **Staged**: 3.1 read-only copies from title (switch `VICTORY_SEND_TITLE`); 3.2 reference
   written by the send for pre-state copies (refresh writes nothing; switch
   `VICTORY_SEND_REF`); 3.3 by-address owner-told ranges (switch `VICTORY_SEND_TOLD`);
   3.4 fallback/upload/pairs/beside + diagnostics; 3.5 cleanup and docs. Each a commit, each
   A/B-able against its parent; section 8.
7. **Estimate**: the copy phase drops from ~62 MB/frame of CPU copying (40-42 MB refresh +
   22.2 MB send source, docs:707-709) to ~22-25 MB (send memory + reference writes), about
   5-9 ms of a 14.7-20.2 ms copy phase, i.e. 8-13 % of the 69 ms frame on the test host; PCIe
   traffic unchanged at ~22.2 MB/frame (section 9). Mirror bytes shrink by the read-only copies'
   share in phase 4, not phase 3 (phase 3 keeps the allocation; section 5.2).

---

## 1. Where a submission's outgoing bytes come from today (question 1, part 1)

A carded copy is `Shadow { card: Some(Card { staging, before, dirty, sent, .. }), data, .. }`
(shadow.rs:28-135, Card 481-513). `Shadow::data` maps `Card::staging` (the CPU side);
`CardCpu` is a D3D12 shared resource, private pages or file pages (shadow.rs:141-148,
334-403). `Card::dirty` holds offsets changed on the CPU side not yet sent; `Card::sent`
holds what each send carried, by number (shadow.rs:481-513 comments).

| # | Site | What it reads | Replaced in phase 3 by |
|---|------|---------------|------------------------|
| S1 | `host/send::take` long runs, send.rs:378-384 (source `shadow.card_data()` at :381, copy at :382, recorded as `CopyBufferRegion` in `Own::record` send.rs:499-502) | CPU side | title memory: `shadow.start + a` read with `host::copy_mapped` into `memory.data + to` (host.rs:12942; the same helper refresh uses today) |
| S2 | `host/send::take` word pairs, send.rs:385-393 (source `card_data()` at :389) and `run_scatter` send.rs:394-410 (raw `u32` read at :404) | CPU side | title memory, read through `host::read_there`/`copy_mapped` into a thread-local bounce buffer, then pairs built from it |
| S3 | `host/send::take` bulk copies, send.rs:414-437 (`copy_nonoverlapping` at :429) and the serial path send.rs:446-453 (`crate::shadow::copy_beside` :447, `copy_nonoverlapping` :451) | CPU side | same, with `copy_mapped`; `copy_beside` needs a title-source variant (its jobs use raw `copy_snapshot`/`copy_nonoverlapping`, shadow.rs:3340-3382, which fault on a missing title page) |
| S4 | `Host::card_record` staging path, host.rs:7167-7179: if `card_sides().0` is Some (shared-resource CPU side) `CopyBufferRegion(card side, staging)`; else `snapshot_private_ranges(list, shadow.buffer, shadow.card_data(), ranges)` | CPU side | title memory: drop the staging branch for carded copies; `snapshot_private_ranges` reads title via `copy_mapped` (host.rs:7554-7570) |
| S5 | refresh fills the CPU side (the source above): `Shadow::take` shadow.rs:7116-7169, `copy` shadow.rs:7171-7193, `take_landed` shadow.rs:7056-7115, `update`/`update_ranges`/`update_free` shadow.rs:6620-6869, `copy_stale` shadow.rs:6923-7004, `merge_under_writes`/`merge_page_under_writes` shadow.rs:6361-6618, `placed_copy` shadow.rs:7251-7268 | writes the CPU side | for read-only copies: none (dirty only). For pre-state copies: the send writes the reference (section 3.2); `merge_under_writes` and `placed_copy` keep writing it |
| S6 | merges write it back: `card_merge` shadow.rs:7439-7504 and `card_merge_relay` shadow.rs:7506-7558 through `safecopy::merge` safecopy.rs:239-303 / `merge_piece` shadow.rs:2086-2097; `land::piece` writes `held` (land.rs:583-722) | writes the CPU side | unchanged - this is the reference's other writer, and the negative result depends on it |

The flow for one submission (all under the submission lock, host.rs:8810-8824):

1. steps recorded by the title's lists (fills, copies, refreshes) are flushed in order
   (`Batch::flush`, host.rs:12100-12902; `Step::Refresh` host.rs:11596-11604,
   `Step::GpuWrite` host.rs:11630-11647, `Step::Copy` host.rs:11560-11572);
2. `crate::watch::ask_once` / `ask_once_end` bound the write-watch askings
   (host.rs:8994-9018, 9068; watch.rs:856, 1039);
3. `picked::declare`, `Shadow::writing` per declared range (host.rs:9109-9115,
   shadow.rs:5865-5918);
4. `Batch::take_declared` (host.rs:12446) then `Host::card_before` (host.rs:7034) ->
   `card_take` (7046): assign `sent_as` (7057-7063), `card_dirty(sent_as)` (7065,
   shadow.rs:1483), `send::take` (7092, send.rs:331), make `Card::before` hashes (7075-7089);
5. for published submissions the take is carried to the sender thread
   (host.rs:9119-9123, `Handoff`, `send_published` host.rs:8489-8512, which calls
   `card_record`); otherwise `card_record` records and executes the send list now
   (host.rs:7107-7290, `ExecuteCommandLists` 7281, `drop(order)` 7290);
6. `placed_copy` after the sends (host.rs:9131-9135, shadow.rs:7251);
7. the flight's lists go to the queue (host.rs:9218-9230 for late, 8560-8568 for published).
   The send list is ahead of the flight's lists on the same queue.

---

## 2. What phase 3 changes, in one paragraph

The refresh (`take`/`copy`/`update`) stops copying title bytes into the CPU side; it keeps
only its *accounting* job: ask the write watch, cut the written parts to the copy, stamp
`Shadow::copied`/`ranged` (shadow.rs:6923-7004, 6796-6869) and mark the ranges dirty
(`card_changed` shadow.rs:7217-7239 -> `Card::dirty`). The send path, at prepare and still in
`send::take`, reads the title bytes of exactly those dirty ranges with the fault-safe readers
and writes them into the submission's own memory, as before. For a copy that keeps a pre-state
(section 6), the same read also fills the CPU side at the copy's offsets, so the reference is
exactly "the bytes this send carried", and the 3-way merge of `safecopy::merge` is unchanged.
For a copy that never needs a pre-state (no shader/copy write ever declared), the CPU side is not
written and the answer to "what did the card hold" is not needed by anyone.

---

## 3. The send path after phase 3

### 3.1 Copy classes

Add one classification to `Shadow` (or `Card`), decided at creation and promotable once:

| Class | How identified | Pre-state? | Sends |
|---|---|---|---|
| `ReadOnly` | `Entry.writable == false` (shadow.rs:7951, 8277; `register_with_flags` 8036-8045, resource.rs:4409) and not a window/by-address and not `changes_only` | no merge ever unless promoted | title, no reference write; refresh marks dirty only |
| `PreState` | `writable` true, or promoted by the first `writing`/`gpu_writes`/`shader_writes` (shadow.rs:5730, 5783, 5865), or a window with declared writes, or a placed destination | yes: CPU side | title, read once, write send memory and CPU side |
| `Told` | `changes_only` (shadow.rs:7200-7212, set by `by_address` shadow.rs:8735-8781 and `memory.rs:740`) | no merge (by-address writes are not brought back) but the word-level diff of `take` (shadow.rs:7116-7169) needs the last sent bytes | keep today's word diff until stage 3.3, then exact owner-told ranges |
| in-place / mapped one-sided / system | `place.is_some()`, `mapped`, `card.is_none()` | not carded; out of scope | unchanged |

`Card::written` (field comment in Shadow, `written()` shadow.rs:7241) is not sufficient
alone: it is set by `gpu_writes` for copy destinations too (shadow.rs:5730-5816), and a copy can
be written long after creation, hence the promotion rule. Phase 3 can ship with a conservative
rule first - `ReadOnly` only for `writable == false` resources whose `writing` is never
called - and promote on first write; a missed promotion is a correctness bug, so the promotion
must be on the *declaration* path, before `gpu_writes` returns (it is called while recording,
before the send, host.rs:11630-11647).

### 3.2 The read, and the reference write

New helper, used by every send path (own memory, fallback upload, pairs):

    // send::take, per copy and range (offset a, bytes n), under the submission lock and QUEUE_ORDER:
    //   read title once with host::copy_mapped / read_there into a worker bounce buffer;
    //   if the copy is PreState: write the bounce to shadow.data + a (the reference);
    //   write the bounce to memory.data + to (submission-owned);
    //   the copy's ranges/offsets recorded exactly as today (Copy.runs/pairs, send.rs:343-373).

- For long runs the bounce is 128 KiB (`COPY_TASK_BYTES`, send.rs:287); a title page that is
  not mapped reads as zeros, as the refresh's own `copy_mapped` does (host.rs:12942-13004;
  `read_sparse` zeroes holes, 13008-13052), and the send's bytes are therefore "title memory,
  holes zero" - identical to what a refresh into the mirror produced before.
- For pairs, `run_scatter` (send.rs:394-410) reads whole `u32`s; read the run first with
  `host::read_there` (host.rs:13099) into a bounce and build pairs; do not raw-dereference title
  memory (it may be unmapped: the guards' blocks and placeholders are not readable at every
  address, watch.rs:1939-2019, `with_holes` test host.rs:16614).
- The reference write is the only new CPU work. It happens in the same pass and under the same
  disjointness rule as the old refresh write: the ranges are the refreshed ranges, which
  `update_ranges` has already cut around `pending` (shaders' declared in-flight ranges,
  shadow.rs:6627-6666), so the write cannot race a landing's read of the same bytes (the merge
  holds `merging.read`, shadow.rs:7627; `merge_under_writes` holds `merging.write`,
  shadow.rs:6422). Keep that property: do not move the read outside `card_take`.
- The fallback path (S4) must write the reference too, or the next merge classifies against a
  stale pre-state. `snapshot_private_ranges` (host.rs:7554-7570) already copies the dirty bytes
  into an upload buffer before the list runs ("so later CPU writes cannot change the source of an
  in-flight copy", host.rs:7548-7553); the same buffer can be written to the reference in the same
  loop.
- `VICTORY_SEND_OWN=0` (send.rs:25-28) takes the no-own-memory path; `VICTORY_SEND_BESIDE`
  (send.rs:278-281) parallelises into `copy_beside`; `VICTORY_SEND_BAR` (send.rs:197-204)
  changes where the send memory lives. All three keep their meaning; only the source of bytes
  changes. `copy_beside` needs a title-source variant (section S3).

### 3.3 By-address / `changes_only` copies

`take`'s carded branch (shadow.rs:7116-7169) computes the dwords where title differs from the CPU
side and sends only those (`word_runs_and_update`, shadow.rs:4460-4521; `push_dirty_runs`
2141). This is not only a PCIe optimisation: by-address copies' shader writes are never brought
back (`by_address` doc shadow.rs:8722-8736: "What shaders write there by address is not brought
back, so the copy is the only place that has it"), so sending an unchanged dword over the card
would destroy a shader write. The reference here is "last sent bytes", and it must exist.

Two options, recommended in this order:

1. **Keep it as it is in phase 3** (reference maintained by refresh for `Told` copies only). Phase
   3 then frees no by-address mirror, but the risk is zero, and the read-only and normal-buffer
   classes already give the CPU-time win. Switch `VICTORY_SEND_TOLD` defaults off.
2. **Stage 3.3: exact owner-told ranges.** The layer's own memory (`watch::own`,
   watch.rs:124-134) is told every write exactly (`owner_wrote`, watch.rs:148-176; the contract
   at watch.rs:124-126). All writes to the by-address arenas go through the four
   `crate::watch::owner_wrote` calls in `memory.rs` (644, 822, 931, 1203), and to the directory
   through the same. Hook a `shadow::told(at, len)` into `watch::owner_wrote` (a
   `OnceLock<fn(usize, usize)>` set by the GPU layer keeps the layering watch->shadow intact):
   it finds the carded copies covering the range (a small map of by-address windows; `find`/
   `peek` shadow.rs:8159, 8200 already answer by address) and calls `card_changed` with the
   *exact* range. Then `Told` copies send exactly the told ranges read from title; the word diff
   and the reference disappear for them. Precision is exact (better than the 4 KiB parts), and the
   `watch::own` contract makes completeness checkable: every write is told.
   Tests: a memory.rs arena write propagates to the copy's dirty ranges only; a shader-written
   dword beside a told dword on the card is not overwritten (the test `only_what_differs_goes_up`,
   host.rs:17195, re-derived).

### 3.4 Why not "read title for everything at send and drop the reference"

That is the take-mode mistake in the send direction: without the reference the merge cannot tell
a card byte it wrote from a title byte written after the send, and the by-address copies cannot
tell a title dword from a shader dword. The negative result (docs:748-792) rules it out for the
merge; sections 5 and 6 show the send itself does not need the reference, but three consumers do:
the merge's `held` (`safecopy::merge` argument), `take_landed`'s echo comparison
(shadow.rs:7056-7115), and `merge_under_writes`'s changed-run computation (shadow.rs:6361-6492).
Phase 3 keeps them; phase 4 replaces the *holder*, not the bytes.

---

## 4. Ordering rules and the new invariants (question 2)

### 4.1 The mechanisms that exist and stay

| Mechanism | Where | What it orders |
|---|---|---|
| send numbering | `card_take` increments `QUEUE_ORDER` before taking (host.rs:7057-7063); `QUEUE_ORDER` host.rs:4264 | every send of changed bytes has a number; a fetch records the number it is known to have run behind |
| `card_dirty(sent_as)` | shadow.rs:1483-1514 | takes each copy's dirty ranges and, in the same `dirty` lock, notes them in `Card::sent` with `sent_as` (`SentRuns::note_joined` 1434); drops notes at/below `RELAY_FETCHED` |
| `skip` | `land_card` shadow.rs:7630-7636 (dirty + `sent.near(fetched_after)`), `card_merge_relay` shadow.rs:7537-7543 | bytes the card had not received when the fetch ran are the title's newer bytes; the fetched older bytes must not overwrite them |
| `fetched_after` | `relay_card_back`: drawing queue records `QUEUE_ORDER` at fetch send (host.rs:7874-7886), copy queue records `behind` = max `sent_as` of the flights (7794-7805); `relay_fetched(after)` 7959; `SentRuns::near` 1455 | the per-fetch horizon of sends |
| flight order | `relay_land` host.rs:7970-8089, `card_done` 7590-7614, `LINE`/`landable` host.rs:4276-4284 | a later flight never lands before an earlier one; the compare's results area is reset only when no plan is out |
| `Had` | land.rs:454-495; host.rs:7741-7757 | pieces already brought by an earlier fetch behind the flight need not be fetched again |
| `merge_under_writes` | shadow.rs:6361-6492, `stale_under_writes` 6317-6358 | a title write into memory a flight may write goes into the reference and `dirty` before the landing, so `skip` covers it |
| landing echo | `Notes::flush` land.rs:548-573, `landed_beside` watch.rs:2662-2705, `Shadow::landed` shadow.rs:7709-7723, `take_landed` 7056 | a page only the landing wrote is not sent up again |
| 3-way merge | `safecopy::merge` safecopy.rs:239-303, `merge_piece` shadow.rs:2086-2097, callers `land_card`/`card_merge`/`card_merge_relay` | a fetched byte goes into title only where the card's post-state differs from the pre-state; elsewhere the title's byte stays |

### 4.2 New invariants

- **I1 (send source).** For every send, each byte put on the queue is read from title memory at
  the copy's title address, once per range, in `send::take`, under the submission lock and the
  `QUEUE_ORDER` hold that assigned the send's number. No send byte comes from
  `Shadow::data`/`Card::staging` for a carded copy.
- **I2 (reference).** For a copy with a pre-state, the CPU side equals the bytes of the last send
  that carried each byte (and the merge's bytes as merges land them); the same title read that
  fills the send memory fills it in the same call. Initial value (bytes never sent) is the same
  as today: both card side and CPU side start zeroed (`CardCpu::allocate` shadow.rs:339-356;
  the D3D12 shared variant's zeroing is a pre-existing assumption worth checking, see 10.6).
- **I3 (skip, unchanged).** A landing with horizon F takes a fetched byte only if the byte is not
  in `Card::dirty` and not in a send numbered > F. Phase 3 does not change `dirty`,
  `SentRuns` or the numbering; it only changes where the *reference* comes from.
- **I4 (number before read).** The send's number is assigned before its bytes are read (as today,
  host.rs:7057-7063 then 7092): a title write that races the read is either included in this send
  (then any fetch behind this send saw it) or is left in the watch journal and sent with a higher
  number by a later refresh. A reader never reads a range without covering the whole range in one
  send (ranges come from the same journal answer).
- **I5 (tearing).** Title writes and the send read are dword-atomic (aligned 4-byte stores/loads);
  a larger value may be split across bytes exactly as the old refresh's copy could split it. The
  pair path reads whole `u32`s; the run path copies raw bytes. This is the same guarantee the
  mirror path had (it copied the same bytes from the same title pages).
- **I6 (read-only copies have no reference, no landing).** A `ReadOnly` copy never has
  `Card::before`, never enters `card_merge*`, never lands. Its only writer of title memory is
  the title; refresh only marks dirty. Assert this in debug (a landing for a `ReadOnly` copy is
  a class bug).
- **I7 (promotion).** The first declared write on a `ReadOnly` copy promotes it to `PreState`
  before the write's send, and establishes the pre-state by sending the *whole declared range* from
  title and recording it in the reference (one pass, in the sync list ahead of the flight's lists).
  Bytes of that range sent earlier while `ReadOnly` were not recorded, so they are re-sent; that
  is the only way the reference can be made equal to the card's pre-state.
- **I8 (every send path records the reference).** Own-memory, fallback upload, pairs and beside
  all go through the helper of 3.2; a send that misses the reference is a merge bug on the next
  landing.
- **I9 (echo suppression unchanged).** `landed` stamps `copied` so a landing-only page is not
  re-sent; for `ReadOnly` copies there is nothing to suppress because there are no landings.
- **I10 (fallback atomicity).** The no-own fallback snapshots title synchronously into an upload
  buffer before the list runs; that snapshot, not the live title, is what the card receives, so a
  later title write cannot change an in-flight copy - the property quoted at host.rs:7548-7553 is
  preserved. The reference takes the same snapshot.

### 4.3 The negative result's rule, restated for phase 3

The merge's pre-state must be "the state the copy sent", per byte. Phase 3 keeps that rule
because the reference is now written from the *sent bytes themselves* (I2) instead of from an
earlier refresh. What would break it:

- a reference write from a *different* read than the send's (two reads of title could straddle a
  title write; the reference would hold a byte the card never received, and the next merge would
  take the card's bytes as shader writes - the same defect as take-mode);
- a send that reads title but is numbered before/after the reference's write differently from the
  other bytes of the same range;
- a promoted copy whose earlier sends were not recorded (I7);
- the fallback path not recording (I8).

Each of these has a test in section 11.

---

## 5. Data structures (question 3)

Nothing is removed in phase 3; the holders of the eventual phase-4 removal are prepared.

### 5.1 Added

- `Shadow::class` (or three atomics / a bit in an existing atomic):
  `Unknown/Promoted`, set at creation from `Entry.writable` (shadow.rs:7951, 8277) and
  `Card::written`; `AtomicU8` like `Shadow::watched` (shadow.rs:56) or `Card::touched`
  (481-513). Read on the send path and the merge paths.
- A title-source variant of `copy_beside` (shadow.rs:2972-2977/3340-3382) or a
  `send::take` path that uses `crate::land::each_under` (land.rs:361) with `copy_mapped`,
  only if `VICTORY_SEND_BESIDE` is kept (off by default).
- Thread-local bounce buffer for pairs (`RefCell<Vec<u8>>`, as `take_landed`/`copy`
  use today, shadow.rs:7057-7060, 7123-7125).
- For stage 3.3: `watch`'s owner-told hook and a by-address window map (a
  `RwLock<BTreeMap<usize, Weak<Shadow>>>` like `LOOSE`, shadow.rs:8790+).

### 5.2 Kept, with refined meaning

| Field | Today | After phase 3 |
|---|---|---|
| `Shadow::data` | pointer to `Card::staging`; the CPU side; written by refresh and merges, read by sends | same pointer; for `PreState` it is the **pre-state holder** (the bytes the card last received), written only by the send (from title), `merge_under_writes`, `placed_copy` and the merges; for `ReadOnly`/`Told` it is unused by the send and must not be read by correctness paths (diagnostics gated) |
| `Card::staging: CardCpu` | the mirror allocation | allocation kept for all classes in phase 3 (no new null-pointer audit); semantics per class as above; phase 4 re-scopes it to the pre-state holder (docs:820-823) |
| `Card::dirty` | offsets changed on the CPU side, not sent | same: offsets the card is owed; refresh marks them without copying |
| `Card::sent`/`SentRuns` | what each send carried, by number | same, unchanged |
| `Card::before`/`before_lock` | per-copy hashes of the card side before a submission | same |
| `Shadow::copied` | asking after which each 64 KiB page was taken | same; the stamp still means "the card side has the page's bytes as of this asking" (refresh stamps it after the send's bytes are taken, as today) |
| `Shadow::ranged`/`ranged_seq` | the last whole-range take | same |
| `Card::touched`/`TOUCHED` | copies with dirty ranges | same |
| `Card::written`/`Shadow::written` | shaders ever declared to write | same; also drives promotion |
| `changes_only` | by-address word diff | same until stage 3.3 |
| `Card::arena` | by-address bookkeeping | same |
| `Shadow::landings`/`landing` | landing bits per page | same (used by `take_landed`); `ReadOnly` copies never set it |

### 5.3 What `Shadow::data` is for a carded copy after phase 3

It is the CPU's copy of **the bytes the card side last received** - the merge's held - for copies
that can be shader-written or copy-destination-written. It is *not* title memory and is never the
send's source. For copies that never declare a write it exists only because the allocation is
kept; nothing reads it on a correctness path (diagnostics: `card_held` shadow.rs:7276,
`upcheck` host/upcheck.rs:109,155,560, `refresh_check` shadow.rs:6872, `stale_pages`
shadow.rs:1522 - gate or skip these for such copies, section 8.4). Phase 4 then makes the holder
explicit (docs:820-823).

---

## 6. Pre-state after the negative result (the lead's question)

### 6.1 What the merge needs, exactly

`land_card`/`card_merge`/`card_merge_relay` call `safecopy::merge(title_ptr, now, held,
len, take_on_fault)` (safecopy.rs:239-303) with `held = Shadow::data` for a carded copy
(shadow.rs:7656, 7495-7507). Per byte: `now` (fetched card byte) is written into `title` only
if `now != held`; otherwise the title's current byte is kept. `held` must be the byte the
card side had when the flight's shaders started. Any replacement must supply exactly that byte
with the same lifetime, per declared range, for every flight in the air. Two cases where only the
reference can decide: a title byte written after the send (not in `dirty`/`sent` yet, docs
negative result item 2, docs:763-774) and a byte a *first-landed copy of the same title memory*
put into title, when a second copy's piece was fetched before that landing (same paragraph; land.rs
ordered-pieces doc, land.rs:19-23).

### 6.2 The three candidates, sized against this code

| Option | What holds the pre-state | Created / sized | Ordering | Cost & risk |
|---|---|---|---|---|
| A. Transient per-submission pre-state of declared ranges (doc option 1, docs:798-800) | a buffer per submission in flight: the card side's bytes of every declared range, copied on the card in the sync list after the sends and before the lists (a `CopyBufferRegion` of the declared ranges per `CardPlan`, next to the hash passes at host.rs:7136-7288) | per plan; bytes = union of declared ranges per submission (the new `declared_stats`, shadow.rs:766-820, measures exactly this: copies, ranges, union, and the lead's log in host.rs ~14380). The world declares overlapping views of its 174 MB heap dozens of times, so the worst case is a whole copy per flight; cap and fall back | the buffer is a snapshot of the card side at the same point the send list executes, so `held` is exactly the post-send pre-state; the merge compares fetched vs it | VRAM of the union per flight (needs the measurement before committing); the merge compares against card memory (fetch it too, or diff on the GPU: the doc's "GPU-side snapshot + exact diff" variant). Small if declared union is small |
| B. Sparse pre-state only where shaders write (doc option 2, docs:801-804) | keep the CPU side only for ranges in `Card::pending`/`writing` (shadow.rs:5865-5918), materialise it at declaration, free it when `copy_back_done` (shadow.rs:6267-6300) drops the range | per declared range per copy; captured **at the send** from the same title read (bytes = what the card receives); promote/prime on first declaration (I7) | identical to today (it is today's reference, just sparse) | host RAM instead of VRAM; the capture is exactly the bytes already read for the send (I2), so no extra title read; freed after the landing; risk: a range declared again later must be re-materialised - `pending` is per submission, so re-declaration re-captures; correctness depends on capturing every byte of every declared range that the compare may flag |
| C. File-backed mirror as it is (doc option 3, docs:805-806; sections 11/18, docs:306-347, 590-626) | today's `Card::staging`/`CardCpu` for every carded copy | full copy; file pages on a small host, 800-980 MB measured (docs:339-341, 620-621) | today's, proven by the tests that killed take-mode | the cost the migration wants to remove; no correctness risk; the fallback for A or B |

### 6.3 Recommendation

**Do not remove the pre-state in phase 3; make the send path its writer, and narrow the class
that needs it.** Concretely: phase 3 keeps **B's shape with C's storage**: the CPU side stays the
holder (no new allocation/lifetime machinery yet), but (a) only copies that can/do declare writes
keep it live and maintained, (b) it is written by the send from the exact bytes the card receives
(I2), and (c) read-only copies keep no reference at all (no merge, I6). This is the smallest
correct step and it is the one the code already has the hooks for: `Card::written`/`written()`
(shadow.rs:7241), `pending`/`Flights` (shadow.rs:2041), `writing` (5865), promotion at
`card_make_before` (7319) and `gpu_writes` (5730).

Evidence for B-style over A for this commit:

- The measurement A needs does not exist yet - it is phase 2's job (the lead has just added
  `declared_stats`/the log line: working-tree shadow.rs:766-820, host.rs ~14380). A cannot be
  landed before that number is known and bounded on an 8 GB card.
- A changes the *merge's* data source (card/transient buffer) and therefore re-opens the byte
  comparison and its ordering; B keeps `safecopy::merge`'s argument semantics exactly and
  therefore keeps all of the tree's merge/landing tests valid (`safecopy::tests`,
  shadow::merge_tests, shadow::land_tests, land::tests, host::refresh_tests). The negative result
  says the tests are the guard rail; B does not move the rail.
- B's capture point is free: the send already reads the bytes from title (I1); writing them to the
  reference is the same pass. No second read, no second snapshot.
- Failure containment: if B is wrong, the reference is stale in exactly the way the old refresh
  could be; the same concurrency tests catch it
  (host::refresh_tests::landings_title_writes_and_light_refreshes_at_once, host.rs ~16920;
  land::tests::a_landing_keeps_a_title_write_the_card_did_not_write;
  safecopy::tests::merges_undo_no_write_of_other_threads). A's failure modes are new code with new
  races.

Sizing for the report's table: with C's storage, phase 3 does not *reduce* the pre-state's bytes,
only its maintenance cost; the bytes freed are the read-only copies' CPU sides, deferred to phase
4's `Card::staging` removal (and measurable in the mirror line, shadow.rs:383-392, plus a
per-class byte line). The A/B must report both: CPU copy time via the frame line (`SEND`
statistics shadow.rs:4361+ and the copies line) and mirror bytes via `mirror_line`.

If phase 2 instead decides A: phase 3 still works, with these changes: `send::take` remains the
place that captures the pre-state for the declared ranges (write the bounce into the per-plan
transient buffer instead of the CPU side, keyed by copy); the send helpers are the only place the
title read happens; I2 becomes "the transient buffer = the sent bytes of the declared ranges".
That is why the send mechanics of section 3 are option-agnostic.

---

## 7. Failure modes, adversarially (question 4)

### 7.1 The take-mode problem, and why phase 3 does not reproduce it

Take-mode failed because it removed the *comparison*, not because it read title (docs:759-781).
Phase 3 reads title but keeps the reference and the comparison: `now` is still fetched card
bytes, `held` is still the last sent bytes, and only bytes where the card wrote are put back.
The analogous trap in the send direction would be a *2-way diff* to compute what to send: compare
title against what the card holds and send only differences. The design does not do that for
normal copies: the ranges come from the write watch (the journal says what the title wrote, so the
send content is determined without a reference). It does do it for `changes_only` copies today
(take's word diff) and that is why they keep the reference (7.3). With that, no send path needs a
2-way compare, and the merge keeps its 3-way one.

### 7.2 Races and what prevents each

| Race / failure | Consequence if unhandled | Prevention in this design |
|---|---|---|
| title writes a byte while the send reads the range | send carries old or new byte (or a mix across bytes); a later refresh re-detects via the journal | I1/I4/I5: aligned dword reads, number before read, journal epoch (`copy_stale` stamps `copied`; a write after the asking gets a later epoch, watch.rs:60-84, 1155-1237, and is re-sent; duplicates are harmless - same or newer bytes) |
| title writes between refresh's asking and the send's read of the same range | the send includes the newer byte and the next refresh also re-sends it | harmless duplicate; the send's number orders it; I4 |
| title writes a page after refresh stamped `copied` but before a landing of an in-flight flight | merge must not take older fetched bytes over it | unchanged from today: the write is in the journal, next refresh sends it with a later number and skip cuts it; the reference is not involved (this is exactly the case take-mode failed to protect) |
| reference written from a different read than the send | merge misclassifies (takes card bytes as shader writes, or misses them) | I2/I8: one read feeds both; a helper with a single implementation for own/fallback/beside; tests 11 |
| landing of an earlier flight reads `held` while the send writes it | torn reference | disjointness: send writes only refreshed ranges, which `update_ranges` cut around `pending` (shadow.rs:6627-6666); landings only touch pending ranges and hold `merging.read` (7627) - same rule as today's refresh writes |
| fallback path forgets the reference | next merge misclassifies | I8; force `VICTORY_SEND_OWN=0` test |
| read-only copy promoted late | reference never established for earlier sends | I7 promotion on the declaration path, prime by re-sending the declared range whole |
| pair path faults on a missing title page | crash in a title thread (to be avoided: `safecopy` handler sends it to its failing exit) | read through `host::read_there`/`copy_mapped` (holes read as zeros) - the same contract the refresh had; test with holes (host.rs:16614) |
| landing echo re-sent for pre-state copies | extra PCIe and a chance to put an older landing byte over a later flight's card write | `landed`/`take_landed`/`land_echo` unchanged for pre-state copies; read-only copies have no landings (I6/I9) |
| a read-only copy is in fact written (undeclared shader write or missed promotion) | title memory loses it; card side has no pre-state | promotion on every declaration path; the `upcheck` diagnostic already exists for undeclared writes (host/upcheck.rs:1-22) but cannot check read-only copies (no reference) - the read-only class must be conservative (only `writable == false` resources that never enter `writing`) |
| send reads title while a landing writes the same bytes | send carries the landed card bytes ("echo") | not new: the mirror source had the same bytes after a landing (the merge writes the reference); and the send's ranges exclude pending ranges; for read-only copies no landings exist |
| `QUEUE_ORDER` held while reading title | the submission lock and queue order held longer; copy-queue fetches delayed | the read is a CPU copy of only the dirty bytes (~22 MB/frame); measure with the frame line; no lock-order change (title reads take no shader locks; `copy_mapped` may take `watch`'s range lock/guards - the same calls refresh made under the same lock today) |
| reference write makes the send slower than the removed refresh copy | net loss | the send writes the reference *instead of* refresh writing it, from the same title read; the removed refresh read is the saving. Measure with `STATS[3]` (send.rs:254) and the copy line |

### 7.3 What may be lost or duplicated, in one line each

- **Lost writes:** none that today's design protects: title writes are protected by the journal +
  skip (unchanged); shader writes by the 3-way merge against the reference (unchanged); by-address
  shader writes by the word diff (kept until 3.3, then by exact told ranges). A missed reference
  write (I8), late promotion (I7) or a raw title read that faults (I5) are the new failure paths;
  each has a test.
- **Duplicated sends:** yes, by design, when a title write lands between a refresh's asking and a
  send read, or after a send: the next refresh sends the newer bytes again. Duplicates are
  byte-equal or newer (same or later title value), and the send numbering makes them ordered; the
  19,667-range/22.2 MB figure may move a few percent - measure.
- **Lost shader writes:** only by the pre-existing undeclared-write hole (unchanged); the read-only
  class narrowing must not extend it (promotion rule).

---

## 8. Staged plan: commits, switches, tests, rollback (question 5)

Each stage is a commit of its own, no mixed semantics, A/B-able against its parent. All tests are
Windows-only CPU/WARP; the in-game run is the A/B described at
`docs/pc-native-memory-handoff.md:69-79` (launch command, auto-start script, memstat scripts,
logs in C:/work/victory-test).

### Stage 3.0 - prerequisite (phase 2, not this report)

The chosen pre-state holder and its tests must be in place first (docs:812-815). With the
recommendation of 6.3, "in place" means: the reference stays the holder and the tests that pin the
3-way rule are green (they are: HEAD e153b5c, 947 passed / 0 failed / 57 ignored per the handoff).
No phase-3 work starts before that.

### Stage 3.1 - read-only carded copies send from title (commit 1)

Changes: add the class (`ReadOnly` for `!writable` resources that never enter `writing`, and
the promotion hook); in `send::take` select the source by class (title for `ReadOnly`, CPU side
for the rest); in `take`/`copy`/`update_free` skip the CPU-side write for `ReadOnly`
(`card_changed` only); `snapshot_private_ranges` takes a title source; `copy_beside` gets a
title-source variant or the beside path is gated off for `ReadOnly` (`VICTORY_SEND_BESIDE` is
off by default); debug assertions for I6.
Switch: `VICTORY_SEND_TITLE` (unset = new behavior; `0` = old refresh-to-CPU-side and
send-from-CPU-side for every class - the one-commit rollback).
Unit tests (no device): `shadow` tests with `Shadow::unbacked` and the title-memory helpers
(host.rs:16592-16654): a `ReadOnly` copy's refresh copies nothing (returns 0 bytes copied but
marks the same dirty ranges as the old path did - assert dirty ranges identical to the
`VICTORY_SEND_TITLE=0` path); a send's bytes equal title memory's for the dirty ranges; a hole in
title memory reads as zeros without faulting (`with_holes`); the reference is untouched.
Host tests: `host::refresh_tests` (host.rs:16580-17111) - `only_what_differs_goes_up`
(host.rs:17195) gains a `ReadOnly` variant (no CPU-side write, dirty = written parts); a new
`a_send_reads_title_memory` and a writer-thread race test; `Carded::send` (host.rs:16889-16898)
becomes source-by-class so the big concurrency test
(`landings_title_writes_and_light_refreshes_at_once`, host.rs:16920+) runs both switches.
WARP/device: extend `host::send::tests::scatter_updates_selected_words_and_keeps_the_rest`
(send.rs:615, ignored, real device) or add a WARP version using `indirect::WarpHarness`
(indirect.rs:685) that fills title memory, records a send list from title and maps the upload
buffer back; run on any Windows machine via WARP.
In-game: A/B with `VICTORY_SEND_TITLE=0/1`, `VICTORY_WALLS_TRACE=1`, same config otherwise;
record frame line (copies ms/MB, sends), mirror line, `VICTORY_MEMORY_REPORT`, screenshot
(`ab-sendsA/B.png`), no device removal; check frames reached and the title's own picture against
the previous commit.

### Stage 3.2 - the reference is written by the send (commit 2)

Changes: for `PreState` copies, the refresh stops writing the CPU side (`take` ->
`card_changed`; `copy`/`update_free` likewise; `take_landed` keeps only the `landed`
stamps and the dirty marking, no CPU-side write); `send::take` writes the reference from the
same bounce as the send memory (3.2), including the fallback upload path; no change to
`merge_under_writes`/`placed_copy`/merges (they keep writing it).
Switch: `VICTORY_SEND_REF` (unset = new; `0` = refresh writes the reference as before).
Tests: all merge/landing tests must pass unchanged under both switch values - these are the
negative result's guard rail: `safecopy::tests::a_merge_puts_what_the_card_changed_and_nothing_
else`, `merges_undo_no_write_of_other_threads`, `land::tests::landings_beside_the_title_and_
its_refreshes_lose_nothing`, `land::tests::a_landing_keeps_a_title_write_the_card_did_not_write`,
`shadow::merge_tests`, `shadow::land_tests`,
`host::refresh_tests::landings_title_writes_and_light_refreshes_at_once`. New:
`the_reference_after_a_send_holds_the_bytes_sent` (dump the reference around a prepare whose
ranges the send took; equals the bytes put in the send memory); the fallback test with
`VICTORY_SEND_OWN=0`; a race test with a title writer thread and a landing thread (the existing
concurrency test is the model). In-game A/B as stage 3.1.

### Stage 3.3 - by-address copies: exact owner-told ranges (commit 3, optional)

Changes: the owner-told hook (3.3), `Told` copies send exact told ranges read from title; the
word diff and reference writes for them go. Switch: `VICTORY_SEND_TOLD` (unset = new; `0` =
word diff as today). Tests: `only_what_differs_goes_up` re-derived for told copies; a memory.rs
arena write dirties exactly its range; a shader-written dword beside a told dword survives on the
card after a send; the by-address `writable_subranges`/`GPU_READONLY` cases unchanged. In-game
A/B.

### Stage 3.4 - fallback, pairs, beside and diagnostics (commit 4)

Fold the remaining paths into the helper (pairs from title, `copy_beside` title variant,
`snapshot_private_ranges` title source if not already in 3.1) and gate the diagnostics that read
the reference: `upcheck` (host/upcheck.rs:155-241, 560 - only checks copies with a CPU side; log
a one-time line for `ReadOnly`), `refresh_check` (shadow.rs:6872), `stale_pages`
(shadow.rs:1522), `card_held` (shadow.rs:7276), `measure_cpu_mirror_nonlocal_usage`
(shadow.rs:7734, ignored). Update `SEND` stats meaning and the frame line. No behaviour switch
needed; the tests are the diagnostic modes run on the existing suite (they are off by default).

### Stage 3.5 - cleanup and docs (commit 5)

Remove the dead refresh-copy branches for `ReadOnly` (the `take`/`copy` paths that wrote the
CPU side), update `docs/pc-native-memory.md` section 21 phase 3 (the wording at docs:816-819 is
now imprecise: "refresh/take no longer write a mirror" - they no longer write the *title* bytes;
the send writes the pre-state holder; the fallback too), the audit's line numbers (docs:720-727
cites send.rs:381/389, host.rs:7185 - host.rs fallback is 7177 and send.rs lines unchanged; the
merge lines have moved by ~40), and the handoff. Rollback: git revert of the commit; every stage
can be reverted independently because the switches are stage-scoped.

---

## 9. Estimates (question 6)

Inputs: frame line "copies 14.7-20.2 ms, 40-42 MB" of 69 ms, sends 22.2 MB/frame in 19,667 ranges,
5,569 pieces compared of which 321 fetched (docs:707-709); one thread copies ~8 GB/s (shadow.rs
copy_wide doc, 2522-2527: "some 8 GB/s").

| Quantity | Today | After 3.1 + 3.2 |
|---|---|---|
| CPU bytes copied for sends/refreshes | ~40-42 MB refresh + 22.2 MB (CPU side -> send memory) = ~62-64 MB/frame in the copy phase | ~22-25 MB/frame: send memory writes + reference writes, one title read each (the refresh copy is gone; the send source is the same read) |
| Copy-phase time | 14.7-20.2 ms (21-29 % of 69 ms) | estimate 6-10 ms: the removed bytes (~40 MB) at 8 GB/s ~ 5 ms, plus fewer reads; measure, do not promise |
| PCIe | 22.2 MB/frame | 22.2 MB/frame +/- a few percent (re-sends of racing title bytes; no word-diff change for normal copies) |
| Reference writes | written by refresh (inside the 40 MB) | written by the send (inside the 22-25 MB) |
| Mirror bytes | all carded copies (file pages: 800-980 MB measured) | unchanged in phase 3 by choice (allocation kept); the `ReadOnly` copies' share is what phase 4 frees; add a per-class byte line now to measure it |
| By-address copies | word diff, reference | same (3.3 frees their reference: the largest single saving if phase 2 does not choose it) |

Compatibility consequences:
- `VICTORY_SEND_OWN`/`_BESIDE`/`_BAR`/`_WB` keep their meaning; `VICTORY_SEND_CHANGED`
  becomes meaningful only for `PreState`/`Told` copies (it is off by default,
  shadow.rs:4343-4356).
- `VICTORY_UPCOPY_CHECK` cannot check `ReadOnly` copies (no reference); the check stays a
  `PreState`/`Told` diagnostic. `VICTORY_REFRESH_CHECK` likewise.
- `VICTORY_MIRROR_FILE_MB` (section 18) is unchanged in phase 3; phase 4 re-scopes what the
  arena holds (docs:820-823).
- `Shadow::data` is never null on a carded copy in phase 3 (no null-pointer audit), which keeps
  the ~24 `self.data` sites (shadow.rs:5882, 5896, 5905, 5996, 6073, 6112, 6359, 6551, 6565,
  6831, 7040, 7083, 7117, 7122, 7203, 7213, 7225, 7388, 7461, 7598, 7633 + the send sites) valid;
  phase 4's re-scoped audit removes the allocation for the classes that do not need it.

---

## 10. Open questions / where the code refines or contradicts section 21 (question 7)

1. **"refresh/take no longer write a mirror" (docs:816-819) is imprecise after the negative
   result.** The refresh must stop being the writer, but the send path must keep the pre-state
   holder current, including the fallback path (host.rs:7171-7179) that the doc does not list
   under sends (it lists it at docs:722 as host.rs:7185). Proposed wording in 8.5.
2. **The doc's audit misses three reference users**: `take_landed`'s echo comparison
   (shadow.rs:7056-7115), `placed_copy` (shadow.rs:7251-7268), and `merge_under_writes`
   (shadow.rs:6361-6492) - the last is listed under sends (docs:721-722) but is really a pre-state
   writer that must stay. Phase 3 must leave all three.
3. **The word-level diff is correctness-bearing, not a PCIe option** for by-address copies
   (docs:733-736 vs shadow.rs:8722-8736, `changes_only` 7200-7212, take's branch 7116-7169,
   memory.rs:740). The send path cannot switch those copies to whole-range sends without
   overwriting shader writes; stage 3.3 is the way to remove their reference, not phase 3's
   default. This is the sharpest contradiction between section 21 and the code.
4. **Where a send's number is assigned vs where the bytes are read.** The doc says "read from
   title memory at prepare time" (docs:816-817); the code splits prepare into `card_take`
   (number assigned, bytes taken today, host.rs:7046-7102) and `card_record` (list recorded,
   possibly on the sender thread for published submissions, host.rs:7107-7290, 8489-8512). The
   read must stay in `card_take` (under the submission lock and `QUEUE_ORDER` hold), for the
   reason in I4 and because the send memory is created there; moving it to the sender thread would
   let a title write be ordered before a number that was assigned earlier than the write. This is
   a design refinement to record.
5. **Pre-state holder decision (phase 2) not made yet.** This report recommends B-shape/C-storage
   (6.3) and defers A (transient per-submission) until `declared_stats` has run on the title
   (working-tree shadow.rs:766-820; the log line reports "declared shader writes in flight: N
   copies, R ranges, X MB declared (Y MB in their union, Z % of the copies' bytes)" - exactly the
   number A needs). If A is chosen, I2/I7 change holder but section 3's send mechanics stand.
6. **D3D12 shared-resource CPU sides may not be zero-initialised** (`CardCpu::Shared`,
   shadow.rs:141-143, 339-356); today's merge relies on the card side and the CPU side starting
   equal for never-sent bytes (see the `whole`/first-hash path, host.rs:7075-7089, 7210-7273).
   Phase 3 keeps the dependency; worth a one-line check in the phase-2 decision record.
7. **The doc's line numbers are stale** (docs:722 host.rs:7185 vs current 7177; docs:724
   shadow.rs:7396-7434/7469-7494 vs current 7439-7504/7506-7558; docs:726 card_held is 7276).
   Update when the phase starts.
8. **`Card::written` is set by copy destinations too** (shadow.rs:5730-5816 `gpu_writes` is
   also "explicit host-recorded CopyBufferRegion destinations"); the read-only classification must
   promote on that path, not only on UAV writes (I7). A read-only resource can legally be a copy
   destination; do not classify by the resource flag alone without the promotion hook.
9. **Echo/`take_landed` wording**: `take_landed` writes the CPU side on mismatch
   (shadow.rs:7104-7110); after 3.2 it must instead mark dirty and let the send do it (or keep the
   write, which is a reference write from title bytes - acceptable but then it is a second writer
   and I8's single-writer property is lost; prefer mark-dirty, tested by
   `what_a_landing_wrote_is_not_sent_up_again`, shadow.rs:5089+).
10. **WARP tests**: section 21 item 6 (docs:742-744) says the WARP tests "that already drive copies
    through a device (shadow::*_tests, host::card_steps) get a no-mirror variant", but at HEAD
    those modules are CPU-only with a fake `Card` (`Shadow::unbacked`, shadow.rs:7562-7582);
    the device tests are elsewhere (host/send.rs:615 ignored, host/upq.rs, `WarpHarness`
    indirect.rs:685). Phase 3 should add a WARP send test rather than adapt a nonexistent one.

---

## 11. Test plan detail (by stage; WARP = runs on any Windows 11 via the software adapter)

- Pure CPU (always run): shadow.rs tests are the natural home for the class logic; title memory
  helpers already exist in host::refresh_tests (host.rs:16592-16654, `title`, `with_holes`,
  `memory`, `one_submission`, `submission`). New fixtures: a `Carded` whose send records
  from a class-chosen source; assert:
  (a) dirty ranges are *identical* with `VICTORY_SEND_TITLE=0/1` (the refresh's accounting must
  not change);
  (b) the send memory equals title memory for the dirty ranges, hole pages zero;
  (c) the reference equals the send memory for `PreState`, and is untouched for `ReadOnly`;
  (d) a title writer thread racing a send loses no write: the next refresh's dirty ranges include
  the raced bytes and the next send carries the newer value (the model is
  host::refresh_tests::landings_title_writes_and_light_refreshes_at_once);
  (e) promotion: declare a write on a `ReadOnly` copy; assert the whole declared range is sent
  and the reference equals the card's post-send bytes.
- Merge/landing regression (must pass unchanged): safecopy::tests (safecopy.rs:481+, in particular
  `a_merge_puts_what_the_card_changed_and_nothing_else`,
  `merges_undo_no_write_of_other_threads`), shadow::merge_tests (shadow.rs ~4630),
  shadow::land_tests (shadow.rs:7727+), shadow::landing_tests (shadow.rs:5089+,
  `what_a_landing_wrote_is_not_sent_up_again`), land::tests
  (`a_landing_keeps_a_title_write_the_card_did_not_write`,
  `landings_beside_the_title_and_its_refreshes_lose_nothing`),
  host::refresh_tests::landings_title_writes_and_light_refreshes_at_once.
- WARP/device: a `WarpHarness` test (indirect.rs:685) that opens a device, makes an upload buffer
  and a command list, records `Own::record` (send.rs:485-547) for a range whose bytes were copied
  from title into the submission memory, executes, maps the upload memory and compares with the
  title's range; a scatter variant for the word pairs. This checks the recorded copy commands and
  the pairs dispatch, which CPU tests cannot.
- In-game A/B (each stage): build release with the GNU toolchain (handoff:30-37), run
  `victory.exe play <dump>/game_scarlett_master.exe --series-s --dlss off --no-framegen-ready
  --fps 30` (handoff:71-72), auto-enter the start screen (handoff:73-74), capture: frame line
  (copies ms/MB, sends, landing), the mirror line (shadow.rs:383-392) and `VICTORY_MEMORY_REPORT`,
  screenshot of the same scene; compare against the parent commit: same picture, no device
  removal, frames reached within the run-to-run variance already documented (docs:771-776), the
  copy-line improvement as estimated in section 9. Under pressure, use the memory scripts in
  C:/work/victory-test (handoff:75-78).

---

## 12. File:line index used in this report (working tree at e153b5c + phase-2 measurement)

- docs: `docs/pc-native-memory.md` 108-133 (D1), 196-205 (D5), 306-347 (11), 590-626 (18),
  694-823 (21, negative result 748-792, options 794-806, phases 808-823), 825+ (22);
  `docs/pc-native-memory-handoff.md` 21-58, 69-79.
- shadow.rs: struct Shadow 28-135; CardCpu 141-148; mirror arena/budget 159-330; CardCpu impl
  334-403; mirror_line 383-392; buffer_sides 459-477; Card 481-513; CARD_STATS 760;
  declared_stats 766-820 (uncommitted); DirtyRanges 1280; SentRuns 1425-1463; card_dirty 1483-1514;
  stale_pages 1522; send_copied 1579; carded_copies 1620; CardSpan/cut helpers 1671-1720;
  relay 2001; relay_fetched 2028; Flights 2041; merge_piece 2086; outside 2099/2123;
  push_dirty_runs 2141; changed_runs 3917; land_echo 3960; send_changed 4343; exact_back 4368;
  word_runs 4397; word_runs_and_update 4460; put_changed 4549; by_parts 5072; refresh 5608;
  gpu_writes 5730; shader_writes 5783; write_combined 5837; writing 5865; pieces/piece/changed
  6269-6286; stale_under_writes 6317; merge_under_writes 6361-6492; merge_page_under_writes 6560;
  update 6620; update_ranges 6627; nothing_new 6668; new_look 6700; nothing_new_with 6728;
  ranged_lockfree 6757; update_free 6796; refresh_check 6872; copy_stale 6923-7004; take_all 7006;
  note_landing 7038; take_landed 7056-7115; take 7116-7169; copy 7171-7193; carded 7194;
  keep_stores 7200; card_changed 7217; card_changed_runs 7222; written 7241; placed_copy 7251;
  card_data 7270; card_held 7276; card_dirty_now 7288; card_sides 7294; card_make_before 7319;
  card_span/run/pieces 7345-7385; card_merge 7439; card_merge_relay 7506-7558; unbacked 7562;
  send_up 7591; take_dirty 7602; land_card 7622-7665; land_back 7671; landed 7709-7723;
  land_tests 7727+; by_address 8735-8781.
- host.rs: QUEUE_ORDER 4264; card_sent 6918; card_before 7034; card_take 7046-7102; card_record
  7107-7290; sync list copies 7136-7288; fallback 7167-7179; ExecuteCommandLists 7281;
  snapshot_private_ranges 7548-7570; card_results_low 7575; card_done 7590-7614;
  relay_card_back 7685-7960; fetch order 7794-7805, 7836-7887; relay_fetched 7959;
  relay_land 7970-8089; card_back 8173-8313; execute 8317; send_late 8390;
  send_published 8489-8568; submit 8787-9xxx (card_take 9119-9123, placed_copy 9131-9135,
  list send 9218-9230); Batch 12100-12902 (Step::Refresh 11596, GpuWrite 11630, Copy 11560);
  copy_mapped 12942; read_sparse 13008; read_pieces 13054; read_into 13090; read_there 13099;
  write_mapped 13208; refresh_tests 16580-17111 (Carded 16860-16899, concurrency test 16920,
  only_what_differs 17195).
- host/send.rs: own 25; short/goes_as_words 34-42; words_under 58; Memory 154; trim 182; on_card
  197; give_back 243; STATS 254; Copy 258; Own 264; beside 278; pack_copy_tasks 295;
  take 331-458 (sources 381/389, pairs 394-410, copies 414-453); record 485-547; memory 550;
  ignored device test 615.
- land.rs: BLOCK/PAGE/JOB 36-40; on 43; skip_on 68; stat 74; Pools 202-384; Piece 386; ordered 394;
  jobs 424; Had 454-495; Notes 506-573; taken 537; piece 583; piece_at 601-722; for_pages 724.
- safecopy.rs: merge 239-303; differ 309; put_changed 347; copy 398; tests 481+.
- watch.rs: PAGE/KERNEL_PAGE/PARTS 36-43; parts_on 52; Journal 198-216; own 127;
  owner_wrote 148-176; PageEpochs/WRITTEN_EPOCHS 235-359; kernel_written 565; ask_ahead 632;
  ask_once 856; ask_once_end 1039; wrote 1051; asked 1128; writes 1155-1237;
  nothing_new_with 1245; light 1392; landing 2628; landed_beside 2662; block_published 2709;
  written_since_taken 2728; writing 3193; kernel_writing 3220.
- memory.rs: owner_wrote calls 644, 822, 931, 1203; keep_stores 740; by_address use 399/536/604.
- host/upcheck.rs: 1-22 (premise), note 109, record 155, look 522, card_sides 560.
- host/place.rs: Placed 233; prepare 261; docs 22-32.


---

## Status note (2026-11-30): stage 3.1 tried and withdrawn

Stage 3.1 (ReadOnly class: copies of `!writable` resources send from title memory, the CPU side
never maintained, promotion on the first declared write) was implemented, unit-tested and A/B'd on
the test laptop, then withdrawn. The evidence:

- Class premise is weak: 3,322 of the 3,691 carded copies were classed ReadOnly at creation, and
  **1,122 of them were promoted** to the CPU-side reference (a write was declared for them after
  all) within the first ~2 minutes. `Entry.writable == false` does not mean "never written on the
  card": the layer writes such buffers itself (copy destinations and the copy-back machinery), and
  only the promotion hook kept that correct.
- Without a CPU-side reference the refresh cannot diff exactly, so a class copy's send carries the
  whole write-watched extent (pages) instead of the changed dwords: ~58-72 MB a frame were then read
  from title memory for such copies, against ~20 MB/frame PCIe sent up in the control. PCIe itself
  stayed comparable (22-23 MB/frame against 20.1-21.5 MB/frame), i.e. the extra read work was not
  paid for by less traffic.
- The A/B's copy phase did not improve (copies 17.3-23.4 ms against 9.6-16.0 ms in the two short
  runs; the scenes were not frame-matched, so only the direction is evidence), and the promotions
  add whole-copy title reads on the submitting thread.
- No correctness failure was seen (the suite's merge/landing tests and the class tests passed, the
  picture was correct, no device removal), but a stage that buys nothing and costs CPU reads and
  promotion churn does not land, and defaulting it would be a regression.

Conclusion: keep the reference for every carded copy, as the negative result of section 21 says; the
send-side work of stage 3.2 stays open, but its expected saving is the redundant CPU-side read (a few
ms), not the elimination of the title read. **The next lever named by the measurements is the title
read itself**: with `VICTORY_READ_STAT=1` a world frame shows 75,000-235,000 title reads/frame,
180-680 MB/frame at 2.5-3.4 KB a call - the per-4 KiB reads of the refresh, the merge-under-writes
path and the merges. `VICTORY_READ_CHUNK_KB` (see the commit that added it) batches the refresh's
own reads; it does not move the frame line alone because the other per-page read sites dominate, and
finding them (per-site counters) is the next step.
