# Design record: no CPU mirror until a copy first declares a shader write

Status: proposal, opt-in only, nothing implemented yet. It is the largest benefit that survives the
reassessment (docs/research/architecture-reassessment.md): it does not need phase 3's send-from-title
for its own correctness, and it is the direct answer to the mandate's question about sparse physical
backing.

## 1. The behaviour being changed

Today every two-sided copy is given a dense CPU side at birth (`Card::staging`/the mirror, or the
file-backed `MirrorArena` range), whether or not any of it is ever needed: it is the source the sends
read and the reference the merge compares against. The census in docs/research/pre-state-and-one-buffer.md
found about half of the copies never declare a shader write at all.

## 2. Why the current behaviour is undesirable on a PC

- The mirror is the third copy of the same bytes (title pages, mirror, card side) and is the one only
  the CPU ever reads and writes. On this 16 GB host the mirrors are file pages to avoid commit
  (section 18), which costs page-cache pressure and file I/O; on a large host they are commit.
- For the copies that never declare, the mirror exists for two services that are never used for them:
  the merge's reference (only needed for declared shader writes) and the landing's write-back (same).
- Their sends could read title memory at send time. The bytes are the same ones the refresh would
  have copied; nothing else needs the CPU side.

## 3. The new invariant

A two-sided copy has **no CPU side** (no mirror range, no pre-state pieces) until the first time one
of its flights declares a shader write to it. 'Declared' is the exact, runtime flag the merge already
uses (`Shadow::writes_pending`/the declaration list), not a resource class guess - the failure of
phase 3.1 was a static class, and this invariant is a different, checkable one: *has a declaration
ever happened*.

Copies in the class keep: the card side (or system-memory copy) and their dirty-range tracking; sends
read title memory for the dirty ranges at prepare time (the ranges are the write-watch's pages, so
the reads are coalesced and their volume is the same as the refresh's today). The refresh step for
such a copy does not read or write a mirror; it only lets the send read what it needs.

## 4. The promotion, when the first declaration happens

At the declaration the copy needs a reference for the bytes its shaders may overwrite: the bytes the
card side held before the submission ran. Two ways to get them without a mirror:

1. **last send's buffer, kept until the declaration** - the send memory is already per-submission and
   recycled; keeping the last one's contents for such copies until the declaration (or a second copy
   of just the declared ranges, taken at the next send) is bounded by the declared pieces and is
   exact by construction. Cost: one small copy of the declared ranges at each send until declaration,
   instead of a mirror for the whole copy.
2. **card-side readback at promotion** - read the card side's ranges back into a fresh pre-state
   before the submission with the declaration is recorded; exact, one-time, but a synchronous
   GPU-to-CPU round trip in preparing (milliseconds) and needs a readback path for system-memory
   copies too.

The design should start with (1): it is a copy of exactly what is sent (the send already has the
bytes in a buffer), needs no readback, and its size is the declared-piece budget the sparse design
wanted anyway. If (1)'s extra per-send copy turns out to cost more than the mirror it replaces, (2)
is the fallback (promotion cost paid once instead of per send).

## 5. Dependents

- `Shadow`: a `no_mirror` state and its transitions; `card_data()` must not be called for the class;
- refresh: the class's path records spans and does not update a mirror; the send reads title memory
  for those spans (the read helpers already exist: `host::read_into` and the chunked reads);
- send: for class copies, read the dirty ranges from title at take time; at each send, if the copy is
  still undeclared, no reference is kept; on declaration, the pre-state is filled from the last
  send's bytes for the declared ranges;
- merge/landing: unchanged contract once the pre-state exists; the class cannot land a write before
  promotion because it cannot have declared one;
- mirror arena: its allocation/residency numbers now count only the declared population;
- diagnostics: the census/ledger lines report class size, promotions, and the memory saved.

## 6. Failure modes and trade-offs

- **Wrong reference at promotion** is the correctness risk; the invariant (exact bytes last sent) and
  a test that forces declaration after two sends, then checks merge with a title write in between,
  is the guard.
- **Send read cost**: the class's sends read title memory (the refresh's reads move from the refresh
  to the send, same volume, no mirror write); the win is the mirror write and its commit/cache cost,
  not the read.
- **Page-extent sends**: the class sends whole stale pages (like 3.1), so the PCIe bytes are the
  page-granular ones; the measured 3.1 PCIe was comparable to the control's (22-23 against 20-21.5
  MB), so this is a bounded cost to measure again per host.
