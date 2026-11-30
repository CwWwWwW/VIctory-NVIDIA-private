# The Direct class reviewed by running every condition (2026-11-30)

> **Status.** Review record, not the design of record: `docs/pc-native-memory.md` section 44 is.
> The owner's rule, recorded in section 43, is that a feature's failure is attributed to the
> implementation before the hardware, and that every condition of a feature gets a run. This file
> is that review for the Direct class (title memory placed over the title's own pages,
> `crate::inplace`): what was run, what it measured, what it found, and what stays open.

## 1. The conditions and how each was reviewed

| # | condition | how it was reviewed | result |
|---|---|---|---|
| 1 | private-memory route (level 3, the default) | title runs (several, 60 s of world each), WARP tests | stable, no device removal; 30-66 windows / 220-428 MB placed out of the system-memory copies |
| 2 | view-memory route (`VICTORY_INPLACE_VIEW=2`) | title runs, first with section heaps on, then with capped heaps | **defect found and fixed**: a heap was sized to the whole section run (up to 512 MB) while admission counted only the placed bytes -> 63 windows / 406 MB, shared 7,439 of 7,183 MB, device removed 0x887A0005. After the cap and the heap charge: no device removal, max shared 7,182 of 7,183, and the route still opens no heap on this title (open, see section 4) |
| 3 | section-heap route (`VICTORY_INPLACE_SECTION=1`) | title runs, WARP test | opens no heap: the registered-handle lookup bug was found by the WARP test and fixed; on the title the sections still do not open (open) |
| 4 | admission: the room left in the shared budget | title runs; the line's Room refusals and the memory line | room refusals counted; the admission now also counts the heap charge, not only the placed bytes |
| 5 | heap charge and lifetime | unit/WARP tests; the in-place line's heap charge; title runs | `HeapCharge` held by the region cache and by every placed copy; the charge is the live heaps; no underflow or negative figure |
| 6 | let-go when the title shows other pages | existing pinning tests; title runs | 0-4 let-go a run, counts balance |
| 7 | default policy | title runs with the default and with `VICTORY_INPLACE=0` | see section 3 |
| 8 | a test process is not a host | suite (958 tests) | level 0 in `cfg(test)` unless asked: the unit tests that exercise the class call its functions explicitly, and no other test gets copies placed under it |
| 9 | cost when the PC is at its wall (a pressure gate) | three title runs with the gate in | **rejected by the review**: the class placed 0 windows and 1,204-1,620 asks were refused 'while the PC's memory was under pressure'. A placement replaces a memory copy with pages the title already has, so refusing on pressure is backwards; the gate was removed |

## 2. The fixed defect, in numbers

Before the fix (view route, `VICTORY_INPLACE_VIEW=2 VICTORY_SECTION_COMMIT=1 VICTORY_INPLACE_SECTION=1`,
60 s of world): 63 windows / 406 MB placed, the shared budget reached 7,439 MB of 7,183 MB, and the
device was removed (0x887A0005, relay fence 5,070). The heap charge of a few dozen placements was
several GB because one heap covered the whole section run it served. With the heap cut to
`VICTORY_INPLACE_HEAP_KB` (16 MiB) and the charge counted by `heap_room`, the same configuration ran
60 s of world with no device removal and the shared budget at 7,182 MB at its highest.

## 3. The interleaved A/B (same stage, launcher configuration)

Four runs back to back, off/on/off/on, so a drift of the machine cannot be read as the class's
cost. Off: `VICTORY_INPLACE=0`; on: the default (level 3, private route). Each arm 60 s of world at
the launcher's 30 fps cap; the frame line sampled once a second.

| arm | windows / MB placed | frames in world 15-60 s | copies a frame | shared, highest | device removed | failure lines |
|---|---|---|---|---|---|---|
| off 1 | 0 | 14.00 fps (9 samples) | 17.2 ms / 50.7 MB | 6,628 of 7,183 MB | 0 | 0 |
| on 1 | 57 / 370 MB | 10.10 fps (8) | 16.6 ms / 52.3 MB | **7,439** of 7,183 MB | 0 | **45** |
| off 2 | 0 | 12.16 fps (8) | 21.6 ms / 67.6 MB | 6,888 MB | 0 | 0 |
| on 2 | 69 / 446 MB | world not reached | - | 7,261 MB | 0 | 2 |

The two on arms place 370-446 MB in 57-69 private-region windows and the shared budget goes to
7,439 MB - past the 7,183 MB it may use - with 45 and 2 failure lines against none in either off
arm. The frames are no better. The class is **not cleared for a default** by this review.

## 4. Open, implementation first

- **The private route's heap charge is not in the ledger (the one that decides the default).** A
  private-memory region heap is up to ~26 MiB (the ask plus the region around it), it is charged to
  the shared budget as a whole, and the class counts only the placed windows' bytes; admission does
  not count the heap charge, and the texture queue - whose line is the shared budget's ledger
  (`resource.rs`: used + card room kept + targets room kept against `room_line`) - does not know
  the heaps exist either, so it does not back off as placements take the budget. In the
  interleaved A/B above that is what puts the two on arms over the line. The fix: give the private
  region heaps the same `HeapCharge` the section/view heaps have, count it in `heap_room`, and
  add `inplace::heap_charge()` to the texture queue's used figure (`resource.rs`) so all the
  consumers of the shared budget plan from one ledger. Then the interleaved A/B again.
- **The view route opens nothing on this title.** The refusal reason is one counter ('not private
  memory committed whole or not one section run') for four different causes: the memory is not
  native-import eligible, its pages are not committed, it is scattered across sections, or it has
  holes. The counters must be split before the route can be judged; until then it is not known
  whether the page-pool windows can be placed at all on a real title (the WARP tests place
  synthetic committed sections, and they do open).
- **The copies a placement replaces are not counted against the copies the placed windows still
  need**, in the same run. The earlier rounds measured the system-memory copy population growing
  when windows were placed (sections 26-31); that is an accounting question of the placement's
  coverage (a window placed exactly versus a window grown and shared), and the review must answer
  it before the class is called free.
- **The frame-time cost of a placement** (opening locks its pages; a section heap locks none) was
  not separated from the machine's own drift in the first runs; the interleaved A/B above is the
  control for it.

## 5. What the review changed in the implementation (this round)

- `VICTORY_INPLACE` defaults to 3 (the fallback policy) outside tests, 0 in a test process unless
  asked (section 44).
- `heap_area_most` (`VICTORY_INPLACE_HEAP_KB`, 16 MiB), `HeapCharge`, `heap_room`, and the
  section/heap route split.
- `NativeStretch.registered`: the size of a section is looked up by its registered handle, not the
  duplicate the heap is opened on (found by \`warp_a_committed_section_opens_as_a_heap_with_its_bytes\`).
- The in-place line reports the region heaps' charge.
- The class is **off by default** until the private route's charge is in the ledger and the
  interleaved A/B is repeated clean; the default is a build-change decision, not a hardware one.

## 6. Conclusion

- The class's first known hard failure (a device removal at 406 MB placed) was an implementation
  defect - heaps sized to whole section runs while admission counted placed bytes - and is fixed:
  the same configuration ran with no removal, the shared budget at its line at its highest.
- The second, found by the interleaved A/B, is also implementation: the private route's ~26 MiB
  region heaps are not counted anywhere, so two on arms went past the shared budget's line and
  failed while the off arms did not. That is the next fix, and the default follows it.
- The view and section routes remain unjudged on the title: no heap opens, and the refusal reason
  must be split before they can be reviewed.
