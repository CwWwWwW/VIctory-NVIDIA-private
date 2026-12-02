# ABI defect investigation: D1 (render-target descriptor increment) and D8 (barrier-action return width)

Status: read-only investigation of the two code defect candidates recorded in
`docs/research/d3d12x-abi-calibration.md` (`D1` at section 4, lines 456-462; `D8` at
lines 508-513). This file is the only write of the round: no code change, no build, no
title run, no binary copy, no commit. `E:` and `C:\work\victory-test` were read only.

Tree read: branch `feat/pc-native-memory`, HEAD `ba35d31` (design 170 / G2 record) with
the G1a locking-test work of task-18 still uncommitted in the working tree
(`descriptor.rs`, `device.rs`, `list.rs`, `pipeline.rs`, `queue.rs`, `resource.rs`,
`root.rs` modified). Line numbers below are that working tree; the only place the
in-flight tests move the cited production lines is `device.rs` (+2 lines above the
device table) and `list.rs` (+5 lines above `METHODS`); `descriptor.rs`, `list/thin.rs`
and the other cited files' production code are not moved by the in-flight edits.
`descriptor.rs` now also carries the in-flight T6 tests, one of which deliberately
leaves D1 open ("kept until the lead's defect decision"); section 1.7 says what the
fix commit must change in it.

NDA boundary: every value below is a fact already derived and stated in the calibration
record (112/128/32/16, offsets, 64-bit enum, bit positions); no header text or comment,
no NDA document text, no PDB name, no GDK binary, no container/ISA/dumpbin output is
reproduced, and no new E: or header reading was made for this file.

Evidence levels used as in the record: DOCUMENT-SUPPORTED (calibration record, itself
derived from the GDK 2026.10 headers), SOURCE-CONFIRMED (repository file:symbol),
EXPERIMENTALLY-VERIFIED (a recorded run/log), INFERRED, UNKNOWN.

## 0. Verdicts

| Defect | Verdict | Can a title observe it? | Fix |
|---|---|---|---|
| D1 - RTV increment 128 vs console 112 | **Real correctness defect at the ABI boundary** (DOCUMENT-SUPPORTED mismatch; three guest-visible paths, one of them guest data movement). Whether *this* title exercises it is UNKNOWN - no saved log shows a symptom. | Yes, three ways: `GetDescriptorHandleIncrementSize(RTV)` return, `CopyDescriptors(Simple)` byte count for the RTV heap type, and the placement/heap-size check. Cannot be observed through per-handle RTV/DSV operations (records are looked up by address, not by slot). | Minimal fix: RTV entry 112, module comment, three pinning tests; same-stage release run. |
| D8 - `ResourceBarrier` return 32 bits vs console 64-bit action enum | **Latent UNKNOWN-use.** Not a current correctness defect: the layer returns the literal 0, and a constant-0 32-bit return leaves RAX = 0 in practice. It is an ABI-width mismatch that would truncate a non-zero action and formally under-specifies the upper half. | Formally yes, the return register is the only observable. Nothing in the layer reads or forwards any bit of it; no saved evidence that the title reads it (UNKNOWN). | Cheap fix for ABI width and future-proofing: `-> u64` on both implementations plus a typed pinning test; the same-stage run is a regression check only. Record-only is defensible, but the fix is 2 lines and strictly safer. |

## 1. D1 - the console's render-target descriptor storage is 112 bytes, the layer answers 128

### 1.1 The console fact (DOCUMENT-SUPPORTED)

`docs/research/d3d12x-abi-calibration.md` section 2.1 (lines 57-67) and section 4 D1:
render-target descriptor storage and increment **112 bytes (7 x 16)**; depth/stencil
128 (8 x 16); CBV/SRV/UAV 32 (2 x 16); sampler 16 (1 x 16); the header's inline helper
maps heap type to that size and its inline copy path copies `count * size` contiguous
16-byte units, so a heap's descriptors are contiguous with no padding. "handle
increment equals storage" is INFERRED (strong). The layer's array is
`[32, 16, 128, 128]` - only index 2 is wrong.

### 1.2 Every use of `increment()` - guest ABI value, not host stride