- **Promotion storms** (phase 3.1's failure) are avoided by construction: a copy declares once and
  stays promoted; the class never re-promotes. The 3.1 storm came from the class being wrong about
  writability, not from the mechanism.
- Device loss and allocation failure keep today's behaviour: the class touches no new GPU resources.

## 7. Verification

- unit/differential tests: a fake copy with a page oracle, no mirror, two sends, a declaration, a
  merge and a landing, asserting the landed bytes equal the reference algorithm with a dense mirror;
- the mirror-accounting line: live mirror bytes before/after an A/B of the class (target: about half);
- a title A/B in the same gameplay stage (section 32/35's method) with failure counts, and the
  class's promotions counted and compared with the census;
- a forced-promotion test where every class copy declares within the first minutes (the worst case,
  the phase-3.1 population's rate).

## 8. Universal scope

The win is memory, so it applies to every host: largest where the mirrors are dense commit (large
hosts) and where they are file pages competing with the cache (small hosts); the class's read cost is
the same shape on both. It is behind a switch and per-copy, so a host that benefits keeps it and one
that does not falls back to the mirror on promotion (or before, if the ratio turns out unfavourable).

## 9. Relationship to the reassessed plan

It is priority 3 in the reassessment: after (1) the refresh data movement the direct/budget-gated
coverage can remove, and (2) the recording/send side; it is the partial design that gives the sparse
pre-state programme a memory win without needing phase 3's completion. Phase 4's S2 then becomes a
second step behind it: the same 'pieces for declared ranges' storage, shared by the promoted classes.

## 10. Implementation plan after the reserve round (2026-11-30, design only)

The sparse mirror reserve is raised and measured (docs/pc-native-memory.md section 41): at this
title's 995 MB of mirrors the reserve was headroom, not a limit, so the class's win is the mirror's
*existence and maintenance*, not the arena's size. The class needs one prerequisite from phase 3 and
nothing else: a send whose bytes come from title memory (docs/research/sends-from-title-memory.md,
stages 3.1 and 3.2). It does not need the take-mode, and it does not need phase 4.

Two staged implementations, each one commit and one A/B, no mixed state:

**S2a - lazy dense mirror, no mirror until the first declaration (switch `VICTORY_NO_MIRROR`).**
A carded copy created while the switch is on gets the card side only: `data` is null, `Card.staging`
is `None`, and `Shadow.data`/the pre-state pointer become an atomic that only promotion writes.
Refresh (`take`/`copy`) copies nothing for such a copy; it records the write-watch's page ranges in
`Card::dirty` as today, so the send set is unchanged. The send path reads title memory for those
ranges (`host::copy_mapped`/`read_there` into `send::Own`, and a title-reading
`snapshot_private_ranges` for `VICTORY_SEND_OWN=0`). On the first declared shader write the copy is
promoted in the prepare: allocate the dense `CardCpu` mirror, fill it from title memory for the
copy, install it as `data`/pre-state, and let the existing send/merge/landing paths take over. The
fill is exact because the declared range was just refreshed (draw.rs calls `refresh` before
`shader_writes`), and every range the merge will read is covered by the fill at prepare time. A
failed allocation is counted and fails the submission with its reason, as other host-side
allocation failures do; it never falls back to a take.

**S2b - sparse pre-state for the promoted copies (phase 4's H2 behind the same switch).** The dense
fill is replaced by 64 KiB pieces allocated lazily for the declared ranges: `PreState` grows a
pieces arm beside `Dense`, the merge's fetched piece is exactly one 64 KiB piece so
`bytes_mut(at, n)` still returns one contiguous slice, and `merge_under_writes` resolves each 4 KiB
page's held pointer through `PreState::ptr(offset)` instead of one base. A fetched piece without a
pre-state is a counted error that leaves the title's bytes (never a take). The five tests in section
7 of the phase-4 audit stay unmodified and must pass with both holders.

**The ordering question, stated before either is built.** The mirror is a snapshot at the refresh
(encode) time; the send reads it at prepare. Reading title memory instead moves the snapshot to
prepare time, which is only safe when the journal says the range did not change between the two: the
title did not write it (the write-watch's asking after the refresh) and no in-flight flight writes
it (the submission write batch, `host::written`, not just the copy's own pending ranges). Where it
did, the send either settles the flights (as `merge_under_writes`/the late-exact path already do)
or keeps the bytes it read at refresh time in a per-submission capture. Stage 3.1 was withdrawn for a
different reason (a static class premise), so its A/B does not answer this; the first S2a A/B must
count sends that had to settle and the copy phase before and after, and the "picture identical, no
stale/undo warnings" check is the acceptance.

**What the A/B reports** (same stage, launcher configuration): mirrors alive and handed out (target
about half), file allocation, promotions and their bytes, copies ms/MB a frame, frames, failure
lines, and a screenshot of the same save. The switch's rollback is `VICTORY_NO_MIRROR=0` in one
build change; the copies' contents are untouched by it (the card side is filled by the send either
way), so nothing has to be migrated back.

## 11. Landed (2026-11-30)

S2a landed and is on by default: the design of record is docs/pc-native-memory.md section 42 (the
class, its promotion, the placed-copy failure found and fixed, the measurements) and section 43 (the
owner's direction that defaults follow hardware, not this laptop, and that the Direct class is the
next project). The sparse holder of S2b (phase 4's H2) is the next shrink after the Direct class.

