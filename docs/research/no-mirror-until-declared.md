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