`descriptor.rs:1188-1190` `fn increment(kind) -> Option<u32>` = `[32, 16, 128, 128]`.
It is **not** the host descriptor stride: the host heap stride is queried from the host
device (`descriptor/host.rs:3047-3052` `HostHeap.step = host.device.GetDescriptorHandleIncrementSize(kind)`;
same at `descriptor/host.rs:10257` `ListViews`; the layer's own RTV/DSV host ring does
the same at `host.rs:2140-2155`). RTV/DSV guest heaps never get a host heap at all
(`descriptor.rs:140-164` `Heap::host` returns None unless kind is VIEWS or SAMPLERS).
The array is consumed in three classes of guest-visible path plus internal mirroring:

| Site | What it computes | Guest-visible? | RTV/DSV reachable? |
|---|---|---|---|
| `descriptor.rs:1196-1198` `increment_size` = device slot 0x78 (`device.rs:940` f[15], named at `device.rs:1011` "GetDescriptorHandleIncrementSize") | the ABI return of `GetDescriptorHandleIncrementSize` | **Yes** - direct ABI return to the title | Yes: kind 2 returns 128 |
| `descriptor.rs:2373-2395` `copy_simple`; `2400-2516` `copy` | guest descriptor bytes moved = `count * increment(kind)`; the copy is a raw `memcpy` of that length (`2383-2391`, `2466-2494`) | **Yes** - the bytes moved between title memory | Yes: the title passes the heap type; kind 2 copies 128 B/descriptor |
| `descriptor.rs:2538-2601` `create_heap` | allocation size `increment(kind) * count` (2548) and the placement heuristic `placed = placement.address != 0 && placement.size == size` (2554-2559) | **Yes** - heap start returned by `GetCPU/GPUDescriptorHandleForHeapStart` (2617-2619) and the title's own placement check (test `placed_heaps_start_at_the_title_memory`, 3265-3291) | Yes: kind 2 |
| `descriptor.rs:153` (`Heap::host` replay), `645` (`sync_heaps`), `348`/`402` (`mirror_range`), and `handle`/`index` at `168-179` | guest index <-> guest handle, mirroring strides | internal only; the handles/strides it derives stay inside the layer | **No**: reachable only for shader-visible heaps (see 1.3) |

### 1.3 There is no guest RTV-handle -> slot conversion

The generic conversion `Heap::index(handle)` (`descriptor.rs:173-179`) and
`Heap::handle(index)` (`166-171`) are the only places a title-provided descriptor
handle becomes a slot index (or back). Every reachable caller passes a shader-visible
heap:

- `create_heap` registers a heap in `SHADER_HEAPS` only when
  `visible = flags & SHADER_VISIBLE != 0 && kind is VIEWS(0) | SAMPLERS(1)`
  (`descriptor.rs:2572`, registration 2589-2597). RTV(2)/DSV(3) heaps are never
  registered.
- `Heap::host` is gated on kinds 0/1 too (`140-147`); `sync_heaps` and
  `mirror_range` only walk `SHADER_HEAPS` (`640-649`, `369-414`).
- `index`/`handle` callers: `descriptor.rs:1951` (SHADER_HEAPS entry),
  `descriptor.rs:325/345/399` (SHADER_HEAPS overlaps), `draw.rs:135, 2441, 5328,
  5564, 5725, 5842, 5873` (the bound view/sampler heaps; `draw.rs:2001-2010`
  `set_heaps` classifies bound heaps by `Heap::samplers()`, `draw.rs:2436-2442`
  `heap_of` searches those), `draw.rs:1727-1780` (the texture pass over the view heap).
  For kinds 0/1 the increment values (32/16) agree with the console, so these
  conversions are correct; increment(2)=128 can never become the divisor or multiplier
  of a slot index on a reachable path.
- RTV/DSV views are records **at the handle**, never slots: `create_rtv`
  (`descriptor.rs:1267-1286`) writes an `RtvRecord` (40 B, `1200-1211`) at the exact
  handle; `rtv_record`/`dsv_record` (`2518-2535`) read it there with no stride; the
  consumers are `draw.rs:2109` (render targets), `draw.rs:2140` (depth),
  `list.rs:1894` (colour clear) and `list.rs:1949` (depth clear). So a title that
  bakes the console 112 for its own RTV handle arithmetic does not get its handles
  mis-mapped to a wrong slot - the record follows the address it passes.

