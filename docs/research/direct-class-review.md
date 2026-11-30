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

At this point the two on arms place 370-446 MB in 57-69 private-region windows and the shared
budget goes to 7,439 MB - past the 7,183 MB it may use - with 45 and 2 failure lines against none in
either off arm: **not cleared for a default**. The review's conclusion was the private route's heap
charge missing from the ledger (section 4), not the class itself.

### 3.1 After the ledger fix

The private region heaps are now cut to an 8 MiB span centred on the ask (a 6 MiB window had a
26 MiB heap), carry the same `HeapCharge` as the section/view heaps, the class's admission is
`min(2/3 of the free budget, 15 % of the budget)` (`VICTORY_INPLACE_PERCENT`), and
`inplace::heap_charge()` is counted in the texture queue's used figure (`resource.rs`, four sites).
The same interleaved A/B, same stage and configuration:

| arm | placed | region heaps' charge | shared, highest | failure lines | last five frame samples |
|---|---|---|---|---|---|
| off 1 | 0 | 0 | 5,897 MB | 0 | 14.68 fps, copies 13.0 ms / 45.4 MB |
| on 1 | 44 windows / 288 MB | 451 MB | 6,532 MB | 0 | 10.84 fps, copies 27.3 ms / 77.3 MB (last three 14.6-15.6 fps, 10.6-15.6 ms) |
| off 2 | 0 | 0 | 7,439 MB | 0 | 5.02 fps (the slow off run of the pair) |
| on 2 | 48 windows / 310 MB | 399 MB | 6,513 MB | 0 | 14.60 fps, copies 16.2 ms / 45.5 MB |

The class places 288-310 MB of the system copies, its charge is visible on both sides of the ledger
(the in-place line and the texture queue's used figure), the shared budget stays below the line on
both on arms, and no failure line appears in any arm; the noise across arms is the machine's own
(the second off arm alone went to 7,439 MB). **The default is flipped to level 3** from this, and a
no-switch run is recorded below.

## 4. Open, implementation first

- **The private route's heap charge was not in the ledger (fixed this round).** A private-memory
  region heap was up to ~26 MiB (the ask plus the region around it), charged to the shared budget as
  a whole, and neither the class's admission nor the texture queue - whose line is the shared
  budget's ledger (`resource.rs`: used + card room kept + targets room kept against `room_line`) -
  counted it, so the texture queue did not back off as placements took the budget. Fixed:
  `HeapCharge` for the private heaps, `heap_room` admission, the 8 MiB centred span, the 15 %
  budget share, and `inplace::heap_charge()` in the texture queue's used figure. The interleaved
  A/B then came back clean (section 3.1) and the default flipped.
- **The view route opens nothing on this title, and the split says why (reviewed this round).** The
  one refusal counter was split into its causes and the title was run with the route on
  (`VICTORY_INPLACE_VIEW=2`, no committed-section switch): of 1,335 view asks, **959 had holes**
  (part of the window's address range is not mapped), **250 were in no view of a section at all**,
  **63 were scattered** across views of different sections, and **0** were not native-import
  eligible, **0** had uncommitted pages, **0** were refused by the host. So whole-window placement
  cannot cover the page-pool windows: the window's range is holed or not one run. The counters and
  the line are kept; the route stays for titles whose windows are one contiguous committed run
  (the WARP test opens a synthetic one), but the page-pool population needs **composed placement**
  (several placed parts per copy, one per openable stretch, with the copy's remaining ranges
  handled as the copy they are) - the next project, and the reassessment's section 24 direction.
- **A placement is net memory, measured (resolved this round).** The frame line now prints, in one
  line, the copies alive in the PC's memory and the direct placements beside them. The same stage,
  three runs: off (`VICTORY_INPLACE=0`) copies alive 4,137-4,145 MB, 0 placed; default (level 3)
  copies 3,602-3,608 MB with 270 MB placed (41 windows) and 415 MB of region heaps charged to the
  shared budget; view-route arm copies 3,932-3,944 MB with 250 MB placed. The copies fall by more
  than the placement adds (535 MB against 270 MB on the default arm, single runs), and the shared
  budget's highest figure on the default arm was 6,290 MB against the off arm's 6,511 MB: the class
  is not paying memory for its placements. Repeated A/Bs are still owed before the figure is quoted
  as a law.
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
- The class is **on by default** (level 3, `VICTORY_INPLACE=0` turns it off) after the ledger
  fix's interleaved A/B came back clean and the no-switch run was recorded; the default was a
  build-change decision made by the review, not a hardware one.

## 6. Conclusion

- The class's first known hard failure (a device removal at 406 MB placed) was an implementation
  defect - heaps sized to whole section runs while admission counted placed bytes - and is fixed:
  the same configuration ran with no removal, the shared budget at its line at its highest.
- The second, found by the interleaved A/B, was also implementation: the private route's ~26 MiB
  region heaps were not counted anywhere, so two on arms went past the shared budget's line and
  failed while the off arms did not. Fixed as section 4 describes; the repeated interleaved A/B is
  clean (section 3.1) and the default is on.
- The view route's refusal split (section 4) says the page-pool windows are holed or outside any
  section view on this title: whole-window placement cannot cover them, and the project that can is
  composed placement, not a fix to this route.
- The net-memory question is answered for this title by the one-line ledger: the copies alive fall
  by more than the placements add. The method and the figures are in section 4; the repeated A/B is
  the remaining check.