### 1.4 Can a title observe 112 vs 128? Yes, in three specific ways

1. **Directly through the ABI**: `GetDescriptorHandleIncrementSize(RTV)` is device slot
   0x78 and returns 128 where the console documents 112. Any title that calls it sees
   the difference.
2. **Through descriptor copies**: `copy_simple`/`copy` with the RTV heap type move
   `count * 128` bytes where the console moves `count * 112`. If the title's own
   handles use the console 112 stride, the extra `16 * count` bytes are read past the
   source extent and written past the destination extent. This is *not* an
   out-of-bounds write outside the layer's allocation: for a heap of `c` descriptors
   the layer allocated `128c` bytes and `112(c-1) + 128 <= 128c` for every `c >= 1`,
   so the stray bytes stay inside the same heap. (Handles obtained through the API start
   from the heap start the layer returned; for an unrecognised 112-size placement that
   is the layer's own `128c` allocation. Only a title that ignored that start and
   derived handles from its own placement address could write past its own `112c`
   region - the same conditional usage, one step less likely.) The effect is descriptor corruption:
   the first 16 bytes of the descriptor(s) after the copied range (the `RtvRecord`
   tag, "described" word and resource pointer) are overwritten with the 16 bytes that
   followed the source descriptors. A copy of descriptor 0 onto descriptor 1 in a
   three-descriptor heap therefore rewrites the head of descriptor 2's record: the
   next `OMSetRenderTargets`/clear on it silently uses the wrong resource (or, with a
   zeroed source, loses the record and hits the layer's WARN paths `list.rs:1863-1878`
   "a clear the host never did" and `draw.rs:2109-2115` "render target without a
   recorded view"). With the console stride fixed, the copy is exactly one 112-byte
   descriptor and nothing else is touched.
3. **Through heap creation/placement**: the layer allocates `128 * count` and only
   recognises the title's extended (placed) heap description when
   `placement.size == 128 * count`. A title that places the RTV heap in its own memory
   and computes the console size `112 * count` is not recognised: `start` becomes a
   layer allocation instead of `placement.address`, and the title's check that the
   heap starts at its memory (the pattern the test `placed_heaps_start_at_the_title_memory`
   records for the shader-visible heap) fails. The same path also over-allocates
   `16 * count` bytes for every non-placed RTV heap.

Per-handle RTV/DSV work is *not* observable: `CreateRenderTargetView`,
`ClearRenderTargetView`, `ClearDepthStencilView` and `OMSetRenderTargets` find the
record by the address the title passes (1.3), so a 112-strided handle with the current
128 increment still lands on its own record.

Saved-log check (EXPERIMENTALLY-VERIFIED sample, read-only): all 667 `*.err.log` under
`C:\work\victory-test` were searched for the two symptom warnings of case 2
("a clear the host never did", "render target without a recorded view"): **0 matches**.
The saved logs are INFO-capped release logs (`crates/victory-core/src/logging.rs:30-35`;
`AGENTS.md:71`), so this is weak evidence only: it says no observed corruption, not
that the title never copies RTV descriptors. The layer's own `descriptor heap` debug
line (`descriptor.rs:2560`) is debug-level and appears in none of the 667 logs, so the
saved runs cannot say whether the title places RTV heaps or with what size. Title usage
is therefore **UNKNOWN**.

### 1.5 Verdict

**Real correctness defect at the ABI boundary.** The returned constant, the guest byte
arithmetic of descriptor copies and the heap-size/placement check all disagree with the
documented console value; the value is guest-visible. Whether this title exercises the
paths that make it observable is UNKNOWN (no log evidence either way; section 3 gives
the one diagnostic that settles it). The risk is conditional: a title that queries the
increment and is self-consistent works today; a title that bakes 112 (the console
constant, and exactly what the header's size constants invite) sees +16 bytes per
descriptor in copies and a silently ignored placement.

### 1.6 Minimal fix

One value and two comments; no other production code depends on the number (all uses
are stride-driven, and the record is 40 B, asserted `<= 112` at `descriptor.rs:1211`,
so it fits either size):

1. `descriptor.rs:1189`: `[32, 16, 128, 128]` -> `[32, 16, 112, 128]`.
2. `descriptor.rs:4-7` module comment: state the console sizes (views 32, samplers 16,
   render targets 112, depth/stencil 128) and delete "128 bytes leaves room for whatever
   stride a title assumes"; the 112 is now the console's, not a spare.
3. `descriptor.rs:1284` `create_rtv` SAFETY comment: "at least 112 bytes" stays true;
   optionally name it the console's render-target size.
4. Tests owned by the in-flight G1a work (task-18) that must change in the same commit:
   `descriptor_increment_is_the_console_descriptor_storage` (`descriptor.rs:2857`)
   asserts `increment(2) == Some(128)` with the comment "kept until the lead's defect
   decision" - the fix commit changes that assertion to `Some(112)` and drops the
   "D1" caveat. `render_target_records_are_found_at_the_console_descriptor_stride`
   (`descriptor.rs:2885`) already uses `increment(2)` for its placement size and the
   console 112 for its second handle, so it adapts: after the fix the placement size
   becomes `2 * 112` and the test keeps passing. `single_range_dispatch_preserves_complete_descriptor_bytes`
   (`2712`) and `heaps_hold_count_descriptors_from_their_start` (`2824`) derive their
   stride from `increment`/kind 0 and need no edit.
5. Not part of the minimal fix: the generic guard in `draw.rs:2001-2010` accepts any
   heap object for `SetDescriptorHeaps`; an invalid title call that bound an RTV heap
   would put 128 into a slot conversion. That is outside the console API contract and
   is a hardening idea only, not a D1 defect.

Safety of the fix (no regression path found): all movement/placement arithmetic becomes
self-consistent at 112; a title that queries the increment now gets 112 and computes
112-strided handles inside a 112*count heap (last record ends at 112*(c-1)+40 <= 112c),
and a title that bakes the console 112 gets exactly what the console gives. Nothing in
the layer assumes the RTV heap is 128-based.

### 1.7 Pinning tests for the fix

In `descriptor.rs` `mod tests` (bare-runner, literal values only):

- `descriptor_increment_is_the_console_descriptor_storage` (extend the in-flight test):
  `increment(2) == Some(112)`; keep `increment(3) == Some(128)`, view 32, sampler 16,
  kind >= 5 -> None (and kind 4 -> None until D2 is decided).
- `placed_render_target_heap_is_recognised_by_the_console_size`: `create_heap` kind 2,
  count 2, `Placement { address, size: 2 * 112 }`; assert `GetCPUDescriptorHandleForHeapStart
  == address`. Fails before the fix (256 != 224, start is the layer allocation).
- `render_target_copy_moves_only_the_console_descriptor_bytes`: non-placed RTV heap of
  three descriptors; `create_rtv` records with three distinct resources at start,
  start+112, start+224; `copy_simple(count=1, dst=start+112, src=start, kind=2)`; assert
  the record at start+112 is the copied one and **the record at start+224 still names
  the third resource**. Fails before the fix (the 128-byte copy overwrites the third
  record's head with the second record's), passes after.
- Keep the in-flight `render_target_records_are_found_at_the_console_descriptor_stride`
  as the record-lookup pin at 112.

### 1.8 The exact same-stage run for D1

A returned constant changes, so `docs/research/gdkx-start-plan.md` ground rule 6 and G1a
criterion 7 (lines 56-58, 466-474) apply: deterministic tests plus a same-stage title run
with the recorded comparator, one title run at a time in the serial slot.

1. `cargo test -p victory-gpu --lib`; record the exact counts (the round-156 baseline is
   1000 passed / 0 failed / 59 ignored; the in-flight G1a tests raise the count - use the
   count at the fix commit). `cargo build --release --locked -p victory`.
2. The layer of record at `C:\work\victory\target\release\victory.exe`, run through the
   existing harness `C:\work\victory-test\run-arm.ps1 -Name d1fix-1 -GameplaySeconds 75`
   (the harness supplies `play <title exe> --series-s --dlss off --no-framegen-ready
   --fps 30 --set VICTORY_MEMORY_REPORT=1`, waits for "world reached", films 75 s of the
   same save/stage, records `exe_sha256`, and writes `summary-d1fix-1.txt`). Quiet host,
   serial slot.
3. Comparator: `world_reached=True`, `failure_lines=0`, `exe_sha256` equal to the built
   release and recorded, `placement_lines`/`frame_lines`/`no_mirror_lines` recorded and
   not worse than the last default-shape quiet run `C:\work\victory-test\summary-conf-166-1.txt`,
   and 0 lines of "a clear the host never did" / "render target without a recorded view".
4. To settle the D1 open question in the same slot (plan O2): add the placement fields to
   the existing debug line (`descriptor.rs:2560`: `?desc, ?placement, placed`), build the
   diagnostics binary and run it once with `VICTORY_LOG=debug` (same harness settings,
   `-Name d1-obs-1`); grep the log for `victory_gpu::descriptor: descriptor heap`. If any
   render-target heap shows `placement.size == 112 * count` with `placed=false` before the
   fix, the title bakes the console constant and D1 was live; if every RTV heap shows
   `placement.address == 0` or `placed=true`, the title either does not place RTV heaps or
   uses the returned increment. That run is evidence, not a gate: the fix is safe in both
   readings, so the release run above is the acceptance run.

## 2. D8 - console `ResourceBarrier` returns a 64-bit action enum, the layer returns u32

### 2.1 The console fact (DOCUMENT-SUPPORTED)

`docs/research/d3d12x-abi-calibration.md` section 4 D8 (lines 508-513): on the console,
graphics-command-list slot 0xd0 `ResourceBarrier` returns a barrier-action enum whose
underlying type is 64 bits and whose values use bits 0-47 (WAIT_FOR_DISPLAY
`0x1000_0000_0000`, WAIT_FOR_RESOURCE `0x2000_0000_0000`, decompress actions
`0x0000_0100_0000_0000`..`0x0020_0000_0000`). The calibration names only slot 0xd0 as
the return-type mismatch; the enhanced-barrier slot 0x490 `Barrier` is answered as void
both by the layer and in the record, and is not part of D8.

### 2.2 Every implementation, registration and caller (SOURCE-CONFIRMED)

Two guest-facing implementations, one per list flavour, and the layer never calls them
except in the thin replay:

| Site | Role |
|---|---|
| `list.rs:1044-1045` `extern "system" fn barrier(this, count, barriers) -> u32` | the regular/older+newer list object; body ends in the literal `0` at `list.rs:1194`. The doc comment already says "Returns the console's barrier 'actions' (none)". |
| `list.rs:3814` `(26, barrier as *const ()) // 0xd0` in `METHODS` | registered in both `LIST_FUNCTIONS` (older) and `NEWER_LIST_FUNCTIONS` (newer) by `list_table` (`list.rs:3889-3907`, statics 3911-3912); slot 26 is below the +2 marker shift so both layouts answer 0xd0. Named in the console-name test table at `list.rs:4029` (`(0xd0, barrier, "ResourceBarrier")`, `CONSOLE_LIST_METHODS[26]`). |
| `list/thin.rs:790-795` `extern "system" fn barrier(...) -> u32` | the thin (recorded) list; writes the call to the stream and returns `0` (line 794). In `MINE` (`list/thin.rs:1102`) -> `thin::table` (`1070-1084`), slot 26 in both layouts. |
| `list/thin.rs:993-995` (translate, `BARRIER` branch) | **the only internal caller**: `super::barrier(list, n as u32, at_or(w, 1));` - the value is discarded (statement, no binding, no log, no branch). |
| `list.rs:777-784` | the four list tables (`OBJECT` older/newer x regular/thin) are only wrapped in `Object::new` and handed to the title; no internal code calls slot 0xd0. |

No other caller exists: a crate-wide search for the function name/pointer
(`barrier as *const`, `super::barrier(`, typed slot calls) finds only the definitions,
the two registrations, the test-name table and the thin replay above. The value is not
stored, not logged, not forwarded to the host and not compared anywhere.

### 2.3 What happens to bits >= 32

- The layer returns a constant 0 from every path of both implementations; the only
  guest-visible effect is the return register at the title's call site.
- x64 Windows ABI: a 32-bit integer return is defined in EAX; the caller may rely on EAX
  only. Architecturally, any write to a 32-bit register zero-extends into its 64-bit
  register, and the Rust code must materialise the constant 0 in EAX, so RAX is 0 after
  the call in practice. INFERRED (architectural + SOURCE-CONFIRMED constant return; not
  measured here - no build or run was made). The formal ABI guarantee is still only the
  32-bit width, and any future non-zero action value (bits 32-47 of the console enum)
  cannot be returned through a `u32` signature at all.
- Thin path: the title's call returns 0 at record time by construction, and the replay
  later discards the real call's value (`list/thin.rs:993-995`), so the thin flavour
  cannot carry an action either way. Nothing reads or forwards the upper 32 bits.

### 2.4 Can the title observe it? (UNKNOWN)

Structurally yes: the return register is the only observable, and a title that reads the
full 64-bit mask would see 0 today (in practice zero-extended) where the console would
return "no actions" for the same barriers - the same semantic value. A title that tests
bits >= 32 against a non-zero action would get "no action", which is also what a console
returns when no action applies. So the current observable value matches the "no actions"
console answer; the risk is entirely about the *declared width* and a future non-zero
action, not about today's value.

Whether this title reads the return at all is UNKNOWN: no saved log line carries it (the
layer never logs it), no call-capture artifact exists in the repository or
`C:\work\victory-test`, and the legacy-barrier statistics line is only emitted with
`VICTORY_BARRIER_STATS=1` (which none of the 667 saved logs set - search result 0). That
slot is *called* by the title (the layer's barrier path records a measured play-run
finding about a short-batch optimisation, `list.rs:1178-1181`), but call/return use
cannot be separated read-only. No ISA/disassembly or title-binary reading was made or is
proposed here (NDA boundary).

### 2.5 Verdict

**Latent UNKNOWN-use.** No current correctness defect: the value returned is the console's
"no actions" value and the high half is zero in practice. The u32 signature contradicts
the documented console width, formally under-specifies the upper half, and would truncate
any future non-zero action; the fix is trivial and removes a class of future silent bugs.

### 2.6 Minimal fix and pinning test

1. `list.rs:1045`: `-> u32` -> `-> u64` (the body's `0` at `list.rs:1194` is then a
   `u64`; the doc comment stays true).
2. `list/thin.rs:790`: `-> u32` -> `-> u64`; the `0` at line 794 becomes `u64=0`; the
   replay call at 994 ignores the value and needs no change. `thin::table` entries are
   `*const ()`, so no table edit is needed.
3. No test or caller change beyond adding the pin; the G1a slot-name test only compares
   pointers and is unaffected.
4. Optional: a comment at both definitions naming the console's 64-bit barrier-action
   enum and stating that the layer has no actions to report (0), so a future emulation
   must return `u64`.

Pinning test in `list.rs` tests (deterministic, no title): a typed binding makes the
width a compile-time property and a call makes the value one, e.g.

```text
let f: extern "system" fn(This, u32, *const Barrier) -> u64 = barrier; // fails to compile before the fix
assert_eq!(f(std::ptr::null(), 0, std::ptr::null()), 0);
// and through the real slot, as the calibration record proposes:
let slot: extern "system" fn(This, u32, *const Barrier) -> u64 =
    unsafe { std::mem::transmute(NEWER_LIST_FUNCTIONS.0[0xd0 / 8]) };
assert_eq!(slot(std::ptr::null(), 0, std::ptr::null()), 0);
```

The call path is safe with a null `this`/null barriers array: both implementations skip
the body and return 0. If the lead prefers record-only, the pin should still be the typed
binding in a comment/record, but the two-line fix is cheaper than a future investigation.

### 2.7 The exact same-stage run for D8

Same build/run block as 1.8 (the two changes can share one release build and one run
block if the lead lands them together; the record's defect list keeps them separate
commits). No behaviour change is expected - the value is 0 before and after - so the run
is the plan's rule-6 regression check: `world_reached=True`, `failure_lines=0`,
`exe_sha256` recorded, placement/frame/no-mirror lines not worse than
`summary-conf-166-1.txt`, serial title slot, one run at a time. No diagnostic is needed
for D8 because the layer cannot observe the title's use of the return; that UNKNOWN
closes only with a title-side capture, which is outside this read-only task.

## 3. What would close the remaining UNKNOWNs

- **D1/O2 (does the title bake 112 or use the returned increment?)**: the
  `descriptor heap` debug line (`descriptor.rs:2560`) extended with `?placement` and a
  diagnostics build run with `VICTORY_LOG=debug` (section 1.8 item 4). The saved release
  logs cannot answer it: the line is debug-only and INFO is the release cap
  (`logging.rs:30-35`), so its absence in all 667 logs is expected, not evidence.
- **D8/O3 (does the title read the return value?)**: needs a title-side call capture or a
  targeted experiment; the layer's own logs can never show it because the value never
  enters the layer. Record this as O3 in the calibration record; it does not block the
  width fix.
- **D2 (heap type 4)**: outside this file; the in-flight T6 test already pins the current
  `None`/0 behaviour and notes the defect.

## 4. Same-stage run comparator (both defects)

Build of record: `cargo build --release --locked -p victory`; suite
`cargo test -p victory-gpu --lib` recorded. Harness:
`C:\work\victory-test\run-arm.ps1`, which sets `VICTORY_HOME=C:\work\victory-home2`, runs
`victory play <title exe> --series-s --dlss off --no-framegen-ready --fps 30 --set
VICTORY_MEMORY_REPORT=1` (plus `-ExtraSet` entries), waits for "world reached", then
75 s of the same save/stage on a quiet host, saves a screenshot, and writes
`summary-<Name>.txt` with `world_reached`, `exe_sha256`, `placement_lines`,
`frame_lines`, `no_mirror_lines`, `failure_lines` and the last error line.
Acceptance: `world_reached=True`; `failure_lines=0`; `exe_sha256` recorded and equal to
the built release; placement/frame/no-mirror lines recorded and not worse than
`summary-conf-166-1.txt` (the last default-shape quiet run: world reached, 0 failure
lines, `exe_sha256=1C10D35B...`); and zero "a clear the host never did" / "render target
without a recorded view" lines for D1. Serial slot: one title run at a time; subagents do
not build or run (this session did neither).

## 5. Evidence index (working tree at HEAD ba35d31 plus task-18 edits)

- Console facts: `docs/research/d3d12x-abi-calibration.md` 2.1 (descriptor storage),
  2.5 row 26/0xd0, 2.7 row 0x78, 3 (line 450 list barrier), 4 D1 (456-462), 4 D8
  (508-513), 6 T6 (539), 7 O2/O3 (550-551). DOCUMENT-SUPPORTED there; the derivation
  method is that record's, not repeated here.
- D1 layer path: `descriptor.rs:4-7, 140-179, 153, 348, 402, 645, 1188-1198,
  1200-1211, 1267-1301, 2373-2516, 2518-2535, 2538-2601, 2617-2619`; device slot
  `device.rs:940, 1011`; host stride `descriptor/host.rs:3047-3052, 10245-10266`,
  `host.rs:2140-2155`; consumers `list.rs:1880-1950`, `draw.rs:2099-2151`.
- D1 tests: `descriptor.rs:2712, 2824, 2857, 2885, 3265` (2857/2885 in-flight from task-18).
- D8 layer path: `list.rs:1044-1195, 3814, 3889-3923, 4029`; `list/thin.rs:790-795,
  993-995, 1070-1084, 1102`; table hand-out `list.rs:777-784`.
- Log checks (read-only): 667 `C:\work\victory-test\*.err.log` searched; 0 matches for
  "a clear the host never did", "render target without a recorded view", "descriptor
  heap", "ResourceBarrier calls". Baseline `summary-conf-166-1.txt`.
- Rules: `AGENTS.md:102-108` (bare-runner tests), `docs/research/gdkx-start-plan.md`
  ground rule 6 (56-58), G1a criteria 4/7 (466-474), serial title slot (30-33, 507).

## 6. Limits

- No build, no test run, no title run, no binary copy, no commit; the same-stage run and
  the suite counts in sections 1.8/2.7 are the proposal, not a result.
- The title-side UNKNOWNs (D1 usage, D8 return use) cannot be settled from the layer's
  logs; no title binary/ISA reading was made (NDA boundary), and none is proposed here.
- The in-flight G1a test edits were read as found; the lead must land the D1 assertion
  change (`descriptor.rs:2857`) in the fix commit to keep the tree's tests truthful.
- Line numbers moved twice during this read (HEAD advanced 0e4e292 -> ba35d31 and
  task-18 is still writing `descriptor.rs`); symbols are the durable references.
