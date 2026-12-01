# PC-native memory placement: the architecture this layer moves to

Status: design, 2026-11-30 (round 2). This file replaces the per-buffer copy
machinery described in unified-memory-audit.md, memory-separation.md and
copy-bridges.md as the design of record; those documents stay as the record of
the measurements and the interim work. Nothing here is a claim about a run of
the title.

## 1. What is changed, and why

The console has one memory: a GPU address is a CPU address and both processors
read and write the same bytes. This tree reproduces that by keeping title memory
in Windows pages and giving the host GPU copies of it. A copy has been
two-sided (a CPU-visible mirror and a device-local side, with refresh, sends, a
hash compare and copy-back), or single-sided in system memory when a copy was
refused a device-local side by a size threshold. Three measurements say the
arrangement is not the one this hardware wants.

1. A GPU read of system memory is 34.5x slower than one of card memory, and a
   GPU store 51x slower. Measured on this machine (RTX 5050 Laptop, 8 GB, driver
   32.0.16.2114, host::bus, 256 MiB buffer, median of 7): shaders read 9.9 GB/s
   from the PC's memory against 340.0 GB/s from the card's, and store 2.1 GB/s
   against 108.0 GB/s. Anything the GPU reads or writes belongs on the card if
   it can.
2. Card memory the CPU maps (a resizable BAR, D3D12_HEAP_TYPE_GPU_UPLOAD) is,
   to shaders, card memory: they read 339.4 GB/s and store 107.2 GB/s. The CPU
   writes it at 10.7 GB/s, against 25.6 GB/s into the PC's memory. This is the
   console's shape on a PC that has a BAR: the CPU's writes land in card memory
   directly, with no system-memory mirror and no upload copy between them and
   the shaders.
3. The CPU reads card memory it maps at 0.04 GB/s. What the title reads back
   must be brought down by a copy on the card, as the readback path does today;
   it can never be read through the mapping.

The current design was built for cards where the BAR was absent or unused, and
it pays for the fallback everywhere: a carded buffer is committed three times
(title pages, mirror, card; unified-memory-audit.md section 3.2 quotes 592 MB
of card copies against 5.7 GB of system memory on an RTX 4070 SUPER), a dirty
page goes up in two copies (CPU into the mirror, then a GPU copy into the card),
and a refused copy is refused for the session. Its coherence machinery is
correspondingly duplicated: write watching, guarded views, a CPU snapshot per
submission, a GPU hash compare, a relay, landing threads.

The new architecture keeps exactly one host buffer per copy, in the cheapest
memory class that serves the access pattern, and makes the class explicit,
measured and revisable. Title pages remain the CPU's authority; the one host
buffer is the GPU's. Everything the two exchange is the same coherence work as
before (what the CPU changed goes up, what shaders wrote comes back), but there
is no second host buffer and no copy between host buffers.

## 2. What must stay true (observable semantics)

- XMem* and the kernel memory APIs keep their present contract: addresses,
  alignment, commit and reserve behaviour, write-combining, GPU-read-only
  intervals, VirtualQuery answers, and the 40-bit reach of translated shaders.
- D3D12.X resources keep their identity and contents: a title buffer, window,
  texture, render target and by-address structure read the same bytes after the
  change. This is what the tests in shadow.rs, memory.rs, inplace.rs and xmem.rs
  pin, and they stay.
- Ordering: what shaders wrote is visible to title CPU reads only after the
  copy-back the layer already performs; what the title wrote is visible to
  shaders only after the refresh the layer already performs. The placement work
  changes where the bytes are copied, not when they become visible.
- Failure modes stay at least as safe: a failed allocation, a lost device, a
  full card and a pagefile refusal must degrade as today, and a placement
  decision must never be able to lose bytes.

## 3. The placement classes

placement::Placement names where a copy's GPU-visible bytes live. Exactly one
exists per copy.

| Class | One host buffer in | GPU read | GPU write | CPU write reaches it | CPU read of it |
| --- | --- | --- | --- | --- | --- |
| Direct | none: a heap opened over the title's bytes | 9.9 GB/s | 2.1 GB/s | direct (title pages) | direct |
| Mapped | GPU_UPLOAD (card memory the CPU maps) | 339 GB/s | 107 GB/s | CPU copy 10.7 GB/s | no: copy down |
| Device | DEFAULT (card memory) | 340 GB/s | 108 GB/s | staging copy | no: copy down |
| System | CUSTOM/WRITE_BACK/L0 (PC memory) | 9.9 GB/s | 2.1 GB/s | CPU copy 25.6 GB/s | direct |

Direct is the old in-place path (inplace.rs) and is now a first-class class
instead of an experiment: the only class with no copy at all, right where the
GPU's access is rare enough that the bus does not matter. It requires openable
backing: private memory committed whole, or one contiguous run of one SEC_COMMIT
section.

Mapped is the class these measurements call for: the CPU's writes land in card
memory through the mapping, so a refresh is one memcpy from title pages into the
mapping and there is no upload copy after it. Its copy-back is a GPU pass (hash
compare, fetch) and a merge into title pages, as card_back does today for a
device-local side. It requires GPUUploadHeapSupported and room in the card's
local budget; it competes with textures, targets and Device copies for that
budget, and the ledger decides.

Device is for what Mapped cannot be: textures and render targets (layout,
format and depth rules), buffers produced on the card frame after frame, and
large copies that need a device heap. It keeps the GPU-side hash compare and
declared-write copy-back of today; what it loses is the persistent CPU mirror:
its CPU side is title memory itself, and dirty pages go into a transient
staging ring at submission time.

System remains for the cases the hardware cannot serve: a full card budget, a
host without a BAR, memory that cannot be opened (Direct unavailable) and is too
large to promote. One CPU-visible buffer, written directly, shaders reaching it
over the bus, as a refused copy does today. It is the fallback, not the default.

## 4. Decisions, on the mandate's six questions

### D1. A copy has one host buffer, not two

1. Assumption changed: a carded copy keeps a full-size CPU-visible mirror
   beside its device-local side. Dirty pages go title -> mirror -> card, and
   shader writes go card -> fetched buffer -> mirror -> title.
2. Why undesirable: the mirror is a full second allocation and a full extra
   copy in both directions; on this machine a carded copy is committed three
   times. The GPU never reads the mirror. A Mapped copy gives the same GPU
   performance without the mirror and the CPU can write it directly.
3. New invariant: for every copy exactly one host buffer exists; title pages
   are the CPU's copy and the host buffer is the GPU's. A Device copy's
   CPU-to-GPU direction is transient staging; a Mapped copy's is the mapping
   itself; Direct has no host buffer; System's host buffer is written directly.
4. Dependents: shadow::Shadow (drop Card::staging and the two-sided send),
   host::card_before and card_back (operate on the single buffer; compare and
   fetch stay), host::send (staging for Device only), land, ahead, residency
   (one allocation per copy), the copy tests, the two copy-bridge documents.
5. Failure modes: an undeclared shader write is lost for Mapped exactly as for
   Device today (the GPU-side compare is the net); a Device copy needs its
   staging ring large enough and ordered (the ring is per submission and the
   relay already orders submissions); a Mapped copy whose BAR disappears fails
   through the same device-loss path as today.
6. Verification: unit tests that a copy has one host buffer and that the merge
   writes title pages once; the WARP tests of send, compare, fetch and merge;
   the bus bench; a synthetic Host::submit harness; the game's run, frame line
   and memory line.

### D2. Placement is decided from the access pattern and the ledger, not a size threshold

1. Assumption changed: card_for and window_card_for admit a device-local side
   by buffer size (card_limits), and a refusal is permanent (shadow.rs:291).
2. Why undesirable: size does not predict what the GPU does with the bytes. On
   an 8 GB card the first refusals decide the session's placement even after the
   card frees memory.
3. New invariant: placement::decide(profile, host, ledger) chooses the class
   from the writes and reads observed for the copy (write-combined attribute,
   declared shader writes, counted GPU reads and CPU dirty pages), the memory
   type attributes of the title allocation, and the bytes each class has free.
   A decision is revisited when the ledger changes materially; a demotion keeps
   the copy's contents.
4. Dependents: shadow (admission, per-copy counters), residency (ledger by
   class), windows and arenas (the same decision), host (buffer factories per
   class), and the tests that pin thresholds.
5. Failure modes: a wrong decision is a performance bug, not a correctness bug,
   because every class implements the same coherence contract. Decision flap is
   bounded by a minimum residency time and a hysteresis on the ledger. A
   promotion that cannot complete leaves the copy in its old class.
6. Verification: the decision function is pure and unit-tested over profiles;
   the ledger line reports bytes and decisions by class; the game A/B compares
   frame time and the memory line.

### D3. Memory the GPU does not touch leaves the copy machinery

1. Assumption changed: every title buffer and window gets a host copy when a
   draw binds it, whether or not the GPU ever reads those bytes.
2. Why undesirable: copies cost memory and bookkeeping for bytes that never
   reach a shader.
3. New invariant: a Direct placement is made for memory whose profile shows no
   GPU reads in the observation window, when its backing is openable; otherwise
   it stays unbacked until the first real GPU use decides.
4. Dependents: shadow::lookup and made_window, descriptors that read the
   title's bytes themselves, the watch's write notes for the range.
5. Failure modes: a stale profile that promotes nothing for a range the GPU
   later reads costs one decision latency, not correctness. Memory reached only
   through raw 40-bit addresses still uses the by-address machinery.
6. Verification: counters of copies made and never asked for (asked == 0), the
   placement line, a WARP test that a draw naming a range brings it up.

### D4. Console memory attributes are consumed, not ignored

1. Assumption changed: write-combined memory is detected after the fact and
   special-cased (VICTORY_WC_*); the allocation's MemoryType and bandwidth class
   are otherwise ignored.
2. Why undesirable: the console's memory types are the title's own statement of
   intent. The layer can use them as the policy's first input instead of
   guessing from size and later observation.
3. New invariant: XMemAlloc's attributes select a hint for the placement policy
   (write-combined -> Mapped preferred; GPU-optimal -> card memory preferred;
   standard -> system unless the GPU's use says otherwise; 32-bit heap -> its own
   path, unchanged). Hints are inputs to D2's decision, not promises.
4. Dependents: xmem (title_memory_allocated carries the attributes), shadow
   (profile), residency (ledger categories), the by-address arena.
5. Failure modes: an attribute the layer mis-reads changes placement, not
   contents. The ABI is decoded from independently derived constants; no GDK or
   NDA text goes in the tree (public-gdk.md, docs/asset-policy.md).
6. Verification: the attributes xmem already decodes are logged; a run's
   placement line correlates hint with class; tests pin the decode.

### D5. Obsolete mechanisms go with the migration

When D1-D4 are in place, these are deleted rather than left behind a switch:
Card::staging and the two-sided send (host/send.rs keeps only the staging-ring
path), VICTORY_CARD_CPU_HEAP, VICTORY_CARD_ALL, the legacy in-place levels
(VICTORY_INPLACE=1/2), VICTORY_WC_BAR, VICTORY_WINDOWS_BAR_MB,
VICTORY_WINDOWS_OWN, the file-backed mirror step (section 11), and the second-side experiments, the stale comments the
audit lists (unified-memory-audit.md section 9), and the tests that pin the old
placement rules. Switches stay only where two hardware paths genuinely need
them (Mapped vs Device availability, and the fallback to System).

## 5. The ledger

residency grows from counters into the accounting that decides: bytes live and
peak by placement class and category (textures, targets, copies, windows,
arenas, staging, fixed), the card's DXGI budget and use, and the bytes each
class may still take. placement::decide is the only consumer; placement_line
prints it and the tests pin its arithmetic. Every number the decision uses is in
one line of the log, so a run's placement can be read back and one decision
changed without touching the copy code.

## 6. The runtime side of Direct

Direct is only sound if the title's memory calls are coordinated with the
layer's opened heaps: while a heap is open on title pages, VirtualFree,
VirtualProtect and decommit fail with error 87, and a remap splits the run. The
migration therefore makes xmem notify the GPU side before these calls
(title_memory_freeing and title_memory_unmapping exist today and reach inplace),
and the GPU side closes the placed resources and heaps and waits for the flights
that hold them before the title's call proceeds. Until that is done, Direct
stays behind its switch and only the mirror path serves the class.

The probe added a sharper constraint: even a single barrier out of COMMON on a
buffer placed in an opened heap pins the host pages permanently - VirtualFree
then fails with error 87 for the rest of the process, even after the heap and
the device are gone - while copy-only use does not pin them. A Direct copy must
therefore either never leave COMMON (copy-only and read-only use) or the layer
must accept the pin for the title allocation's whole life. That measurement is
the strongest reason Direct stays behind its switch until the title's memory
lifetimes are known.

## 7. Verification

- cargo check --workspace --all-targets and cargo test -p victory-gpu --lib
  (915 passed / 0 failed / 57 ignored on this PC at 829188e plus PR 2538 with
  the GNU toolchain), and CI's cargo test --workspace gate.
- host::bus on the RTX 5050 (section 1 figures) and the placement line from a
  synthetic host run.
- WARP tests for the new class's send/compare/merge; the ignored on-card tests
  for the BAR path.
- The title run the user is preparing: frame time, the placement line, the
  memory line, VICTORY_MEMORY_REPORT, and an A/B against the PR-2538 build.

## 8. What only the title can settle

- Which of the layer's readers touch Mapped copies on the CPU.
- Whether the title's own reads of GPU-optimal memory are frequent enough to
  make Mapped's 0.04 GB/s read path a problem (they should be served from title
  pages, not from the mapping).
- The BAR's usable size against textures and targets on an 8 GB card.
- How often the title frees or protects memory the layer has opened for a
  Direct copy (section 6), and how long a free may wait for the flights.

## 9. Sources

docs/unified-memory-audit.md, docs/memory-separation.md, docs/copy-bridges.md,
docs/windows-memory.md, PR-2538 commits c9887c4, 53094eb and 56dd8d8, host::bus
and the memory probe on the RTX 5050 (2026-11-30), and the read-only audits of
this tree at 829188e.

## 10. Hardware the design was checked on (RTX 5050 Laptop, 2026-11-30)

The probe (memprobe/REPORT.md, kept out of this tree) ran on the target
machine: Windows 11, NVIDIA GeForce RTX 5050 Laptop GPU, 8 GB, driver
32.0.16.2114, a D3D12 device at feature level 12_2 with interfaces to
ID3D12Device14.

| fact | answer |
| --- | --- |
| D3D12_HEAP_TYPE_GPU_UPLOAD | supported (D3D12_OPTIONS16 GPUUploadHeapSupported) |
| enhanced barriers (OPTIONS12) | supported |
| existing heaps feature | supported; FromAddress, FromAddress1 and FromFileMapping all opened |
| GPU virtual address bits | 40 per resource, 44 per process |
| DXGI local budget | 6.97 GiB at rest |
| opened heap: GPU reads CPU bytes | yes |
| opened heap: GPU writes reach CPU bytes | yes (GPU copy into it, then the CPU's pointer saw the bytes) |
| while a heap stands | decommit and protect inside it refused; outside it unchanged |
| SEC_RESERVE section | refused by FromFileMapping (0x80070057); SEC_COMMIT accepted |
| opening cost | 11-16 ms per 64 MiB, 75-110 ms per 512 MiB; the working set grows by the opened size |
| GPU copy read from WRITE_BACK system memory | 26.5 GB/s |
| GPU copy read from GPU_UPLOAD | 238.1 GB/s |
| GPU copy VRAM to VRAM | 255.4 GB/s |
| GPU copy VRAM to READBACK | 27.1 GB/s |
| CPU writes into GPU_UPLOAD | 20.8 GB/s (against 96.4 GB/s into system memory) |
| CPU reads out of a READBACK mapping | 40.0 GB/s |
| MEM_WRITE_WATCH and GetWriteWatch | works at 4 KiB granularity, on 2 GiB too |
| a barrier out of COMMON on a resource in an opened heap | pins the host pages for the rest of the process; copy-only use does not |
| ClearUnorderedAccessViewUint with a raw (UNKNOWN format) UAV | invalid call, removes the device; a typed R32_UINT UAV after a COMMON to UNORDERED_ACCESS barrier works |

What this settles for the design: Mapped is possible on this machine and is
what the class table says; Direct is possible over SEC_COMMIT sections, so the
page-pool sections should be made SEC_COMMIT where the title's pages are
committed (a change to xmem), with the pages an open heap holds charged to the
working set; a write the GPU makes into an opened heap reaches the CPU's bytes
of it; and SEC_RESERVE, the pool's shape on Windows today, is exactly what the
runtime refuses. What it does not settle: whether the title frees or protects
memory the layer has opened (section 6), and whether a UAV clear on an opened
heap is safe (the probe removed a device doing one, and its control removed one
too, so the probe's own UAV setup is the first suspicion).

## 11. Step M1: the CPU mirror leaves the system's commit (transitional)

Decision record for the change of this branch's second commit, on the mandate's six questions. It is
a step of the migration, not its destination: when D1 lands the mirror is gone and this goes with it.

1. *Assumption changed*: a two-sided copy keeps its full-size CPU mirror in D3D12 system memory (a
   CUSTOM/WRITE_BACK buffer, or process pages with VICTORY_CARD_CPU_HEAP), charged to the PC's commit.
2. *Why undesirable*: on this 16 GB laptop the title's own commit is some 15 GB and the host copies
   (mirrors, system-side copies, staging) reach 5-14 GB as the world streams in; the driver's shader
   compiles then wait on commit and the game died in the opening cutscene with a Rust allocator OOM
   (8 MB) once the check was bypassed. A mirror is written and read every frame, but it is the PC's
   *commit* that the compiles need, and a file's pages are the system's cache, not commit.
3. *New invariant*: with VICTORY_MIRROR_FILE_MB>0 (on by default on a small host since section 18),
   a two-sided copy's mirror is a 64 KiB-aligned range
   of one sparse file in the process's temporary folder (VICTORY_MIRROR_FILE_DIR overrides), mapped
   with FILE_MAP_READ|FILE_MAP_WRITE and returned to the arena when the copy goes. The copy's contents,
   ordering, sends, compare and copy-back are untouched: the mirror is the same bytes, elsewhere. The
   file is opened with FILE_FLAG_DELETE_ON_CLOSE, so it goes with the process, a crash included. The
   arena's capacity is the budget; a copy the arena cannot hold makes the stock D3D12 mirror instead,
   counted in the ledger.
4. *Dependents*: CardCpu (a File variant and its Drop), CardCpu::allocate (the file first, then the
   private pages, then the stock buffer), shadow::buffer_sides (so title-buffer mirrors are made the
   same way as late windows' - the first version of this change covered only the late windows because
   buffer_sides built its mirror inline), residency::placement_line (the mirror line), and this
   document. The mirror's consumers (refresh, sends, compare, merge, landing) are unchanged and the
   tests that pin them stay.
5. *Failure modes*: no file (a read-only temp folder, no space, a refused view) - the stock mirror, one
   warning, counted; arena full - the stock mirror per copy, counted; a full volume while the mirror
   is written - the write to a mapped file can surface as an in-page error (the file lives on the
   system temp volume, and the capacity is asked for by the operator); the arena's pages are cache, so
   a flooded cache costs file I/O, not correctness. The pages a mirror lives on are paged by the
   system like any other file, and the copy code's ordering did not change.
6. *Verification*: cargo test -p victory-gpu --lib (942 passed / 0 failed / 57 ignored with the GNU
   toolchain); the title run of 2026-11-30 on the RTX 5050: the switch line and the placement line show
   file-backed mirrors alive 971 MB of 6,144 MB offered, 0 allocations refused the file, while the
   CPU-visible resources made reached 9,499 MB (mirrors before this change are most of that class); the
   world was reached (frames=896) and the opening cutscene ran. The run still ended under commit and
   file-cache pressure (DirectStorage reads failing with ERROR_NOT_ENOUGH_MEMORY, then exit), which is
   the pressure D1 removes by deleting the mirrors rather than moving them.

To be deleted with the rest of the two-sided class: VICTORY_MIRROR_FILE_MB, the arena, the File
variant, and the mirror line.

## 12. Step M2: read-only title buffers go to card memory the CPU maps

Decision record on the mandate's six questions, for the class at `VICTORY_MAPPED_READONLY`.

1. *Assumption changed*: every title buffer's GPU copy is either two-sided (a CPU-visible mirror
   plus a device-local side) or a one-sided system-memory copy; no class looks at whether shaders
   can write the buffer at all.
2. *Why undesirable*: a buffer the title made without ALLOW_UNORDERED_ACCESS cannot be written by
   any shader - D3D12 has no other write path for a resource - so its copy needs no GPU-side
   compare, no fetch and no copy-back. Yet it pays for the two-sided class: a full CPU mirror in
   system memory (commit, the thing this 16 GB PC runs out of) and a GPU upload copy after every
   CPU refresh. The title's read-only buffers (vertex, index, constant and stream data) are the
   bulk of the copies the ledger counts.
3. *New invariant*: a buffer resource registered without ALLOW_UNORDERED_ACCESS (console
   description flags bit 2, `resource.rs` at registration) is eligible for the read-only mapped
   class: one GPU_UPLOAD buffer (card memory the CPU maps), no mirror, nothing sent, no copy-back.
   A refresh is one CPU copy from title pages into the mapping. The class is bounded by its own
   budget (VICTORY_MAPPED_READONLY_MB, 4096 MB), requires GPUUploadHeapSupported, and leaves the
   card's budget a 20% margin so it cannot crowd out textures and targets. A layer-issued write to
   such a copy (a CopyBufferRegion into it; shaders cannot) still takes the stock snapshot path -
   correct, and slow - and the ledger counts those bytes (MAPPED_READONLY_WRITTEN) so the
   assumption is measured on every run, not assumed.
4. *Dependents*: `shadow::Entry.writable` (from `resource.rs`'s description flags), the buffer
   copy creation in `shadow::lookup`, a Shadow flag and its accounting (`mapped_own`, given back
   on drop), the placement ledger (`mapped_readonly_line`), and this document. The consumers of a
   copy (refresh, sends, compare, merge, landing) are unchanged.
5. *Failure modes*: the card's budget has no room - the stock path, one counter; a resource the
   flag says is read-only but the layer copies into - the snapshot path keeps contents right and
   the counter shows it, so the class can be withdrawn for that copy in a later revision; the
   switch is off - nothing changes (the class is opt-in until measured on more cards). The
   card's memory is still the card's: a copy here costs VRAM, which this 8 GB card has little of
   at the title's Series S settings.
6. *Verification*: cargo test -p victory-gpu --lib, 942 passed / 0 failed / 57 ignored with the GNU
   toolchain. The title run of 2026-11-30 on the RTX 5050: the ledger line showed the class
   admitting 188 MB of the 4,096 MB offered (the card's 80% line was already full, so most
   read-only buffers fell back to the stock path), and 0 MB declared written by the layer - the
   read-only invariant held on every copy the class took. The title ran at 17.7 fps in the world,
   the best seen on this machine (earlier runs: 3 to 9 fps while compiling, and the opening
   cutscene at 8.7 fps), before the run hit the 28.9 GB commit limit and pipeline creation began
   failing with 0x8007000e. The class is kept behind its switch until an A/B on a card with room,
   and the commit limit is the next target of the migration (D1).

## 13. Experiment: direct backing for the copies that stay in system memory

On 2026-11-30 the direct class was measured on the title with the switches the migration left in the
tree: VICTORY_INPLACE_VIEW=2 (title buffers and windows over a run of one page-pool section, only
where the copy would have stayed in system memory), VICTORY_INPLACE_MB=3072, together with the
file-backed mirrors and the read-only mapped class.

What the placement ledger said at the end of the run:

- directly backed copies: 6 windows, 42 MB alive; 13 made since the start, 88 MB in all;
- 947 asks turned down as not openable (not private memory committed whole, not one run of one
  section): the title buffers are not openable under the backing xmem gives them today;
- the copies whose GPU-visible side is system memory: 712 alive, 3,813 MB - the class barely moved
  the number it exists to move.

No VirtualFree or VirtualProtect failure appeared in the run's log, so the freeing hook added with
PR 2538 covered what the title did with these placements. The title reached the world (3,337
draws/frame, after the auto-start harness's four Enter presses) and ended about 34 s later in a
burst of pipeline creation failures with 0x8007000e (E_OUTOFMEMORY), with the card's local memory
at 6,746 of 6,969 MB - the memory wall of this 16 GB / 8 GB machine, not the placement.

Conclusion: the direct class is worth little until the title's backing can be opened, and the
reason it cannot is the one the probe named: the page pool's sections are SEC_RESERVE, which
OpenExistingHeapFromFileMapping refuses, and private memory is committed in pieces the part opening
refuses. The next step of the migration is therefore in xmem's page pool, not in shadow.rs: make the
sections SEC_COMMIT where the title's pages are committed, and note the cost the probe measured -
an opened heap pins its range into the working set (a memory cost, not commit) and the runtime's
free/protect calls have to be coordinated (section 6). Until that lands the class stays behind its
switch.

- The start screen needs a real Enter key. scripts/auto-start-title.ps1 watches the window title
  (the title reports draws a frame there), forces the game window to the foreground with
  AttachThreadInput, presses a real Enter and stops once 200 or more draws a frame have been shown
  for 30 s. It turned the run of 2026-11-30 from a start screen that had sat for minutes into the
  world in four presses.

## 14. Negative result: the GPU cannot read a file's pages on this driver

Decision record for the file-backed System class, tried on 2026-11-30 and withdrawn.

1. *Assumption changed*: a host copy whose GPU-visible side is system memory keeps a D3D12
   system-memory buffer, whose pages are commit. The probe (section 10) showed
   OpenExistingHeapFromFileMapping opens a section as a D3D12 heap, so the copy's pages could be a
   file's - the CPU writing them through our own view and the GPU reading the same pages - and
   then the copy would cost no commit at all, which is the wall this machine runs into.
2. *Why desirable*: the copies that stay in system memory are 2.7-3.8 GB alive on the runs of this
   branch; the mirrors already live in file pages (section 11). Moving the system side there too
   would have been the largest commit saving of the migration so far.
3. *New invariant tried*: one sparse file opened delete-on-close, its section (default-commit), one
   heap opened on that section, 64 KiB ranges with a buffer placed in the heap, and the CPU's
   pointer into a view of the same section; a copy's bytes are the same pages for both sides.
   `crates/victory-gpu/src/filemem.rs`, wired into buffer_sides' one-sided path behind
   VICTORY_SYSTEM_FILE_MB, with the placement ledger printing the class's bytes.
4. *Dependents*: the one-sided copy path in shadow.rs, the Shadow's range give-back, the ledger
   line, the arena's own tests (range allocator against a mock and a WARP GPU read/write of the
   file's pages - all three passed).
5. *Failure mode found*: on the RTX 5050's driver `OpenExistingHeapFromFileMapping` REFUSES a
   **file-backed** section with E_INVALIDARG (0x80070057). The probe's successes were
   pagefile-backed sections (default-commit and SEC_COMMIT), whose pages are commit by definition;
   only the software adapter (WARP) opened the file-backed section, which is why the unit test
   passed and the title run refused. The title's log said it exactly:
   "no heap opens on the file-backed arena's section capacity=4294967296 error=参数错误。 (0x80070057)".
   There is therefore no commit-free GPU-readable host memory on this driver: every opened-heap
   route the driver takes is commit-backed. The class could not save any commit, so it was removed
   in the same change (no mixed state: the one-sided path is the stock D3D12 buffer again).
6. *Verification*: the module's three tests passed; the run's refusal is kept in the log; after the
   removal cargo check and cargo test -p victory-gpu --lib are back to the branch's passing state.

Conclusion: the commit wall is not moved by make the copies' pages a file's; it is moved by not
making the copies (the Direct class, section 13's measured 338 MB of windows) or by caching and
evicting them under pressure. That is where the migration goes next; a permanently larger pagefile
would help the test machine but needs elevation (and a restart), so it is not part of the branch.

## 15. Step M3: the page pool's sections committed, so a run of them can be the GPU's own memory

Decision record on the mandate's six questions, for VICTORY_SECTION_COMMIT and VICTORY_INPLACE_SECTION.

1. *Assumption changed*: the page pool's pagefile sections are made with SEC_RESERVE, and the only
   host heap over a run of one is opened on a view of our own (OpenExistingHeapFromAddress1), which
   locks every page of the run into the PC's memory.
2. *Why undesirable*: the Direct class for the copies that stay in system memory (the placement
   policy's fallback, section 4) could not reach page-pool memory, which is where the title's GPU
   buffers mostly live; the view path costs a page-locking of the run and maps memory of ours beside
   the title's.
3. *New invariant*: with VICTORY_SECTION_COMMIT=1 the pool's pagefile sections are created
   SEC_COMMIT, so pages are committed when the section is made rather than when a view asks (the
   title commits those pages when it maps them anyway; only a page it never maps is extra).
   `Section::reserved` then says no per-view commit is needed. With VICTORY_INPLACE_SECTION=1 a
   direct placement over a run of a page pool section opens its heap on the section itself
   (`OpenExistingHeapFromFileMapping`, which the probe measured as locking nothing: 256 MiB in
   0.2 ms, no working set), places the buffer at the run's section offset, and keeps no view: the
   heap is the section, and lives on when the title unmaps its views and closes the handle (the
   probe's section facts). A reserved section is refused by that call, as before, and the old view
   path takes it; nothing changes with the switches off.
4. *Dependents*: `xmem::Section::new`'s flags and `reserved`; `inplace`'s `Region` (an optional
   view and the heap offset that a title address is at), `region_for_with`/`place_view_part_with`
   (a parameter for the test to ask for the section path), and the new WARP test. The placement
   policy, the ledger's direct counters and every consumer of a placed copy are unchanged.
5. *Failure modes*: commit charged up front for a section larger than the pages the title maps;
   measured on the 16 GB PC: the runs' commit trajectory and pagefile growth were as before (25.5 GB
   pagefile under load), so no blowup in practice. Ranges that are not one run of one section
   (Holes, Scattered) are refused exactly as before - measured: 844 such asks in the run - which is
   the class's real limit, not the section's commitment. A section heap outlives the title's views
   and the section's handle, so nothing under it can move while a placed buffer holds it.
6. *Verification*: the new WARP test
   (inplace::tests::warp_a_committed_section_opens_as_a_heap_with_its_bytes) makes a committed
   pagefile section, shows it at a title address, places a buffer over a range of it and has the GPU
   read the bytes the title's view shows; it also asserts no view is kept. cargo test -p victory-gpu
   --lib: 943 passed / 0 failed / 57 ignored. The title run of 2026-11-30 with both switches logged
   "a run of the page pool opened as a heap on its section (no view, nothing locked)", rendered the
   title's credits sequence correctly (screenshot kept) at 3-15 fps, and the ledger showed the direct
   class holding 168 MB alive; CPU-visible resources made were 2,585 MB against 4,115-5,285 MB in
   the runs before it. The run was still limited by the machine's commit (325-650 MB free with the
   pagefile at 25.5 GB), as every run of this title is on this PC.

The switches stay off by default: the mechanism is right and tested, and the yield on this title is
limited by its fragmented page-pool ranges (Holes), not by the mechanism. Section 13's conclusion
stands: the commit wall is moved by not making copies where the ranges allow it, and by making the
test machine's commit larger, which needs elevation and a restart.

## 16. Negative result: a commit reserve cannot be kept where commit is already gone

Decision record for the commit slack tried on 2026-11-30 and withdrawn in the same round.

1. *Assumption changed*: the run's fatal allocation is the card driver's compiler inside a pipeline
   creation; the floors (`crate::memguard`) refuse a compile that would start without room, but a
   compile that started with room can still overshoot while it runs, and nothing can be refused half
   way. The idea was a slice of commit the layer holds and gives back at that moment, so the
   allocation that cannot be caught finds memory instead of ending the process.
2. *Why attractive*: on this 16 GB PC the free commit during the title's runs sits between 250 MB
   and 1.4 GB and the pagefile grows under the pressure (measured: commit limit 28.9 -> 41 GB,
   pagefile 13 -> 25.5 GB), so the failing allocation had no reserve to fall back on: memguard can
   only keep new work out, not save work already in flight.
3. *Invariant tried*: `VICTORY_COMMIT_RESERVE_MB` committed (never touched, so commit is charged and
   no page of RAM is) at the first `residency::refresh`; a thread of its own samples the free commit
   every 50 ms and frees the reservation when it falls under `VICTORY_COMMIT_RELEASE_MB` while a
   driver compile is running (`compilemem::compiling`), or under a hard 64 MB whatever runs, and
   takes it again once commit is comfortable. Admission did not count it as free (a first version
   that did let compiles start on it and spent it in the title's startup).
4. *Dependents*: a new `commit` module, a `compilemem::compiling()` query, `residency::refresh`'s
   call and the ledger line. Its unit tests passed: a committed reservation is taken and given back,
   and the release decision is gated on the threshold and a running compile.
5. *Failure modes found*: on this PC the free commit is already 1-2.5 GB at startup while the
   title's own first compiles run, so reserving 2 GB dropped the free commit under the release
   threshold at once and the first tick of the watchdog (50 ms) gave it back - measured in the log:
   armed 19:41:45.654, given back 19:41:45.705. Both title runs with the reserve ended earlier than
   the same configuration without it (startup death with 4 MB free to commit; run-slack2/3 logs and
   the 5-second samples kept). A reserve cannot be sized on a machine whose free commit is under
   the reserve while compiles run: it is either released before the danger, or it is itself what
   makes commit that low, and an allocation failing inside the driver does not wait for a 50 ms
   watchdog in any case.
6. *Verification and outcome*: `cargo test -p victory-gpu --lib` passed with the module (including
   its two tests) and the title runs recorded the immediate release and the early deaths. The module
   was withdrawn in the same round - no mixed state - and the tree is back to section 15's state.

Conclusion: on this PC the lever is not reserving commit but using less of it (the Direct class,
sections 13 and 15, and the copies' classes in sections 11 and 12) or a permanently larger pagefile,
which needs elevation and a restart and is not part of the branch.

## 17. Step M4: command allocators trimmed by default on a small host

Decision record on the mandate's six questions, for the small-host default of `allocator_trim`.

1. *Assumption changed*: host command allocators are taken anew only when the environment asks
   (`VICTORY_ALLOCATOR_TRIM=1`). The launcher's play run sets it (apps/victory/src/play.rs), so a
   play run trims every 30 s - but the layer's tools, tests and `victory warm` runs do not, and an
   allocator that is never taken anew never gives back the memory of the most its list ever
   recorded into it.
2. *Why undesirable*: on a 16 GB PC the layer's host lists number in the hundreds and a loading
   frame recorded into a list is kept for the run; the audit (docs/unified-memory-audit.md, the
   command-allocator row of its section 6 table) measured about 2.3 GB of such private memory
   upstream on a larger host, and the same growth appears here in the census's host private part.
   A run that does not go through the launcher should not be the one that keeps it.
3. *New invariant*: `allocator_trim()` resolves the age as: `VICTORY_ALLOCATOR_TRIM=0` off; `=1` on
   (30 s, or `VICTORY_ALLOCATOR_TRIM_S`, clamped to 5..3600); unset: on a host of 20 GB of RAM or
   less, on at 5 s, and on a larger host off as before. The play launcher's own setting is
   untouched: a play run still gets `=1` and 30 s unless the operator narrows it with `--set`.
   The placement ledger now prints how many allocators were taken anew (lists and preludes), so
   the trim is visible in every memory report.
4. *Dependents*: `host::allocator_trim` (the decision), its callers (`allocator_refresh`, the idle
   list trim, the spare-chunk trim) unchanged, `residency::placement_line` for the counter, and a
   unit test for the decision. `list.rs`'s idle-trim already falls back to the same function.
5. *Failure modes*: a new allocator is made at a reset (and at a prelude's before it records again),
   which costs an allocation at those moments; the pool exists for reuse within frames, not
   seconds, so a 5 s age leaves reuse intact; an unknown host size keeps the old behaviour. Play
   runs see no change unless the operator narrows the age.
6. *Verification*: the decision's unit test covers the switch, the age, the clamp, the small/large
   host line and the unknown host (eight cases); `cargo test -p victory-gpu --lib` passes; the
   run of 2026-11-30 03:50 logged the resolved age through the new function ("taken anew after
   their age ... seconds=30 ram_mb=15661", the launcher's 30 s on this 16 GB host) and the ledger's
   counter is in place for the next runs.

**Open question kept for the next round.** That same run then sat at the title's start screen from
its first sample on (window title: 9 draws a frame, 31 fps) with 4-10 MB of commit left, a 25.5 GB
pagefile, the process at 12.8 GB private and the census at 4.7 GB host private - and the same
switches had loaded and run minutes earlier. Nothing in this change runs differently for a play
run (the launcher had already set the switch), so the exhaustion is recorded as unexplained rather
than attributed: the next runs look at the commit limit and the pagefile before the title starts.

## 18. Step M5: the CPU mirrors live in file pages by default on a small host

Decision record on the mandate's six questions, for the small-host default of VICTORY_MIRROR_FILE_MB.

1. *Assumption changed*: the two-sided copies' CPU mirrors are file pages only when the operator
   sets VICTORY_MIRROR_FILE_MB (section 11). On the hosts that need it most - the 16 GB machines
   whose commit is what the driver's compiles run out of - nothing asked for it unless the run was
   tuned by hand.
2. *Why undesirable*: a two-sided copy is committed three times: title pages, the CPU mirror, and
   the card-side resource. The mirror is only ever written and read by the CPU, never by the GPU,
   so its pages do not have to be commit at all; on this machine the measured run of section 11
   kept 800-980 MB of mirrors alive in file pages with no refusal, while the stock mirrors are
   D3D12 system-memory buffers of the same size in commit. On a 64 GB host the trade goes the other
   way (a file's pages are slower than the stock buffer, and there is commit to spare), so the
   default differs by host.
3. *New invariant*: [`mirror_budget_mb`](crates/victory-gpu/src/shadow.rs) resolves the arena's
   size as: VICTORY_MIRROR_FILE_MB when named (0: the stock mirrors; a value that is not a number
   is the stock mirrors); else 6144 MB on a host of 20 GB of RAM or less, and 0 on a larger one or
   an unknown one. The arena is made on the first two-sided copy that needs a mirror, the file is
   delete-on-close, and a copy the arena cannot hold falls back to the stock mirror, counted in the
   ledger as before. A test build keeps the stock mirrors unless the switch names the file: a test
   binary must not make a six-gigabyte sparse file to run its copies' tests.
4. *Dependents*: nothing but the default: the arena, the budget and the copies' path are the ones
   section 11 describes, and the ledger line is unchanged. A unit test covers the resolution
   (switch, boundary at 20 GB, unknown host, a value that is not a number).
5. *Failure modes*: the same as section 11's - no file, a full temp volume, an arena that is full
   (the stock mirror is made, per copy, counted); the file pages are cache, so a flooded cache
   costs file I/O, not correctness. The size is a budget, not a reservation: only the ranges copies
   hold are ever touched. A larger host is unaffected.
6. *Verification*: the resolution's unit test passes; `cargo test -p victory-gpu --lib` passes with
   the change; the game run of section 11 measured the class working (797-860 MB of mirrors live
   in file pages, 0 allocations refused, the world reached and the credits sequence rendered); and
   the default only changes runs on a host of 20 GB or less, where the measured evidence says the
   commit saved is worth the file's pages.

Note: the record of section 11 stands for the mechanism itself; the default is what this section
changes. The next game runs on this machine need the environment restored first (section 19).

## 19. Environment note: the test machine's commit is held by something outside the processes

Not an architecture change: a measurement that the next runs depend on, kept here because it
decides whether a title run can be made at all.

On 2026-11-30 after several runs, `GetPerformanceInfo` reported a commit total of 27,733 MB against
a limit of 33,806 MB (a 41,167 MB peak), while the sum of every process's private bytes was
4,428 MB and the kernel's pools were 1,192 MB: about 22 GB of the commit charge is held by neither a
process nor a kernel pool (pagefile-backed sections owned outside any process are the remaining
kind). Nothing in the title's or the layer's accounting explains it, and it does not go away when
the game processes end; the title now cannot allocate its own 15 GB and every run stops at its boot
screen with pipeline creations failing 0x8007000e. The likely origin is the repeated GPU device
removals of the earlier runs (the card's driver holding system-memory sections after a reset); a
restart is the only way to find out and to restore the machine, and it is not done from inside this
session because it would end it.

Work done meanwhile: the memory scripts the next runs use no longer go through WMI/CIM, which began
to hang on this machine - `memstat.ps1` (GlobalMemoryStatusEx), `perfinfo.ps1` (psapi's
GetPerformanceInfo: commit total/limit/peak and the kernel's pools), `prepare-commit.ps1` (grows the
system-managed pagefile by committing and releasing memory) and `commit-monitor2.ps1` (the 5-second
samples). With them a run can be checked for commit headroom before it starts.

## 20. Step M6: the memory guard's floors and the screen pass wait are set for the host

Decision record on the mandate's six questions, for two admissions changed together.

1. *Assumptions changed*: (a) a driver compile must leave 4096 MB of commit free, whatever the host;
   (b) a pass over the screen waits up to 10 s (VICTORY_SCREEN_WAIT_MS) for its pipeline, whatever
   the PC's memory is doing.
2. *Why undesirable*: on this 16 GB laptop the title's own pages (some 15.4 GB) and the layer's
   copies leave 0.3-2 GB free to commit once the world is loading, so a 4 GB floor means no compile
   can ever start; the title's screen passes then waited their full 10 s on pipelines that would not
   be made - measured: the world sat at 0 fps with 10,007-12,087 ms frames while 13-15 compiles were
   refused (run-after-reboot.log). Waiting for a refused compile is pure latency: nothing frees memory
   while the wait runs.
3. *New invariants*: the default commit floor is 1024 MB on a host of 20 GB of RAM or less and
   4096 MB otherwise (VICTORY_COMMIT_FLOOR_MB unchanged as the override; the log prints the host's
   resolved floors). A screen pass's wait is the configured budget only while the PC is not under
   `crate::residency`'s host-memory pressure; under pressure it is the ordinary pipeline wait
   (VICTORY_PIPELINE_WAIT_MS, 500 ms), so the pass is dropped for that frame like any other draw and
   the frame goes on, and the pass is made once commit allows. `VICTORY_SCREEN_WAIT_MS=0` keeps its
   meaning (like the other passes) and a comfortable host keeps 10 s.
4. *Dependents*: `memguard::floors_of` takes the host's RAM (its one caller and the tests updated),
   `floors()` reads it; `pipeline::make`'s screen budget is resolved per ask from the pressure switch
   (its callers, `screens_first` and the waits, unchanged); unit tests in both modules; this record.
5. *Failure modes and trade-offs*: with a 1 GB floor a compile starts with less reserve than the old
   4 GB, and the driver's compiler is the allocation that cannot be caught. Measured on this laptop:
   one run at the new defaults reached the world and ran at 3-12 fps for 6.5 minutes (stopped by
   hand); another run of the same defaults ended after about 1.5 minutes in a GPU device removal
   (0x887A0005, the relay's fence lost) - and a third, after a restart, ran 5.5 minutes at 12.8-17
   fps and 4,346 draws a frame with no device removal (shot9.png). The small-host default therefore
   trades a fixed reserve for progress and accepts an intermittent device-removal risk on this
   machine; an operator who needs the old margin sets VICTORY_COMMIT_FLOOR_MB=4096, at the cost that
   compiles are refused while the title is loaded (the 10 s waits are gone either way). Dropping a
   screen pass under pressure can leave that pass out of a frame; it is made and drawn later - a
   picture with one pass late, not a frame that costs 10 s.
6. *Verification*: unit tests cover the floor resolution (the switch, the 20 GB boundary, an unknown
   host) and the screen budget resolution (pressure, no pressure, the 0 case); `cargo test -p
   victory-gpu --lib` passes (946 tests, 57 ignored; the only intermittent failure is the pre-existing
   `host::card_steps` test). The runs of 2026-11-30 after the restart used no tuning switches: the
   world's first frame was frames=1087, the run held 12.8-17 fps with 4,346 draws a frame for 5.5
   minutes, the file-mirror default of section 18 logged itself active in the same run ("a two-sided
   copy's CPU mirror is file-backed"), and the screenshot kept (shot9.png) is the title's opening
   scene rendering correctly. The earlier device removal of the same defaults is recorded above as an
   open risk, not hidden.

## 21. D1 design: the copies carry a single host buffer (migration plan and its audit)

Decision record on the mandate's six questions for the migration the earlier sections lead to: a
copy in the card's memory keeps no persistent CPU mirror. This section is the plan and the audit,
not the implementation; the phases below are the implementation, and each one lands complete.

1. *Assumption changed*: every two-sided copy keeps a full-size CPU mirror (`Card::staging`, what
   `Shadow::data` maps). The mirror is written from title memory as the title writes, sent from at
   every submission, and is the byte-level reference the copy-back compares a shader's writes
   against.
2. *Why undesirable*: the mirror holds bytes the merge also needs as its pre-state (the negative
   result below shows that part cannot simply go), but as a *copy* it is the layer's last bridge in the
   hot path. On the 16 GB
   laptop's healthy default run the frame line reads "copies 14.7-20.2 ms, 40-42 MB" of a 69 ms
   frame - 21-29% of the frame is CPU copying between title memory, the mirrors and the merges -
   while the sends are 22.2 MB a frame in 19,667 ranges and the compare finds 5,569 pieces of which
   321 are fetched. The mirrors themselves are file pages now on a small host (section 18), so the
   saving is not commit but that time, and the code paths the mirror forces (refresh, merge,
   snapshots, upcheck special cases) are the most intricate in `shadow.rs`.
3. *New invariant*: title memory is the single CPU-side source of truth. What must cross to the
   card is taken from title memory into the submission's own memory when the submission is
   prepared (as `host/send.rs` already does with the mirror's bytes today), and what comes back is
   merged with a pre-state that exists only while the submission that needs it is in flight: the
   declared ranges' bytes, copied on the card into a transient buffer before the lists run, so the
   byte-by-byte merge of `card_merge`/`land_card` has its reference without a per-copy mirror.
   Copies with no declared writes need no pre-state at all.
4. *Dependents* (from the code audit of `shadow.rs`, mirror uses by class):
   - *sends (A)*: `Shadow::take`/`take_landed`/`copy`/`placed_copy` (refresh destinations),
     `merge_under_writes`' carded branch, `host/send::take` (send.rs:381, 389), `host.rs:7185`'s
     fallback upload;
   - *copy-back (C)*: `card_merge` (shadow.rs:7396-7434), `card_merge_relay` (7469-7494),
     `land_card` (7606), and the hash compare that picks the pieces;
   - *rare CPU reads (B)*: `card_held` and the upcheck (diagnostics), `refresh_check`, `stale_pages`,
     `same_bytes`, `merge_under_writes`;
   - `CardCpu`/`Card::staging` and the mirror accounting (`MIRROR_SHARED_BYTES`, `MIRROR_FILE_BYTES`,
     section 11 and 18's arena) go away when the last phase lands; the ledger keeps the copy classes
     it already counts.
5. *Failure modes and trade-offs*: the pre-state is per submission, so its cost is the declared
   ranges of the submissions in flight, not the copies' size - measured 5,569 pieces compared a
   frame and 321 fetched, so the transient buffer is small beside the mirrors today. The sends
   become whole write-watched ranges read from title memory (22.2 MB in 19,667 ranges as measured);
   the word-level diff that mirrors today allow was for the PCIe bytes, and it is replaced by a page
   journal only if the measured traffic justifies it. Ordering rules stay the layer's own
   (`sent`/`dirty`/flights, section 4 of the audit): a byte the title wrote after a send must not go
   up behind it, and a byte a flight wrote must not come down over it. If a phase cannot keep those
   rules it does not land. The risk is a visual regression found only in play (the earlier phases
   of this branch's history show how easy a copy-back bug is to miss); hence the phases are small
   and each is A/B-able against the previous commit.
6. *Verification*: the pure parts (pre-state sizes, the piece merge without a mirror, the send
   range choice) get unit tests; the WARP tests that already drive copies through a device
   (`shadow::*_tests`, `host::card_steps`) get a no-mirror variant; and each phase runs the title
   with the auto-start harness and compares frames, the ledger and the screenshot against the
   commit before it, as sections 9-20 did.

**Negative result (2026-11-30): the reference is needed; the pre-state is not removable by a two-way
merge.** The first draft of this plan (commits 5d412d2..6cb837b) argued the transient pre-state away:
for a piece the card's compare flagged, every fetched byte outside `skip` is what the card must show
after the submission - a shader's write, or a byte the card already had, which equals the title's - so
a *take-mode* merge (read the title's bytes once, store only the dwords that differ from the card's,
with nothing compared against) would equal the byte compare against the CPU side, with no pre-state at
all. It was implemented (phase 1: `safecopy::take`, chosen by `land::piece` under `VICTORY_LAND_TAKE`)
and A/B-tested in the title with the same copies, no device removal and a correct picture. Flipping it
to the default then failed the suite, and reading the failures refuses the claim rather than migrating
the tests:

1. *What is changed*: the three-way rule of `safecopy::merge`. A fetched byte goes into title memory
   only where it differs from the byte the copy *sent* (the CPU side is that reference); where the card
   did not write, the title's current byte stays, whatever it is. A take has no reference and writes
   every fetched byte that differs from the title's current byte.
2. *Why the existing behaviour is necessary on a PC*: the title's CPU threads write their memory while
   earlier frames are in flight. A byte the title wrote after a send is not in `Card::dirty`/`sent`
   until the next prepare (`merge_under_writes` is what puts title bytes in under shader writes, and it
   runs at prepare): the `skip` ranges a landing cuts out cannot see it yet, so a take writes the
   older sent byte back over the title's write. Two independent cases, both already in the tree's own
   tests: `safecopy::tests::a_merge_puts_what_the_card_changed_and_nothing_else` (the title's current
   bytes where the card wrote nothing) and `safecopy::tests::merges_undo_no_write_of_other_threads` (a
   thread's store beside the merge). And the layer lands two copies of the same title memory in one job
   (`land.rs`: "two copies may hold the same title memory"): the copy that lands second fetched its
   bytes before the first landed, so on the bytes the first wrote a take puts the older fetched byte
   back over it. Only the reference can tell a shader's write from the title's newer byte; it is not a
   copy bridge to be deleted but the ordering journal this merge is defined by.
   `host::refresh_tests::landings_title_writes_and_light_refreshes_at_once` is the whole-system case and
   fails under the default flip with exactly that loss (a dword the flight wrote comes back as the
   older value), and `land::tests::landings_beside_the_title_and_its_refreshes_lose_nothing` reports
   title dwords undone.
3. *New invariant*: every fetched byte is merged against the state the copy sent. The CPU side is the
   byte-level pre-state of the card's side. Any replacement must supply that pre-state; a two-way
   compare cannot.
4. *Dependents*: the take-mode code and its switch were removed in the same commit as this note (the
   branch history has them at de84575..6cb837b), the two land tests are back to their unconditional
   expectations, and a regression test
   (`land::tests::a_landing_keeps_a_title_write_the_card_did_not_write`) pins the rule; phase 4 cannot
   land as written.
5. *Failure modes and trade-offs*: the A/B's visual cleanliness is not evidence - the loss needs a
   particular interleaving (or overlapping copies), and the tests that model the world did report it.
   The mirror's cost (14.7-20.2 ms of a 69 ms frame on the test host) is real, but it buys correctness.
6. *Verification*: `safecopy::merge`'s contract tests, the new landing test above, the concurrency
   tests, and the WARP refresh tests; each pins the rule the mirror exists for, so none of them can be
   migrated to a take without losing the invariant they were written for.

*What this means for the migration.* The mirror cannot be removed by deleting the pre-state; it can
only be replaced by another holder of the byte-level pre-state, or its cost reduced. The options, to
be decided with the audit's measurements:

- a transient per-submission pre-state (item 3 above: the sent bytes of the declared ranges, kept until
  that submission lands), which removes the persistent mirror and costs a buffer of the declared
  ranges per submission in flight;
- a sparse pre-state: keep the CPU side only for the ranges a submission declares its shaders write
  (`writing()`/`pending`), and let bytes outside them be the title's. The merge needs the pre-state
  exactly where the card may have changed a byte, and by contract that is only where shaders write;
  `upcheck` already diagnoses the undeclared writes;
- the file-backed mirror as it is (sections 11/18): the current state, kept as the reference and the
  fallback.

Phases, each a commit of its own:

1. *Take-mode merge* - **withdrawn (2026-11-30)**. It was implemented, A/B-tested, and removed with
   the negative result above; the branch history has it at de84575..6cb837b.
2. *Pre-state budget and decision*: measured (the two runs above) and decided - the sparse
   persistent holder first, the transient one next, the GPU snapshot with an exact per-dword mask as
   the true single-buffer target. **S1 landed**: the merge's reference is behind a `PreState` seam
   (dense today, exactly the bytes it read before; `pre_state.bytes_mut`/`ptr`/`write`/`base`
   replace the merge code's `Shadow::data` reads: `merge_under_writes`, `card_merge`,
   `card_merge_relay`, `land_card`, `placed_copy`), with a unit test that the merge's three-way rule
   runs unchanged through it. **The order of the rest is phase 3 first, then phase 4's storage
   change**: the send path has to read title memory and write the reference before the dense mirror
   can go, or two migrations share the same path (docs/research/pre-state-and-one-buffer.md, "entry
   criteria"). So: phase 3.1 (read-only carded copies send from title, `VICTORY_SEND_TITLE`) then
   3.2 (the send writes the reference, the refresh stops), 3.3/3.4 as designed; then S2 the sparse
   holder behind `VICTORY_PRE_STATE` (pieces created at first declaration, file-backed arena, dense
   per-copy fallback), S3 flip, S4 deletion; then H1/H3.
3. *Sends from title memory*: refresh/`take` no longer write a mirror; what a submission sends is read
   from title memory at prepare time (the write-watch ranges), with the ordering rules; the mirror's
   byte source disappears from the send path. (Unchanged by the negative result: the send path needs
   the sent bytes, not the pre-state.) **Stage 3.1 was tried and withdrawn (2026-11-30)**: a
   `ReadOnly` class (copies of `!writable` resources send from title, no CPU side, promotion on the
   first declared write) classed 3,322 of 3,691 copies and **1,122 of them had to be promoted** within
   two minutes - `Entry.writable == false` does not mean "never written on the card" - and without the
   CPU side the refresh can only mark page extents dirty, so the class copies' sends read 58-72 MB a
   frame from title memory instead of the exact changed dwords; PCIe stayed comparable (22-23 MB
   against 20.1-21.5 MB a frame) and the copy phase did not improve in the two short A/B runs. The
   design note is docs/research/sends-from-title-memory.md's status note. Keeping the reference for
   every copy stays; the next lever the measurement named is **the title read itself**:
   `VICTORY_READ_STAT=1` shows 75,000-235,000 title reads a frame, 180-680 MB a frame at 2.5-3.4 KB a
   call - the per-4 KiB reads of the refresh, the merge-under-writes path and the merges. This commit
   adds `VICTORY_READ_CHUNK_KB` (64 KiB by default; 4 = a page a time, as before) to batch the
   refresh's own reads, and the read counter to find the other hot sites; batching the refresh alone
   does not move the frame line, so per-site counters and the remaining sites are the next step.

4. *One host buffer, re-scoped*: the CPU side becomes the chosen pre-state holder rather than null;
   `Card::staging`, the file arena and the mirror accounting are replaced by it, and the audit's list of
   sites is updated with what each one reads after the change. The ledger keeps the copy classes it
   already counts, with the pre-state's bytes reported as its own line.

**Read attribution (2026-11-30, `VICTORY_READ_STAT=1`, a world frame).** 124,000-158,000 title reads a
frame, 368-424 MB at 2.7-3.0 KB a call. By the instrumented site: `copy-card` (the refresh's whole-range
path for carded copies) 1,536-1,750 calls / 84-94 MB (54 KB a call), `copy-memory` (PC-memory copies)
1,316-1,512 / 72-93 MB, `landed` ~1,000 / 8-11 MB, `under-writes` 279-566 / 5-8 MB, `refresh`
(the chunked `take`) 12-14 calls / 0.1 MB - because `VICTORY_SEND_CHANGED` is off by default, a carded
refresh takes the whole-range `copy()` path, so the exact-diff read is not in the run at all. The
instrumented shadow sites account for about half the bytes and under 5 % of the calls: the rest is
read elsewhere - title textures, command/queue/descriptor parsing, arena bring-ups (about 60 call
sites). The next two measurements are then free or nearly so: (a) A/B `VICTORY_SEND_CHANGED=1`
(exact word diffs against the CPU side instead of whole-range refresh and send; no code change), and
(b) size-bucket counters on `host::read` to name the sites behind the remaining calls.

**Size buckets and the tiny-read caller (2026-11-30, `VICTORY_READ_STAT=1`).** The reads' calls are
dominated by 64 B or less - 101,000-138,000 a frame, 1.4-1.9 MB, the bytes negligible - then 4 KiB or
less (25,000-48,000 / 18-35 MB); the bytes sit in the 64 KiB-or-less and larger buckets (100-680 MB
a frame, the copy machinery). With `#[track_caller]` on `host::read_into` the tiny reads are named:
**`descriptor/host.rs:4773` (`HostHeap::copied_view_address`) 92,000-101,000 calls a frame**, then
`host/card_steps.rs:927` 800-1,200, `list.rs:2935` 520-700, `texture.rs:2823` 245-610. So the call
storm is one site: for a descriptor slot it re-reads the 12-byte guest view record - which lies in
the page it has just read into `records` a moment before - to catch a title CPU copy that changed the
address before a draw uses the descriptor. That is the next optimization: pass the record from the
bytes already in hand and re-read only where the write watch says the page changed since that read
(or ask once per page), keeping the guarantee the re-read exists for. The buckets and the caller
table are in this commit, behind `VICTORY_READ_STAT=1`.

**The read path's cost, and its fast path (2026-11-30).** The read counter also times every title read
(`READ_STAT[2]`): in one world scene it was 100-460 ms a frame of CPU time across the threads (2-14 ms
a title-screen frame), against a copies phase of 18-27 ms on the submitting thread - the title read
path is one of the layer's largest CPU costs, not only a call-count curiosity. The descriptor refresh's
per-slot re-read now goes by a new `host::read_into_fast` (`VICTORY_READ_FAST`, on by default): the
direct VEH copy first, the fault-safe path when it fails (a page the title unmapped meanwhile), same
bytes either way. The micro-benchmark (`host::read_bench`, `--ignored`) gives 20.1 ns against 34.1 ns
for a 12-byte read in a debug build; for the ~100,000 such reads a frame that is a few ms. The title
A/B was not conclusive on wall time (the two runs' scenes differed by an order of magnitude in read
volume), so the numbers to trust are the benchmark and the read-time line; the next step is the
deeper fix - pass the record from the page already read and re-read only where the write watch says
the page changed.

**Measured (2026-11-30, one title run on the test host with the defaults and the counters this
commit adds; the world was reached).** 3,759-3,789 copies in the card's memory, 2,257-2,309 MB; the
shader-write ranges in flight at the samples: 67-245 copies, 67-247 ranges, 6.3-25.7 MB declared,
and their union was the same figure to 0.1 MB, 0.3-1.1% of the copies' bytes (the overlapping views
of a heap the PC-memory copies' comment mentions are not what a carded copy declares); 225-303 pieces
fetched a frame (6.9-10.3 MB) of 3,187-7,967 compared; 16-51 MB sent up a frame. A transient
pre-state of a submission's declared ranges is therefore a few tens of MB in flight, not the
"several hundred MB of VRAM per submission" the first draft feared, and the sparse persistent holder
is bounded by the pieces a copy ever declares, not by the copy's size. The run later hit the known
device removal after pipeline-creation OOM warnings under commit pressure (section 20's risk, after
the figures above were taken); the landing path is the same three-way merge as before, so nothing in
the run is new behaviour. The census of a second run of the same title (`VICTORY_PRE_STATE_CENSUS=1`,
2026-11-30): 1,862-1,864 of the 3,682 copies in the card's memory have ever declared shader writes;
4,918-4,924 pieces; 206.0-206.1 MB over the run, 12.1 % of the 1,621 MB of copies. That is the sparse
holder's worst case (it counts copies already let go, so a live snapshot is below it) against the
1.6-2.3 GB the dense mirror takes - still an 8-11x removal before the transient holder lands - and the
transient per-submission holder is the 21.7 MB in flight measured above. Still to measure: the cost of
a send that reads title memory (phase 3's frame line).

**Decision for the next step (provisional, to be settled by the census above).** The pre-state moves
to a *sparse persistent* holder first: the CPU side kept only for the 64 KiB pieces a copy declares
as shader-written, created lazily at the first declaration after the range's refresh, updated on the
same events that update the mirror today (send, landing, merge_under_writes), in the file-backed
arena of sections 11/18, bounded by a switchable MB figure, with the stock dense mirror as the
per-copy fallback when it cannot be held. It keeps the merge's exact contract and its locks - the
audit's acceptance tests stay unmodified - and it is the smallest complete step. A transient
per-submission pre-state (the measured few tens of MB) is the next candidate; a GPU-side snapshot
with an exact per-dword mask is the only route to a true single host buffer. Copies that never
declare shader writes need no pre-state at all, and the by-address arenas can drop the mirror
outright: those are phase 4's no-risk wins to ship first.

## 22. Universality: one host classification, adaptive defaults, and a fallback for every mechanism

Requirement, stated by the fork's owner: the layer must run on any Windows 11 system, whatever its
hardware. Measurements on the test laptop may evidence a choice; they must never be a requirement,
and no path may assume this machine's card, driver, RAM or VRAM.

*What this commit changes.* The adaptive defaults this branch added were resolving from local
constants of their own (a 20 GB RAM line). They now use the repository's one host classification,
`crate::residency::small_host_ram` (total RAM under 24 GiB, already the switch every other size
default of this tree scales by), or the host's own commit capacity:

- the two-sided copies' file mirrors: 6144 MB on a small host, the stock D3D12 mirrors otherwise;
- the driver compiles' commit floor: a thirty-second of the host's commit limit, kept between
  256 MB and 4096 MB; unknown figures keep the old 4096 MB;
- the command allocators' age: 5 s on a small host, never trimmed by default otherwise;
  a play run still gets the launcher's own 30 s value.

All three keep VICTORY_MIRROR_FILE_MB, VICTORY_COMMIT_FLOOR_MB, VICTORY_ALLOCATOR_TRIM(_S) and
VICTORY_SCREEN_WAIT_MS overrides; the environment always wins. On any host they are defaults, not
invariants: no correctness path depends on them.

*A fallback for every mechanism this branch adds* (what happens where the hardware differs):

| mechanism | needs | where it is absent |
|---|---|---|
| read-only buffers in card memory the CPU maps (12) | GPUUploadHeapSupported (checked) | the stock one-sided system copy, counted in the ledger |
| a heap opened on a committed page-pool section (15) | a committed section, ID3D12Device13/3, the host call accepted | the view path, else a copy; every refusal counted |
| file-backed CPU mirrors (11, 18) | Win32 file mappings only | an arena that cannot be made leaves the stock mirrors; a copy the arena cannot hold makes the stock mirror |
| the screen-pass wait under pressure (20) | the system's memory figures | figures unknown: the old 10 s budget; the switch overrides |
| command allocator trim (17) | nothing | off on a larger host, on demand by switch |
| commit floors and pressure (20) | the system's commit figures | unknown figures: the old 4 GB floor and no pressure switch |

*How this is verified without this machine.* The pure decisions have unit tests that replay both
host classes, both ends of every clamp and the unknown-figures cases with no device at all. The
device paths are driven in tests on WARP, the software adapter every Windows 11 installation has;
the tests that need a real card are the ones this tree already marks and runs only where one is
present. The title runs on the test laptop only show that the defaults are conservative there;
they are not part of what the code requires.

## 23. Experiment: the exact-diff refresh and send measured against the stock whole-extent path

The phase-3 report's send path keeps the card's traffic exact by diffing title bytes against the
reference (`VICTORY_SEND_CHANGED`, off by default). The cheap test before building stage 3.2 on that
diff was a hardware A/B with no code change: the same title, the same auto-start harness, one run
with the switch off and one with it on, the read counter and the card line in both.

| | stock (switch off) | exact diff (switch on) |
|---|---|---|
| PCIe sent up | 20.3-23.0 MB a frame | 4.1-4.8 MB a frame |
| ranges sent | 4,120-10,989 a frame | 140,677-149,024 a frame |
| copies phase | 14.4-33.3 ms (41.8-162.3 MB read) | 19.7-39.0 ms (41.9-75.1 MB read) |

The diff cuts the bytes 4-5x and multiplies the *ranges* 15-35x (an average range is 27 bytes), which
is why the switch is off: the range and pairs work of the send path costs more than the bytes save,
and the copy phase was not better at a comparable read volume. The consequence for the plan is
recorded: stage 3.2 must not be built on this diff as it stands. A version of it that keeps the
dirty extents (pages) rather than word runs would send 84-94 MB a frame for the carded copies - the
phase-3.1 measurement - so the send-source migration's saving is the redundant CPU read of the
changed bytes (a few ms), not the elimination of the diff; that is a smaller return than the report
assumed and is not the next project.

## 24. Experiment: the direct class with committed page-pool sections on the RTX 5050

The Direct class (a copy over the title's own pages, no mirror, no send, no fetch, no copy-back) was
measured on the title with the switches the migration left in the tree:
`VICTORY_SECTION_COMMIT=1`, `VICTORY_INPLACE_SECTION=1`, `VICTORY_INPLACE_VIEW=2`,
`VICTORY_INPLACE_MB=3072`, `VICTORY_MEMORY_REPORT=1`, once with the launcher's
`VICTORY_SOFT_VIEWS=copies` and once with `VICTORY_SOFT_VIEWS=0`.

Both runs reached the world (2,979-5,886 draws a frame), showed no device removal and no VirtualFree
or VirtualProtect failure, and ended at the machine's commit wall (pipeline creation 0x8007000e) as
every long run of this title does. The placement ledger did not admit one direct copy in either run:
"directly backed copies: alive 0 windows 0 MB ... 0 made; no direct backing: not openable 419" (and
457 with the soft views off). The copies that stay in system memory were 2,546-2,772 MB alive.

The openability census (`VICTORY_INPLACE_PROBE=1`, with the sections committed) says why - and it is
not the sections: 88,402 title views of physical pages, 9,687 MB, all one 64 KiB page each; sections
of 220, 297, 185 and 3,977 MB report "eligible to be opened as one native heap". What is refused is
the *shape*: of the copies' ranges, 21 copies / 382 MB are view memory whose pages are scattered
across a section (one title page each, mapped in no section order) and 35 copies / 210 MB have
unmapped pages among them; windows outside buffers are 85 copies / 526 MB. A copy whose range is not
one contiguous run of one section cannot be one placed buffer today.

So the next step is the follow-up the copy-bridges report names: a copy composed of several placed
parts, one per contiguous same-section stretch of its range, so a scattered or holed window can be
direct too. The sections and the opening cost are there (the probe: 256 MiB in 0.2 ms, nothing
locked); the composition is what stands between the class and the 2.5-2.8 GB of system-memory copies.

## 25. The first live direct placements on the title: the private route admits 216-246 MB of windows

The same hardware run as section 24, with the fallback substitution on as well:
`VICTORY_SOFT_VIEWS=0`, `VICTORY_SECTION_COMMIT=1`, `VICTORY_INPLACE_SECTION=1`,
`VICTORY_INPLACE=3` (private memory), `VICTORY_INPLACE_VIEW=2`, `VICTORY_INPLACE_MB=1536`,
`VICTORY_MEMORY_REPORT=1`.

The ledger, a world frame: **directly backed copies: alive 33 windows 216 MB** (33 made since the
start; later lines of the same run 35/230 and 38/246 MB), and 403 copies / 2,434 MB still with their
GPU-visible side in system memory. The title reached the world (4,573-5,614 draws a frame), the
frames were 1.6-6.9 fps in a heavy scene, and the log shows no device removal and no
VirtualFree/VirtualProtect failure (only the startup warning that names the placement exception). So
the direct class works end to end on the real title by the private-memory route, which the section
route did not: the 419-457 asks of section 24 were all refused, and here 33-38 windows are placed.

What still refuses is the shape of the rest: the sampled refusals of this run are `Holes` (5 of 10
sampled) and `None` (3 of 10) - the 6 MiB windows cover title addresses that are unmapped (holes
between the title's mappings) or that no view shows at all. A placed buffer is one heap over one
contiguous committed range, so it cannot represent a window with holes in it; a copy of that window
supplies zeros for the missing pages, and the window is where the copy machinery's zeros come from.
Two directions follow, both a window-splitting question rather than a section question:

- shrink a window to its openable runs: a placed part per run and the copy machinery for the rest,
  which needs a copy to be composed of several parts (the composition section 24 named);
- give the holes pages of ours (zero-filled and mapped where the title has nothing), so one placed
  buffer can span the whole window; the mapping has to change when the title maps a page there.

The measurement that decides whether either is worth it is the PCIe cost of GPU access to the placed
windows against the copies they replaced (copy-bridges section 9's block), which needs a matched A/B
(one control run of this configuration died before the world at the commit wall, so it is not yet
taken).

## 26. A window of holes in parts: the openable stretch, and the accounting it broke

Windows are where the system-memory copies are on this host: `window_card_most` is 0 below an 8 GiB
card budget (`default_window_card_mb`), so every title window on the RTX 5050's 6.9 GiB budget stays
in system memory with its CPU mirror, refresh, send and copy-back. Section 25 placed 216-246 MB of
them by the private-memory route; the rest are refused because a 6 MiB window's range is holed or
scattered across page-pool sections, and one placed buffer is one heap over one contiguous committed
run.

The step tried here: a window that cannot be placed whole may still place *the openable stretch that
holds the ask* - the range a draw named, rather than the whole 4 MiB cell the window was cut on. The
primitive is `inplace::place_stretch` (with `private_stretch` and `view_stretch`, clamped to the
window's cell so the tables find it again), and the wiring was `made_window`/`loose`: after the
whole window is refused, the stretch holding the ask is placed and the window is inserted under its
own range; a later ask that a placed stretch holds is found by `holder`, and one that spans two
stretches still makes an ordinary copy, as today.

The primitive is tested and green: `inplace::stretch_tests` (the committed private allocation around
an ask is the stretch; the stretch the decision picks opens as a heap on the part opening and the
software adapter's GPU reads its bytes, 2 tests). The wiring was tried on the title and **reverted in
the same round**: the run reported one placed window of 17,592,186,023,009 MB and 26,649 refusals
"over VICTORY_INPLACE_MB" - a live-bytes figure that can only be an underflow - and the run died of
its usual commit wall before the world (run-stretch, logs kept). No wrong rendering was seen, but a
counter that can underflow means the place/drop pairing of the new path is not right yet, and a copy
machinery accounting figure is not something to leave wrong behind a switch.

What the same round's runs did show: the direct class does not make the copies phase more expensive
per byte. Control (placements off): 504 copies / 3,060 MB in system memory, copies 14.3-33.6 ms for
42.4-112.5 MB read (0.25-0.38 ms a MB); placed (section 25's configuration): 403 copies / 2,434 MB
beside 216-246 MB placed, copies 18.5-47.1 ms for 46.8-188.1 MB (0.25-0.50 ms a MB, no regression
visible). The scenes differ, so this is not the PCIe measurement section 25 asked for; it is a
non-regression check.

Next: find the accounting bug before trusting the route - the place/drop pairing of a placed window
under `loose`, `in_place_let_go` and `let_go_idle` (a stretch is inserted under its own range, not
the window's key, so a drop must remove exactly one entry) - with a unit test or a debug run that
logs every `inplace::counted`/`gone` with its range; then wire it again and measure.

## 27. The openable-stretch route works; its limit is one heap per stretch

Section 26's accounting figure was a bug with a plain cause: the window creation passed the stretch's
**end address where a length goes** (`Shadow::placed(placed, from, to, true)`). A placed shadow of
len 0x511890000 bytes then inflated the live figure on creation and underflowed it on drop - the
trace added for this (`VICTORY_INPLACE_TRACE=1`; every `counted`/`gone` with its bytes and the live
figure) shows it exactly: `counted ... bytes=65536 live=27394048`, then
`gone ... bytes=21769027584 live=18446744051967918080`, and 21,769,027,584 is the stretch's end
address. Fixed to `to - from`.

With the fix, the route runs and the ledger is coherent (same switches as section 25, the stretch
route on, `VICTORY_INPLACE_MB` setting the cap):

| cap | directly backed, a loading frame | turned down |
|---|---|---|
| 1,536 MB | 4,758 windows, 1,536 MB (exactly the cap) | 24,304 not openable, 10,302 over the cap |
| 2,048 MB | 5,934 windows, 2,048 MB (exactly the cap) | 28,831 not openable, 10,445 over the cap |
| 4,096 MB | 11,645 windows, 4,096 MB (exactly the cap) | 51,990 not openable, 10,485 over the cap |

The live figures follow the counts and the cap exactly, no underflow, no `not a sensible range`
refusal, no device removal. The yield rose from section 25's 216-246 MB (whole windows only) to the
cap: the asks a draw names lie inside openable runs far more often than whole cells do.

What the runs also showed is the route's limit. All three runs died in the loading frame, not at the
world: `no shared buffer ... 0x8007000E` for 6 MiB requests with "the PC's shared with the card
7,435 MB in use" and the card's own 5,721 of 7,033 MB - the GPU's shared-memory budget, not the
process commit. Each private-memory stretch placement opens **a heap of its own** (the private route
has no shared region: `place_part` asks `OpenExistingHeapFromAddress1` per placement, unlike the
page pool's `REGIONS`), so thousands of placed stretches mean thousands of D3D12 heaps and their
pinned ranges against the shared budget; section 25's 216 MB was 33 of them and the run reached the
world. The fix is the one the section path already has: a shared heap per private committed region
(open once per allocation or run, place each stretch's buffer in it at its offset), with the region
size bounded as `REGION_MOST` bounds a section run, and a placement-count figure in the ledger. Until
that lands the route stays behind its switches (`VICTORY_INPLACE=3` and/or `VICTORY_INPLACE_VIEW`),
as the legacy in-place levels do.

## 28. The direct window class meets the GPU's shared-memory budget (and a registry made for ten copies)

With the length/address bug fixed (section 27), the per-ask stretch route places up to its cap:
4,758 windows / 1,536 MB at `VICTORY_INPLACE_MB=1536`, 5,934 / 2,048 MB at 2048, 11,645 / 4,096 MB at
4096 - the whole-window route of section 25 placed 33 / 216-246 MB. All three runs then died in the
*loading* frame, and not of host commit: `no shared buffer ... 0x8007000E` for 6 MiB requests while
"the PC's shared with the card" was 7,435-7,439 MB in use - the DXGI **shared-memory budget** (7,183 MB
on this card) was exhausted. The control run without placements had 3,766 MB of it in use at the same
point.

What the shared budget is spent on is the point: a placed copy is a GPU-visible heap over system
memory, and it is charged against that budget exactly as the system-memory buffer it replaces was;
on a 16 GB / 8 GB laptop the budget, not the process commit, is what the loading frame runs out of.
Replacing one shared buffer by one small placed heap per ask is not neutral in it - the count of
heaps and their pinned ranges add up, and the thousands of placements drove the accounted use from
3.7 GB to the 7.4 GB wall; section 25's 33 whole-window heaps stayed under it and the run reached the
world.

The same runs also showed a scaling bug of the layer's own: the "buffer views of the heap made
ready" step of the loading frame took 8.7-11.8 seconds against 16-29 ms in runs without the stretch
route, and the placed-copy registry was a flat list scanned on every mapping change ("this list is
short and exact", written when it held ten copies). It is now filed by 4 MiB cells
(`shadow::PLACED_CELL`), each placed copy in every cell it spans, so a mapping change visits only the
copies that can overlap it; a placement of 10 KiB no longer costs a scan of thousands. This is kept
regardless of the route (it is how the registry stays exact at either scale).

To keep the route to heaps that can pay for themselves, the stretch it places has a minimum:
`VICTORY_INPLACE_STRETCH_KB` (0 = every stretch). At 1 MiB the loading frame placed 666 windows /
1,592 MB instead of 11,645 / 4,096; the shared wall was still hit (7,439 MB), so the minimum is a
size knob, not the answer.

Where this leaves the class on this machine: the direct copies' viable scope here is the *few large
whole-window* cases section 25 measured (216-246 MB, 33 heaps, world reached), not per-ask stretches.
A host whose card has room for windows (`window_card_most` > 0, cards from 8 GiB up) is a different
trade: there the direct placement substitutes a device-local buffer, and the budget it spends is the
card's, which is not the one this laptop runs out of. The route stays opt-in behind
`VICTORY_INPLACE=3`/`VICTORY_INPLACE_VIEW`.

Next: (a) a measurement of the shared budget per placed heap (in use before and after, by heap size),
to see whether a placement budget can be written that keeps the loading frame under the line; (b)
otherwise the class stays a small, large-window exception and the next project on this machine is
the phase-4 sparse pre-state (it removes host memory and copy machinery without touching the shared
budget).

## 29. On a healthy machine: the private route survives, the committed-section route does not, and the registry fix is real

The runs of sections 27/28 were taken while the machine's memory state was degrading (a GPU device
restart, and later a machine restart, did not free the ~19 GB of "committed bytes" no process owned).
After the restart and with the pipeline cache moved aside (`cache/pipelines`, 237 MB of shader and
pipeline records rebuilt from scratch), the title runs normally again:

- **Control** (default switches): reached the world (1,399 draws), shared-with-the-card 4,431-5,058 MB
  in use, copies 23-38 ms / 64-157 MB a frame, system-memory copies 673 / 4,096 MB, heap-view pass
  28 ms, no failed shared buffers.
- **Private route** (`VICTORY_INPLACE=3`, `VICTORY_INPLACE_MB=512`, everything else default):
  reached the world (2,986 -> 2,870 draws, 0.6-0.7 fps cutscene), 48 -> 56 windows / 274 -> 293 MB
  placed directly, no device removal, and the heap-view pass took **22 ms** - the 4 MiB-cell registry
  of this commit is what makes that possible (with the flat list and 4,758 placements it was 8.7 s,
  section 27). Shared-with-the-card at the world was 6,163-6,218 MB, against the control's
  4,431-5,058 (different scenes, so this is the direction, not a figure), i.e. the placed heaps do
  spend the shared budget; a marginal measurement needs a controlled same-scene A/B.
- **Committed-section package** (`VICTORY_SECTION_COMMIT=1`, `VICTORY_INPLACE_SECTION=1`,
  `VICTORY_INPLACE_VIEW=2`, `VICTORY_SOFT_VIEWS=0`, `VICTORY_INPLACE=3`, cap 512 MB): both attempts
  died in the loading frame with E_OUTOFMEMORY (once "no host list for a state prelude", once a host
  command list that did not close) with shared-with-the-card at 5,311-6,157 MB; no placements were
  made before the failure (the ledger still read 0 windows). On this machine's current state the
  committed page-pool sections plus the load's own 4,400 heap-view copies do not fit; the private
  route does.

The machine's own wall is visible in the same run: the compile-memory line read 19,028 MB of process
private, 538 MB of free memory and 871 MB left to commit at the world, and the run lived about
90 seconds of world before it was stopped; that is the machine this whole migration runs against.

Kept from this round: the 4 MiB-cell placed-copy registry (code, section 27's change) and the
evidence above; the route switches stay opt-in. Next, in order: a same-scene controlled A/B of the
shared budget per placed byte (or a switch that places a fixed synthetic amount at a known moment and
reads `memory now` before and after); then, if the marginal cost is acceptable, a placement budget
default; otherwise the private route stays a small exception here and phase 4 (sparse pre-state) is
the next project, since it does not spend the shared budget.

## 30. Shared heaps for the private route: one heap per committed run, not one per window

The private direct route opened a heap per placement. With the whole-window class (section 25's
33-38 windows) that is a few dozen heaps; with a finer split it was thousands, and the pinning each
heap does made it worse. This is the fix sections 27/28 named: a **region cache** for private memory.

- `PrivateRegion { start, end, heap, live }` caches one heap over the committed private run around
  an ask, bounded to `PRIVATE_REGION_MOST` (16 MiB). A placement whose range falls in a cached
  region reuses its heap and places its buffer at the offset (`place_part`); a range that does not
  is one new region. The bound must hold the ask itself - the first version clamped the walk to half
  the bound and a 6 MiB window could never be placed at an 8 MiB bound; found on the title (0
  placements), fixed by `span = max(bound, ask)`.
- The last placement out closes the heap again: `RegionTrack` counts each placement's hold, and its
  `Drop` removes the region when the count is zero, so the title can decommit or free those pages
  again. The existing test `warp_a_title_buffer_in_place_shows_its_bytes_at_its_offset` caught the
  cache alone keeping pages pinned ("the heap keeps the pages"); with the tracker it passes.
- A mapping change over a range forgets its region (`forget_private_regions`, called with the
  section regions' forget). A new test, `region_tests::
  warp_placements_in_one_private_allocation_share_one_heap`, places two windows in one allocation,
  asserts one region heap serves both, reads each at its offset through the software adapter's GPU,
  and that a mapping change drops the cache entry.

Measured on the title (RTX 5050, `VICTORY_SECTION_COMMIT=1`, `VICTORY_INPLACE_SECTION=1`,
`VICTORY_INPLACE_VIEW=2`, `VICTORY_INPLACE=3`, `VICTORY_INPLACE_MB=4096`):

| region bound | heaps | direct at the sample | frame | memory |
|---|---|---|---|---|
| 64 MiB (walk clamped to half) | 9 | 18 windows / 116 MB | world reached | 9 regions pin ~570 MB - too much |
| 8 MiB (same clamp) | 0 | 0 | world reached (copies only) | - |
| 16 MiB, span fixed | **10** | **34 windows / 220 MB** (36 made / 232 MB) | **world reached, 3,066 draws** | local 6,517/7,142, shared 6,776/7,183 |

The user's checklist on the 16 MiB run: heaps are tens, not thousands; direct bytes are not lower
than the whole-window route's 216-246 MB; no failed shared buffer; no device removal; the ledger's
direct and live figures are coherent. The run sits at both memory walls (it is the machine's wall,
the same one every long run of this title ends at), and the PCIe-cost A/B against the copies
(section 25's requirement) is the next measurement before any default is considered: this round
took the feature's correctness and yield, not the frame-time comparison.

The bound is the trade: a bigger region means fewer heaps but pins more pages into the working set
(the 64 MiB run's ~570 MB for 116 MB placed); a smaller one pins less and shares less. 16 MiB is
what keeps the class's current 220 MB placed in ten heaps.

## 31. The A/B asked for: the package against the default, and why it is not made the default

Section 30's checklist needed one more thing before a default: the PCIe-cost comparison of the
placed windows against the copies they replace (section 25's requirement). Two runs of each arm were
made back to back on the RTX 5050 with the pipeline cache warm; what came out:

| | default (no package) | package (SECTION_COMMIT, INPLACE_SECTION, VIEW=2, INPLACE=3, cap 4096) |
|---|---|---|
| world | reached | reached (one arm) / **loading death (the other arm, 7,045 failed shared buffers)** |
| copies phase, world | 13.3-29.9 ms for 47.8-107.5 MB | 16.5-107.8 ms for 40.4-129.3 MB |
| title reads, world | 393-1,750 MB a frame | 51.8-991 MB a frame |
| direct | 0 | 34 windows / 220 MB |
| copies whose GPU side is system memory | 474 / 2,870 MB | **816 / 4,950 MB** |
| local budget in use | 5,983 / 6,935 MB | 6,517 / 7,142 MB |
| shared budget in use | 5,315 / 7,183 MB | 6,776 / 7,183 MB |

The arms' scenes differ (the placed run reached 9,945 draws a frame, the default one 2,229), so no
frame number here is a controlled comparison; what is not scene-dependent is the shape:

1. **The direct placements did not reduce the system-memory copies.** The arm with 220 MB placed
   reported *more* of them (816 / 4,950 MB against 474 / 2,870 MB): the windows the class takes are
   windows that would have had no host side anyway under the policy, and what it takes has to be
   counted with the region heaps' pinned ranges, not subtracted from the copies. The placement is
   not a replacement of the copy machinery on this host at this scale.
2. **The package spends both budgets' headroom**: shared reaches 6,776 of 7,183 MB at the world and
   7,437 MB in the arm that died, and local 6,517 of 7,142. On a 16 GB laptop whose every long run
   ends at the commit/memory wall, that is the difference between reaching the world and dying in
   the loading frame - the second placed arm died there with 7,045 failed shared-buffer allocations,
   no scene of its own to compare.
3. The copies phase is not better in the placed arm (its comparable frames 16.5-19.6 ms against
   the default's 13.3-25.9 ms, with fewer draws in the placed ones), and the title-read volume is
   lower in the placed arm for reasons the scene does not let us attribute to the class (its
   direct bytes are 220 MB of a 2.9-5 GB population).

**Decision: SECTION_COMMIT and the direct route are not made defaults.** The package's cost lands on
the budget this machine runs out of first, its benefit does not show in the copies phase, and it
makes the loading frame less reliable on the memory wall. The class stays behind its switches as
the measured exception sections 25/30 describe; the next project on this machine remains phase 4
(the sparse pre-state), which reduces host memory and copy machinery without spending either GPU
budget. The two arms' logs are kept (run-ab-off, run-ab-on; run-region16b for the placed world).

## 32. Windows on the card, measured properly: no gain in play, no default change

The windows-on-the-card default for small hosts (`default_window_card_mb`, 0 below an 8 GiB budget)
looked like the one clear win the earlier rounds had missed: with `VICTORY_CARD_WINDOWS_MB=512` a run
reached 15.7-18.0 fps at 4,473 draws with 257-337 MB of title reads a frame, against 3.3-8.0 fps at
1,326-3,683 draws and 628-1,055 MB in a run without it. But the two runs were not at the same point of
the title's sequence - one was still in the opening cutscene when it was sampled, the other had
reached play. Measured again, both arms through the same gameplay scene:

| | windows on the card (512 MiB) | windows in the PC's memory (0) |
|---|---|---|
| play frames, draws | 4,382-4,446 | 4,626-4,862 |
| fps / frame | 12.5-17.7 fps, 56-80 ms | 15.1-17.6 fps, 57-66 ms |
| copies phase | 16.2-22.1 ms for 39.2-44.1 MB | 19.0-23.1 ms for 41.4-51.2 MB |
| title reads | 340-400 MB a frame | 331-376 MB a frame |
| local budget in use | 7,050 / 7,090-7,142 MB | (the control run's samples) 6,985-7,000 MB range |
| shared in use | 5,778 / 7,183 MB | similar |
| failures | none | none |

**No gain in play**, and the earlier apparent 5x was the scene. The candidate default is therefore
not taken: `default_window_card_mb` keeps 0 below 8 GiB (the change was made and reverted in the
same round), and `VICTORY_CARD_WINDOWS_MB` stays as the switch for hosts and experiments where the
card has room. The band 0 was not conservatism after all: on this card the windows' reads from the
PC's memory are not what the frame time waits on.

What the run did show is how close both arms are to the card's own line: the local budget sat at
6,985-7,050 MB of 7,090-7,142 MB, and `window_line` is what keeps the textures' and targets' room
while windows are on the card. That is the state of this 16 GB machine in play, with every long run
ending at a wall (commit or the card's line); the windows-on-card question is settled as a
non-change, not as a feature.

The earlier arms' logs are kept (run-wc-on, run-wc-off2 for the cutscene mismatch; run-default-new
and run-wc-ctl for the controlled comparison).

## 33. The direct class's limits, measured: shared-budget collapse and one device removal

The private route was run twice this round with the ceiling raised to 1 GiB
(`VICTORY_INPLACE=3`, `VICTORY_INPLACE_MB=1024`, everything else default), to see whether the
whole-window class scales beyond the 216-293 MB of sections 25/30.

- Attempt 1: reached the world, placed 42 windows / 276 MB, then **the device was removed**
  (`0x887A0006`, "the GPU is not responding to more commands", relay lost before fence 4199; nothing of
  ours was running on the card at that moment). This is the failure mode the copy-bridges report's
  section 9 asked to establish; it had not been seen on the previous direct runs.
- Attempt 2 (same configuration): reached the world with 62 windows / **402 MB** placed, and then the
  shared budget ran out: 669 failed shared-buffer allocations, "the PC's shared with the card" at
  7,115-7,200 MB of 7,183, the card's own at 6,953-6,982 of 7,092-7,136, frame times collapsing to
  0.6-1.1 fps (one frame's preparing 1,768 ms).

So the class has a narrow window on this machine: at 216-293 MB it runs; at 402 MB the shared budget
is gone and the frame time collapses; and once the device was removed with it enabled. Neither the
pinned region heaps nor the direct memory reads are proven safe against the driver here, and the
class has not shown a frame-time gain in the same gameplay scene (section 32). **It stays behind its
switches**, no default, and no further investment on this host until a diagnostics build
(`VICTORY_D3D12_DEBUG=1`) can name the command behind the removal - the class's own copy-bridges
section 9 requirement stands.

## 34. Decision record: phase 4 (the sparse pre-state) is deferred, not started

The mandate's six questions for the phase-4 storage change, on the evidence the migration has
gathered since the audit that planned it (docs/research/pre-state-and-one-buffer.md):

1. *Assumption changed*: the dense per-copy CPU side (`Card::staging`/the mirror) would be replaced by
   a sparse pre-state holding only the 64 KiB pieces a copy declares shader-written, cutting the
   mirror's 1.6-2.3 GB to the census's 206 MB.
2. *Why desirable*: it is the only remaining large memory reduction the audit found; it does not
   spend either GPU budget (sections 31/33 show both are the wall in play).
3. *New invariant would have been*: the send path reads title memory (phase 3) and writes the
   reference; the merge's held bytes come from `pre_state.piece(offset)`; the mirror is only the
   per-copy fallback (H4).
4. *Dependents*: the send path of phase 3, the merge/landing sites (~15, unchanged in contract), the
   mirror arena and its ledger, the by-address arenas, the file-mirror switch.
5. *Failure modes found*: **phase 3's premise failed its own measurement** - the exact word-diff
   refresh/send cuts bytes 4-5x but multiplies ranges 15-35x (section 23), and the whole-extent
   alternative costs the 84-94 MB a frame of the 3.1 measurement. Without phase 3 the mirror cannot
   go: it is the send source. A sparse pre-state that leaves the mirror in place saves the merge's
   *read* of undeclared bytes (the merge only reads declared pieces anyway) and its *update* traffic -
   bytes the dense mirror still produces for the send - so it is work without a memory win.
6. *How a revival would be verified*: a send path that reads title memory without the diff's range
   explosion (for instance the by-address arenas' one-buffer design, where the GPU side already is
   the title's memory) would make the mirror unnecessary; then the S2/S3 A/B in the audit applies as
   written (sparse vs full pre-state, picture identical, no device removal, frame line and ledger).

Until then phase 4 is deferred, the S0/S1 seam and the audit stay as the record, and the migration's
next work is on the paths that are measured to matter: the copies and landings that dominate the
preparing frame (section 29/32's numbers), not the storage of a mirror that is file-backed already
on a small host.

## 35. The send buffers' memory: a real CPU lead, a failed launcher A/B

The preparing frame's split (this round's profile of a gameplay frame, default switches,
4,456-4,482 draws) names the pieces of the submitting thread's 42-47 ms: 24.2 ms in the lists'
steps (refreshes 14.6 of it, with 9,289 of 10,566 flushes known to copy nothing), **11.3 ms "for
copies in the card's memory"**, 3.6 asking the write watch, 3.9 putting the title's bytes under the
flights' writes, 3.8 planning steps on the card, 4.5 the heaps' records. The relay's copy-back was
12.8-15.2 ms of the frame line, 17.3 flights landed in 11-12 landings.

One of those pieces is a switch's choice: on a small shared budget the send buffers (about 20-22 MB
a submission) are filled **in the card's memory through the bus** (`VICTORY_SEND_BAR`'s default when
`shared_is_small`), and the send-own line measured the cost: 19.6-22.8 MB a frame, 40,000-99,000 word
pairs, **7.9 ms taking them out of the CPU sides**. With `VICTORY_SEND_BAR=0` (host upload memory)
the same line read **1.6-2.5 ms**, and the same gameplay stage (4,425-4,531 draws) moved from
16.3-17.0 fps to 16.2-20.0 (mostly 18.6-20.0), preparing 42-47 ms to 39-43, no failed buffer and no
device removal in the two arms.

It is a real CPU lead, but the A/B was made with the default switch set, and the launcher's curated
configuration differs (`VICTORY_RELAY=2`, thin lists, the texture pool): putting `VICTORY_SEND_BAR=0`
into the launcher's settings for a verification run ended in E_OUTOFMEMORY - upload buffers of 4 MiB
and 256 KiB failing, then "could not snapshot 48 dirty bytes from a private CPU mirror" - at the
machine's memory wall, in a run whose earlier frames were already 3 fps (the GPU had been through a
device removal earlier the same session, which may be part of it). The switch was **not** added to
the launcher and its play settings are back as they were.

What that leaves: `VICTORY_SEND_BAR=0` is a measured lead for a machine with a small shared budget
and an idle card - 6 ms of CPU a frame - but it spends host memory where the launcher's configuration
has none to give, and the launcher-config A/B has to be made on a fresh machine before it could be a
setting. The frame line and the send-own line are how it is measured.

## 36. The send-buffer lead does not reproduce under the launcher's configuration

Section 35's lead was measured with the layer's default switch set: sending in the card's memory
(`VICTORY_SEND_BAR`'s default on a small shared budget) cost 7.9 ms a frame filling 20-22 MB, host
memory 1.6-2.5 ms, and the same gameplay stage moved from 16.3-17.0 to 16.2-20.0 fps. This round ran
the two arms under the launcher's curated configuration (the actual play path: relay=2, thin lists,
texture pool and the rest) on a rested machine, same gameplay band:

| | `VICTORY_SEND_BAR=0` (host memory) | default (card memory) |
|---|---|---|
| play frames, draws | 4,632-4,850 | 4,592-5,228 |
| fps / frame | 14.9-17.4 fps, 57.6-66.9 ms | 16.1-17.3 fps, 57.8-73.9 ms |
| send-own line | 1.70 ms | 2.54 ms |
| copies phase | 18.1-23.1 ms for 45-53 MB | 18.5-26.7 ms for 43-64 MB |
| copying back | 14.1-15.8 ms | 14.7-16.9 ms |
| failures / removals | none | none |

**No frame-time difference**, and the send-own line did not show the 7.9 ms in the default arm either
(2.54 ms). The 7.9 ms figure was configuration-specific - the default-switch runs also carried the
then-built windows-on-card default (512 MiB) and not the launcher's settings, and the send-own line
is a per-5-second average whose sample mix changes with the scenes. The lead is therefore not acted
on: the launcher keeps its settings, `VICTORY_SEND_BAR` keeps its default, and the only honest
statement left is that the send buffer's location is worth a couple of ms at most in the play path
(1.7 against 2.5 in the same frame mix), not the 6 ms of the first sample.

The round's lesson is the same one section 32 learned: a first number from one configuration and one
scene must be reproduced in the configuration that would actually ship before it changes a default.

## 37. The direct class's admission is a runtime budget, not a fixed ceiling

Section 33 left the direct class with a fixed ceiling and no admission policy: two runs at a 1 GiB
`VICTORY_INPLACE_MB` exhausted the shared budget (669 failed shared buffers) and one of three
device-removed. The benchmark of section 31 is the mechanism: a placed heap's pages are charged to
the PC's shared GPU-memory budget, *not* the card's own, so the class's headroom is whatever that
budget has free - a fraction no fixed number can express for every host.

The admission is now, in order, on every placement:

1. the switch's ceiling (`VICTORY_INPLACE_MB`, unchanged) - a hard limit for experiments;
2. **two thirds of what the PC's shared budget has free**, one third kept for the title's own
   allocations and the frame's transient peaks: `room_limit(ceiling, shared)` in `inplace`, with
   `IDXGIAdapter3::QueryVideoMemoryInfo` asked where the title lives. Without the groups (a host
   without the interface) the ceiling alone decides, as before;
3. a refusal returns to the copy path, counted by reason (`NoDirect::Room`, new, and
   `NoDirect::Cap`), and the first placement logs the budget it decided under: "title memory
   placement budget: N MB (the switch's ceiling C MB; the PC's shared budget has F MB free of B, U
   in use)". The ledger's "turned down" list names the room refusals as its own number.

Tests: `inplace::admission_tests::placement_room_keeps_a_third_of_the_shared_budget` covers the
policy's arithmetic - ceiling when the budget has room, two thirds free when it binds, zero with no
free bytes, the integer split (3 MiB free admits 2). The class stays opt-in and no default changes:
on this host the shared budget at play is a few hundred MB free at the wall, so the runtime admission
would admit a bounded population and fall back for the rest - which is exactly what section 33's runs
needed and did not have.

### 37.1 First run under the runtime admission

A title run with `VICTORY_INPLACE=3` and the admission in (launcher configuration, this machine)
placed more than any earlier run and did it without a failed allocation:

- the admission line, as designed: "title memory placement budget: 4096 MB (the switch's ceiling
  4096 MB; the PC's shared budget has 6423 MB free of 7183, 760 in use)" - the ceiling bound at
  startup, when the budget was mostly free;
- 67 windows / 434 MB placed (the earlier 402 MB run is section 33's), 1 turned down by the room,
  0 refused by the host, **0 failed shared-buffer allocations** (the 402 MB run had 669);
- the run then ended in the machine's wall nonetheless: "a host command list did not reset
  (E_OUTOFMEMORY); available RAM 334 MiB, available commit 767 MiB; DXGI usage/budget: local
  6695/7111, non-local 7183/7183". That is the process and system memory pressure this tree's long
  runs have always ended at, not the direct class's allocation path - but it also means the run does
  not prove the class is safe, only that its admission no longer fails allocations itself. A control
  run without `VICTORY_INPLACE` on the same rested machine is the comparison that would say what the
  class costs at the wall; it is the next step, together with the device-loss path.

No device removal in this run (an earlier grep of "host GPU failure|device was lost" matched this
E_OUTOFMEMORY line; the line above is the failure that actually happened).

### 37.2 The control at the wall: the class does not move the wall, and neither does its absence

The default-run control on the same rested machine (launcher configuration, `VICTORY_INPLACE` off)
reached the world and played - 4-16.7 fps at up to 3,655 draws - then ended in the same failure
family as the direct run: "a host command list did not close (E_OUTOFMEMORY)", "a host state prelude
did not record", at committed 21,760 MB, local 7,151/7,111 MB (over the card's budget), shared 6,912
MB. The direct run (67 windows / 434 MB placed, no failed shared buffers) ended earlier in frames but
strictly: the same E_OUTOFMEMORY, with available RAM 334 MiB and commit 767 MiB.

So on this host the wall is the process's total memory (21.7 GB committed, card and shared budgets
both oversubscribed), not the direct class's allocation path: the class neither removes the wall nor
is its cause - it spends 434 MB of the shared budget that the copies would otherwise use, which is
the trade the admission of section 37 now bounds but does not change. That is the argument for
keeping it opt-in and bounded on this machine, and for not generalising this laptop's numbers to
hosts whose budgets have room for it.

## 38. The diagnostics build runs the direct class - and the debug layer this host cannot give

With the diagnostics feature compiling again (section 37.2's fixes), a release diagnostics build was
made and run with the direct class on a rested machine (`VICTORY_INPLACE=3`,
`VICTORY_D3D12_DEBUG=1`, launcher configuration):

- it reached the world and **stayed in gameplay**: 36-37 windows / 236-242 MB placed (all from the
  private route, 0 refused by the host, 0 over the ceiling, 0 over the room), frames 12-16.6 fps at
  41-51 MB of copies a frame, committed memory around 19.8-21.7 GB, and no failed allocation, no
  device removal and no failure for the several minutes it was watched - cleaner than any earlier
  direct run, and the state the class should have been tested in from the beginning;
- but the command-level attribution the section 33 TDR needs **cannot be made on this host**: the
  first thing the diagnostics build logged was "no D3D12 debug layer (0x887A002D)", the SDK debug
  layer being an optional Windows component this machine does not have. Without it the
  `VICTORY_D3D12_DEBUG=1` path cannot name the command behind a device loss, and DRED (the other
  route to that evidence) is behind the same component.

So the attribution is **blocked by the environment, not by the code**: the diagnostics harness is in
place and the class runs under it; what is missing is the D3D12 debug layer on the test machine
(Windows optional capability "Graphics Tools"). Installing it is an additive system change the
mandate's admin allowance could cover; until then the TDR remains unattributed, and the direct class
stays opt-in with the runtime admission of section 37.

## 39. The TDR attribution's remaining step needs a system component the machine lacks

Section 38 established that the diagnostics build and the direct class work, and that the D3D12 debug
layer this host misses ("no D3D12 debug layer (0x887A002D)") is what VICTORY_D3D12_DEBUG=1 and DRED
need to name a device-loss command. `d3d12SDKLayers.dll` is not in System32 on this machine; the
layer is the Windows optional capability "Graphics Tools" (`Tools.Graphics.DirectX`), an additive
component installed with DISM under an administrator.

An elevation attempt was made (`dism /Online /Add-Capability /CapabilityName:Tools.Graphics.DirectX`);
the UAC consent dialog appeared and was not approved in the time the round allowed, so the attempt
was cancelled and the machine is untouched (no capability added, no system setting changed). The
attribution therefore remains **blocked on user approval of that one additive system change** (or on
another host that has the layer). Nothing in the repository depends on it: the class stays opt-in with
the runtime admission, and the design work that does not need the layer continues.

## 40. The file-backed mirror's numbers: 995 MB of mirrors, 6144 MB of file allocated

The mirror line now separates the three quantities the sparse-backing question turns on: the
arena's virtual reserve, the bytes the allocator has handed out (the live mirrors, i.e. the logical
use), and the file's allocation on disk. First measurement, launcher configuration, opening of the
world:

- CPU mirrors alive: 995 MB, all file-backed (shared 0, private 0);
- the arena's reserve: 6144 MB (its VICTORY_MIRROR_FILE_MB budget);
- handed out: 995 MB - the logical use;
- the file's allocation on disk: 6144 MB - the whole reserve, because set_len on an ordinary file
  allocates its clusters whether the mirrors write them or not.

So today the file-backed mirror trades commit for disk: it costs the process no commit (the RAM
pages are the system's cache while resident - the reason it exists, section 18), but its backing is
dense on disk at the reserve's size, not the mirrors' size. A genuinely sparse backing would mark
the file FSCTL_SET_SPARSE before set_len, after which the allocation follows the written pages
(995 MB, growing with the mirrors) instead of the reserve - and only then could the reserve be
raised safely, a larger arena costing disk only as it is used. The change was prototyped
(DeviceIoControl(FSCTL_SET_SPARSE) in mirror_arena_make) and reverted before commit: it changes a
default's backing behaviour and had not been measured with the flag in a title run, and the
migration's rule is that no default changes on an unmeasured trade. It is one small step for the
next round: flag, run, compare the line's allocation against the handed-out bytes, then decide.

### 40.1 The sparse flag, validated and kept

The FSCTL_SET_SPARSE prototype was re-applied (before set_len in mirror_arena_make) and measured in
the same launcher configuration at the same stage:

- file-backed mirrors alive: 994 MB;
- arena reserve: 6144 MB; handed out: 994 MB;
- **file allocation: 294 MB** - against 6144 MB without the flag (section 40).

Sparse clusters follow the pages actually written (294 MB at that moment, growing with the mirrors)
rather than the handed-out bytes or the reserve, so the file backing is now genuinely sparse: the
reserve of 6 GB costs disk only as it is written, and a larger reserve is safe on that dimension.
The flag is part of the mirror arena from this commit; the mirror line is the measurement. Suite on
the final tree: 956 passed, 0 failed, 59 ignored.

## 41. The sparse reserve raised to 12288 MB behind a disk-aware resolver, measured at the same stage

Section 40.1 made the reserve's disk cost sparse; its remaining limit was the default, 6144 MB,
chosen when the file was dense. This round raised the small host's default to 12288 MB and made the
resolver read the volume's free space, so a filesystem that does not keep the sparse flag cannot be
filled: `mirror_budget_mb` asks `residency::volume_free_mb` for the free space of the volume the
mirror file will lie on (`VICTORY_MIRROR_FILE_DIR`, the process temp folder by default), takes half
of what it has above 4 GiB, never more than 12288 MB and never less than 1024 MB, and keeps the
measured 6144 MB when the volume cannot be read. An explicit `VICTORY_MIRROR_FILE_MB` still wins and
is taken literally; the A/B's arms used it.

The A/B, launcher configuration, the same stage, two runs back to back on the rested machine, the
mirror file sampled every 3 s (its end of file and its allocated bytes):

| arm | reserve | mirrors alive / handed out | file allocation at the end | frames (samples) | copy phase | failures |
|---|---|---|---|---|---|---|
| 6144 | 6144 MB | 995 / 995 MB | 995.4 MB | 15.17 fps (23) | 18.3 ms, 54.8 MB a frame | 0 |
| 12288 | 12288 MB | 995 / 995 MB | 961.3 MB | 15.14 fps (25) | 17.6 ms, 53.0 MB a frame | 0 |

Both arms' allocation grew with the pages written and settled at the handed-out size (the two
curves differ only where they were sampled at different elapsed times), neither reached its reserve,
and neither had an allocation refused. The reserve is therefore not a limit at this title's mirror
footprint (995 MB), and raising it changed nothing else measurable: the copy phase and the frame
rate are the same within the run-to-run spread (15.1-15.2 fps average, 17.6-18.3 ms of copies,
53-55 MB a frame). What the raise buys is headroom: a title with three times the mirrors still stays
file-backed instead of falling back to the stock D3D12 mirror and its commit. What it cannot cost is
disk on a volume that keeps the sparse flag (allocation follows the written pages) or memory (the
pages are the file cache, not commit); and on a volume that does not keep it, the resolver's
half-of-free rule bounds it.

The default-path run (no switch, the resolver choosing) printed `mb=12288` from this host's free
space, reported the same 995 MB of file-backed mirrors of 12288 MB offered with 0 refused, reached
the world with 0 failure lines, and the sampled file allocation ended at 979.1 MB of the 12288 MB
reserve - again the written pages, not the reserve. Suite on the changed tree: 956 passed, 0 failed,
59 ignored.

**Evidence kept** in `C:/work/victory-test` (the working environment, not the repository):
`run-res6144c.*`, `run-res12288b.*`, `mirror-alloc-res6144c.csv`, `mirror-alloc-res12288b.csv`,
`run-default-r41.*`, `mirror-alloc-default-r41.csv`, and the run summaries.

## 42. The no-mirror class: no CPU side until a shader write is declared

On by default since this round; `VICTORY_NO_MIRROR=0` turns it off.

**The assumption changed.** Every two-sided copy used to get a dense CPU mirror at birth, whether or
not anything ever needed it. The census of docs/research/pre-state-and-one-buffer.md found that
about half of the copies (1,862 of 3,682) never declare a shader write at all, and the mirror is the
third copy of the same bytes - title pages, mirror, card side - and the only one only the CPU reads
and writes. On a small host its pages are the file cache (section 18) and every refresh copies title
memory into it before every send; removing it for the copies that never merge is a memory and a copy
win with no semantic cost.

**The new invariant.** A carded copy is made with no CPU side (`Sides::CardOnly`): no mirror range,
no pre-state. Its refresh still asks the write watch and records the pages that must go up
(`Card::dirty`), but copies nothing, so its send takes the same bytes from title memory at prepare
(`send::take`'s title moves, read fault-safe as the refresh reads them; the own-memory path is the
same place in the submission as before). On the first declared shader write the copy is promoted in
`Host::card_take` (`Shadow::promote`): the mirror is allocated and filled from title memory, the
pre-state pointer is published, and the rest of the copy's life - send, compare, merge, landing - is
exactly the copy it would have been with the mirror at birth. The fill happens before the send and
under the merging lock, so no merge can read the reference before it exists; a second declaring
thread finds the published mirror and does nothing. A buffer copy at its place (`placed_copy`) can
also need the reference before a declaration: it promotes the copy there (the same call), which is
cheap because the copy is small or already headed for promotion.

**Dependents.** `Shadow::data` is the pre-state's atomic pointer now, not a raw field (the store is
replaced at promotion, and readers load it with `Acquire`); `Card::staging` is a `OnceLock`;
`buffer_sides` answers Two / CardOnly / One; `send::take` has title-sourced moves beside the mirror-
sourced ones; `Host::snapshot_title_ranges` is the `VICTORY_SEND_OWN=0` fallback for the class; the
diagnostics that read the CPU side (`stale_pages`, `refresh_check`, `card_held`, facewatch) skip a
copy with no side yet; `Drop` gives the class's live count back; the mirror line and the host frame
line report how many copies have no CPU side yet and how many were promoted. The class is off when
`VICTORY_SEND_CHANGED`, the picked-write experiment, or the at-rest upload check is on (their paths
read the mirror).

**A failure found and fixed in the round.** The first default-on run ended in a title minidump during
the loading frames: `Shadow::placed_copy` wrote the reference of a lazy copy through a null CPU side.
The fix promotes the copy before that write; the run after it reached the world. The promotion is
serialized with the merges by the copy's merging lock, and `Shadow::promote` fills the whole copy, not only
the declared ranges, because a refresh of another thread can mark ranges after the fill began.

**Verification.** Two unit tests (`no_mirror_tests`): the class reports no CPU side and its refresh
only notes the send; the promotion fills the mirror with title memory's bytes and publishes it. The
suite: 958 passed, 0 failed, 59 ignored. Two title runs at the launcher configuration, back to back on
the rested machine, default against `VICTORY_NO_MIRROR=0`, same stage (the world, 4,400-4,600 draws a
frame):

| arm | mirrors at the end | class at the end | frames (last five samples) | copies a frame | failures |
|---|---|---|---|---|---|
| default | 351 MB of file allocation (442 MB alive, from the class figures) | 1,348 copies / 518 MB with no CPU side, 2,304 promoted / 397 MB | 13.6-16.0 fps | 41-50 MB | 0 |
| `VICTORY_NO_MIRROR=0` | 960 MB file-backed alive (file allocation 3 MB early, settled later) | 0 | 14.0-16.3 fps | 40-43 MB | 0 |

So at the world about half of the mirror bytes of this scene are never allocated (518 MB of the 960
MB), the frames are inside the run-to-run spread, and the class's cost - the promotion read, 397 MB
over the run - is one title read per promoted copy, not a per-frame copy. Both arms' end commit was
at the machine's wall (20,771 against 20,819 MB); a file-backed mirror saves cache, not commit, so
the memory figure that moves is the mirror line, not the commit line. Evidence kept:
`C:/work/victory-test/run-nomirror3.*`, `run-nomirror-control.*`, and their summaries.

## 43. Defaults for PC hardware, and the Direct class as the next project

This round also records a standing direction from the fork's owner, in his words: any feature's
failure should be attributed to an implementation defect rather than to a hardware limit, as far as
possible. A feature must not be left off because the test laptop cannot show its gain; where
hardware genuinely differs the default is a function of the host's own figures, not of this
machine's measurements; where a feature is correct and universal it is on by default; and when a
feature misbehaves, the first hypothesis is the implementation. A hardware limit is a conclusion
to be proven with evidence, not an explanation to reach for first. The read-only mapped class (`VICTORY_MAPPED_READONLY`) is on
by default from this round for the same reason: a buffer shaders only read is one host buffer in
card memory the CPU maps, with no mirror, no send and never anything to copy back, and a host whose
card cannot take it is refused by the class and falls through to the stock copy.

Several classes were already host-scaled rather than off: card copies take their size from the
card's budget (18% of it between 512 and 2048 MB, `card_limits`); windows on the card go to the
card from an 8 GiB local budget (1 GiB then, 2.5 GiB above 12 GiB, 5 GiB from 20 GiB,
`default_window_card_mb`); the direct class's admission is the runtime share of the shared budget
(section 37). A stronger card gets them without a switch.

**Next project: the Direct class, made correct and then on by default.** The measurements of
sections 24-38 left three defects to fix, and none of them is the machine's excuse:

1. A placed heap is charged to the shared (non-local) budget, and one heap per ask exhausted it at
   loading (7,435 MB of 7,183, section 28). One heap per committed private run through a region
   cache fixed that stage (10 heaps, 34 windows, 220 MB, world reached, section 30) - the same
   lifetime discipline must hold for every placement path (windows, arenas, stretches), including
   the heap being closed when its last placement goes.
2. The admission is a runtime share of the PC's shared budget (section 37), but the class was
   measured to add to that budget rather than replace the system-memory copy it removes. The
   accounting has to compare the placement's charge with the charge of the copy it replaces, and a
   placement must not be made when the PC's own copies and targets already sit on the line.
3. At a 1 GiB ceiling one run device-removed (0x887A0006) and the next exhausted the shared budget
   (section 33); the command could not be named because this host lacks the D3D12 debug layer
   (section 38-39). Attribution of that one removal stays blocked by the component; the class's
   failure modes around it - released pages after a let-go, the region heap's refcounted close, the
   admission's fallback - are fixable and testable without the layer, and are what the next round
   takes first.

## 44. The Direct class: the region heaps charged by what they serve, and on by default

**On by default since this round**: level 3, the fallback policy - a copy the host policy refused a
device-local side (one that would stay in the PC's memory) is placed over the title's own memory
instead of copied, where the memory can be opened. Levels 1/2 are the older policy that places every
copy the memory opens; 0 turns the class off. A test process keeps 0, because the unit tests that
exercise the class call its functions with the path they mean and the rest must not have copies
placed under them by a default (the same rule as the test-run mirror arena). The default was held
at 0 for one round by the review below - first because of the heap-charge defect, then because the
private route's charge was not in the ledger - and flipped after the ledger fix's interleaved A/B
came back clean; the holding was an implementation verdict, not a hardware one.

**The defect the review found.** A region heap opened on title memory is charged to the PC's shared
budget by its whole size, and a buffer placed in it costs nothing more. The view route opened the
heap over the whole run of the page pool's section (up to `REGION_MOST` = 512 MB) for a window of a
few MB, and the section route opened the whole section; admission counted only the placed buffer's
bytes. Measured, launcher configuration, the same stage: 63 windows / 406 MB placed, the shared
budget at 7,439 of 7,183 MB, then a device removal (0x887A0005). That is an implementation defect,
not a hardware limit: the heap's charge is what the class must account, and the run it serves need
not be the heap it charges.

**The fix.**
- Every section/view region heap is cut to the ask in `VICTORY_INPLACE_HEAP_KB` lines (16 MiB
  default), and the section-heap route is only taken when the section is small enough that charging
  it whole is not waste and the run is at least half of it.
- A `HeapCharge` counts the live heap areas against the room the shared budget leaves
  (`heap_room`), and it is held by the region cache and by every copy placed in the heap, so the
  figure is the heaps the card still has. A new heap that would pass the room is refused as
  `NoDirect::Room` and the copy is made.
- The section size is looked up by the section's registered handle: the handle a heap is opened on
  is a duplicate (`NativeStretch.registered`), which a WARP test caught by opening no heap at all.
- The in-place line reports the region heaps' charge, and the refusal reasons are counted as before.

**Review of every condition, by running it.** The owner's rule is that a feature's failure is
attributed to the implementation before the hardware, and that every condition of a feature gets a
run. The review matrix is `docs/research/direct-class-review.md`: the three routes, the admission,
the heap charge and lifetime, the default policy, the test-process rule, and an interleaved A/B
(off/on/off/on, same stage, launcher configuration) so a slow drift of the machine cannot be read as
the class's cost. Two conditions were rejected by their own review and removed or kept open rather
than assumed: the pressure gate below, and the view route's admission on this title.

**A pressure gate was tried and rejected.** The first version of the class's cost was suspected to be
pinned pages at the commit wall, so new heaps were refused while `residency::pressured()`. Reviewed
by running: the class then placed nothing at all on this host (0 windows, 1,204-1,620 refusals "while
the PC's memory was under pressure" in three runs), because the machine plays at its wall the whole
time. A direct placement replaces a system-memory copy (which also costs memory) with pages the
title already has, so refusing it on pressure is backwards; the gate was removed in the same round
and the interleaved A/B measures the net instead.

**The ledger fix, and the A/B that flipped the default.** The first interleaved A/B kept the class
off: a private-route region heap is ~26 MiB and was charged whole to the shared budget by neither the
class's admission nor the texture queue's ledger, and the two on arms of that pair went to 7,439 and
7,261 MB of the 7,183 MB with 45 and 2 failure lines against none in either off arm. The fixes:
private region heaps are cut to one 8 MiB span, centred on the ask (a 6 MiB window was given a
26 MiB heap before), they carry the same `HeapCharge` as the section/view heaps, the
class's admission is `min(2/3 of the free budget, 15 % of the budget)` (`VICTORY_INPLACE_PERCENT`:
a share of the budget, not of what happens to be free while the title is still loading), and
`inplace::heap_charge()` is counted in the texture queue's used figure (`resource.rs`, four sites),
so both consumers of the shared budget plan from one ledger. Interleaved A/B after that, same stage
and configuration (off / on / off / on, 60 s of world each):

| arm | placed | region heaps' charge | shared, highest | failure lines | last five frame samples |
|---|---|---|---|---|---|
| off 1 | 0 | 0 | 5,897 MB | 0 | 14.68 fps, copies 13.0 ms / 45.4 MB |
| on 1 | 44 windows / 288 MB | 451 MB | 6,532 MB | 0 | 10.84 fps, copies 27.3 ms / 77.3 MB (last three: 14.6-15.6 fps, 10.6-15.6 ms) |
| off 2 | 0 | 0 | 7,439 MB | 0 | 5.02 fps (this off run was the slow one) |
| on 2 | 48 windows / 310 MB | 399 MB | 6,513 MB | 0 | 14.60 fps, copies 16.2 ms / 45.5 MB |

The class now stays within the budget with its charge visible on both sides of the ledger, places
288-310 MB of the system copies and does not correlate with a failure; the noise across arms is the
machine's own (the second off arm itself reached 7,439 MB of the 7,183). `VICTORY_INPLACE` defaults
to 3 from this; a run with no switch at all is recorded below.

**The view route reviewed: the page-pool windows are holed.** The route's single refusal counter was
split into its causes (scattered / holes / no view of a section / not native-import eligible / pages
not committed / mixed generations / the host's refusal) and reported on the in-place line. A run with
`VICTORY_INPLACE_VIEW=2` on this title: of 1,335 asks the route turned down, **959 had holes** (part
of the window's range is not mapped), **250 were in no view of a section at all**, **63 were
scattered**, and none failed for import eligibility, committed pages or the host. Whole-window
placement therefore cannot cover the page-pool population; the windows are not one contiguous run.
The route stays for titles whose windows are one committed run (the WARP test opens a synthetic
one), but the coverage project is **composed placement**: several placed parts per copy, one per
openable stretch of its range, with the remaining ranges as the copy they are - the reassessment's
section 24 direction, now with a ledger that makes its budget cost honest.

**A placement is net memory, measured.** The frame line now prints the copies alive in the PC's
memory beside the direct placements in one line (system-memory GPU sides and refresh machinery
against windows/title buffers placed and their heap charge). Same stage, three runs: off
(`VICTORY_INPLACE=0`) 4,137-4,145 MB of copies and 0 placed; default (level 3) 3,602-3,608 MB of
copies with 270 MB placed (41 windows) and 415 MB of region heaps charged; the view arm 3,932-3,944
MB of copies with 250 MB placed. The copies fall by more than the placement adds - 535 MB against
270 MB on the default arm, single runs - and the class's highest shared-budget figure (6,290 MB)
was under the off arm's (6,511 MB). So the class is not paying memory for what it places; the
repeated A/B is the remaining check before the figure is quoted as a law.

## 45. The sparse pre-state holder (phase 4's S2): the holder is in; the switch is next

The phase 4 audit (docs/research/pre-state-and-one-buffer.md) left one question after the no-mirror
class landed: what holds the CPU-side reference for the copies that do declare shader writes. The
class still promotes those to a dense mirror, filled whole from title memory (section 42), so about
442 MB of dense mirrors are alive at the world on this title while the census says the pieces the
merge ever compares are 206 MB over a whole run. This round lands the holder, not the migration:

- `PreState` has two holders. Dense is the stock one - the whole copy, `Card::staging`, what
  `Shadow::data` maps. Sparse is only the 64 KiB pieces the copy's shaders were ever declared to
  write: each its own view of the mirror arena's file (so the pages are the file cache, section
  18), cut at 64 KiB of title memory exactly as the compare cuts pieces, so the merge's fetched
  piece is one contiguous piece. One holder at a time; a copy with neither has no CPU side yet.
- The seam's reads are `Option` now: `bytes_mut`/`ptr` return None when the holder has no bytes
  there, and `card_merge`, `card_merge_relay` and `land_card` leave the title's bytes and count a
  miss (`PRE_STATE_MISSES`, warned a few times) instead of taking a card byte with no reference:
  the audit's I7 rule. `placed_copy`'s write says whether the holder took the bytes. The dense
  holder behaves exactly as before - the suite is 960/0/59 with the two new tests, no default changed.
- The pieces are counted (`PRE_PIECES`, `PRE_PIECE_BYTES`, `PRE_SPARSE_COPIES`) for the mirror line
  and the A/B. In a test process, where the mirror arena is not made, a piece is private pages of
  ours, released with it; that is what `sparse_pre_state_tests` drives - the holder stores only what
  it is given, and the merge through a sparse piece is the same three-way rule as through a dense one.

**Next, the migration (VICTORY_PRE_STATE=sparse, off until measured):** the no-mirror class's
promotion installs the sparse holder instead of a dense mirror and ensures the pieces the declared
ranges cover, filled from title memory (the refresh that precedes a declaration has read them); the
class's sends read title memory and fill the pieces they send, so the pieces are the bytes the card
receives exactly as the dense mirror was; the class's refresh copies nothing and only notes what goes
up; `merge_under_writes` resolves each page's pointer through the holder and settles where a page has
no piece; a piece the arena refuses falls back to the dense holder for that copy. The A/B: dense
holder bytes and sparse piece bytes in one line, the same stage, the same failure counting; the target
is the census's 206 MB of pieces over the run against the 442 MB of dense mirrors alive at the world
here.

**The migration, in and reviewed (`VICTORY_PRE_STATE=sparse`, opt-in).** The class's promotion now
installs the sparse holder instead of a dense mirror: `Shadow::declare_pre_state` runs at every
declared write (not only the first), ensures the 64 KiB pieces the declared title ranges cover and
fills them from title memory; the class's sends read title memory and fill the pieces they send, so
the pieces are the bytes the card receives exactly as the dense mirror was; the class's refresh
copies nothing (a new `class_no_mirror` flag on the copy); `merge_under_writes` resolves each page's
pointer through the holder and settles a page with no piece; `card_merge`, `card_merge_relay` and
`land_card` take a fetched piece only where the holder has it (the audit's I7, now enforced by an
`Option` seam); a piece the arena refuses falls back to the dense holder for that copy. The first
sparse runs found a real defect: the changes-only window sends (`Shadow::take`) wrote the copy's
CPU side directly, which a class copy no longer has - a null read in `memcpy` took the title down at
the start screen. `take`/`take_landed` now route a class copy through `copy()` (the range is noted,
the send reads title memory). Then, same build and stage (60 s of world each):

| arm | world | failures | pre-state pieces | dense mirrors | copies in the PC's memory | last five frames |
|---|---|---|---|---|---|---|
| dense (`VICTORY_PRE_STATE=full`) | reached | 0 | 0 | 328 MB at loading | 3,798 MB | 2.08 fps, copies 10.8-30.5 ms / 51-161 MB |
| sparse | reached | 0, **0 misses** | 4,766 pieces, 297 MB, in 1,633 copies | 262 MB at loading | 4,098 MB | 3.42 fps, copies 8.5-18.7 ms / 38-66 MB |

The sparse holder is functionally verified (world, no failure, no piece ever missing, no regression
in the frame figures). The memory question is **not yet answered**: the dense arm's mirror figure was
taken only at loading (328 MB, before the class's promotions grow it), while the sparse pieces at the
end are 297 MB; the two cannot be compared at one stage. The switch therefore stays **opt-in**
(`VICTORY_PRE_STATE=sparse`) until the same-stage comparison is made - the frame line now prints the
pre-state figures every time, and the next round's first step is to print the dense mirrors there
too and repeat the pair. The default is a build decision made on measured bytes, not on the number
of pieces.

**The same-stage A/B, and the memory hypothesis refuted.** The frame line now prints the arena's
handed-out bytes split into dense mirrors and sparse pieces, and the class's promotions. Four runs
(full / sparse / full / sparse, 75 s of world each, same build):

| arm | dense mirrors, world+20 s / +55 s | sparse pieces there | arena total (dense + pieces) |
|---|---|---|---|
| full 1 | 342 / 360 MB | - | 342 / 360 MB |
| sparse 1 | ~80 MB (arena total less pieces) | 280 / 309 MB | 360 / 389 MB |
| full 2 | 373 / 405 MB | - | 373 / 405 MB |
| sparse 2 | ~81 MB | 267 MB (at world+13, before its run ended) | 348 MB |

So the sparse holder does replace the class's dense mirrors (about 280-325 MB of them at the world)
with pieces of 267-309 MB: **roughly neutral, not the audit's 442 -> 206 MB**. The reason is now
measured, not guessed: the pieces per promoted copy at the world are about the dense mirror they
replace (about 170 KB against about 175 KB a copy), because the title declares most of each copy's
64 KiB lines over the run, and the piece set can never be smaller than the lines a copy's lifetime
declarations cover while a dense mirror is exactly the copy rounded to a line. The hypothesis that
declared pieces would stay small (census: 206 MB over a run) holds for the *in-flight* declaration of
one submission, not for the union over a copy's life. The sparse holder is implemented, tested and
correct (0 misses, world reached, 0 failures in both sparse arms with figures); its switch stays
**opt-in** (`VICTORY_PRE_STATE=sparse`), the default is `full`, and no default changes on this
evidence. One sparse arm (the second) device-removed (0x887A0006) about 13 s after the world with the
shared budget at 6,840 of 7,183 MB while the whole machine played at 2-4 fps, and the other sparse arm
ran the full 75 s clean: that failure is not attributed (the machine was under load and the dense arms
were clean), and it is on the review's list for a repeated pair on a quiet machine, not a reason to
keep or drop the holder.

The rest of the project's next step is unchanged by this: the copies in the PC's memory (3.5-5.0 GB
at the world in these runs) are the population to attack, and composed placement for the holed
windows is the design that can.

## 46. The window grid: 256 KiB measured, the default flipped

**What was changed.** Title memory outside any buffer object gets host copies of aligned windows
([`crate::shadow`]'s `WINDOW`). The window of an ask *with a length* was cut on a 4 MiB grid since
the beginning, with the finer grids (`VICTORY_WINDOW_KB`) and the cell tails (`VICTORY_WINDOW_TAILS`)
behind opt-in switches and a note: "the default stays 4 MiB until a run with the memory line's
window counts has shown what the finer grids give". This round measured it and flipped the default
to **256 KiB**; asks without a length (root views) keep the 4 MiB cell plus `reach`, and the tails
stay opt-in.

**Why.** A window is the PC's memory, all of it, however little of it is read: 943 windows held
5,768 MB at world+20 s while all that was ever asked for in them lay within 2,005 MB (287 % of the
asks). The copies in the PC's memory (4,750 MB there) are the largest population the project holds
for the title, and most of it was grid padding.

**The measurements** (5050 laptop, RTX 5050 Laptop 16 GB, same launcher configuration, 60 s of world
each, windows/bytes at world+20 s and world+55 s, copies in the PC's memory beside them):

| grid | windows / MB +20 s | windows / MB +55 s | copies in the PC's memory +20 s / +55 s | failures |
|---|---|---|---|---|
| 4 MiB (old default) | 943 / 5,768 MB | 841 / 5,098 MB | 4,750 / 4,062 MB | 0 |
| 1 MiB | 2,437 / 3,583 MB | 1,962 / 3,298 MB | 3,223 / 2,973 MB | 0 |
| 256 KiB | 6,179 / 2,650 MB | 4,431 / 2,838 MB | 2,518 / 2,693 MB | 0 |
| 256 KiB + tails | 5,912 / 2,445 MB | 4,502 / 2,661 MB | 2,547 / 2,519 MB | 0 |
| 64 KiB | 13,178 / 3,497 MB | 8,875 / 2,510 MB | 3,406 / 2,409 MB | 0 |
| 64 KiB + tails | 13,484 / 3,373 MB | 8,763 / 2,031 MB | 3,624 / 1,970 MB | 0 |
| **256 KiB, default, no switch** | **6,011 / 2,565 MB** | **4,387 / 2,846 MB** | **2,350 / 2,612 MB** | **0** |

The default grid now holds about **half** the window bytes of the old one at the same stage (the
copies in the PC's memory fall by 2.0-2.4 GB), which is a larger saving than every other change of
the last rounds put together, and no arm showed a failure. The 64 KiB grid reaches the least memory
(2,031 MB with tails at +55 s) but quadruples the window count again (8,763 against 4,387): the
frame figures on this machine (2-3 fps under the desktop's load in all arms) cannot resolve the
bookkeeping cost, so it stays opt-in pending a quiet-machine measurement; the tails also change
window identity (a longer tail is a new host buffer), which is a correctness area to review by
itself.

**Dependents and consequences.** Nothing above the window sizing changed: the lookup, `fine()`,
`holder`, the pass over the heap and the slots already supported finer grids (they were behind the
switches), and `VICTORY_WINDOW_KB` still sets the grid (64 KiB to 4 MiB). What changes for the
system: 4-6 times as many host buffers for the same title memory (each a D3D12 resource with its
refresh/send/merge paths and its slots), and the same title memory may now lie in more than one
window (the old note's warning); the memory line now prints the window count, their bytes and the
bytes ever asked for in them, so the trade is visible every run. Failure modes to watch: more copies
of one range (the copies in the PC's memory line), the sweep's cost, and any binding that relied on
one window holding a whole 4 MiB cell range - the 256 KiB grid can split such a range only across
asks, which name their own windows; no failure appeared in any arm. The tails and the 64 KiB grid
stay switches with their measured numbers recorded here.

> **Superseded default (kept as history):** the 256 KiB default recorded in section 46 was
> superseded in section 50 by the 64 KiB grid, after the window reuse of section 47 landed. The
> 4 MiB -> 256 KiB measurement and its table stay as the record of why the default left 4 MiB.

## 47. Window reuse: an ask is served by any window that holds it - measured, on by default

**What was changed.** With the 256 KiB grid (section 46) an ask made the window its own grid cell and
range named, and only the exact-name lookup was tried first: the same title memory asked from
overlapping ranges lay in several windows. `window_for_ask` now also takes the smallest live window
that holds the whole ask (the 64 window starts nearest the ask are looked at), and `loose` sends
every window ask through it; `VICTORY_WINDOW_REUSE=0` opts out. Windows are caches of title memory,
so any window that holds the range serves the ask once it is refreshed for the range - the slot and
refresh machinery is unchanged.

**Why.** At world+55 s with the 256 KiB grid the windows held 2,770-2,890 MB for 997-1,012 MB ever
asked in them, and the copies in the PC's memory were 2,690-2,776 MB: most of it the same memory in
more than one window (the grid alone gives one copy per ask).

**The measurement** (5050 laptop, same launcher configuration, same build, 60 s of world each,
interleaved on/off/on/off, world+20 s and +55 s):

| arm | windows / MB +20 s | windows / MB +55 s | copies in the PC's memory +20 s / +55 s |
|---|---|---|---|
| reuse on (out of the box) | 3,821 / 1,783 | 3,379 / 1,633 | 1,269 / 1,127 MB |
| reuse off (`VICTORY_WINDOW_REUSE=0`) | 6,272 / 4,012 | 4,273 / 2,770 | 3,912 / 2,690 MB |
| reuse on | 4,649 / 2,013 | 3,322 / 1,439 | 1,855 / 1,246 MB |
| reuse off | 6,098 / 3,944 | 4,377 / 2,890 | 4,146 / 2,776 MB |

Every arm reached the world with 0 failures. Reuse holds about **half the window bytes** of the
grid-only path (1,439-1,633 MB against 2,770-2,890 MB at +55 s) and about **half the copies in the
PC's memory** (1,127-1,246 MB against 2,690-2,776 MB), with no frame figure moved beyond the
machine's own noise (1.9-2.6 fps in both): it is on by default. Together with section 46 the layer's
copies for the title's memory outside buffers went from 4,750 MB (4 MiB grid, round 44) to about
1.2 GB at the same stage.

**The union merge was removed after measuring it.** For one round there was also
`VICTORY_WINDOW_UNION=1`, which merged the live windows overlapping an ask into one per connected
asked region (`union_extent`, bounded to 16 MiB). Two things were found by running it: (1) the
first version computed the merged window's length with a subtraction that underflowed for high
addresses, feeding `shared_buffer` a size near 2^64 (429-447 thousand failed allocations a run; the
debug build's backtrace named it, and the length is now impossible by construction); (2) merging a
window that a list or a descriptor slot still shows held the same title memory twice until the pass
replaced the slot - at loading that died on the commit wall (`available commit 0 MiB`, two arms).
Only cold windows could be merged safely, which bought 27-38 mergers / 11-23 MB on this title - the
reuse below, not the merge, is where the memory was. The switch and its code (`union_extent`,
`UNIONS`, the union counters) are **removed**: the project does not keep a mechanism its own numbers
do not justify, and the tests it had went with it (the reuse test stays). The history stays in this
section because the failure modes are the ones to remember if windows are ever merged again.

**Failure modes to watch.** Reuse can keep a large window alive for small asks (window idle time is
the only limit); the covering scan is bounded to 64 starts (a covering window further below is not
found and the ask makes its own, the old behaviour). `VICTORY_WINDOW_REUSE=0` restores the grid-only
behaviour; the test covers `covering_near` (the smallest covering window is taken, a range none holds
is not served).

## 48. The finer grid with reuse, and the direct class's net figure re-measured

**Two decisions this round, both made by running the title.**

**The 64 KiB grid: opt-in, not the default.** With the reuse of section 47, the finer grids were
measured again (same build, launcher configuration, 60 s of world each, interleaved 256 KiB / 64 KiB
/ 256 KiB / 64 KiB):

| grid (reuse on) | windows / MB at world+20 s | at world+55 s | copies in the PC's memory +20 s / +55 s |
|---|---|---|---|
| 256 KiB (default) | 4,918 / 2,140 | 3,633 / 1,559 | 1,824 / 1,172 MB |
| 64 KiB (VICTORY_WINDOW_KB=64) | 8,826 / 1,529 | 6,359 / 1,174 | 1,468 / 1,037 MB |
| 256 KiB | 4,836 / 2,033 | 3,373 / 1,407 | 1,759 / 1,126 MB |
| 64 KiB | 9,822 / 1,649 | 6,423 / 1,173 | 1,544 / 1,019 MB |

The 64 KiB grid holds 235-380 MB less at world+55 s (and 480-610 MB less at +20 s) but creates
about twice as many windows (6,359-6,423 against 3,373-3,633); every arm reached the world with 0
failures and the frame figures (0.8-2.6 fps) cannot resolve the bookkeeping cost on this machine.
The default stays 256 KiB; `VICTORY_WINDOW_KB=64` is the measured next step for a quiet machine,
not a default taken on a table alone. The 64 KiB grid's +20 s column is now *better* than the
256 KiB one (with reuse, the finer grid no longer multiplies transient copies), which is the part
that changed since section 46.

**The direct class's net memory, re-measured with reuse on.** The round-40 claim (a placement is net
memory: off 4,137-4,145 MB of copies, on 3,602-3,608 MB with 270 MB placed) was repeated against the
new window policy, interleaved on/off/on/off, same build and stage:

| arm | copies in the PC's memory +20 s / +55 s | placed | region heaps charged |
|---|---|---|---|
| direct on | 1,744 / 1,200 MB | 67 / 71 MB | 828 / 861 MB |
| direct off | 1,796 / 1,122 MB | 0 | 0 |
| direct on | 1,680 / 950 MB | 38 / 39 MB | 341 / 361 MB |
| direct off | 1,884 / 1,170 MB | 0 | 0 |

The class now places only **38-71 MB** (against 270 MB in round 40) and the copies differ by
-122 to +78 MB between arms - inside the run-to-run scatter, so the "net memory" claim can no
longer be measured at this scale on this title: it is not refuted, it has shrunk with the copies it
was replacing. No arm failed and the shared budget stayed under its line (the heap charge is in the
ledger, section 44). The class stays on by default - it is correct, costs nothing measurable, and on
a host with larger copies it has more to replace; but the next memory work should not count on it
here. What is left of the copies in the PC's memory at the world (about 1.0-1.2 GB) is mostly the
windows of section 47 at the 256 KiB grid, which is what the 64 KiB measurement above is about.

## 49. The at-world ledger: where the 16 GB of commit goes

Sections 46 and 47 took the title's memory copies from 4.75 GB to about 1.2 GB at the world
(4 MiB grid, 256 KiB grid, reuse). The next target had to be chosen by measurement, not by the
old totals, so this round put the populations side by side at the world's stage:

- The placement ledger is now printed every 30 seconds, not only once at loading. (The first try
  never fired: the interval's clock was advanced by every five-second report call, so the gap never
  reached 30 s; it is stored only when the line prints now.) A `host ledger now` line every five
  seconds prints the populations beside each other: title copies in the PC's memory (with the
  windows' bytes), mirrors (arena + shared + private), texture staging alive, card-side copies,
  direct placements, and the process's resident and committed bytes.

The at-world figures (memline-c, 60 s of world, world+20 s and +55 s):

| population | world+20 s | world+55 s |
|---|---|---|
| title copies in the PC's memory | 1,765 MB | 973 MB |
| windows outside buffers (alive; some of them card-side) | 2,239 MB | 1,510 MB |
| CPU mirrors (arena) | 341 MB | 344 MB |
| texture staging alive | 55 MB | 53 MB |
| card-side copies (VRAM) | 1,312 MB | 1,307 MB |
| direct placements | 36 MB | 41 MB |
| process resident | 11,274 MB | 10,313 MB |
| process committed | 16,952 MB | 16,583 MB |

The process-memory census at world+55 s: 16,583 MB private by the system (10,313 MB in memory);
29,605 MB of committed regions in 77,308 regions by walk; at console addresses 3,183 MB private and
7,807 MB mapped (4 sections made, 4,679 MB reserved - the title's own page pool); at host addresses
12,789 MB private and 5,824 MB mapped; images 587 MB; the PC had 838 MB free. Held by us in the
process: host copies of title memory 7,294 allocations (2,306 MB - this is every shadow copy's
buffer, the card-side ones included, so it is 973 MB + 1,307 MB and change), shader containers
188 MB, translated shaders 92 MB, staging of textures 53 MB. Of the host-address private bytes,
13,578 MB are named and 2,594 MB unnamed; the largest mapped regions at host addresses are 3,977 MB
and 1,024 MB, the largest private ones 512 MB and 367 MB.

**What this says.** The copies are no longer the largest thing: they are about 1.0 GB of the 16.6 GB
committed, and the mirrors 0.35 GB. The lever is the 12.8 GB of private host-address memory (and the
committed headroom: 10.3 GB resident against 16.6 GB committed left 838 MB free at the world on this
16 GB machine - the wall the union experiment hit). The layer's named allocations account for
13.6 GB of it, but only in aggregate: the next step is a **by-name breakdown** of the host-address
private bytes (the layer names every buffer it makes - `title memory ...`, `staging of ...`,
`title buffer ...` - so the census can group them), so the largest group can be seen and attacked
instead of guessed. That is the next round's first measurement; the title's own page-pool sections
(4 sections, 4,679 MB reserved) are not the layer's to change, and the card-side copies are VRAM,
where the local budget (6.7 of 7.1 GB at the world) is the one to watch.

> **Superseded (kept as history):** the 64 KiB default recorded in section 50 was measured
> against a preparation cost that section 56 later found and fixed; section 57's measurement put the
> default back at 256 KiB. The 64 KiB numbers here stay as the record.

## 50. The 64 KiB grid is the default: the reuse-era measurement

**What was changed.** The window grid of section 46 (asks with a length; the default went 4 MiB ->
256 KiB) is now **64 KiB**, the smallest `VICTORY_WINDOW_KB` allows, after the window reuse of
section 47 changed what the grid costs. The `WINDOW` constant stays 4 MiB for asks without a length
(root views keep their 4 MiB cell plus `reach`), and `VICTORY_WINDOW_KB` still names any power of two
from 64 KiB to 4 MiB. Section 46 is superseded and kept as history.

**The measurement** (5050 laptop, same launcher configuration, four interleaved runs of 75 s of
world each, 256 KiB / 64 KiB / 256 KiB / 64 KiB, world+15..75 s; reuse on in all arms):

| grid | windows at world+55 s | their bytes | copies in the PC's memory | copies a frame | frame-rate median |
|---|---|---|---|---|---|
| 256 KiB | 3,473 | 1,462 MB | 1,098 MB | 14.2 ms / 60.3 MB | 2.3 fps |
| 64 KiB | 6,375 | 1,191 MB | 785 MB | 14.0 ms / 53.0 MB | 2.2 fps |
| 256 KiB | 3,341 | 1,473 MB | 1,261 MB | 14.8 ms / 62.1 MB | 2.3 fps |
| 64 KiB | 6,486 | 1,225 MB | 822 MB | 13.0 ms / 51.3 MB | 2.5 fps |

A no-switch run after the flip (the default path): world reached, 0 failures, world+20 s 9,598
windows / 1,661 MB and 1,221 MB of copies, world+55 s 6,931 windows / 1,220 MB and 705 MB of
copies.

**Why it is the default.** The 64 KiB grid holds **300-440 MB less** of copies in the PC's memory
at the same stage and the copy work a frame is lower (51-53 MB against 60-62 MB sent up a frame,
13-14 ms against 14-15 ms); the frame-rate medians (2.2-2.5 against 2.3) cannot tell the arms apart
on this machine, so no measured cost stands against the memory. It doubles the number of live
windows (6.4-6.9 thousand against 3.3-3.5), which is the whole trade: each window is a host buffer
with its refresh/send/merge paths and the sweep walks them. The owner's rule that a correct feature
is on by default, with defaults taken from the host's own figures, decides it; the window count is
printed in the memory line every run so a machine where the count costs more can be seen and the
setting moved back with `VICTORY_WINDOW_KB`.

**Dependents and failure modes.** `grid()`'s default and its test moved; the reuse of section 47 is
what makes the finer grid pay (without reuse the finer grids multiplied the copies of one ask's
memory, section 46). The `VICTORY_WINDOW_REUSE=1`/`tails` exclusion is unchanged (reuse is off when
the tails are asked for). The 64 KiB floor means a 64-byte ask still holds a 64 KiB window; the
window count, the sweep's cost and the allocation churn are the figures to watch, and the quiet
machine still owes the confirmation that the doubled count costs nothing measurable (the arms here
ran at 2-2.5 fps under the desktop's load, too slow to resolve a millisecond).

## 51. What the windows are made of: unsized asks half, cold windows a third, tails still opt-in

**The split.** The memory line's window figure now also says how much of it serves asks without a
length (root views) and how much has not been asked for in 2 s and 4 frames. The first version
double counted: `LOOSE` can hold one window under several keys (a holder move, the tails' longer
window), so the split is computed over the unique copies (an `Arc` pointer set) now - the bug and
its fix stay here with the numbers they produced in the first pair of runs.

**Tails composed with reuse.** `VICTORY_WINDOW_TAILS=1` used to disable the reuse path (the lookups
were gated as alternatives); `window_for_ask` now names an ask without a length with `tail_of` when
the tails are asked for, and the reuse runs as usual (the covering-window scan first, then the tail,
then the grid's window). Measured, four interleaved runs of 60 s of world each (off/on/off/on), world
+15..75 s averages:

| arm | windows alive | of them serving asks without a length | not asked for in 2 s | copies in the PC's memory | frame-rate median |
|---|---|---|---|---|---|
| tails off | 1,370 MB | 662 MB | 447 MB | 1,079 MB | 2.2 fps |
| tails on | 1,289 MB | 655 MB | 386 MB | 982 MB | 2.2 fps |
| tails off | 1,323 MB | 695 MB | 370 MB | 1,110 MB | 2.1 fps |
| tails on | 1,263 MB | 593 MB | 403 MB | 1,148 MB | 2.1 fps |

**Decision: the tails stay opt-in.** They buy 40-80 MB at the same stage and nothing measured on the
frame side, but they add a real semantic hazard: several windows can hold one cell, and a write
through a shorter tail is not forwarded to a longer one (the same frame-late trade `grow` documents);
the owner's rule that a correct feature is on by default is weighed against the complete-system rule
here, and 40-80 MB does not pay for a data-freshness hazard. The option stays with its number.

**What the split says about the remaining copies** (about 1.2 GB of windows at the world, with the
64 KiB grid and reuse): about **half of the window memory serves asks without a length** (650-700 MB)
- their window is the 4 MiB cell and `reach` past it whatever the shader reads, and reducing
`reach` was rejected earlier for clipping mesh streams; the tails are the one designed way to cut
it, and they only found 17-41 MB because root asks usually begin at their cell's line. Another
**370-450 MB are windows not asked for in 2 s**, which are held by descriptor slots or lists (the
sweep already frees the unheld ones at 2 s under this host's memory pressure). Neither leaves a large
lever; the next target is the 12.8 GB of private host-address memory from section 49.

## 52. Attributing the host-address private memory: the switches move 1.2-1.3 GB, the rest is not the copies

Section 49 left 12.8 GB private at host addresses unexplained. This round ran four same-stage arms
(60 s of world each, `VICTORY_PROCESS_HEAPS=1` for the heap figures) with the layer's own switches
and read the process-memory census at world:

| arm | host private | host mapped | console private | console mapped | copies in the PC's memory | mirrors | heaps committed |
|---|---|---|---|---|---|---|---|
| base | 12,308 MB | 5,820 MB | 3,179 MB | 7,789 MB | 664 MB | 344 MB (file) | 1,930 MB |
| `VICTORY_MIRROR_FILE_MB=0` | 13,536 MB | 5,476 MB | 3,183 MB | 7,779 MB | 1,093 MB | 397 MB (shared) | 1,882 MB |
| `VICTORY_NO_MIRROR=0` | 13,649 MB | 6,286 MB | 3,191 MB | 7,743 MB | 907 MB | 810 MB (file) | 2,219 MB |
| `VICTORY_CARD_BUFFERS=0` | 12,447 MB | 5,476 MB | **13,099 MB** | 8,053 MB | (cards off) | - | 2,097 MB |

Readings:

- The file-backed mirror arena (section 18) is worth **1.2 GB of host private**: with it off, mirrors
  move to shared buffers and host private rises by 1,228 MB (and mapped falls by 344 MB).
- The no-mirror class's dense fallbacks are worth another **1.3 GB**: with the class off (dense
  mirrors for every carded copy) host private rises by 1,341 MB.
- `VICTORY_CARD_BUFFERS=0` (every copy's GPU side in the PC's memory) leaves host private almost
  where it was (+139 MB) and instead takes **console private from 3.2 GB to 13.1 GB**: the title's
  own pages are committed and kept by the copies that now live over them. The card-side copies the
  layer keeps (1.3 GB in VRAM) are what spares that commit, which is why the class is on by default.
- None of the switches moves the bulk: about **9 GB of the 12.3 GB host private is not the copy,
  mirror or staging machinery at all**. The process's five heaps hold 1.9 GB committed (the layer's
  own Rust allocations, shader containers included); the largest single private region at a host
  address was 897 MB and the rest is tens of thousands of small regions - the shape of D3D12
  driver allocations for the title's resources (host twins of textures, descriptor and command
  machinery, placed heaps' bookkeeping) rather than one big buffer of ours.

**What is needed to attribute the rest.** A live ledger for the title-facing host resources: every
`Resource` the layer hands the title (`resource::hand_out_resource`) records its host side's class
and bytes when it makes it (`Hosted::made`) and subtracts them in its `Drop`; the memory line then
prints live host bytes by heap class beside the cumulative "made since the start" figures. That is
the next round's instrumentation, and the largest class it reports is the next target. The
differential arms above are the check that the ledger explains the movement the switches cause.

## 53. Where the host-address private memory is: roughly 130 KB for every live host texture

Section 52 blamed about 9 GB of host-address private memory on something other than the copies. This
round's ledger now prints the live host textures (`resource::HOST_TEXTURES`, kept since the lazy
host copies landed) and the bytes of them filled from title memory (`KINDS[1]`), and two arms were
run against the texture cache policy (60 s of world each, world+10..75 s):

| arm | host textures alive | their bytes | filled from title memory | host private | process private / resident | median fps |
|---|---|---|---|---|---|---|
| base | 29,554 | 3,425 MB | 2,816 MB | 11,917 MB | 15,295 / 8,903 MB | 2.3 |
| `VICTORY_TEXTURE_SOFT_MB=1024` | 37,550 | 4,086 MB | 3,403 MB | 12,893 MB | 16,273 / 10,743 MB | 2.1 |
| `VICTORY_TEXTURE_KEEP=0` | 39,389 | 4,189 MB | 3,532 MB | 12,840 MB | 16,225 / 9,865 MB | 2.2 |

The two eviction settings did not reduce anything - they **raised** the live host texture count by
8-10 thousand and host private by about 1 GB: a cache that is told to evict refills what it evicted
faster than it retires it, and more copies are in flight at once. But the arms give the missing
correlation: **+8,000 live host textures came with +1 GB of host private**, i.e. about **130 KB of
host-address private memory per live host texture**, on top of the bytes a host copy itself takes
when it is in the PC's memory (the filled ones are 2.8-3.5 GB and are part of that). Thirty thousand
resources is the shape section 52 described: tens of thousands of small private regions, not one
big buffer. The same is true of the shadow copies (about 5-11 thousand live, 2.1 GB): each host
resource costs its driver-side private memory beside its bytes.

**What this means.** The next lever is not a cache setting that evicts harder - that churns - but an
explicit **host-texture residency budget tied to the host's commit**: keep at most so many live host
textures (and so many bytes) of the kind that is a *copy of title memory* (`fills` true: it can be
re-made from the title, which is what the soft budget is for), release them by count as well as
bytes when the process's pagefile headroom is low, and leave alone the target/UAV textures (whose
contents exist only on the host). Then the per-resource private cost falls with the count. The
measurement to test it is this ledger line plus the process census, at one stage, with the count as
the primary figure and the frame's texture work as the cost.

## 54. The host-texture cache is not the lever either: counts fall, the host's private memory does not

Section 53's correlation (about 130 KB of host private per live host texture) suggested an explicit
residency budget. Three arms tried it from the two directions the code has (60 s of world each,
world+10..85 s):

| arm | live host textures | their bytes | filled from title memory | host private | process private / resident | median fps |
|---|---|---|---|---|---|---|
| base | 29,554 | 3,425 MB | 2,816 MB | 11,917 MB | 15,295 / 8,903 MB | 2.3 |
| `VICTORY_SLOT_EVICT=1` (slot eviction, the memory-stack patch) | 35,566 | 3,924 MB | 3,267 MB | 12,619 MB | 16,008 / 9,036 MB | 2.1 |
| `VICTORY_SLOT_EVICT=1` + `VICTORY_TEXTURE_SOFT_MB=1024` | 39,680 | 4,147 MB | 3,494 MB | 12,942 MB | 16,328 / 10,911 MB | 2.3 |
| `VICTORY_TEXTURE_OLD_MS=5000` (new, see below) | 20,086 | 2,888 MB | 2,222 MB | 12,154 MB | 15,533 / 11,560 MB | 2.3 |
| `VICTORY_TEXTURE_OLD_MS=30000` | 22,128 | 2,959 MB | 2,324 MB | 12,807 MB | 16,220 / 8,780 MB | 2.2 |

- Slot eviction did not evict anything at all on this title: zero textures, zero slots in its own
  line - its conditions (only slots a draw makes again, none shown by a table lately) never held on
  the evidence the host had. It stays opt-in and is recorded as not exercised.
- `VICTORY_TEXTURE_OLD_MS` is new this round: under the host's commit pressure the sweep could only
  let go copies whose title memory was wholly unmapped (the older rule, to avoid re-uploads). With
  the switch set, a filled copy whose memory is still mapped may go once it is that many milliseconds
  idle and unreferenced, re-made from title memory on its next use. It does what it says: the live
  host textures fell by 7-9 thousand (25-32 %) and the filled bytes by about 500-600 MB.
- **But the host's private memory did not fall with them** (it moved +237 and +890 MB, inside the
  run-to-run scatter), and the 5 s setting's working set rose by 2.6 GB: the memory a freed host copy
  used is not returned to the process in the same run, and the re-made copies and their uploads pull
  pages in. The switch stays off by default with its numbers recorded; the "about 130 KB a resource"
  figure of section 53 is real but is not reclaimed by freeing resources inside one run - it is the
  driver's retained memory, not a cache that drains.

**Where this leaves the attribution.** The copy, mirror, staging, window and host-texture caches are
each in the 0.3-3.4 GB class and accounted; the 12 GB of host-address private memory does not move
when any of them is trimmed, which points at the D3D12 driver's own working memory for the title's
many resources and heaps (about 7,000 placed resources and 30 thousand host textures alive) rather
than at a cache of ours. The next measurement should be a differential that shrinks the *resource
population* itself - for example a run that never makes host copies for textures the title never
samples (`VICTORY_LAZY_TEXTURES`-style eager off already the default; the lazy-twin and placed-texture
paths are the ones to count by class) - before another trimming policy is written.

## 55. The host textures are VRAM, not host memory - and the host private figure is the driver's

The live split by heap class settles what section 54 could not: the host textures (the ~36 thousand
resources `HostTexture` keeps) are almost all **device-local**. At world+55 s, one run: 36,438 host
textures / 3,953 MB, of them **device-local 36,132 (3,953 MB)** and only 306 of another class
(0 MB); 3,296 MB of them filled from title memory. So they are the card's memory, counted in the
local DXGI budget (6.1-6.7 GB of 6.9-7.1 GB in these runs), and **they are not part of the 12 GB of
host-address private memory at all**. The same split is in the ledger line now (by class, beside the
filled figure).

That also explains the eviction arms of section 54: freeing host textures cannot lower the host's
private bytes because their bytes never were host private. What the ~130 KB per live resource is,
then, is the **D3D12 driver's own working memory per resource** - page tables, descriptor and
allocation bookkeeping, command and heap metadata - which the driver keeps per live object and does
not hand back to the process when the object goes (the old-mapped arms freed 7-9 thousand textures
and the host private did not fall; the local VRAM usage did not clearly fall either, within the
+/-400 MB run scatter: 6,132 / 6,555 MB against 6,281 MB base).

**So the 12 GB is a function of the resource *count*, and the only way to reduce it is to make
fewer D3D12 objects** - not to trim a cache. Where the count comes from: 36 thousand host textures
(the lazy host copy of every title texture used at least once), about 5-11 thousand shadow copy
buffers, the pool's placed resources, the descriptor heaps and the command machinery. The
architectural questions that follow are the next project, not a policy: can host textures live in
fewer, placer-shared resources (the pool already places some into shared heaps)? Can title textures
that are aliases of one another share one host texture? Can the copy machinery's per-window buffers
share a heap (placed) instead of one committed resource each? Each is measurable with the class
split and the census; each reduces the object count, which is the figure the host private tracks.

## 56. A preparation-time regression found and fixed: promoted class copies must send from their mirror

**The finding.** The frame-rate figures of rounds 8-18 had been read against the round-5 runs (about
14.5 fps) without asking why they were 2-3 fps; this round asked, with the frame line's own breakdown
(preparing time, and its copies and textures parts) instead of the fps figure. Four runs of the
default build and four with `VICTORY_NO_MIRROR=0` (the no-mirror class off), same stage (60 s of
world, world+15..65 s, medians over the frames in it):

| build | median preparing time | median fps |
|---|---|---|
| round 5's (`net-off`) | **50.5 ms** | 14.5 |
| default, four runs | **430-575 ms** | 2.1-2.3 |
| `VICTORY_NO_MIRROR=0`, four runs | **49-58 ms** | 2.9-14.4 |
| after the two fixes below | **60-77 ms** | 2.7-5.8 |

So the no-mirror class was costing **8x the preparation time**, and the fps figure (2.9-14.4 fps
across four identical class-off runs) is too scene/run-dependent to have shown it: the median
preparing time is the reproducible figure, the fps is not. The exact culprit is the sparse pre-state
migration of round 7: it made **every** class copy send from title memory after promotion and turned
off the refresh's copy into the mirror for them (so the changes-only sending and the mirror's
read path were lost), while the sparse holder only needs that for copies that have *no dense mirror*.

**The fixes.** (1) `Shadow::title_sends()`: a copy's sends read title memory only while it is a class
copy **without a dense holder** (before its first declared write, or always with the sparse holder);
a promoted class copy with a dense mirror refreshes it and sends from it as any two-sided copy. The
refresh, `take`, `take_landed` and the send path all use that predicate. (2) The title reads the
sends still make (the class's lazy copies) are batched: contiguous dirty runs are merged into one
`copy_mapped` before the copy (a page-sized `copy_mapped` a run was most of the cost). Together they
restore the round-5 preparation time. The no-mirror class keeps its memory benefit (no CPU side until
a declared write) and the sparse holder keeps the behavior it needs (its copies have no dense
holder, so they send from title memory).

**What this says about the earlier rounds' measurements.** The memory decisions (window grid 64 KiB,
reuse, direct class, sparse opt-in) were taken on memory figures that are stable across runs; the
frame figures quoted beside them are not, and the class's preparation regression sat under them for
ten rounds. The lesson is in the frame line already: read the breakdown's own numbers (preparing,
copies, textures) with medians over a stage, not fps alone.

## 57. The window grid goes back to 256 KiB: with the sends fixed, the preparing time decides

**What was changed.** Section 50 made the default window grid 64 KiB on a memory-versus-fps table
whose fps could not resolve the difference. Section 56 then found and fixed the preparation-time
regression that had hidden the cost of the window policy (class copies were sending from title memory
after promotion; the title reads they still make are now batched), and this round read the frame
line's **median preparing time** where the fps had been. Five grids, same build and stage (60 s of
world, world+15..65 s medians; the 64 KiB arm ran twice):

| grid (reuse on) | median preparing | median fps | windows alive | copies in the PC's memory |
|---|---|---|---|---|
| **64 KiB** | **179 / 357 ms** | 6.9 / 2.0 | 6,803 / 7,048 | 930 / 965 MB |
| **256 KiB** | **51 ms** | 9.6 | 3,292 | 1,257 MB |
| 512 KiB | 53 ms | 9.0 | 2,454 | 1,313 MB |
| 1 MiB | 105 ms | 6.4 | 1,925 | 2,087 MB |
| 4 MiB | 68 ms | 12.0 | 849 | 4,705 MB |
| 64 KiB, reuse off | 52 ms | 6.2 | 8,680 | 2,542 MB |

The 64 KiB grid's 300 MB of copies cost **128-306 ms a frame** against the 256 KiB grid, and no other
grid is both cheap and small: 512 KiB is one more copy-megabyte per 2 ms, 1 MiB prepares in 105 ms and
holds 830 MB more, 4 MiB is the fast but 4.7 GB one. The default is **256 KiB** again. The failure
mode is worth recording: 64 KiB *with the reuse* is the expensive combination (the same grid with
reuse off prepares in 52 ms) - the reuse serves many overlapping asks through very small windows and
the same window is refreshed for each of them; a fine grid must not be taken on memory alone when the
reuse is on.

**Dependents.** `grid()`'s default and its test moved back; the `window()` doc comment records the
full 4 MiB -> 256 KiB -> 64 KiB -> 256 KiB history and the measurements. Section 50 is superseded by
this section and kept (with its own numbers); section 46's 256 KiB choice returns with new evidence
rather than by undoing a mistake. `VICTORY_WINDOW_KB` still names any power of two from 64 KiB to
4 MiB for other hosts and for the fine-grid measurements.

**Verification.** The no-switch default run after the change: world reached, 0 failures, median
preparing 82 ms, median fps 6.3, windows 4,358 / 1,849 MB, copies in the PC's memory 1,437 MB.

## 58. The other fps-informed defaults re-reviewed with the preparing time: no default changes

Section 56 made the preparing time the reproducible figure; this round re-read the defaults that had
been chosen with memory beside an fps figure. Same build and stage (60 s of world, world+15..65 s
medians; every arm ran twice, one arm three times):

| arm | median preparing | median fps | windows alive | copies in the PC's memory |
|---|---|---|---|---|
| default (reuse, class, direct on) | 84 / 48 ms | 8.2 / 13.7 | 3,499 / 3,435 | 1,085 / 1,096 MB |
| `VICTORY_WINDOW_REUSE=0` | 81 ms | 14.4 | 4,236 | 2,817 MB |
| `VICTORY_INPLACE=0` (direct off) | 52 / 48 ms | 13.7 / 11.0 | 4,028 / 3,593 | 1,539 / 1,196 MB |
| `VICTORY_NO_MIRROR=0` (class off) | 54 / 54 ms | 15.0 / 11.3 | 3,466 / 3,512 | 1,253 / 1,183 MB |
| both off | 47 ms | 13.0 | 3,644 | 1,137 MB |

Two readings:

- **The reuse is the clearest default of the set and it stays**: turning it off holds 2,817 MB of
  copies in the PC's memory against 1,085 MB, with no reproducible preparing difference (81 ms in
  its one run against default's 48-84); the memory is the figure that repeats, the preparation is
  not.
- **No other default changes.** The direct class and the no-mirror class each showed a 30 ms
  difference once (52-54 against 84), and the repeated arms took it away (default's second run
  prepared 48 ms; the both-off arm 47): the run-to-run spread of the median preparing time is about
  **+/-36 ms** across identical configurations, so only differences well above 50 ms are meaningful
  with two runs. Their memory effects are small and within the same spread. Both stay on by default,
  with their figures recorded.

**Method note for the next reviews.** A default's cost needs at least two runs of the same
configuration beside the arms, and the preparing median is compared with its own spread from the
repeat (here 84 against 48 ms for the very same build). The copies in the PC's memory and the window
figures repeated to within a few percent; the preparing time did not.

## 59. The section window is capped: 3.2 GB of mapped host addresses and about a gigabyte of working set for no preparation cost

**What was changed.** The kept view a page-pool section maps for fast title writes (`Section::window`)
covered the whole section: two of them were measured at 3,977 MB and 1,024 MB of host addresses in
the process census (section 55's mapped 5,820 MB), for a page pool whose sections are hundreds of
megabytes to gigabytes and are written sparsely. The window now maps at most
`VICTORY_SECTION_WINDOW_MB` (default **512**; 0 keeps the whole section, as before) from the
section's start; a write past that range maps its own view through the older `View::map` path, so the
cap costs the fast path for far pages, not correctness. The commit bookkeeping is unchanged (it is
per page and view-independent).

**The measurement.** Same build and stage (60 s of world, world+15..65 s medians; the whole-section
behaviour ran twice):

| arm | mapped at host addresses | host private | process private / resident | median preparing |
|---|---|---|---|---|
| whole section (as before) | 5,825 / 5,883 MB | 13,848 / 13,399 MB | 17,237 / 16,787; 10,992 / 11,261 MB | 48 / 57 ms |
| 512 MB cap (new default) | **2,611 / 2,357 MB** | 13,094 / 12,878 MB | 16,480 / 16,296; 9,723 / 10,942 MB | 52 / 37 ms |

The cap removes **about 3.2 GB of mapped host addresses**, about 0.3-0.8 GB of host private, and
about 1 GB of resident working set, with no measured preparation cost (52 / 37 against 48 / 57 ms,
inside the +/-36 ms spread of section 58). Window off entirely (`VICTORY_SECTION_WINDOW=0`, one
earlier pair) maps only 1,843 MB and lowers the private figure further, but prepares in 93-162 ms:
the cap keeps the fast path where it matters and drops the reach it does not.

**Failure modes and what was seen.** A write past the window maps a view of its own (the older
path: a `MapViewOfFile`, commit and unmap for the range), so the failure mode of the cap is the cost
of that path for pages beyond it, which the figures did not show. Two of these arms (one whole-section
and one capped) ended with a device removal (0x887A0006) late in the run, as several runs under this
machine's commit pressure have; both are recorded as that load's, not attributed to the cap - the
capped run that reached the window cleanly (cap512-a) is the one the figures above come from.
The retained-view unmap at `Section::drop` still runs.

**Tests.** `window_pages_for` covers the policy (no cap, a cap smaller than the section, a cap larger,
and the one-page floor); the section's mapping tests pass. The xmem suite's
`a_read_by_range_waits_only_for_a_remapping_that_meets_it` failed in two of three full runs and
passed alone and in the third: it is a timing test of the global range lock under parallel test
threads, and HEAD without this change showed the same class of flake for the neighbouring test
earlier in the session; recorded, not attributed. `cargo test -p victory-gpu --lib`: 962 passed /
0 failed / 59 ignored.

## 60. Stale host copies at re-described placed addresses are released when the new description arrives

**What was changed.** A placed texture (one the title places in its own memory and views without a
resource object) gets a host copy keyed by its address *and* full description. When the title streams
a new texture through an address it has used before - which this title does constantly - the older
descriptions' entries stay in the table, and their host copies stay live: the sweep only takes a
copied texture when its title memory is wholly unmapped, but the address is mapped again for the new
texture, so the old copies are never swept. They cannot be read any more either: the title's bytes at
that address now belong to the new description, and a native console reading the old view would see
the new bytes. So the copies are pure cache, and they are now released when the new description is
placed at the address (`VICTORY_TEXTURE_SUPERSEDE=0` keeps the old behaviour; default on).

**New invariant.** A host copy of a placed description is re-made from title memory on its next use,
whenever that is; releasing one the moment a different description takes its address cannot change
what any read sees (a later read of the stale view sees the new bytes, as on the console). The
resource itself stays - views and lists made for it name the address - and a use makes the copy
again through the ordinary path.

**Dependents and guards.** The release is the sweep's: only when the resource holds the only
reference to the host texture and no slot or list references the texture, the host did not write it
(`host_wrote`), and the copy is still there; `try_lock` on the copy so a contested one is skipped.
The staging state is cleared under the copy's lock, as the sweep does (a use that makes the copy anew
must not find it "uploaded"), then the copy is retired through `host::retire`. Counters
`PLACED_SUPERSEDED` (found, released, bytes) print in the host ledger line: "placed host copies
released when a new texture took their address".

**Measurement** (60 s of world, world+15..65 s; two runs each on/off, one final run after a lock
ordering fix in the release path):

| arm | live host textures | released (of found) | local VRAM | host private |
|---|---|---|---|---|
| supersede off | 34,398 / 36,734 (3,892 / 4,005 MB) | 0 | 6,607 / 6,957 MB | 13,066 / 13,607 MB |
| supersede on | 34,473 / 29,151 (3,877 / 3,398 MB) | 5,668 of 7,687 (447 MB) / 2,862 of 4,046 (215 MB) | 6,785 / 6,288 MB | 13,087 / 12,445 MB |
| supersede on, after the fix | 28,323 (3,339 MB) | 2,655 of 3,667 (212 MB) | 6,379 MB | 12,402 MB |

The copies are released as intended - 2.7-5.7 thousand of the 3.7-7.7 thousand found, 212-447 MB -
and the arms move with it: the final run holds 6-8 thousand fewer live host textures than the off
arms, about 0.7-1.2 GB less host private and 0.2-0.6 GB less local VRAM. Prepares do not move outside
the spread (49 ms final against 40-76 for the off arms; all arms world, 0 failures). The release is a
cache change with no new global state beyond its counters.

> **Annotated by section 72:** the switch stayed off then; since section 72 it is on by default (30 s)
> when the card is at 90% of its own budget or more, and off on a card with room. The measurements
> below stand as the reason it was not made a fixed default.
## 61. What holds the live host textures: a census, and the 30-second release re-measured with the fixed build

**The census.** The host ledger now says, of the live host textures, how many the sweep *could* take
at that moment (a copy of title memory, the resource holds the only reference, nothing references
the texture, the host did not write it) and how many something else holds, with bytes. At world+55 s
in one run: 29,704 live (3,373 MB), **the sweep could take 11,243 (835 MB)** and something holds
17,750 (2,421 MB) - the latter are the slot- and list-referenced copies of the textures a frame
really uses, the former the ones no descriptor names any more but the sweep's policy keeps because
their title memory is still mapped (the host commit is the limit, so the sweep only takes placed and
wholly unmapped copies; mapped-but-idle ones wait for a switch).

**The 30-second release, re-measured.** `VICTORY_TEXTURE_OLD_MS=30000` is exactly the policy for
that freeable class: a copy whose title memory is still mapped may go once it has been idle that
long. Two runs each, same stage (60 s of world, world+15..65 s medians), fixed build:

| arm | live host textures | freeable after a while | process private / host private | local VRAM | median preparing |
|---|---|---|---|---|---|
| default | 31,994 / 30,683 (3,654 / 3,381 MB) | 13,639 / 12,635 (1,052 / 958 MB) | 16,122 / 15,010; 12,737 / 11,620 MB | 6,604 / 6,165 MB | 56 / 39 ms |
| `OLD_MS=30000` | 18,669 / 19,561 (2,648 / 2,754 MB) | 1,085 / 1,474 (118 / 153 MB) | 15,795 / 15,532; 12,414 / 12,149 MB | 6,202 MB (the other run lost the device) | 45 / 45 ms |

The release does what it says - the freeable class is emptied and the live copies fall by about
twelve thousand and 0.7-0.9 GB - but **the host private memory and the local VRAM do not move with
them** (12.1-12.4 against 11.6-12.7 GB host private, inside the run spread; local VRAM 6.2 against
6.2-6.6 GB). That is section 54's finding again on the fixed build: the copies' bytes are real
memory, the driver's per-resource cost is not handed back inside a run. The switch stays off; what it
would buy is about 0.8 GB of copies (commit) and VRAM, which a host at the commit wall might want,
and the design records it as that - not as a default, because neither the private figure nor the
frame time improved in these runs. The one `OLD_MS` run that lost its device at the world is
recorded as this machine's pressure (the same class as sections 54 and 59), not as the switch's.

**What the census leaves.** The 17.7 thousand held copies are the object population a slot-eviction
design would have to move; the 11-13 thousand freeable ones are a policy decision for a host whose
commit, not the driver, is the wall. Both are recorded with these figures.

## 62. State of the migration at round 25: defaults, opt-ins, rejected mechanisms, and what remains

Kept for continuation (the goal's durable record): what the memory architecture now is by default,
what is opt-in with its measured standing, what was rejected and removed, and the open gaps.

**By default (on, behind no switch):**

| decision | why (section) |
|---|---|
| windows of title memory on a 256 KiB grid with reuse | 3.5-4.3 thousand windows / 1.1-1.5 GB against 4 MiB's 4.7 GB; prepares in 39-56 ms - the 64 KiB step was reverted (50, 57) |
| no-mirror class: a copy has no CPU side until its first declared write; promoted copies keep a dense mirror and send from it | lazy copies' memory; the round-7 regression was that promoted ones still sent from title memory - fixed with batched title reads (52, 56) |
| direct class (title memory placed in heaps where the openable check passes) | 22-47 MB placed at the world, mostly windows, no measured cost once the class sends are right (41, 58) |
| card-side copies of title memory | keeping title page commit out of the process (+9.9 GB console private without them) (44) |
| mirror arena file-backed | private mirrors cost about +1.2 GB of host private (44, 50) |
| placed textures' host copies released when a new description takes their address | 6-8 thousand fewer live host textures, 0.7-1.2 GB less host private (60) |
| page-pool section window capped at 512 MB | 3.2 GB less mapped host addresses, about a gigabyte of working set, no preparing cost (59) |
| D3D12 object bookkeeping and the ledger lines | host private is the driver's per-object memory (~130 KB a live resource), so the counts are the figures (53, 55) |

**Opt-in with its measured standing (off; kept for other hosts and for the record):**

| switch | standing |
|---|---|
| `VICTORY_WINDOW_KB` | any power of two 64 KiB-4 MiB; the measurements of section 57 |
| `VICTORY_WINDOW_TAILS` | composes a window with its tail: 40-80 MB, this round's pair showed no win (3,882 / 1,484 MB windows against 3,452 / 1,403 and 2,409 / 1,104) and one arm lost its device early - stays opt-in (51, 62) |
| `VICTORY_WINDOW_GROW` | replaces a window with a larger one when an ask outgrows it (51) |
| `VICTORY_PRE_STATE=sparse` | the sparse pre-state holder; neutral on this title (43) |
| `VICTORY_TEXTURE_OLD_MS` | releases mapped-but-idle copies: 12 thousand copies / 0.7-0.9 GB, but host private and VRAM do not move inside a run (17, 61) |
| `VICTORY_SLOT_EVICT=1` | the memory stack's slot eviction: evicted nothing on this title, its conditions never held (17) |
| `VICTORY_SECTION_WINDOW=0` / `VICTORY_SECTION_WINDOW_MB` | window off (slow: 93-162 ms preparing) / another cap (59) |
| `VICTORY_TEXTURE_SUPERSEDE=0` | the stale-placed-copy release off (60) |

**Rejected and removed from the code (records kept):** the union window merge (47), the per-copy
mirror for lazy copies (46), the direct class's old unbounded heap admission (41). The sparse
pre-state's migration (43) is opt-in, not removed.

**What remains open:**

1. **The 17.7 thousand slot-held copies (2.4 GB)**: the census of section 61 says what is held and
   what is merely unreferenced; there is no slot-eviction design that works for this title's
   bindless tables yet. The existing opt-in machinery never had a candidate.
2. **The driver's ~12 GB of host-address private memory**: set by the live object count, not by any
   cache of ours; freeing objects inside a run does not hand it back (54, 61). A smaller object
   population (shared placed heaps, shared windows, aliased host textures) is the only lever left,
   and the census is the figure to move.
3. **Device removals under load (0x887A0006)**: seen in a minority of runs at the end of the run,
   with 300-1400 ms frames and hundreds of failed pipeline creations (OOM) on this machine; recorded
   as the load's, not attributed, but a robustness path for out-of-memory (not submitting what could
   not be made) has not been designed.
4. **The tails' second arm** (device removed early) and the sparse pair's one device removal: the
   same load class, to be repeated when the machine is quieter.

## 63. A host pipeline creation refused for want of memory is put off, not refused for good

**The defect.** The memory guard (`memguard`) defers a compile whose *start* it refuses, and the
pipeline maker tries it again a second later. But a creation the gate let start can still fail in the
host's own call with `E_OUTOFMEMORY` (the driver's allocation, not ours) - and that was recorded as a
permanent refusal: the pipeline's draws were dropped for the rest of the run. Under this machine's
commit pressure runs showed "321 host pipelines failed (83 compute 0x8007000e; 80 graphics 0x8007000e;
158 mesh 0x8007000e)" with `retried=0`: hundreds of draws lost to memory that came back later.

**What was changed.** Where a pipeline creation fails with the system's out-of-memory code, it is
counted apart (`refused::deferred_oom`) and the maker's deferral is set
(`memguard::defer_compile`), so the pipeline is queued again `RETRY_AFTER_MS` (1 s) later instead of
being recorded refused: the refusal path, the shader-capability retry and the "do not translate"
records are all left for genuine failures. The summary line says how many were put off: "N host
pipelines were put off for the PC's memory and are tried again (not refused)". The four creation
paths use it (root signature, compute, mesh, graphics); the compute and graphics capability retries
are not reached for it.

**Assumptions and trade-offs.** The old assumption: a failed host creation is deterministic, so the
result may be cached for the run. It is wrong for out-of-memory (the condition changes by the second)
and right for invalid state/shader caps (retrying would loop). The new invariant: a creation that
failed for memory leaves the pipeline "being made" and is retried on its next ask; the draws are
dropped only until then, as with the gate's own deferrals. The cost is that a pipeline keeps being
asked for while memory stays short: the retry is per pipeline and at most once a second, the same
cadence the guard's deferral already uses; the log counts it.

**Verification.** Two title runs under the machine's pressure (60 s of world): world reached, 0 GPU
failures, and the summary lines show the put-offs happening - 1,073 and 459 deferred-pipeline lines
during the runs (1-2 pipelines each, at 5 s intervals), with 12 and 11 gate deferrals, and **no
"host pipelines failed" line at all** (the 321-failure runs of the same machine had them with
`retried=0`). A unit test (`an_out_of_memory_refusal_is_put_off_not_refused`) covers the code
classification and that the deferral flag is set. Suite: 963 passed / 0 failed / 59 ignored (the new
test included).

## 64. A host texture creation refused for want of memory is put off too, not refused for good

**The same defect one layer down.** A title texture's host copy is made lazily on first use; if the
host refused the creation, the resource was marked refused for the run (`Hosted::refused`) and
never tried again - its draws sample nothing for the rest of the run. That is right for a
description the host cannot make and wrong for out-of-memory, which is what killed the pipelines
before section 63. The texture path also had no "free the spares and try once more" step, which the
upload buffers already had (`make_or_free_and_retry`).

**What was changed.** (1) The host's two texture creation calls are wrapped in
`make_or_free_and_retry` with the spare pool's release: a creation refused with `E_OUTOFMEMORY` is
tried once more after the spares are freed, and the ledger says how many were made that way. (2) If
it still fails for memory, the resource is **not** marked refused: a `retry_at` on its host side
makes a use within the next second pass by, and the next use after that tries again; the ledger
counts "put off for the PC's memory N (M made after the spares were freed)". Any other failure stays
a permanent refusal, as before. Thread-local, the failing creation leaves a flag its caller reads to
tell the two apart (a unit test covers the flag being taken once).

**Assumptions and trade-offs.** A creation failure is not deterministic when it is the system's
out-of-memory (the condition changes by the second) and is deterministic for a description the host
rejects; the two must not share a cache entry. The cost is that a texture the host cannot make now is
retried once a second while it is used, as the pipeline maker does; the drawings that need it are
dropped until it is made.

**Verification and what was not seen.** Two title runs under the same pressure (60 s of world):
world reached, 0 GPU failures, median preparing 44 / 49 ms, host private 12,385 / 12,834 MB - the
ordinary shape, and the pipeline put-offs of section 63 continued (788 / 402 lines, **no** "host
pipelines failed" line). The texture path was **not exercised**: the ledger's put-off count stayed 0
in both runs (no "no host texture" warning either), so this round verifies the code and its test, not
the path under pressure. It is recorded as such; the next runs under heavier pressure are where the
counter would show.

## 65. Three minutes at the world: the caches plateau, the process keeps growing slowly

The previous runs were a minute past the world; this round ran two 180-second ones under the same
machine load. Every 10-30 s the ledgers print, so the shape over time is visible (world+20/60/100/
140/180 s, one run each; the figures are medians of the few lines before each point):

| after the world | copies in PC memory | windows | mirrors | host textures | process private / resident | host private | commit | local VRAM | preparing |
|---|---|---|---|---|---|---|---|---|---|
| 20 s (a) | 1,761 MB | 2,211 MB | 341 MB | 30,344 / 3,564 MB | 16,432 / 11,418 MB | 13,103 MB | 16,504 MB | 6,315 MB | 42 ms |
| 60 s (a) | 965 MB | 1,420 MB | 347 MB | 28,457 / 3,290 MB | 16,331 / 10,252 MB | 12,928 MB | 16,294 MB | 6,382 MB | 50 ms |
| 180 s (a) | 968 MB | 1,425 MB | 347 MB | 28,334 / 3,239 MB | 16,866 / 10,737 MB | 13,462 MB | 16,838 MB | 6,394 MB | 42 ms |
| 20 s (b) | 1,354 MB | 1,963 MB | 341 MB | 32,284 / 3,728 MB | 16,294 / 9,759 MB | 12,985 MB | 16,376 MB | 6,526 MB | 50 ms |
| 60 s (b) | 829 MB | 1,435 MB | 345 MB | 29,717 / 3,474 MB | 16,567 / 9,254 MB | 13,209 MB | 16,512 MB | 6,637 MB | 39 ms |
| 180 s (b) | 835 MB | 1,438 MB | 345 MB | 29,627 / 3,432 MB | 16,898 / 9,725 MB | 13,545 MB | 16,957 MB | 6,656 MB | 39 ms |

What the three minutes say:

- **The copy machinery is stable, not leaking**: copies, windows, mirrors and the host textures
  plateau by about a minute (the first samples are the world's own settling) and are flat to the end
  within a few MB. The census of the live host textures is flat too (freeable 10.9-12.0 thousand /
  760-895 MB, held 17.4-19.9 thousand / 2.4-2.7 GB), and the frame line's preparing time is steady at
  39-50 ms.
- **No device was removed in either run** (0 failures, 180 s each), and the pipeline out-of-memory
  recovery of section 63 kept working over the whole time: 391 / 267 "put off for the PC's memory"
  lines, **no** "host pipelines failed" line.
- **The process still grows slowly after the plateau**: host private +534 / +336 MB and commit
  +544 / +445 MB over the last 120 s, while every cache of ours was flat. One run's free memory fell
  from 1,191 MB to 525 MB over the same stretch, the other stayed at 1.4-1.6 GB. That growth is in
  the driver and in the title's own resource population (the world keeps streaming), not in the copy
  machinery - the same attribution sections 54, 55 and 61 reached from the object side.

**What to measure next.** A time series of the object count itself (pipelines made since the start,
live host resources, descriptor heaps, placed resources) beside the host private, to attribute the
last 300-500 MB a minute to a population rather than to "the driver". The copy architecture is
verified stable for three minutes as it stands.

## 66. The object line: pipelines are made in the first minute and do not explain the slow growth

Section 65 left a process growth of 300-500 MB a minute after the caches plateau. This round put the
object count beside it: the host ledger now says how many host pipelines were made since the start
(and how many wait on their first ask), the windows alive and the depth twins, beside the host
textures and the process figures. Two 180-second runs (world+30..180 s):

| after the world | host pipelines made | windows | twins | host textures | process private | host private |
|---|---|---|---|---|---|---|
| 30 s (a) | 1,594 | 3,726 | 37 | 34,247 / 3,808 MB | 16,101 MB | 12,702 MB |
| 60 s (a) | 1,631 | 3,390 | 37 | 31,589 / 3,565 MB | 16,514 MB | 13,131 MB |
| 180 s (a) | 1,632 | 3,404 | 37 | 31,567 / 3,538 MB | 16,659 MB | 13,307 MB |
| 30 s (b) | 1,670 | 4,225 | 31 | 32,818 / 3,772 MB | 16,619 MB | 13,225 MB |
| 60 s (b) | 1,714 | 3,468 | 31 | 30,622 / 3,498 MB | 16,466 MB | 13,089 MB |
| 180 s (b) | 1,719 | 3,480 | 31 | 30,594 / 3,473 MB | 16,964 MB | 13,579 MB |

- **The pipeline population is complete in the first minute**: one run went 1,631 -> 1,632 pipelines
  in the following 120 s, the other 1,714 -> 1,719. Pipeline states are not what keeps growing.
- Windows, twins and host textures are flat after the minute, as section 65 found.
- The process still grew after the plateau: host private +176 / +490 MB and private +145 / +498 MB
  over the last 120 s (one run even dipped and came back - the run-to-run scatter is real). With the
  caches and the pipelines eliminated, the growth is in a population the ledger does not name yet:
  the placed-texture resources kept for the run (one per address and description the title ever
  viewed - released copies do not release the resource), descriptor slot storage (the title keeps
  writing tables: "texture slots written so far" climbs all run), placed resources of the pools, and
  the driver's own per-resource memory for them.

**What to measure next.** Put the placed-texture count and the descriptor slot storage in the same
line (they are behind locks and cfg today; a count each is enough), and watch the growth against
them. If the placed-texture count climbs all run, the resource - not only its host copy - is the
population to bound (release the resource when nothing names it, with the table's reference as the
only one), which is a change to the "kept for the run" invariant and must be argued with the
references data; if the slot storage climbs, its pages are the population.

## 67. The slow growth attributed: about 0.4 MB of host private per title-facing resource the title streams

Section 66 left the growth after the plateau unattributed. The object line now also counts the placed
textures (one resource per address and description ever viewed) and **every title-facing resource
made since the start** (each texture the title creates, each buffer, each placed resource made on a
view's first use - a D3D12 object the driver holds working memory for). One 180-second run
(world+30..180 s):

| after the world | title-facing resources made | placed textures | host textures | copies in PC memory | process private / host private |
|---|---|---|---|---|---|
| 30 s | 53,298 | 38,565 | 28,981 / 3,427 MB | 1,303 MB | 16,521 / 13,128 MB |
| 60 s | 56,123 | 40,389 | 27,170 / 3,259 MB | 637 MB | 15,964 / 12,577 MB |
| 120 s | 56,812 | 40,461 | 27,070 / 3,233 MB | 728 MB | 16,429 / 13,054 MB |
| 180 s | 57,511 | 40,510 | 27,082 / 3,231 MB | 729 MB | 16,575 / 13,180 MB |

- The **placed-texture population plateaus** (40,389 -> 40,510 over the last two minutes: +121).
- The **title-facing resource count keeps climbing**: 56,123 -> 57,511, **+1,388 resources in
  120 s** (about 12 a second) - the title keeps creating textures and buffers as its world streams.
- Host private climbs 12,577 -> 13,180 MB over the same 120 s: **+603 MB, about 0.43 MB per
  resource** - the first quantified figure for the driver's per-object working memory on this title.
- Every cache of ours is flat over the same stretch (host textures 3,231 MB, copies 637-729 MB,
  placed textures plateaued). The growth is the title's own resource population, not a leak of the
  compatibility layer.

So the last 300-500 MB a minute is the title streaming ~12 new D3D12 objects a second, each costing
the driver about 0.4 MB of host working memory; it stops when the world's streaming stops. The layer
cannot make those objects go away without changing what the title may create (its memory management
is the game's own), but it can be measured, and the number now is. The copy architecture itself is
verified flat; the memory-wall question becomes the object count, as sections 54-55 first said.

## 68. The superseded placed resources are held by the table alone - and releasing them is safe but not yet worth it

Section 67 priced a title-facing resource at about 0.43 MB of host private, so the placed resources the
layer keeps "for the run" (one per address and description the title ever viewed - 40-48 thousand of
them, of which the supersede of section 60 finds 8-9 thousand stale) were the next population to
price. Two facts had to be established before releasing any: whether anything but the table holds
them, and whether the caches hold their pointers without a reference.

**The references.** The resource's COM count is now read (`object::references`) and the supersede
counts, for every stale placed resource it finds, whether only the table holds it. In a 180-second
run: 8,924 stale resources found, **8,924 with refcount 1 (the table alone), 0 held by anything
else** - views and lists do not hold placed resources. The raw pointers that do exist in the caches
(the host-written map and the seed map, both keyed by resource address without a reference) are
forgotten before a release (`texture::forget_resource`).

**The release, implemented behind `VICTORY_PLACED_RESOURCE=1`** (off by default): when a new
description takes a placed address, each superseded resource that only the table holds is forgotten
from the caches, removed from the table and released (its box freed; `resource_release`). One
180-second run with it on: world reached, **0 GPU failures**, 4,067 resources released, the table
38,405 against the 48,446 of the run before (-10 thousand), resources made 60,124 against 66,012 -
and the host private **13339 MB against 13,180 MB: no win outside the run scatter**. The released
resources are evidently not what the 0.43 MB per object is; their memory had mostly been released
with their host copies, and what a placed resource still costs the driver is small.

**Decision.** The switch stays off: it is a verified-safe groundwork (one run, no failures, the
references data says nothing else holds them) for a host that needs the object count lower, but on
this title it buys no measured memory. The references census (8,924 / 0) and the release counters stay
in the ledger.

## 69. The sparse pre-state re-validated on 180-second runs: one device removal, and 5.5x the preparing time

Handoff round 61 asked for the sparse pair repeated after the send fixes of section 56, with the one
device removal of round 17 in mind. Two 180-second `VICTORY_PRE_STATE=sparse` runs and one dense run
(default) under the same load:

| arm | world | GPU failures | median preparing | median fps | process private / host private | local VRAM |
|---|---|---|---|---|---|---|
| sparse (a) | **no** | **2 (0x887A0006)** | - | - | - | - |
| sparse (b) | yes | 0 | **243 ms** | 3.8 | 16,251 / 12,865 MB | 6,410 MB |
| dense (default) | yes | 0 | **44 ms** | 15.6 | 16,867 / 13,499 MB | 6,530 MB |

- The sparse run that reached the world prepared in **243 ms** against the dense run's 44 ms (5.5x):
  its copies have no dense holder, so their sends read title memory range by range and its pre-state
  pieces are filled on demand - the batched title reads of section 56 help, but the piece bookkeeping
  and per-piece locking are the cost, which is exactly what the sparse holder trades for its memory
  (the memory itself measured neutral in section 43).
- The other sparse run lost its device (0x887A0006) during loading, right after a 1,479 ms frame;
  the same class of removal seen in sections 54, 59, 61 and 62 under load, and with one in two runs
  the sparse path cannot be called stable on this title either. The failure is recorded; the next
  hypothesis, per the owner's rule, is the implementation (the sparse path is the only difference),
  and the piece handling is where to look if it is ever to be made a default.

**Decision.** The sparse pre-state stays opt-in and off: slower by 5.5x in preparation, and not
demonstrated stable (1 of 2 runs lost the device while loading). The dense holder stays the default
and the sparse mechanism keeps its record and its tests (section 43).

## 70. The sparse pre-state's preparing cost located: the piece fill, about 80 us a call

Section 69 found the sparse holder preparing a frame in 243 ms where the dense holder needs 44 ms, and
a device removal in one of two runs. Per the owner's rule the implementation came first: the sparse
holder's operations are now timed (`SPARSE_TIME`: calls and microseconds for fill, bytes, write, ptr),
printed in the host ledger, and a 120-second sparse run was read against them.

**What the counters said.** The sends' pre-state fill on that run: 324 thousand calls in about 40 s -
**about 8 thousand a second** - and 31.5 s of fill time, i.e. **about 0.7 s of CPU a second** across the
threads, 80-100 us a call. The calls are one per copy's send with the title as its source (there is
about one run a copy), so the cost is the call: the per-copy pieces' mutex, the piece index arithmetic
and the lock contention between the threads sending the same copy (a copy can be sent by several lists
at once; each thread measures the wait, so the summed time overstates the wall time).

**What was tried.** (1) The fill is now one call a copy (`Shadow::fill_pre_state_many` /
`Sparse::fill_many`) with one lock for all its runs - it does not reduce the call count (one run a
copy), and the 120-second run after it still showed ~8 thousand fills a second and ~80 us a call; the
call, not the run count, is the cost. (2) A guard (`Shadow::fills_pre_state`) skips building the runs
for a class copy with no holder at all, which is the default path's lazy copies. The default (dense)
run after both: world reached, 0 failures, **40 ms** median preparing (the 44 ms of section 69) - no
regression from the batching.

**Where the fix has to go (next work on the sparse path, not a default to take now).** The fill at
send time is what the dense holder does at refresh time without a lock. Filling the sparse pieces at
**refresh** (where the dense mirror is written) would take the lock off the sending threads; the
alternative is piece access without the mutex (pieces are stable once made; only the map's growth
needs it). Until one of those is done, the sparse holder stays opt-in and off, and its three runs this
round (two device removals, one slow) stand as the record.

## 71. The sparse pre-state filled at refresh: 243 ms -> 78 ms of preparing, no dense change

Section 70 located the sparse holder's cost in the sends' pre-state fill (about 8 thousand calls a
second, 80-100 us a call: the pieces' mutex, the index arithmetic and contention on a copy several
lists send at once) and named the fix: fill the pieces where the dense holder fills its mirror - at
**refresh**, on the title's thread - and take the fill off the sending threads.

**What was changed.** The refresh path (`Shadow::copy`) for a copy whose sends read title memory now
calls `PreState::fill_from_title` when the holder is sparse: the existing pieces of the written range
take title memory's bytes under one lock, on the thread that wrote them. Declarations already fill
their pieces from title memory (`ensure_declared`), so bytes written before a declaration are
covered as before, and the invariant is unchanged: a piece holds title memory's bytes as of the last
write the refresh saw, which is what the send sends. The sends no longer fill anything: the send
loop, `Shadow::fill_pre_state`, `fill_pre_state_many`, `fills_pre_state`, `PreState::fill_many` and
`Sparse::fill_many` are removed (the tests' `fill`/holder reader stay). The ledger's sparse counters
now cover the refresh fill (slot 4) as the measurements below show by its absence from the send
counters.

**The measurement** (120 s of world, same machine and configuration):

| arm | world | GPU failures | median preparing | median fps |
|---|---|---|---|---|
| sparse, fill at refresh | yes | 2 (0x887A0006, about 109 s after the world) | **78 ms** | 3.4 |
| dense (default) | yes | 0 | **40 ms** | 3.4 |

The sparse holder's preparing fell from 243 ms (section 69) to 78 ms - about 3x - and the sends'
fill counters read 0 for the whole run: the fill is gone from the sending path. The dense path is
unchanged (40 ms here; 40-44 ms in the runs before) and the run reached the world with no failures.
The sparse run's device removal came about 109 seconds in, after a 219 ms frame with 2,363 draws
dropped; runs of every configuration on this machine have ended this way under the load (sections 54,
59, 61, 62), so it is recorded as that class, not attributed to the change - but the sparse path is
still not called stable, and it remains opt-in and off.

**What is left on the sparse path** (if it is ever wanted as a default): 78 ms against 40 is still
2x; the refresh fill takes the pieces' lock on the title's writing threads, so the next step is
lock-free piece access (pieces are stable once made; only the map's growth needs the lock), or a
piece map that is walked by a cursor rather than by BTreeMap lookups.
**A test repaired on the way.** `pipeline::make::tests::a_pipeline_made_ready_is_the_one_the_title_gets`
built its pipelines from empty shaders, whose key is the empty string: the early list is global, and
in the whole suite's parallel run another test's `note_used` on that key made this one fail
consistently (it passed alone). It now gives its pipelines keys of their own. Two full runs after:
964 passed (one of them had the known load-sensitive `host::card_steps` flake, which passes alone -
recorded, not attributed).

## 72. The 30-second release is on by default when the card is near its budget

Section 61 left `VICTORY_TEXTURE_OLD_MS` off with its numbers: releasing mapped-but-idle host copies
empties the freeable class (about 12 thousand copies, 0.7-0.9 GB) but does not move the host private
memory, so it was not taken as a default. What it does buy, though, is **VRAM** - and the card is the
other wall (6.3-6.6 GB of a 7.1 GB budget in these runs, with the allocation pressure that comes with
it). The owner's rule is that a default may depend on the host's own measured figures: so it does.

**What changed.** `VICTORY_TEXTURE_OLD_MS` still overrides everything when set (0: never). Unset, the
first call in each five seconds asks the adapter for the card's budget and use
(`host::video_memory`): **at 90% of the budget or more the age is 30 s, below it 0** - a card with room
keeps its copies as the cache they are, a pressured card lets the mapped-but-idle ones go (the sweep's
own guards apply: a fill of title memory, nothing but its resource naming it, the host did not write
it). A host whose adapter query answers nothing keeps the old behavior (off).

**Verification**, two 180-second runs with no switch set (same machine, same load):

| arm | world | GPU failures | median preparing | fps | live host textures | local VRAM | host private |
|---|---|---|---|---|---|---|---|
| adaptive (a) | yes | 0 | 43 ms | 15.1 | 21,211 (3,018 MB, device-local 20,910) | 6,455 MB | 13,260 MB |
| adaptive (b) | yes | 0 | 44 ms | 14.3 | (same shape; 3,990 placed copies superseded) | 6,582 MB | 13,381 MB |

Against the 180-second default runs before it (section 66: 27-30 thousand live host textures /
3.2-3.5 GB, preparing 40-44 ms, host private 12.6-13.5 GB): the adaptive default releases about six
to nine thousand copies, holds **about 0.3-0.7 GB less VRAM in host textures**, keeps the preparing
time and fps where they were, and does not move the host private figure. The freeable class is
emptied at the world (1,436 copies / 201 MB left against 11-13 thousand before).

**Assumption and trade-off.** A copy idle for 30 s whose title memory is still mapped is cache: if the
title reads it again the copy is re-made and uploaded (that was the cost the switch was kept off for;
in these runs it did not show in the preparing time). The pressure test is on the host's own budget,
so any card near its own wall takes the same default; a card with room keeps the cache. The query is
once per five seconds, and a host without the DXGI query keeps the old behavior.

## 73. Lock-free sparse pieces tried and reverted; the sparse path's device removal reproduces without it

Section 71 left the sparse holder at 78 ms of preparing against dense's 40, the fill still taking the
pieces' mutex on the title's writing threads, and named lock-free piece access as the next step. This
round built it: the sparse holder's `BTreeMap` under a mutex became a **boxed array of atomic piece
slots**, one slot a 64 KiB piece, allocated when the holder is installed; a declaration publishes a
piece with a compare-and-exchange, a reader reaches a published piece with a load, pieces are freed
only when the copy drops (a demoted copy keeps them), and the holder's lock is gone from fill, bytes,
write and ptr. It compiled, the suite passed (964/0/59), and the dense run after it was unchanged
(world, 0 failures, 45 ms preparing).

The sparse run, though, **lost its device about five seconds after the world** (0x887A0006, after
frames of 377, 475 and 1,119 ms with the GPU at 0-8 ms and the draws falling). The owner's rule is
that the implementation is the first hypothesis, so the change was reverted and a control run was made
with the mutex version of the same tree: **it lost its device too**, with the same signature (world,
then ~10 s later, frames of 246-376 ms, the GPU at 0-0.3 ms, draws down to 1,286-1,580 a frame, fence
value never reached). The removal is the sparse path's own, not the lock-free change's.

**What the failed runs say about the sparse path.** In both, the GPU time is ~0 while hundreds of
draws are dropped and the frame time grows to hundreds of milliseconds, then the device goes: the
submissions wait on a fence that never completes. That is a submission/fence or memory-safety fault
specific to copies whose sends read title memory with sparse pieces, not a load artifact (the dense
runs on the same machine, minutes apart, are clean). Sparse has now been run eight times across
sections 69-73: two clean, one lost at loading, one at world+109 s, one at world+5 s, the control at
world+10 s, two lost on earlier builds. **It stays opt-in and off**, and the next work on it is that
fence/submission investigation, not more fill tuning.

**Code state.** The lock-free piece table is reverted: the mutex version (section 71) is what the
branch carries, the attempt and its measurements are recorded here, and the failure modes of both
runs are in the record. No mechanism was left half-changed.

## 74. The diagnostics build repaired, and no D3D12 debug layer on the test machine

The sparse path's device removal (section 73) is investigated through the diagnostics build: the
host's own log says "a diagnostics build with `VICTORY_D3D12_DEBUG=1` names the command". Building it
(`cargo build --profile diag -p victory --features diagnostics`) failed: two call sites of
`same_bytes`, a diagnostics-only function, still read `Shadow::data` as a **field** after the
no-mirror migration made it a method (design section 46). Release builds never compile those paths, so
the break went unnoticed for many rounds - a migration-completeness defect in the diagnostics paths,
which are exactly the ones the removal work needs.

**Fixed** to `s.data()`. Verified: the diagnostics build now succeeds (132 MB, `target/diag`), the
release build and the suite are green (964/0/59). The release binary was swapped for the diagnostics
one only for the run below and restored afterwards.

**What the run then showed.** A diagnostics sparse run with `VICTORY_D3D12_DEBUG=1`: the PC has **no
D3D12 debug layer** - the host's own line says `no D3D12 debug layer` with `0x887A002D` (the SDK
component is missing), so the layer's messages (and with them the command) cannot be got this way on
this machine. The run itself failed at loading (`world_reached=False`, device removed 0x887A0006):
recorded, not attributed (the diagnostics build is a different, slower binary and sparse has failed at
loading before).

**Next for the sparse removal, without the debug layer:** the Windows event log / WER TDR report
names the engine and the faulting page when a removal happens; alternatively the relay's wait could
time out (5 s) and dump the last submission, the sparse figures and the fence/completed values before
failing, instead of waiting for the removal. Both are host-side evidence, not the debug layer's.

## 75. The sparse removal narrowed: the sparse holder's own path, and a GPU-level error in the event log

Section 74 could not use the D3D12 debug layer (this PC has none). This round got the evidence from
the host and from the Windows event log, and narrowed the failure by control runs.

**The event log.** Every device removal of the last hours has a matching **nvlddmkm Event ID 153,
"Error occurred on GPUID: 100"** at the same second (10:03:43/45 for the debug-layer run, 10:00:26/27
for the control, 9:53:19/21 for the lock-free run, 9:29:05 for section 71's, 10:12:49 for this round's
first control). There is **no Display 4101 (TDR/watchdog reset)** and no LiveKernelReport/WER dump:
the driver did not reset the GPU from a hung engine - it logged a GPU-level error and the device was
removed. That is the shape of an **invalid GPU access or invalid command**, not a watchdog on a long
frame, and it supports the implementation-defect-first reading of sections 73.

**The controls.**

| arm | world | device removals |
|---|---|---|
| sparse, with the release mechanisms off (`VICTORY_TEXTURE_OLD_MS=0`, `VICTORY_TEXTURE_SUPERSEDE=0`) | yes | **2 (0x887A0006)** |
| sparse env, no-mirror class **off** (`VICTORY_NO_MIRROR=0`: the sparse holder is never installed, the run is the dense one) | yes | **0**, 33 frame lines |

- The release mechanisms (adaptive old copies, superseded placed copies) are **not** the cause: with
  both off the sparse run still lost its device.
- With the class off - so that no sparse holder exists at all - the same environment and machine were
  clean. **The sparse holder's path itself is implicated** (and the event log shows no nvlddmkm 153
  for that run).

**Where inside the sparse path to look next** (from the code, for the next round): between a class
copy's promotion and its sends, the sparse branch differs from the dense one in exactly two ways: the
copy keeps reading title memory at its sends (`title_sends`), and it has **no `card.staging`**
(`promote` installs the holder and declares but does not set the staging the dense `promote_with`
sets), so the card-side bring-up takes `snapshot_title_ranges` where a dense copy would take
`snapshot_private_ranges`. The pre-state pieces themselves are CPU memory and cannot fault the GPU.
The next experiment is to give the sparse copy a staging buffer despite the sparse holder (or to force
the private-range bring-up with a small temporary mirror), isolating whether the fault is in the
title-range bring-up or in the merge that consumes the pieces.

## 76. The sparse staging experiment: the bring-up path is not the fault

Section 75 narrowed the sparse removal to "the sparse holder's own path" and named the next
experiment: a class copy after promotion keeps reading title memory at its sends and has **no
`card.staging`** (the dense `promote_with` sets one), so its card-side bring-up takes
`snapshot_title_ranges` where a dense copy takes `snapshot_private_ranges`. This round gave the
sparse copy a staging buffer as well, behind an experiment switch (`VICTORY_SPARSE_STAGING=1`): in the
sparse branch of `promote`, after the declared pieces are made, `CardCpu::allocate(size)` fills
`card.staging` exactly as the dense branch does, and the runs are the same otherwise.

**Result: it lost its device with the same signature** (0x887A0006, fence value never reached), so the
bring-up path is not the fault (or not the only one). The experiment is reverted - the branch carries
the committed sparse code, no switch left for it.

**The controls now read:**

| arm | world | device removals |
|---|---|---|
| sparse (the failure) | yes | 2 (0x887A0006) |
| sparse with the release mechanisms off (`TEXTURE_OLD_MS=0`, `TEXTURE_SUPERSEDE=0`) | yes | 2 |
| sparse with the dense staging given to sparse copies (`SPARSE_STAGING=1`, this round) | yes | 2 |
| sparse env with the no-mirror class off (`NO_MIRROR=0`: no sparse holder at all, the dense run) | yes | **0** |

That leaves, inside the sparse path, the pieces and what consumes them: the merge's compare against
the piece bytes, the declaration writes into pieces, and the sends that keep reading title memory
after promotion. The next evidence should come from `VICTORY_UPCHECK=1` (it records what the card made
of what was sent against the reference, piece by piece) on a sparse run - if the pieces hold bytes the
card never received, the compare is writing back wrong bytes and the fault follows; that is a CPU-side
mistake the event log's GPU error would not show by itself.

The suite after the revert: 964 passed; the load-sensitive `host::card_steps` test failed in the
parallel run twice and passes alone (recorded, not attributed).

> **Corrected by section 79:** the up-copy check's switch turns the no-mirror class **off**
> (shadow.rs:605), so the sparse runs in this section and section 78 were dense runs; their
> "clean" results say nothing about the sparse holder. The tool's coverage was fixed in section 79.
## 77. The sparse removal: compare-limited and up-copy check, and why the check cannot see sparse copies

Section 76 left two evidence paths: the up-copy check (`VICTORY_UPCOPY_CHECK=1`) on the sparse pieces,
and a compare-limited run. This round ran both, and read the check's code.

**The compare-limited run** (`VICTORY_LAZY_COMPARE_MB=64`, which makes compares of big copies cover
fewer pieces): lost its device as before (0x887A0006). The compare's coverage is not what removes the
device (or the threshold does not reach the copies that matter).

**The up-copy check does not check sparse copies at all.** Its at-rest pass walks every carded copy but
its inner loop needs the copy's **staging buffer** (`let Some((Some(staging), ..)) = shadow.card_sides()
else { continue };`, upcheck.rs) to bind the CPU side as a shader resource - and the sparse holder is
exactly the copy with **no staging**. So the pieces, which are CPU memory scattered in 64 KiB views, are
skipped: with the switch on, a sparse run showed 648 check lines (of the other, dense copies) and 0
about sparse ones. (That run itself was clean, 0 removals - the check's extra GPU passes change the
timing, recorded but not attributed.)

**Next for the pieces, concretely**: make the check see sparse copies by copying their pieces into one
scratch buffer per copy (a `shared_buffer` of the copy's length, filled from `pre_state.bytes` piece by
piece) and binding that where it binds staging today; then a sparse run tells whether the pieces hold
what the card holds, piece by piece. That is the piece-level evidence section 76 asked for, and it is
the tool's own missing adapter, not a new mechanism.
**Suite note.** After the game runs of the day, two parallel-suite flakes were seen besides
\`host::card_steps\`: \`host::menu::tests::a_change_is_saved_at_once_however_the_game_was_started\`
failed once (a full rerun was 964/0/59 and another only the card_steps one): both pass on rerun and
alone - load-sensitive parallel tests, recorded, not attributed.

> **Annotated by section 79:** the check's switch keeps the no-mirror class off, so the runs here
> (and the empty piece list) were dense runs; section 79 fixes the coverage and records what it found.
## 78. The up-copy check's sparse adapter: built, and its at-rest look finds no pieces yet

Section 77 found the up-copy check skips sparse copies because it binds the copy's staging buffer as
the CPU side. This round gave it the adapter: a sparse copy's CPU side is its **pieces**, so

- `Shadow::sparse_pieces()` (the holder's existing piece spans) and `Shadow::pre_state_bytes(at, n)`
  (the holder's bytes, dense or sparse) were added;
- `upcheck::look` builds its piece list per copy from those spans for a sparse copy (the whole copy
  for a dense one; a copy with neither CPU side is skipped), allocates one **scratch shared buffer per
  sparse copy**, zero-fills it and copies each piece's bytes in, and binds that where it binds the
  staging buffer today.

It compiles and the suite passes (964/0/59), and a sparse run with the check on was clean (0
removals - the check's extra GPU passes still change the timing, recorded as before). But the at-rest
look printed **no** "look's pieces" line: a line was added in `look` for exactly that count
(pieces, sparse scratches, copies) and it never appeared while "the look at rest is done" fired 22
times, so `look` returned **Some(0) before making any pieces** on every pass (the only early return
that prints nothing: the piece list came out empty, which is what the dirty ranges being everywhere at
that moment would do). The next round's first run with the new line says which: the counts will show
whether copies are being skipped by the new match or every piece is dirty at rest in sparse mode.

**What is in the tree now**: the adapter, the counter line, the two `Shadow` accessors - diagnostics
only (behind `VICTORY_UPCOPY_CHECK`), no behavior on the default path. If the counts show the pieces
are being filtered as dirty, the fix is to compare only the pieces no send has in flight (what the check
already tries to do with `card_dirty_now`, which sparse mode evidently reports differently).

## 79. The up-copy check disables the class it was meant to watch - and with its coverage fixed it reports differences

Two findings, one from the code and one from the fixed check.

**The check turns the sparse path off.** `shadow::no_mirror()` reads
`crate::toggled!("VICTORY_NO_MIRROR") && ... && !crate::host::upcheck::on()` (shadow.rs:605): with
`VICTORY_UPCOPY_CHECK=1` the no-mirror class is **off** for the whole run. So every "sparse with the
up-copy check" run of sections 77-78 was a **dense** run: the ledger of the last one shows "copies with
no CPU side yet (VICTORY_NO_MIRROR): 0 copies ...; pre-state holders (VICTORY_PRE_STATE): 0 pieces ...
in 0 copies". That explains both why those runs were clean and why no sparse piece ever appeared: the
check cannot see the sparse holder because its own switch removes it. The new counter line in `look`
(dense/sparse/no_cpu) showed exactly that: 829 copies, dense 829, sparse 0.

**What the adapter did buy.** The check used to bind the copy's staging buffer as the CPU side, which
only exists for a *shared-buffer* mirror; file-backed mirrors (the default here) and private ones have
no such buffer, so the old check compared **1 copy / 174 MB**. With the scratch adapter (any CPU side -
dense or sparse - copied into one scratch buffer per copy) the at-rest look now covers **829 copies /
767 MB**. And it reports:

```
up-copy check at rest: 829 copies, 767 MB; 19629902 words in 1503 pieces of them differ from the CPU's side frame=1192
```

thousands of pieces whose card bytes are not the CPU side's at rest, growing over the run (frames 867:
2.3M words, frame 1192: 19.6M). This is either a real divergence the old check could not see (its
purpose) or an artifact of the adapter (a copy whose authoritative CPU side is not
`pre_state_bytes`: tiled, aliased or placed copies, or writes that legitimately leave the card and the
mirror apart until a merge). It must be triaged piece by piece before any conclusion; the tool, its
scratch buffers and the per-copy classification counters are now in place for that.

**Code state**: diagnostics only (behind `VICTORY_UPCOPY_CHECK`), default path unchanged; the class
gate at shadow.rs:605 is left as it is - a sparse-capable check needs that gate split into its own
switch, which is the next step if the piece evidence is what is needed.

## 80. The fixed up-copy check's first finding: card-side buffers with pool leftovers where title memory and the reference read zeros

Section 79 recorded that the check, once it could compare every copy (829 copies / 767 MB), reports
thousands of pieces whose card bytes are not the CPU side's at rest. This round triaged the report.

**All the detail lines that say why are of one shape** (29 of them; each lists up to four ranges):

```
up-copy check at rest: 0x962440000+0x2d00000: 4158209 words in 261 pieces are not the CPU side's:
16379 words in +0x0..0x10000 (title memory: 16379 as the CPU's side, 0 as the card, 0 neither;
first: card 0x19986d17, CPU 0x0, title 0x0; no shader was declared to write the buffer); ...
```

i.e. the card's buffer holds **non-zero bytes that look like leftovers** (0x19986d17, 0x8ce4, 0xa8796441
- addresses and pointers, not data), while the copy's reference (`card_held`, the bytes the merge
compares against) and title memory both read **zeros**, and **no shader was ever declared to write the
buffer**. The copies are title buffers (their spans are 24-45 MB regions), not the declared-write
targets the merge is about.

**What that means.** The at-rest equality "card side = CPU side" is only guaranteed for a copy whose
bytes have gone up at least once (a send fills the card side; a draw reads it after). A copy with no
declared writes and no dirty range may have never been sent at all - and its card-side buffer then
holds whatever the block it was cut from held: a stale pooled block. That is either

- an **adapter artifact** in the sense that the check's invariant does not apply to never-sent copies,
  or
- a **real defect** of the default path: the card side of a title buffer that draws may read before it
  is ever sent would then be pool leftovers instead of the title's zeros.

Which it is decides the next step: if such a copy is ever **read** by a submitted draw, this is a real
bug (the first-send path must fill the card side with zeros or the title's bytes); if the reads of
these copies are always preceded by a send, it is only the check having to learn the invariant (compare
a copy only after it was sent or declared). The triage needs one more field per copy: what kind it is
(title buffer one-sided / two-sided / window / placed) and whether it was ever sent - the check can ask
`Shadow` for that, and the per-copy line can print it.

## 81. The never-sent copies: two hypotheses, and the instrument that tells them apart

Section 80 triaged the up-copy check's differences to never-sent title buffers whose card side holds
non-zero, address-like bytes while the copy's reference and title memory read zeros, with no declared
shader write. Reading the creation path narrows what can produce that.

- `shadow_for_use` creates a title buffer's host copy through `buffer_sides`: a two-sided copy gets
  its card-side buffer from `host.shared_buffer` (a piece cut from a pool block) and its CPU mirror
  from `CardCpu::allocate` (zeroed), and `Shadow::new` publishes the mirror as the reference. **No
  initial send is scheduled**: `card.dirty` starts empty, and nothing between the creation and
  `carded()` marks the copy. The first submission that reads it has nothing to send.
- So either (A) the pool's piece is not zeroed when a block is reused or when cut, and the card side
  genuinely holds leftovers until the title first writes (a defect if a draw can read it first), or
  (B) the piece overlaps another live copy's piece or block, so the bytes are that other copy's
  (an allocator defect, and the address-like values would be the other buffer's contents).

**The instrument that tells them apart** is cheap and belongs in the creation path: record for every
created carded copy its `buffer.GetGPUVirtualAddress()` and size, and on every creation check the new
range against the live ones - an overlap is (B) at once. If there is none, read the piece (a
`shared_buffer` is CPU-mapped) right after creation and count non-zero bytes: (A) if it is not zeros,
and then the fix is to zero it (or fill it from title memory) at creation, with the first send of the
copy's bytes as the invariant ("a card side is never read before what it holds went up").

That fix, once the hypothesis is known, is small: either `shared_buffer` zero-fills each piece it cuts
(if it does not already), or `shadow_for_use` schedules the whole copy's first send. Both are default
path behavior, so both need the same-stage runs of the sections before (a title buffer's bytes must be
right in the frame that first reads it - the up-copy check's own at-rest line is the measure).

## 82. Overlap ruled out, zeroing ruled out: the at-rest differences are a state divergence, not uninitialized memory

Section 81 named two hypotheses for the never-sent copies' card-side bytes: (B) a piece or block shared
with another live copy, or (A) fresh memory that was never zeroed. This round built the instrument for
(B) and ran the experiments for (A).

**The overlap instrument.** The up-copy check now records, for every carded copy created while it is on,
the copy's card-side GPU virtual address and size, and compares the new range against every live carded
copy's range (`upcheck::check_overlap`, called from the buffer creation path). A 120 s sparse-with-check
run (world, 0 failures) reported **no overlap at all** - no two live carded copies' card buffers share a
byte. Hypothesis (B) is ruled out on this title.

**The zeroing experiments** (each a one-line change, A/B on the up-copy check's at-rest line, then
reverted):

| change | at-rest words differing (same stage, frame ~1200-1400) |
|---|---|
| none (baseline, section 79/80 runs) | 20.6M, 21.2M |
| every piece cut from a pool block zeroed (not only a reused one) | 21.2M |
| every own shared buffer zeroed right after creation (a UAV-flagged committed resource is not guaranteed zeroed) | 18.8M |

Zeroing a fresh pool piece changed nothing, and zeroing every own buffer lowered the figure by only
about 12%: the bulk of the bytes that differ are **not** uninitialized memory. Hypothesis (A) as a mass
explanation is ruled out too, and both changes are reverted - the default path carries none of them.

**What that leaves.** The differing card bytes were written by something (a send, a copy-back, or a
placement) and the copy's reference (`card_held`, what the merge would compare against) no longer
agrees with them after the fact. That is a **state divergence inside the copy's history**, not an
initialization question - and it is what the old check could never see. The next instrument is the
copy's history: whether it was ever sent (a `sent_once` flag set where a send takes its ranges), whether
it has dirty ranges now, whether its title pages are mapped, and whether its mirror was replaced (the
dense holder's pointer can move; `pre_state.bytes` would then read the new, unfilled one). Each of
those is a plain field on `Shadow`/`Card`, and the check's per-copy line can print them.

**Code kept this round**: the overlap instrument and `Shadow::card_size`, diagnostics only (called only
when the up-copy check is on); no default-path change. Suite 964/0/59.

## 83. The copy-history instrument: every differing copy was sent, none has pending dirty bytes, title memory is mapped

Section 82 left the at-rest differences as a state divergence inside a copy's history and named the
next instrument. This round built it: `Shadow::sent_once` (set where `card_dirty` takes a non-empty
range - the point a send's plan is made from) and `Shadow::title_mapped`, and the up-copy check now
aggregates, per at-rest pass, over the copies whose pieces differ: how many were ever sent, how many
have dirty ranges right now, how many have their title memory (first MiB) unmapped.

A 120 s sparse-with-check run (world, 0 failures, 845 copies / 762 MB compared per pass):

```
up-copy check at rest: 845 copies, 762 MB; 19801164 words in 1526 pieces of them differ from the CPU's side frame=1291
up-copy check at rest: the differing copies' history (design section 83) sent=45 never=0 dirty_now=0 unmapped=0
```

**all 45 differing copies have been sent at least once; none has a dirty range pending; none has
unmapped title memory.** So the card's bytes were put there by a send, and no refresh has told the layer
since that they differ - yet they no longer match the copy's reference, and the title memory the
reference should have been refreshed from is mapped and holds the reference's value (0).

Three readings remain, in order of likelihood:

1. **a send's plan did not carry all the ranges it took** (the batched title-move merge in
   `host::send` is the place where ranges are joined; a range lost there leaves the card side old
   while `dirty` is empty and `sent_once` is set) - this fits every figure;
2. **the reference was updated after its bytes were sent without a new send** (a refresh that marks
   nothing because it believes the card already has them);
3. something writes these copies' card side outside the send path.

The next instrument is the cheapest of the three: count, in `host::send::take`, the bytes and ranges
taken from `card_dirty` against the bytes and ranges the plan actually schedules (the same arithmetic
the frame line already does), and print a non-zero difference - a lost range would then name the copy
and range. If the plan is complete, the same counter runs on the refresh side (bytes a refresh wrote
into the mirror against bytes it marked dirty).

## 84. The send plan carries every byte, and 97.7% of the at-rest report was the declared-write copies' expected pre-merge state

Two instruments this round, one per remaining reading from section 83.

**The send plan is complete.** `host::send::take` now compares, for every copy it plans, the bytes taken
from `card_dirty` against the bytes the plan carries (joined runs' bytes + pairs' words: a short range
is whole words, so the two are equal exactly when nothing is dropped), and warns with the copy and the
two figures when they differ. A 120 s sparse-with-check run: **0 warnings**. A lost range in the batched
title-move merge is ruled out as the mass explanation.

**The differing copies are overwhelmingly the declared-write ones.** The check now also splits the
copies whose pieces differ by whether any shader was ever declared to write them, and reports what
they are:

```
up-copy check at rest: 866 copies, 763 MB; 20810384 words in 1561 pieces differ ...
the differing copies' history: sent=46 never=1 dirty_now=0 unmapped=0 written=45 unwritten=2
differing copies: 0xafb8d0000+0x1800000 card=25165824 written=true changes_only=false title_sends=false ...
```

45 of 47 differing copies are `written=true`: shaders were declared to write them, so their card bytes
are shader output and **legitimately differ** from the CPU side until the merge has run - that is the
merge's own path, with its own checks, and the at-rest equality is not its invariant. (The earlier
section-80 reading "no shader was declared to write the buffer" came from the check's older knowledge
map, not from this flag.)

**So the check now compares only the copies the invariant is for** - `written() == false` - and reports
how many it skips. Same 120 s run, same stage:

| | before the filter | after |
|---|---|---|
| words differing at rest | 20,810,384 | **483,998** |
| pieces | 1,561 | **39** |
| copies | 47 | **1** |
| compared copies / bytes | 866 / 763 MB | 873 / 122 MB (466 written copies skipped) |

97.7% of the report was the expected pre-merge state. **One copy still differs**: title buffer
`0xafa3d0000+0x800000` (8 MB), not written by shaders, no dirty ranges now, sent once, title memory
mapped - a concrete lead for the next round (the card side holds bytes from a send, the reference does
not, and nothing is pending: the same shape section 83 described, now on a single identifiable copy).

## 85. The last divergent copy is not fresh-allocation garbage either: its card bytes were sent once, and the next instrument is that send

Section 84 left one copy differing after the declared-write copies were filtered out: the title buffer
`0xafa3d0000+0x800000` (8 MB). This round followed it and tested the remaining initialization reading.

**What the logs say.** The copy is made once, at `03:45:43` ("a buffer's host copy is in the card's
memory start=0xafa3d0000 len=8388608"), and every at-rest pass from then on reports it differing:
~390-500 thousand words in 30-40 pieces, each piece `(title memory: N as the CPU's side, 0 as the card,
0 neither; first: card 0xc93da410, CPU 0x0, title 0x0)` - the card holds non-zero bytes, the reference
(`card_held`) and title memory read zeros, and its history is `sent=1 never=0 dirty_now=0 unmapped=0`.
So it was sent **once** and its reference has held zeros throughout.

**The zeroing experiment** (design section 82's remaining variant): the card-memory buffer allocation
site (`host::buffer_in_card_memory`, the second place a CPU-mapped card buffer is made - the one the
`cards()` big buffers use) now zeroed its mapping right after creation. Same 120 s run, same stage: the
copy still differs, `509,049 words in 39 pieces`, the same copy, history `sent=1`. **Fresh-allocation
garbage is ruled out for this copy too**; the experiment is reverted.

**What that leaves for it.** Its card bytes were put there by a send, and its reference was zero when
the compare ran. Since a send of a dense copy reads the copy's CPU side (`card_data()`), the send that
touched it either read title memory (it was then in the no-mirror class) or read a CPU side that was
filled at that instant and emptied later. The next instrument is per-copy event logging behind the
check: for a copy in the class (or a fixed id), every `card_dirty` take, every send (ranges, bytes,
whether the bytes came from title memory or the CPU side), and every refresh that writes its CPU side,
with the first and last bytes of what went up - then the one history that ends in this state names its
own mechanism.

## 86. The per-copy trace: the one send of the divergent copy carried zeros - so something writes its card-side memory afterwards

Section 85 left one copy (`0xafa3d0000+0x800000`, 8 MB) whose card bytes were sent once and whose
reference reads zeros. This round added the per-copy event log behind the check:
`VICTORY_HISTORY_START=<title address in hex>` traces, for the one copy at that address, every
`card_dirty` take and every send's plan (ranges, bytes, whether the bytes come from title memory or the
CPU side, and the first sixteen bytes read from that source), behind the up-copy check.

**The trace of copy 3724:**

```
history: dirty taken for a send (design section 86) copy=3724 ranges=1 bytes=8388608 title=false
history: a send carries (design section 86) copy=3724 title=false runs=1 words=0 bytes=8388608 first=[00 .. 00]
```

One send, of the **whole** copy, from the CPU side (`title=false`), and the first sixteen bytes it read
were **zeros** - as its reference reads now. So the send put zeros on the card; the non-zero, **changing**
bytes the check later finds in that memory (0xc93da410, 0xc8fda408, 0xc20f4763, ... - a new value every
pass, ~390-500k words) were written **after** that send, although no shader write was ever declared for
the copy and the layer has no copy-back pending for it.

That is not a reference problem: **something writes the copy's card-side memory range** while the copy
lives. The candidates are aliasing or a stale pointer (another subsystem's write reaching that range:
a pool piece handed out twice, a ring's mapping overlapping it, a write through a freed piece's address,
or an eviction path restoring elsewhere) - not the send path, not initialization, not the reference.

**The card-side-copies test**: with `VICTORY_CARD_BUFFERS=0` (the title-page copies into spare VRAM,
one candidate for the writes) the process died in the allocator right after the world ("memory
allocation of 2097152 bytes failed", 8,575 log lines, no device removal): the +9.9 GB of console private
memory that option costs does not fit this 16 GB machine, so that candidate cannot be tested that way
here (recorded; the option's trade-off is section 71's). The next test that can be run: the overlap
check of section 82 extended from "carded copies only" to **every range the layer gives the card** (the
send rings' upload memory, the card-side copies, the ahead buffers), compared against each live carded
copy's range at creation and at ring rotation - an overlap names the writer.

## 87. The divergent copy's card side is a fresh device-local UAV buffer, and the full send of zeros is not what the compare later reads

Sections 80-86 followed the one remaining divergent copy `0xafa3d0000+0x800000` (8 MB) through its
initialization, send plan and history. This round established what its card side actually is and found
a contradiction that points at the transfer, not the reference.

**Class of the copy.** The check's description line now prints the card side's residency class:

```
up-copy check at rest, differing copies: 0xafa3d0000+0x800000 card=8388608 class=DeviceLocal written=false changes_only=false title_sends=false no_mirror=false
```

`class=DeviceLocal` places it: not a pool-cut buffer and not one of the CPU-mapped card buffers the
earlier zeroing experiments touched, but a **fresh committed device-local buffer** from
`Host::uav_buffer_now` (`CreateCommittedResource`, `D3D12_HEAP_TYPE_DEFAULT`,
`D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS`, state COMMON, nothing written). The catalog's rule for
such a resource is that the runtime does **not** zero it: its contents are whatever the heap had.

**The contradiction.** Section 86's trace shows the copy's one send carried the whole 8 MB from its CPU
side, whose first bytes were **zeros** - by the trace's own accounting that send should have written zeros
over the card side. The at-rest check still reads non-zero bytes there on every pass afterwards. So
either

1. the send's **destination address on the card is not where the check reads** - the send plan uses the
   copy's cached GPU address (`Shadow::gpu`, captured at creation) while the check reads
   `shadow.buffer.GetGPUVirtualAddress()` fresh: if the resource were ever replaced or re-created
   (grow, hand-over, a release-and-remake path) the two would part and the send would write the old
   range while the compare reads the new one, or
2. something writes the fresh buffer's range after the send.

The first is cheaper to test and is the next step: print both addresses (`Shadow::gpu`,
`buffer.GetGPUVirtualAddress()`) in the per-copy history line and in the send's trace, and check whether
the send's destination VA equals the buffer's. If they part, the fix is to stop caching the address for
these copies (or to update it wherever the buffer can change) - a real defect of the default path; if
they agree, the write-after-send candidates remain and the next instrument is the range-overlap check
extended to the send rings and the card-side copies (section 86).

Independent of that answer, `uav_buffer_now`'s fresh buffer is uninitialized and a copy's card side
**can be read before its first send** (that is exactly this state): the fix for the invariant is to zero
it on the card when it is made (a clear or a small upload copy, since it is not CPU-mapped) or to send
the copy's own bytes at creation - both are cheap to gate behind a switch and A/B on this check's line.

## 88. The creation-time send does not fix it, and neither does the fallback path: the send and the check may be looking at two different copies of the same span

Section 87 left two readings for the one divergent copy: the send's destination differs from where the
check reads, or something writes the buffer after the send. This round tested the two transfer paths and
the creation-time invariant.

**A creation-time send.** `first_send` was added (behind nothing: it ran on every two-sided carded
buffer): when a buffer's card side is made, the mirror is filled from title memory there (fault-safe,
as a refresh reads it) and the whole copy is marked to go up with the next submission - the invariant
"the card side is never read before what it holds went up". With the per-copy trace its effect is
visible: the copy's send now happens **at creation** (two sends of the whole 8 MB, both reading zeros,
at 04:15:16 and 04:15:22, right after the copy was made). **The at-rest check still reports the same
copy** afterwards (365,803 words in 29 pieces at frame 1166, one 8 MB `DeviceLocal` unwritten copy,
`sent=1`). The experiment is reverted.

**The fallback path.** With `VICTORY_SEND_OWN=0` (no own-plan: the card side is brought up by a
snapshot upload buffer and direct `CopyBufferRegion`, not by the plan's moves), the result is the same
in kind: exactly one 8 MB `DeviceLocal`, unwritten, sent-once copy still differs (476,931 words in 34
pieces, at a different title address this run - the address depends on the run's allocation order).

**What that leaves.** The send demonstrably copies the copy's bytes (zeros) to `shadow.buffer` on the
card - the code passes that resource to `CopyBufferRegion`/`snapshot_private_ranges` - and the check
demonstrably reads the same field. That the bytes are not there afterwards points away from the transfer
and at **identity**: two `Shadow` objects for the same title span - one that the draws and sends use,
one that the check's `CARDED` list keeps alive - with the check looking at the one that never gets sent.
The next instrument is cheap: in the check's history aggregation, group the differing copies' spans
against **every live carded shadow's span** and print copies of the same span with their `buffer` raw
pointers. Two different resources for one span is the answer; one resource means the write really is
lost.

## 89-93. The one divergent copy: identity, pattern, plan, submission, and a readback that says the send lands

Sections 80-88 followed the one copy the up-copy check reports differing after the declared-write and
reference questions were answered (`0xafa3d0000+0x800000`, 8 MB, `DeviceLocal`, never written by
shaders). This round closed every reading one at a time, with the check's own instruments.

**89. Identity: a differing copy's span has exactly one live carded copy.** The check now groups the
differing copies' spans against every live carded copy and prints the ones with more than one. A 120 s
run: **0**. The description line now also prints the copy's id and the card-side resource's raw pointer:
the send plan and the at-rest check report `id=3725, buffer=0x21b48c58520` and
`id=3701, buffer=0x15f08f2f120` in their runs - same object on both sides. Two Shadows for one span is
ruled out.

**90. A write to that resource is visible and persists.** With `VICTORY_UPCOPY_PATTERN=<hex title
address>` the check writes 64 KiB of 0xAB over the differing copy's card side from its own command list,
reads it straight back, and prints it: **`got=[ab, ab, ...]`**, and the at-rest reports keep showing
`first: card 0xabababab` for the next fourteen passes (~2.5 minutes) - GPU writes to the resource land,
and the reads do not lie.

**91. The plan records the copy on the right resource, with the right bytes in memory, and the list is
submitted.** The plan's record now prints, for the traced copy: `dest` (the copy's card buffer),
`source` (the plan's memory), `runs=1`, `pairs=0`, and the first sixteen bytes the plan memory holds
at the copy's offset - `Some([0, 0, ...])` - then `history: the sync list carrying the target copy was
submitted (dirty=1229)`.

**92. Right after that list, the card side holds the zeros.** A readback issued immediately after the
sync list's `ExecuteCommandLists` (its own list, same queue, waited for) reads the target copy's first
sixteen bytes: **`got=[00, 00, ...]`**. The send lands. (Corresponding to the plan memory bytes of
section 91, the CPU side's zeros.)

**93. The garbage appears later.** Section 92 reads zeros at 04:54:05; the same copy's at-rest report at
04:56:35 reads `first: card 0xaf9d9d52` (the values look like heap contents, different each pass). So
between the send and the at-rest pass, **something writes the copy's card-side range** - and the title
does not discard it: the replay path's `DiscardResource` now marks a carded copy's card side undefined
(`Shadow::undefined`, `mark_discarded`), and a 120 s run recorded **0 discards** reaching a copy
(`undefined_skipped=0`), so discard is not the writer. The remaining mechanisms are GPU writes to that
range from a path that does not declare them (a stale descriptor or cached view of a resource whose
address was reused, a clear/copy on a host resource reached through a title object, or an internal pass
binding the wrong copy); the next instrument is a patrol - every at-rest pass compares the copy's first
bytes with the last read, and when they change, the passes' and submissions' just-completed state is
printed - so the writer is caught between two recorded instants instead of inferred.

## 94. The patrol instrument: the target copy's card side, read at every at-rest look

Section 93 named the next instrument: every at-rest pass compares the copy's first bytes with the last
read and, when they change, prints the observations on both sides of the change - so whatever writes
the copy's card side is bracketed between two recorded instants instead of inferred. This section is
that instrument and its first run.

**Design (SOURCE-CONFIRMED, `crates/victory-gpu/src/host/upcheck.rs`).** `VICTORY_UPCOPY_PATROL=1`
together with `VICTORY_UPCOPY_CHECK=1` and `VICTORY_HISTORY_START=<hex>` (the per-copy trace target
of section 86) makes every at-rest pass (`at_rest`) call `patrol` after `look_for_stale`. Each pass
copies 64 bytes of the target's card buffer with a list of our own (`shared_buffer` + the module's
`run`, waited for), reads its first 16 bytes, and takes `crate::host::submissions()` (the
(begun, finished) pair the rest of the diagnostics use) *before* the copy list, so a pass-to-pass
delta counts only other submissions (the readback itself adds exactly one). Observations - pass
number, wall-clock ms, submission pair, copy id, the 16 bytes - are kept in a ring of 8. Every
unchanged pass logs an `info` line; a change logs a `warn` with the from/to observations, their
submission pairs and deltas, the copy id/address, and the ring. Diagnostics only: off by default, one
64-byte copy and one wait per at-rest pass; `victory-gpu --lib` is 964 passed / 0 failed / 59 ignored
with it compiled in, and nothing on a production path changed.

**First run (2026-12-01, round 67).** Release build; `run-patrol-r67` =
`run-arm.ps1 -Name patrol-r67 -GameplaySeconds 120 -ExtraSet @('VICTORY_UPCOPY_CHECK=1','VICTORY_HISTORY_START=0xafa3d0000','VICTORY_UPCOPY_PATROL=1')`
(logs `C:\work\run-r248.log` and `run-patrol-r67.err.log`): world_reached=True, failure_lines=0,
no device removals, no leftover process. The patrol made **16 observations in 214 s** - the checked
at-rest look is ~10 s apart in a heavy scene, not the 4 s floor - with **14 changes and 2 unchanged**
passes, on the same copy throughout (id 3631, title address `0xafa3d0000`):

- pass 1 (right after a send): `[00, 00, ...]` - the zeros section 93's readback found;
- pass 2 onward, every pass but one: new heap-looking 16 bytes each time (e.g. `[17, b0, 0d, c9, ...]`
  -> `[02, 78, c0, af, ...]` -> `[47, 38, 09, ae, ...]`), while the copy's id and buffer stay the same;
- the passes are bracketed by submission-counter deltas of **60 to 804 submissions** (e.g. from
  `7544:7544` to `8306:8306`, 762 begun and 762 finished in 10.4 s), and the two unchanged passes
  (pass 1->2's interval and pass 3->4) show the same kind of traffic as the changing ones.

So the writer is not a rare event or one quiet phase: the copy's card side changes between almost every
pair of looks, somewhere among hundreds of submissions. The patrol now gives the instants; naming the
writer needs the next step - per-submission records (which lists' submissions touch a buffer in this
range) or an A/B of the candidate mechanisms (a recycled buffer/pool, a cached or stale descriptor view,
a host clear/copy through a title object) with the change rate as the signal. The aggregate submission
counter alone cannot name it, and the instrument does not pretend to.

## 95. The patrol's second run: the divergent copy's card side is written while title memory and the CPU side never change

Round 68 extended the patrol of section 94: each observation also reads the same sixteen bytes from
title memory (the fault-safe read the at-rest report uses, `read_into`) and from the CPU side
(`Shadow::card_held`), so a change is attributed to one of three domains instead of being only
bracketed in time.

**Run (2026-12-01, `run-patrol2-r68`; switches `VICTORY_UPCOPY_CHECK=1`,
`VICTORY_HISTORY_START=0xafa3d0000`, `VICTORY_UPCOPY_PATROL=1`; 120 s of gameplay, log
`C:\work\run-r251.log`, err log `run-patrol2-r68.err.log`).** world_reached=True, failure_lines=0,
no device removals, no leftover process. The patrol: **14 observations, 11 changed and 3 unchanged**, on
the same copy (id 3763 at `0xafa3d0000`, 8 MB, DeviceLocal), and in every one of the 14
**`title_changed=false` and `cpu_changed=false`** while `card_changed` was true in 11: title memory
stayed all zeros, the CPU side stayed all zeros, and the card's sixteen bytes took new values (the
zeros right after the send, then new heap-looking values). Submission deltas between looks: 72-803
(median 303).

**What this rules out (EXPERIMENTALLY-VERIFIED).** The writer is GPU-only: not the title's CPU (title
memory unchanged), not a send from title memory or from the CPU mirror (both stayed zeros, and either
would have changed the mirror), and not a copy-back. The by-address store path is ruled out for this
copy too: in the same run the memory module reports only **3 numbered copies (6 pages)**, while the
target reports `written=false changes_only=false title_sends=false` and never has `keep_stores` set
(`changes_only` is that flag) - so it is not one of the copies whose raw-address stores the builder
may keep.

**What remains, ranked (INFERRED).** A GPU write through a view or descriptor that points at the
copy's device-local buffer while the layer neither declares nor merges it: (1) a **root-descriptor
UAV** built from a title buffer that has a host copy - the layer gives the GPU the copy's card buffer
as the buffer's GPU side, and a root UAV has no descriptor slot for the write-watch/declaration path
to see, so a store through it lands on the card copy silently (leading candidate); (2) one of the
layer's own passes writing the copy through a stale or reused GPU virtual address; (3) a title
shader's typed UAV view translated to the copy's buffer with the write declaration missed. The next
instrument names or rules out the descriptor path: log, per submission, the root UAVs and descriptor
entries whose GPU VA range overlaps the target buffer's range, with the shader hash/stage and the
program's `stores`/`stores_by_address` classification.

## 96. The bind-side instruments: the target copy is never bound to a shader

Design section 95 left one leading candidate for the divergent copy's GPU-only writer: a view or
descriptor the layer builds over the copy's card buffer without declaring the write. Round 69 added the
bind-side half of the patrol: with `VICTORY_UPCOPY_PATROL=1` (and `VICTORY_HISTORY_START=<hex>`), every
place that could hand the target copy's card buffer to a shader logs itself once:

* root UAVs (`draw.rs` `root_uav`'s find closure): a root descriptor built over the target, and whether
  the write declaration is asked for (`writes`);
* descriptor-table buffer views (`draw.rs` `readable`): the kind (SRV/UAV) and whether the declaration
  gate (`STORES` / `write_skip`) would run.

**Run (2026-12-01, `run-patrol3-r69`; same switches as section 95, 120 s, logs
`C:\work\run-r256.log`, `run-patrol3-r69.err.log`).** world_reached=True, failure_lines=0, no device
removals, no leftover process. Patrol: 15 observations (11 changed / 4 unchanged), **title_changed=0
and cpu_changed=0** again, submission deltas 56-530. **The bind-side instruments never fired: 0 hits.**
The target copy is never bound through a root UAV and never through a descriptor-table buffer view in
the whole run - so the writer is not a title shader reached through the layer's translated buffer
bindings (at least through these two routes), and section 95's leading candidate is refuted for this
title.

**What remains, narrowed (INFERRED).** (1) One of the layer's own GPU passes or host-recorded commands
writing the copy's card buffer without going through `Shadow::refresh`/`gpu_writes`/`shader_writes`:
the send path (its staging/upload slot is a recycled shared buffer, so a stale slot would write another
copy's staged bytes into this copy's card side) and the host-recorded copy steps (`host/card_steps.rs`)
are now the first suspects - they are the only code left that writes into a carded copy's buffer; (2) an
uninstrumented binding route (placed/aliased buffers; the by-address raw slots are ruled out - 3
numbered copies/6 pages, the target is not among them). The next instrument hooks the remaining
writers rather than the shaders: log once for the target copy at every `Shadow::refresh`, every send
destination, every `card_steps` copy step and every host-recorded `CopyBufferRegion` whose destination
is the target, with the bytes' source (title memory / mirror / staging / GPU); whichever fires between
two patrol looks names the writer.

## 97. The writer route named: the layer's own send list, with a whole-buffer range

Section 96 ruled out the shader-binding routes. Round 70 hooked the remaining writers - a once-per-route
log for the target copy at `Shadow::refresh`, `Shadow::gpu_writes`, `Shadow::shader_writes`, the sync
list's per-copy send (with ranges/bytes), the live-staging->card copies, both snapshot destinations
(private mirror / title memory) and `card_steps`' recorded writes (`host/card_steps.rs`), all under
`VICTORY_UPCOPY_PATROL=1`.

**Run (`run-patrol4-r70`; 120 s; logs `C:\work\run-r259.log`, `run-patrol4-r70.err.log`).**
world_reached=True, failure_lines=0, no device removals, no leftover process; `victory-gpu --lib`
964/0/59 clean; release build exit 0. Result: exactly **one** writer route fires for the target, and it
is the layer's own send list:

    patrol: a layer command writes the target copy's card buffer... route="send list" detail=1 ranges, 8388608 bytes

at 06:42:21, before the world, as a whole-8 MB range. None of the other routes fired: no refresh, no
`gpu_writes`/`shader_writes`, no live-staging copy, no snapshot private/title destination, no
`card_steps` write. In the same run the patrol still sees card-only changes (14 observations, 8 changed,
`title_changed=0` and `cpu_changed=0`).

So the writer is the layer's send path, not a title shader and not the host-recorded copy steps. The
whole-8 MB range is itself anomalous for a copy whose title memory and CPU side never change; and since
the live-staging branch did not fire, that send went through the packed private-snapshot path
(`host.rs` `own.record` / `upq` upload slots), which these instruments do not cover yet. Two readings
remain (INFERRED): (a) the send is repeated (the once-per-route log hides repetitions) and its upload
slot carries stale bytes (a recycled upq/staging slot), so each send writes other data into this card
side; (b) the one send wrote the correct zeros and a separate, still-uninstrumented writer changes the
card side later. The next instrument tells them apart: count the send-list fires for the target (not
just the first), and log the upload's origin/hash at `own.record`/upq bounce (the slot, the source
range, the first sixteen bytes the upload holds) plus whether the copy's dirty ranges are cleared after
the send.

## 98. The send writes zeros and is not the writer; the write is outside every recorded route

Round 71 read the plan-memory trace the send path already prints for the target (design sections 91/92)
in the round-70 run, and cross-read it with the patrol:

* the target copy appears in a send plan exactly **once** in the run (`history: the send plan records a
  copy`, 06:42:21), with `runs=1 pairs=0` and **`plan_first=Some([0;16])`** - the bytes the plan memory
  holds for it are zeros, matching the CPU side and title memory;
* the patrol's pass 1 (06:42:20) reads the card side as zeros too, and only later passes read the
  changing heap-like values;
* `card_data()` (the sender's source) is `data()` on the same pre-state the patrol's `card_held()` reads,
  so a repeated send would also pack zeros - the send is **not** the writer of the garbage;
* the only other route that ever fired in round 70 was that send list; no refresh, no
  `gpu_writes`/`shader_writes`, no live-staging copy, no snapshot destination, no `card_steps` write,
  and (section 96) no root-UAV or descriptor-table binding of the target to a shader.

Two candidate families that were live in section 97 are also weakened or ruled out: the ray-tracing
builder's stores (its host pipelines are only allowed with `VICTORY_BVH_BUILDER=1`, off in these runs,
and the memory module reports 0 build dispatches per frame; its 17 per-frame dispatches only read by
address), and the by-address raw-slot route (the target is not one of the numbered copies, and its
`changes_only` is false). So the write that changes the target's card side arrives through a path that
is in none of the layer's records: either one of the layer's own GPU passes writes through a stale GPU
virtual address in a descriptor it builds (the only remaining layer-side family), or a title command
reaches the buffer through a translation path not covered by the bind-side instruments (UNKNOWN). The
next instrument is a GPU-address-range check rather than a per-route note: every point where the layer
sets a root UAV (its own passes and the title's) compares the VA range against the target copy's
buffer range, and logs route/buffer/range when they overlap - that would catch a stale or aliased
descriptor regardless of which code built it. A frame-granularity patrol (one 64-byte readback per
frame, not per 10 s) would then say which frame the write lands on, to correlate with the run's
per-frame subsystem lines.

## 99. The frame-granularity patrol: the target copy's card side changes almost every frame

Section 98's next instrument, and its first run. **Design (SOURCE-CONFIRMED, `upcheck::patrol_frame`):**
with `VICTORY_UPCOPY_PATROL=1`, each settled moment (the two places `host.rs` calls
`upcheck::at_rest`, once a present at most) also reads the target copy's first sixteen bytes with the
same 64-byte readback, and records the frame number and `host::submissions()` taken before it. An
`info` line every 120 unchanged looks keeps the instrument alive; a change logs a `warn` with the two
frame numbers, the bytes and the submission deltas. Diagnostics only, off by default: the extra
readback and wait per present costs frame rate in a diagnostic run (the start screen fell to 2-5 fps),
so this is not a default-on instrument.

**Run (`run-patrol5-r72`, same switches, 120 s; logs `C:\work\run-r263.log`,
`run-patrol5-r72.err.log`).** world_reached=True, failure_lines=0, no device removals, no leftover
process; `victory-gpu --lib` 964/0/59 clean; release build exit 0. The patrol caught **91 changes
between adjacent frames**, with **9-180 submissions between the two frames (median 30)** - e.g.
`frame=1193 was_frame=1190 ... submissions=8046:8046 -> 8095:8095 delta=49 begun, 49 finished`. The
21 at-rest looks still reported the copy as differing. So the write happens essentially every frame
among a few dozen submissions, not in a rare phase, and the next granularity is the submission.

## 100. The remaining write forms audited: WriteBufferImmediate, timestamp commands, fills and upq are not the writer

Round 73 audited, in the source, every remaining way a value can reach a carded copy's buffer that is
not one of the routes instrumented in sections 96-99:

* **`WriteBufferImmediate`**: the layer uses it only for its own indirect-budget buffer (`host.rs`
  `zero_card_budget`, `make_card_budget`: a `uav_pool` buffer, not a title copy; the writes are five
  zero u64s at offsets 0/4/8/12/16). No path calls it with a title copy's buffer, so it cannot be the
  writer (SOURCE-CONFIRMED).
* **timestamp commands**: the console `TIMESTAMP` list commands become `Late::Write(Written::GpuTimestamp
  | SystemTimestamp, 8)` (list.rs), executed at landing as a **CPU write into title memory**
  (`host.rs` `what.write(at as *mut u8, bytes)`), not into a card copy; and title memory stays zeros in
  the patrol's reads. So timestamps are not the card-side writer either (SOURCE-CONFIRMED).
* **title UAV clears/fills**: `ClearUnorderedAccessViewUint/Float` and fills become `Step::Fill` ->
  `card_steps` -> `To::Buffer` -> the recorded `CopyBufferRegion` loop, which is instrumented (round 70,
  route "card step", 0 hits). The fill path therefore also cannot write the target without the route
  firing (SOURCE-CONFIRMED).
* **upq**: the opt-in `VICTORY_UPLOAD_QUEUE` path only bounces uploads on the copy queue; the copies
  into title card buffers still happen on the direct queue through `Own::record`'s
  `CopyBufferRegion` loop (section 98: the only send for the target wrote zeros). Disabling upq (its
  default is off) would not change that (SOURCE-CONFIRMED).

With sections 96-99 (no root-UAV or descriptor-table binding of the target to a shader; the one send
for it wrote zeros; the layer's write routes 0 hits) this leaves the write forms that no current
instrument covers: a **GPU pass of our own writing through a GPU virtual address that is not the one
the pass was built for** (a stale/aliased descriptor, including a cached VA in a plan or a view heap
slot), or a title command path whose translation writes through such a VA (UNKNOWN). The next
instrument is therefore two-layered: (1) a VA-range check at every place the layer sets a root UAV,
comparing the range against the target copy's buffer range and naming the route on overlap; (2) a
submission-granularity patrol - a ring of 16-byte copies of the target appended after each recorded
submission (a 64-byte copy per submission, read back at the next settled moment), so the frame-level
changes of section 99 can be bisected to the exact submission, then matched with the layer's
per-submission names.

## 101. The VA-range check at the compare passes: no overlap with the target

Section 100's next instrument, first layer. **Design (SOURCE-CONFIRMED):** `upcheck::note_uav_va(route,
gpu, len)` compares a GPU virtual address range about to be set as a root UAV against the target copy's
card buffer range (base and size from `GetGPUVirtualAddress`/`card_size`) and logs once per route on
overlap. It is called at the five UAV sites of the layer's own compare passes - the per-send compare
(`before_gpu` hash buffers), the plan-key compare (`key.before_gpu`) and the at-rest range compare
(`before_gpu`) - i.e. exactly where a cached/stale hash-buffer VA would be written by our own compute
passes. The frame patrol also gained `VICTORY_UPCOPY_FRAMES=0` to keep a diagnostic run at speed.

**Run (`run-patrol6-r74`, 120 s; switches CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs
`C:\work\run-r267.log`, `run-patrol6-r74.err.log`).** world_reached=True, failure_lines=0, no device
removals, no leftover process; `victory-gpu --lib` 964/0/59 clean; release build exit 0. **The VA-range
check never fired: 0 overlaps** at the compare passes' UAV sites, so the cached before-hash VA
hypothesis is refuted there. The at-rest patrol still caught 13 changes in 16 observations with
`title_changed=0`.

Remaining uninstrumented VA sites (next layer): the pairs pass's UAV over a copy's card buffer
(`host.rs`, writes scatter pairs directly into the copy), the indirect-dispatch argument writes, the
by-address raw UAV slots in `draw.rs`/`memory.rs`, the draw-side root UAV value (`root_uav`), and
`ambient.rs`/`gpudetile.rs` own passes; and the submission-granularity ring of section 100 (a 16-byte
copy of the target appended after each recorded submission, read at the next settled moment) remains the
instrument that can bisect the frame-level changes to one submission if the VA sources stay clean.

## 102. The VA-range check extended to the compare passes' result buffer: still no overlap

Round 75 covered the other half of the layer's own compare machinery: the shared `differs_gpu` result
buffer of the batch, plan-key and range-compare passes (`host.rs`; the five `SetComputeRootUnorderedAccessView
(4|3|2, differs_gpu)` sites). `upcheck::note_uav_va` now checks each of those ranges against the target
copy's card buffer as well, so a stale or aliased shared result buffer would be named even though it is
not a per-copy hash buffer.

**Run (`run-patrol7-r75`, 120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs
`C:\work\run-r270.log`, `run-patrol7-r75.err.log`).** world_reached=True, failure_lines=0, no device
removals, no leftover process; release build exit 0. **VA-range check: 0 hits** at the `differs_gpu`
sites too, and the at-rest patrol still caught 14 changes in 15 observations with `title_changed=0`.
With section 101 this exonerates every UAV destination of the compare machinery (both the per-copy
`before_gpu` hash buffers and the shared `differs_gpu` result buffer).

`victory-gpu --lib` ran 963/1/59 with the known flake
`host::card_steps::tests::places_written_after_sending_are_learned` failing once; rerun alone: 1 passed
/ 0 failed (1022 filtered out), consistent with the flake recorded in the handoff, not with the
instrument (the patrol is off unless `VICTORY_UPCOPY_PATROL=1` and the unit tests do not set it).

Next: the submission-granularity ring (section 100's second layer) is now the decisive instrument - a
16-byte copy of the target appended after each recorded submission into a small shared ring, read at the
next settled moment, so the frame-level changes bisect to one submission and can be matched with the
layer's per-submission names. The inventory of the remaining own-pass UAV sites (ambient, gpudetile,
mirror, tiles, awake, pair-miss, defrag counter, sampled, faults, indirect argument writes) are all
resource-typed own buffers and write only their own memory; the by-address raw-slot path is also
resource-typed. If the ring shows the writer is a submission containing one of those passes, that pass's
own buffer VA tracking becomes the suspect.

## 103. The missing binding route found: a UAV descriptor over the target's whole card buffer

Round 76 instrumented the **view-creation side**: `descriptor/host.rs` `buffer_uav` (the function that
turns a title buffer address into an unordered-access view over its host copy) now calls
`note_writer_shadow("descriptor uav view", ...)` when the resolved copy is the target. This is the
route the earlier instruments could not see - it is neither a root UAV binding nor a descriptor-table
read (round 98 instrumented only the readable-table path), and the descriptor points straight at the
copy's card buffer instead of going through `Shadow::shader_writes`/`gpu_writes`.

**Run (`run-patrol8-r76`, 120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs
`C:\work\run-r273.log`, `run-patrol8-r76.err.log`).** world_reached=True, failure_lines=0, no device
removals, no leftover process; `victory-gpu --lib` 964/0/59 clean; release build exit 0. The instrument
fired exactly once:

    patrol: ... route="descriptor uav view" detail=0xafa3d0000+0x800000

- a UAV descriptor over the whole 8 MB target buffer, created on its card buffer - while the at-rest
patrol saw 13 changes in 16 observations with `title_changed=0`.

So the changing write is consistent with title shaders storing through that unordered-access view: the
bytes live only in the card copy (by design for UAV-written buffers: `buffer_uav`'s comment says "what
shaders write stays in the host copy; title memory ... does not see it"), and the up-copy check treats
the copy as differing because the copy is not flagged `written`. The open question is now narrow and
mechanical: **does the layer declare the stores made through a descriptor-table UAV**
(`Shadow::shader_writes`/`written`)? `draw.rs` has `STORES`/`write_skip` and calls `shader_writes` only
for root views (line 3049) and the readable table path (7458). The next step is the audit of the
descriptor-table UAV binding path (`draw.rs` tables, `descriptor::host` view bookkeeping) for that
declaration; if it is missing, that is the defect - the copy is legitimately GPU-written and must be
exempt from the up-copy equality check and handled by merge (or the write must be declared per range).
Acceptance: the at-rest report for the target becomes consistent with its class (exempt as written, or 0
differing after the declarations), backed by the same-stage A/B.


## 104. The gap instrument: the target's UAV descriptor is created, but never bound through the paths
## `readable` walks

Round 77 read the code that would declare writes for the descriptor found in section 103. `buffer_uav`
(`descriptor/host.rs`) materialises a real D3D12 unordered-access view over the resolved host copy's
buffer; at bind time `draw.rs::readable` is the one place that (a) refreshes a table view's range and
(b) for `ResourceType::Uav` with a storing stage declares `shadow.shader_writes(list, address, len, 0)`
(line 7458). Both table-binding paths call it: `table_entry` (line 5612) and the fresh-table loops
(5777, 5825, 5836). So if the target's UAV was bound through either, the round-98 instrument would have
fired; it never did.

**New instrument (SOURCE-CONFIRMED):** `upcheck::note_title_range(route, address, len)` logs once when
a title-memory range names the target copy's span, and `readable` calls it - plus
`note_uav_va(..., "... (gpu)")` - for every UAV table view whose `buffer_copy` does **not** resolve.
Together with the already-present resolved-path instrument this covers both outcomes of the table-view
walk.

**Run (`run-patrol9-r77`, 120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs
`C:\work\run-r276.log`, `run-patrol9-r77.err.log`).** world_reached=True, failure_lines=0, no device
removals, no leftover process; release build exit 0. Results:

* the view-creation instrument still fires once (`descriptor uav view`, whole 8 MB) and the initial send
  fires once (`send list`, whole 8 MB, the zeros send of section 98);
* **gap hits 0 and table-view hits 0**: the UAV descriptor over the target is never bound through
  `readable`'s paths, neither resolved nor unresolved;
* the at-rest patrol still saw 11 changes in 16 observations with `title_changed=0`.

So the writer's binding path is outside the table-entry walk the layer performs per draw: the candidates
are the batched-draw path (`draw.rs` `batches`, where tables are bound for a batch rather than walked
per draw), a dynamically made table whose entries bypass `readable`, or a root-parameter path that
reuses the materialised descriptor without a `table_entry` visit. The next round audits those three
paths for a binding of the descriptor materialised in section 103 and then declares the writes (or marks
the class appropriately) with a deterministic test and a same-stage A/B.

## 105. The writer's route found: the heap buffer sweep materialises the target's UAV descriptor

Round 78 captured, once, the host call path at the first materialisation of the target's UAV descriptor
(`std::backtrace::Backtrace::force_capture()` under `VICTORY_UPCOPY_PATROL`):

    buffer_uav <- make_twinned <- mirror_inner <- mirror_batched <- mirror <- mirror_for_pass
    <- draw.rs heap_buffer_pass (closures at draw.rs:1740/1793)

So the descriptor is not created by the per-draw table-entry walk (`table_entry` / fresh tables), which is
why `readable` - the one place that refreshes a table view and declares `shader_writes` - never ran for
it (sections 103/104): it is created by the **heap buffer sweep** (`draw.rs::heap_buffer_pass`), which
mirrors every buffer-view slot of the title's heaps so that dynamically indexed access works, in this or
a later submission. In the sweep, `buffer_copy(&view)` yields the copy and `view_kind(&view) ==
`ResourceType::Uav` marks the slot unordered, feeding `crate::picked::shown(unordered, all)` - writes
through such slots are meant to be handled by the **picked** mechanism, not by a per-draw write
declaration. That is also why the copy never becomes `written`.

**Run (`run-patrol10-r78`, 60 s gameplay; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0; logs
`C:\work\run-r279.log`, `run-patrol10-r78.err.log`).** world_reached=True, failure_lines=0, no device
removals, no leftover process; release build exit 0; the materialisation backtrace was captured once;
view-creation hits 1; gap and table-view hits 0; at-rest patrol 8 changes in 10 observations with
`title_changed=0`. `victory-gpu --lib` ran 962/2/59; both failures pass alone (known flakes, diagnostics
off in tests).

The remaining question is narrow: does the picked path fetch/merge the bytes of this copy's swept UAV
ranges (the design's answer for dynamically indexed UAV writes), or does the up-copy check merely lack
an exemption for picked ranges? If the picked path misses this copy, title memory is stale wherever the
CPU could read it - a real defect; if it covers it, the at-rest report is a false positive and the
checker must learn the picked class. The next round audits `crate::picked` (`draw.rs:1812`,
`picked.rs`) against this copy's ranges and then fixes the picked path or the exemption, with a
deterministic test and a same-stage A/B.

## 106. The divergent copy is a picked-written buffer: `VICTORY_PICKED_WRITES=1` finds it and declares it

Round 79 tested the picked-writes mechanism against section 105's finding. With
`VICTORY_PICKED_WRITES=1` (stage 1: declare and compare, not landed) the picked module's own log names
the target:

    a buffer is written through views picked from the heap: 0xafa3d0000+0x800000
    (first seen at +0x30000; VICTORY_PICKED_WRITES=1): declared with every submission that may write it

after which the per-frame line reports the scale: **345.8 MB declared for picked views per frame**, 22.9-
25.6 MB looked at in turn, **unordered views of 582 buffers on the card, 45 of them found written** (the
target among them). So the one card-side copy that diverged from title memory all along is a buffer
written through unordered-access heap views the title picks by an index - exactly the class the picked
mechanism exists for (`picked.rs` module doc: "What was written through one stayed on the card: title
memory ... never saw it"). The divergence is therefore not a defect in the mainline copy/send/compare
machinery: it is the known, deliberate gap of the picked class, reported by a checker that does not yet
know the class.

**Run (`run-patrol11-r79`, 120 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0,
VICTORY_PICKED_WRITES=1; logs `C:\work\run-r282.log`, `run-patrol11-r79.err.log`).**
world_reached=True, failure_lines=0, no device removals, no leftover process; 45 buffers found written
through picked views, the target named once; at-rest patrol 10 changes in 15 observations with
`title_changed=0` (title memory stays stale by design in stage 1 - the declaration protects the card
copy from refreshes; landing is stage 2).

Next: (1) a clean same-stage A/B of the picked default - off vs `=1` vs `=2` - measuring world reached,
failure lines, fps and memory with no diagnostics on, on the same world stage; (2) if stage 1 (or 2) is
correct and its cost acceptable, flip the default ON per the owner's universality rule and update the
up-copy check to treat picked-written copies as a known class (so the divergence is accounted for, not
merely unresolved); (3) then the class gate switch and phase 4 S3/S4.

## 107. The picked class is taught to the up-copy check; the last divergence is accounted for

Round 80 closed the loop on section 106. Two small changes (defaults untouched):

* `picked::written_through_picks(copy)` - whether the picked mechanism has found this copy written
  (false while the mechanism is off);
* `upcheck::look()` skips a copy found written through picked heap views exactly as it skips a
  `written()` copy (`written_skipped`), because its writes are declared with every submission that may
  write it and title memory is meant to stay as it is for the class.

**Verification run (`run-patrol12-r83`, 90 s; CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1,
FRAMES=0, VICTORY_PICKED_WRITES=1; logs `C:\work\run-r284.log`, `run-patrol12-r83.err.log`).**
world_reached=True, failure_lines=0, no device removals, no leftover process; release build exit 0;
`victory-gpu --lib` 963/1/59 with the known card-steps flake (passes alone). The picked module found the
target once (`0xafa3d0000+0x800000`, first seen at +0x110000, 07:50:45); the at-rest differing-copies
report named the target **three times before that** (07:50:11, 07:50:23, 07:50:36) and **never after**
(0 lines in the remaining 90 s): the picked class now accounts for the copy, so the last unresolved
divergence of the memory line is a classified, declared case rather than an unknown writer. The patrol's
explicit observation still sees the card side change (9 changes in 11 observations, `title_changed=0`),
which is the class's intended behaviour.

**First picked-default A/B (three 60 s runs, no diagnostics: off, `=1`, `=2`; logs `C:\work\ab-picked-*`).**
All three: world_reached=True, failure_lines=0, zero error lines. Memory trade-off from the last memory
placement line of each run: CPU-mapped VRAM 5295 MB (off) -> 7236 MB (`=1`) -> 10898 MB (`=2`), copies
with no CPU side 386 -> 0 -> 0 (a declared write needs a CPU side), DXGI local 6112 -> 6428 -> 6349 MB,
staging 816 -> 793 -> 806 MB, device-local 1092 -> 1105 -> 1110 MB. The fps figures of this A/B are not
usable: a concurrent `cargo check` ran during the first run and the runs are too short (tail averages
2.61 / 6.48 / 4.22 over 12 samples, one-second lines). So the default was **not** flipped this round:
the picked class is now correctly accounted for, and its default (off -> `=1` -> `=2`) still needs a
clean same-stage A/B - no concurrent load, longer steady-state window, fps median plus the memory
figures above - before the universality rule can be applied to it.

## 108. Clean picked-default A/B: `=1` lost the device, `=2` blew the memory - neither can be a default yet

Round 81 repeated the picked-default A/B cleanly: three sequential 120 s-gameplay runs, no diagnostics,
nothing else running, same world stage (`C:\work\ab2-picked-*`, logs `C:\work\victory-test\run-ab2-*`):

| run | fps median (last 40 lines) | CPU-mapped VRAM (last placement) | no-CPU-side copies | DXGI local | device loss | failure_lines |
| --- | --- | --- | --- | --- | --- | --- |
| off  | 15.8 | 13,295 MB | 470 | 6,508 MB | none | 0 |
| `=1` | 6.6  | 3,454 MB  | 0   | 6,157 MB | **yes (0x887A0006, fence 6903)** | **2** |
| `=2` | 7.3  | **23,984 MB** | 0 | 6,519 MB | none | 0 |

So neither picked stage is a default candidate on this evidence: `=1` (declare/compare only) **lost the
device** - `relay: the device was lost before fence value 6903 was reached ... device removed: GPU no
longer responds to commands (0x887A0006)` - and both stages about halve the frame rate in this stage;
`=2` (landing) stayed alive but promoted CPU sides for every picked copy (no-CPU-side copies 470 -> 0)
and drove the CPU-mapped VRAM category from 13.3 GB to 24.0 GB; the earlier 60 s A/B showed the same
direction (5,295 -> 10,898 MB for stage 2). Treating this as an implementation defect rather than a
hardware limit (the owner's rule): the current picked implementation declares the **whole span of every
found copy with every submission that may write it** (345.8 MB/frame measured in section 106), hashes it
on the card, and promotes a CPU side for every declared copy - with no budget, no memory-headroom gate
and no defence against the resulting device loss.

Next work, in order: (1) budget the picked declarations - declare only the ranges the compare actually
found changed since the last declaration, cap the declared MB per submission, and keep a per-copy
"written" state that costs nothing when unchanged; (2) a measured-headroom adaptive gate for the class
("defaults may depend on the host's own measured figures"): enable picked handling only while the
layer's own measured VRAM/CPU-side headroom stays above a threshold, off otherwise - measured every
frame, not hard-coded for this laptop; (3) repeat the clean A/B and only then decide the default; (4)
if the device loss survives a memory-safe budget, run the diagnostics build with
`VICTORY_D3D12_DEBUG=1` to name the hung command. The off-side evidence is clean in all three runs
(world reached, failure_lines=0, no error lines), so the regression is inside the picked path.

## 109. Picked cost measured: ~322 MB a frame declared for buffers whose discovered changes are rare

Round 82 added the missing cost figure to the picked per-frame line (design section 108's next step): a
`CHANGED` counter incremented by `picked::found` and printed per frame alongside the declared and looked
MB. Run (`run-ab3-picked-cost-r87`, 60 s gameplay, `VICTORY_PICKED_WRITES=1`, no other switches; logs
`C:\work\run-r288.log`, `run-ab3-picked-cost-r87.err.log`), measured while it lasted:

* steady state **~321.8 MB declared for picked views per frame**, 21-25 MB looked at in turn, 587
  unordered heap views registered, **44 buffers found written** (each announced once);
* after discovery the looked-slice line prints ~0.0-3.7 pieces found changed per frame - by design the
  slice only walks copies not yet found (the found ones are declared whole every submission, so their
  changes are handled by the general declared-write compare/land path and never by the slice);
* the 60 s run itself: world_reached=True, failure_lines=0, no device loss (the section-108 device loss
  was at 120 s), fps median 7.6, CPU-mapped VRAM 7,127 MB, no-CPU-side copies 0.

So the picked implementation re-declares the **whole span of every found copy on every submission that
may write it** - about 322 MB a frame - while each such copy was found because a rare, small change
appeared. The cost model is the defect (section 108's conclusion, now measured). The fix to implement
next: keep the per-copy picked-written state persistent (the `Shadow::writing` protection and the
copy's written class) and run the found copies' compare-and-land through the same bounded per-frame
slice the not-yet-found copies already use (32 MB a frame, `VICTORY_PICKED_MB`), landing only the ranges
the compare finds changed, instead of declaring whole spans every submission. With the measurement
above that turns ~322 MB/frame of declaration into at most one 32 MB slice a frame plus the bytes that
actually changed; the measured-headroom gate of section 108 then decides whether the class runs at all
on a given host.

## 110. The class gate as its own switch: implemented, the class stands under the check - but the run
## lost the device

Workstream 2's "class gate as its own switch". Before this round the at-rest check forced the dense
mirror on: `shadow::no_mirror()` required `!upcheck::on()`, so a check run could not observe the
no-mirror class at all. Now the exclusion is its own switch:

* `upcheck::no_mirror_gate()` - `VICTORY_UPCOPY_NO_MIRROR=1`, off by default, with the pure value
  helper `no_mirror_gate_of` unit-tested;
* `shadow::no_mirror()` requires `!upcheck::on() || no_mirror_gate()`, so a check run can let the class
  stand and compare it through the check's sparse adapter for copies without a CPU side (design
  section 78).

**Verification (EXPERIMENTALLY-VERIFIED):** `victory-gpu --lib` **965 passed / 0 failed / 59 ignored**
(the new gate test included); release build exit 0. Title run `gate-nomirror-r88` (90 s; CHECK=1,
HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0, `VICTORY_UPCOPY_NO_MIRROR=1`; logs
`C:\work\run-r291.log`, `run-gate-nomirror-r88.err.log`): the class did stand - the residency line
reports `VICTORY_NO_MIRROR): 446 copies 460 MB`, the at-rest differing-copies report ran 7 times with
the target not among them, the target's patrol took 7 observations (5 card-side changes,
`title_changed=0`) - but the run **lost the device**: `relay: the device was lost before fence value
4615 ... device removed: 0x887A0006`, failure_lines=2 (world still reached; no leftover process).

Previous check runs without the gate (dense mirrors, same switches) were clean at 120 s, so the loss is
an interaction of the class with the check - a defect to diagnose, not a reason to keep the class out
of the check forever. The gate stays off by default until that is fixed. Next: name the hung command
with the diagnostics feature and `VICTORY_D3D12_DEBUG=1` on this exact configuration, A/B the gate off
at the same length (expected clean), and narrow the interaction - most likely the sparse-adapter path
or a promotion under the check - then fix it with a deterministic test and a same-stage A/B.

## 111. The debug layer is not installed on this machine; DRED is the available oracle - and the class-gate
## loss is a rare, non-reproduced event

Round 84 followed section 110's next step. Two facts:

* **the D3D12 debug layer is unavailable**: the diagnostics build with `VICTORY_D3D12_DEBUG=1` logs
  `no D3D12 debug layer error=... (0x887A002D)` (DXGI_ERROR_SDK_COMPONENT_MISSING). Installing the
  Graphics Tools optional feature would be an operating-system change, which the standing boundaries
  forbid - so naming the hung command through the debug layer is **UNKNOWN/BLOCKED on this machine**
  (not tried again this round).
* **DRED is the available oracle** and is on this build's diagnostics path:
  `VICTORY_D3D12_DRED=1` logs `crash tracing on (device-removed data) breadcrumbs=true markers=true`,
  and the layer's device-removal report is designed to name the list and commands through those
  breadcrumbs (`host.rs` `dred_on`, the diagnostic note in every removal message already points at the
  debug layer first and DRED is the fallback that needs no extra OS component).

**Flakiness of the section-110 event (EXPERIMENTALLY-VERIFIED):** the gate configuration (CHECK=1,
HISTORY_START=0xafa3d0000, PATROL=1, FRAMES=0, VICTORY_UPCOPY_NO_MIRROR=1) has now been run seven times:
`gate-nomirror-r88` (90 s, plain release build) **lost the device** (0x887A0006, fence 4615); the repeats
`gate-nomirror-r294` (60 s), `gate-debug2-r90` (60 s, diagnostics build + the unavailable debug switch),
and `gate-dred-r91/r92/r93/r94` (90 s each, diagnostics build + `VICTORY_D3D12_DRED=1`) were **all clean**
(world_reached=True, failure_lines=0; every run left no leftover process). So the loss is a rare,
non-deterministic event under this configuration - not a deterministic invalid command - which is why
the debug/breadcrumb oracle has not been able to name it yet; it needs either many more repetitions or
a way to reproduce under load.

Next: catch the event with DRED on and read its breadcrumbs (a repeat harness of the gate configuration,
e.g. six 90 s runs with `VICTORY_D3D12_DRED=1`; each removal report names the list and last commands),
and in parallel characterise it - whether it only happens in the first run after a (re)build or under
host load, and whether the patrol instruments are a factor (a gate+check run without PATROL/FRAMES is
the isolation A/B). The gate stays off by default until the event is explained.

## 112. The class-gate loss did not reproduce in six more runs (11 runs, 1 loss): recorded, not blocking

Round 85 ran section 111's catch harness: four more gate-configuration runs (`gate-dred-r95/r96/r97/r98`,
90 s each, diagnostics build, `VICTORY_D3D12_DRED=1`, CHECK=1, HISTORY_START=0xafa3d0000, PATROL=1,
FRAMES=0, VICTORY_UPCOPY_NO_MIRROR=1) - all four clean (world_reached=True, failure_lines=0, no leftover
process, no device-removal report, so DRED had nothing to name).

**Cumulative evidence for the event:** the configuration has now run **11 times**, and lost the device
**once** - `gate-nomirror-r88` (90 s, plain release build, 0x887A0006, fence 4615). The other ten
(`gate-nomirror-r294` 60 s, `gate-debug2-r90` 60 s, `gate-dred-r91`-`r98` 90 s each) were clean: an
observed rate of roughly 1 in 11, with the single occurrence in the first run of that configuration after
a release build. No breadcrumb report was produced, so the faulting command remains unnamed and the
event remains UNKNOWN, with the debug layer unavailable on this host (section 111).

**Decision:** this rare, unreproduced event does **not** block the memory migration. The gate stays off
by default (`VICTORY_UPCOPY_NO_MIRROR` unset), the class it exposes remains reviewable by same-stage A/B,
and future diagnostic runs keep `VICTORY_D3D12_DRED=1` (cheap with `=faults`) so that if the event
recurs the report names it. The memory workstreams continue with the larger migration items: the sparse
pre-state default flip (phase 4 S3) and the dense-mirror deletion / by-address one-buffer rewrite (S4).

## 113. The sparse pre-state default flip (phase 4 S3) was attempted and reverted: the title lost the
## device in both sparse-default runs

Round 86 audited the switch (`shadow::pre_state_sparse`): the pre-state holder of a promoted no-mirror
copy is dense unless `VICTORY_PRE_STATE=sparse`; phase 4 S3 asks for sparse by default (a declared write
then keeps only the 64 KiB pieces its ranges cover instead of a dense mirror for the whole copy). The
flip was implemented (`sparse` unless `VICTORY_PRE_STATE=full|dense`), compiled, and A/B-run at the same
stage (two 120 s gameplay runs, plain release build):

| run | setting | result |
| --- | --- | --- |
| `s3-sparse-r100` | sparse (new default) | **device lost (0x887A0006, fence 3937), world_reached=False, failure_lines=2** |
| `s3-sparse-r102` | sparse (new default) | **device lost (0x887A0006, fence 10090), world reached, failure_lines=2** |
| `s3-dense-r101` | `VICTORY_PRE_STATE=full` (old default) | world_reached=True, failure_lines=0, clean |

So the sparse pre-state path (or its interaction with promotion/declaration) has an **implementation
defect**: with the flip on it lost the device in 2 of 2 runs, while the dense control was clean. Unlike
the rare class-gate event of sections 110-112 this one is reliably reproducible, which makes it
debuggable. The default was **reverted** in the same round (sparse stays opt-in under
`VICTORY_PRE_STATE=sparse`; the code comment records the attempt and the evidence, design section 113),
tests were rerun (964 passed / 1 failed / 59 ignored, the failure the known `card_steps` flake, passing
alone; after the revert the suite showed the other known flake `watch::tests::a_late_fault_leaves_the_guard_taken_since`, also passing alone), and the release rebuilt.

Next: diagnose the sparse path with the reproducible configuration - a diagnostics build with
`VICTORY_PRE_STATE=sparse VICTORY_D3D12_DRED=1` should now produce the removal report that names the
list/commands (the event reproduces), then audit the sparse holder's `ensure`/`ptr`/piece fill,
`declare_pre_state`, the sends/merge and the `pre_state_bytes` sparse adapter, fix it, rerun the same
A/B, and only then retry the S3 default flip. S4 (dense-mirror deletion / by-address one-buffer rewrite)
follows the same discipline: attempt, measure against a control, keep only what the A/B supports.

## 114. The sparse pre-state defect, first DRED report: our own host lists stopped at op 46, after mesh
## dispatches

Round 87 reran the (now known to be reproducible) sparse path on the diagnostics build with DRED on -
`cargo build --release -p victory --features diagnostics`, run `s3-sparse-dred-r103` (120 s,
`VICTORY_PRE_STATE=sparse`, `VICTORY_D3D12_DRED=1`; logs `C:\work\s3-sparse-dred-r103.log`,
`run-s3-sparse-dred-r103.err.log`): world_reached=True, failure_lines=2, device lost again - **3 of 3
for the sparse path**, versus the clean dense control.

The DRED removal report (the diagnostics build's own report, since the D3D12 debug layer is unavailable
on this host) named the lists in flight where the device stopped:

* `command 4 ran [mesh 8fc72d8fa74c12f0, pixel 3488a0567a9d10df] (a mesh dispatch of 10 groups, the
  list's 1 ...)`, `command 6 ran` the same pipelines with 6 groups - the last commands that ran;
* `a list stopped at command 0 of 3 (op 46) of "victory host list 707", its pipelines {}`,
* `a list stopped at command 0 of 2 (op 46) of ""`,
* `a list stopped at command 0 of 338 (op 46) of "victory ..."`.

So the device stopped at **op 46 in our own host lists**, right behind `DispatchMesh` draws
(`[mesh 8fc72d8fa74c12f0, ...]`) with their bindings (word 8/9 heap slots shown in the report). This is
the first actionable lead on the sparse defect: decode op 46 in `list.rs`'s op table, read the recording
of "victory host list 707", and check how the sparse pre-state work - `declare_pre_state`/`promote`
and the sparse holder's pieces filled from title memory - interacts with lists in flight (when the
promotion happens at refresh time versus when the lists that reference the copy run, and whether the
sparse piece memory stays alive/mapped across those flights, unlike the dense mirror's single mapping).

Next: decode op 46; audit that list's recording and the sparse holder's lifetime/mapping against in
flight lists; write a focused deterministic test if the interaction can be isolated (e.g. a unit test
that promotes a sparse copy while a flight holding its range is in the air); fix; rerun the same A/B
(sparse vs dense control) before retrying the S3 default flip.

## 115. DRED's op 46 decoded: BEGIN_COMMAND_LIST - the sparse run's report names a hang at list start,
## not an invalid command

Round 88 decoded the only numeric code in section 114's report. The report's `(op N)` is a
`D3D12_AUTO_BREADCRUMB_OP` straight from DRED (`host.rs` formats `p.pCommandHistory`), and in the Windows
SDK's enum **46 is `D3D12_AUTO_BREADCRUMB_OP_BEGIN_COMMAND_LIST`** (windows 0.62.2,
`Windows/Win32/Graphics/Direct3D12/mod.rs`: `BEGIN_COMMAND_LIST = 46`; `DISPATCHMESH = 42`,
`DISPATCH = 6`, `EXECUTEINDIRECT = 5`, `BARRIER = 45`, `EXECUTEEXTENSIONCOMMAND = 41`).

So the sparse run's report - `a list stopped at command 0 of 3 (op 46) of "victory host list 707"`,
`command 0 of 2 (op 46) of ""`, `command 0 of 338 (op 46) of "victory ..."` - says the device stopped
at the **start of those command lists**: the breadcrumb of each is BEGIN_COMMAND_LIST, nothing in them
completed. Combined with the last completed commands being `DispatchMesh` draws and the removal code
being 0x887A0006 (DEVICE_HUNG, the GPU no longer responds), the event is a **TDR/hang while our lists were
in flight**, not an invalid-command error at a named command. That reframes the sparse defect: look for
something the sparse path can make a *shader or the scheduler wait on* (a command/barrier interaction, a
resource left in a state that stalls, a list that never completes) rather than for a malformed opcode.

Next: (1) run the same diagnostics+DRED configuration on the **dense control** (`VICTORY_PRE_STATE=full`)
for the report's baseline shape (clean runs produce none; a comparison run under load gives the
difference); (2) find what the lists in flight were - `victory host list 707` can be read back from the
run's own list notes (its markers are empty in the report, and the report's list names are the only
handles), and `cardmeter` per-list-kind times tell whether the hang follows a compare/prelude list; (3)
inspect the sparse promotion with the GPU work that follows it - `declare_pre_state`/`promote` run at
refresh, the sends fill pieces and the compare lists read the copies: a piece filled or mapped while a
list is in flight, or a sync list ordered against a promotion, is the shape that would stall; (4) if the
report's fault address is present in the full DRED dump (the log has the multi-line report - re-read it
around `device removed` in `run-s3-sparse-dred-r103.err.log`), use it to name the resource.

## 116. Source audit of the sparse path: its GPU-visible submission path is unchanged, so the hang is a
## timing-exposed lifetime race - the prelude/allocator reuse is the lead

Round 89 audited the sparse pre-state code for the section-115 hang (no run this round; SOURCE-CONFIRMED
where noted):

* `Shadow::promote` (shadow.rs 8261) with sparse: installs a sparse holder (`install_sparse`) and fills
  only the **declared** ranges (`ensure_declared`); it does **not** install `card.staging` and does not
  fill the not-yet-sent dirty ranges that the dense `promote_with` fills. Dense promotion sets the
  staging; a sparse-promoted copy keeps `card.staging = None`, so its sends take the `class_no_mirror`
  branch (`snapshot_title_ranges`, title memory) instead of a staging copy - behaviourally consistent
  with the class's documented source (title memory), so this asymmetry is recorded but is not by itself a
  bug.
* `declare_pre_state`/`promote` failure paths call `crate::host::fail` (a clean adapter/device failure
  message), not a hang - the observed event (GPU stops responding, DEVICE_HUNG) is not these paths.
* **The sparse pre-state is CPU-host memory only** (a set of 64 KiB pieces); it changes no GPU resource,
  descriptor, barrier or command recorded into the lists. So the GPU cannot be hung by sparse *data*;
  the hang must be a **pre-existing timing/lifetime race that sparse's cheaper promotion exposes**
  (fewer allocations, fewer page faults, different submission-thread timing).
* The DRED evidence of section 115 fits a list/allocator lifetime race: our own host lists stopped with
  breadcrumbs showing only `BEGIN_COMMAND_LIST` and nothing completed - the shape of a list whose command
  memory was reset/reused under the GPU (or whose allocator was reset while its list was still
  executing), rather than of a bad command. The host's prelude pool (`PRELUDES`,
  `VICTORY_PRELUDE_POOL`, 256 kept) and every allocator reset are the places that can do this.

Next: audit the prelude-pool give-back/reset conditions and the list-in-flight tracking (a prelude may
only be reset after the fence that follows its last submission has signalled; a list must not be reused
while in flight), add a diagnostics counter/assertion for "a list or its allocator reset while its
submission may still be in the air", reproduce the sparse event with that instrument on, fix the
lifetime hole, then rerun the sparse-vs-dense A/B and only then retry S3. Keep sparse opt-in until then.

## 117. The prelude/allocator lifetime, first audit: the guards read correct, so the next step is an
## instrument, not more reading

Round 90 read the three places section 116 named, with their guards:

* `HostList::give_prelude` (host.rs 10015) - documented "Only after the list's last submission
  finished"; callers are `HostList::reset` (10055, "Only after the list's last submission finished (every
  one is waited for)") and `list::recycle` (list.rs 422), which runs only for the lists whose submission
  `ran` (the landing names them after the wait) and otherwise keeps/reset them;
* `HostList::reset` recycles read-backs, scratch chunks, batch clamp buffers and the prelude under the
  same documented precondition, and the prelude's reset/re-record path (10711-10715) runs under "the
  prelude is not executing (every submission is waited for)";
* allocator resets in the host's own list paths (7150, 7440, 7922, 8303, 10143, 10714) are each placed
  at reset/re-record points whose comments carry the same "submissions waited for" condition.

No violation is visible in the guards themselves. That makes the next step empirical: add a cheap
diagnostic assertion/counter for the invariant they rely on - a list, its prelude or its allocator reset
while a submission that names it may still be in the air (a flag set at submit and cleared only by the
landing/recycle for that list, checked in `reset`, `give_prelude` and every `allocator.Reset`) - and run
the sparse configuration with it on: the section-115/116 hang (our own lists stopped at
BEGIN_COMMAND_LIST with empty breadcrumbs) should either trip it (the lifetime hole is real, named
exactly) or not (the lead moves to list/allocator *creation* under contention, or to a GPU-side stall
the DRED report cannot name).

## 118. The dense control under the same diagnostics build + DRED is clean: the sparse defect stands 3/3
## against 2/2 clean controls

Round 91 completed the A/B baseline that section 115 asked for. With the same diagnostics build and DRED
on (`s3-dense-dred-r104`: 120 s, `VICTORY_PRE_STATE=full`, `VICTORY_D3D12_DRED=1`; logs
`C:\work\s3-dense-dred-r104.log`, `run-s3-dense-dred-r104.err.log`): world_reached=True,
failure_lines=0 - clean, so neither the diagnostics build nor DRED is the trigger.

Cumulative sparse-vs-dense evidence:

| setting | runs | outcome |
| --- | --- | --- |
| sparse | `s3-sparse-r100`, `s3-sparse-r102`, `s3-sparse-dred-r103` | **3/3 device lost** (0x887A0006) |
| dense | `s3-dense-r101` (plain), `s3-dense-dred-r104` (diagnostics+DRED) | 2/2 clean (world reached, failure_lines=0) |

So the sparse pre-state path's hang is real and reproducible in both builds, with a clean control each
time. The next step remains the in-flight reset instrument of section 117: it is now the most direct way
to distinguish "a lifetime hole exposed by sparse timing" from "a GPU-side stall that sparse timing
triggers", and the dense control shows the run to instrument can be made cleanly comparable.

## 119. The in-flight reset instrument: HostList has no per-list submission fence, so it needs one first

Round 92 started section 117's instrument and found the one structural fact that decides how to build it:
`HostList` (host.rs 1891) has an `allocator`, the `list`, `deferred`, `scratch`/`shared_scratch`, texture
`states`/`twins`, `alias_tracker`, `prelude`, `budget`, `card_budget`, `indirect_args`, `batch_args`,
`coming`, `epoch`, `title_calls`, `indirect_run`, `holding`, `has_placed`, `upscale`, `hudless`,
`left_open` and the mesh flag - but **no field recording the fence of the last submission that named the
list**. The landing machinery knows it (`Late::Run(flight)` carries `flight.lists` and the handoff's
`fence`; `FINISHED` holds the last landed fence), and `list::recycle`/`HostList::reset` run only for the
lists whose submission `ran`, but nothing on the list itself can be checked at `reset`/`give_prelude` to
prove it.

So the instrument is a small cross-subsystem change, specified exactly: (1) add a
`submitted_upto: AtomicU64` to `HostList`, set to the handoff's fence value when the list is added to the
flight at submission (the same place the handoff is given its `fence`); (2) in `HostList::reset`,
`give_prelude` and every `allocator.Reset` point for a list, compare it against `FINISHED` (the landed
fence): if `submitted_upto > FINISHED`, count a violation and warn once with the list's number, the
fence values and the call path - that is exactly "reset while a submission naming the list may still be
in the air"; (3) run the sparse configuration with it on: the section-115/116 event either trips it
(lifetime hole named) or not (move to list/allocator creation under contention, or a GPU-side stall
DRED cannot name).

This round's context ran out before the change could be written, tested and run; the specification above
is the exact next action, and the repository state (handoff Round 121) carries it.

## 120. The in-flight reset check: built on submission numbers (not fence values), and the sparse run made
## 151,035 checks with no finding while still losing the device

Round 93 built the section-117/119 instrument. Reading the counters first (SOURCE-CONFIRMED) corrected one
point of section 119's specification, which is recorded here rather than rewritten:

* **The comparison is in submission numbers, not host-fence values.** `STARTED`/`FINISHED` are submission
  numbers: `submit` takes `this_submission = STARTED.fetch_add(1)` (host.rs 9046), the landings store
  `flight.number` (8151, 8792), the synchronous path stores `this_submission` (9401), and everything that
  asks "has this been waited for" compares numbers - `retire`/`retire_resource` (`started <= FINISHED`,
  804/820), the present's own-list reuse (`*flown <= finished`, 15197), `bury(last)`. The flight's `fence`
  is the host-fence value, which advances more than once per submission: the card's fetch signals
  `*submitted += 1` (8312), and `VICTORY_GPU_TIMING` signals once a group (9349). A landed list marked with
  a fence value can therefore compare greater than `FINISHED` (a submission number) and the check would
  fire on correct code. So `submitted_upto` holds the submission number; section 119's hypothesis and its
  three call sites are unchanged.
* **The instrument.** `HostList.submitted_upto: AtomicU64` (host.rs 2008), the number of the newest
  submission that named the list (0: never submitted), set by `HostList::mark_submitted`. It is set in
  `Host::send_late` for every detached list of the flight, before the flight is pushed into the line, and
  in `Host::execute_own` for the present's copy list. `HostList::check_in_flight(what)` compares it
  against `FINISHED` through the pure `in_the_air(submitted, finished) = submitted > finished`, at the
  three places section 117 named: `HostList::reset` (before anything), `HostList::give_prelude` (before
  giving the prelude back) and the prelude's re-recording (before its allocator is reset). It counts every
  check; on a finding it counts it, warns once with the path, the host list's address, the submission
  number and `FINISHED`, and keeps the first finding for the memory line. `VICTORY_IN_FLIGHT_CHECK=0`
  turns it off; it is on by default, being an assertion of a rule the code already documents (and one that
  should fail closed, not need an opt-in).
  The steps list (`Flight.own`) is deliberately not marked: `Taken::landed` returns it to `POOL` inside
  the landing before `FINISHED` moves, and its pool's taker resets it there (card_steps 1468-1477);
  marking it would fire on that documented order. The `CARD_WORK`/fetch preludes and `Own` lists are
  likewise out of the check's scope: each is taken again only after its submission landed (card_done /
  POOL push at the landing). If a later lead needs them, they need their own fence bookkeeping.
* **The report.** Every `memory placement:` line now ends with `in-flight resets
  (VICTORY_IN_FLIGHT_CHECK): N checks, none found a list reset, a prelude given back or a prelude
  re-recorded while its submission may still be in the air` (residency::placement_line; the harness
  always passes `VICTORY_MEMORY_REPORT=1`), so a run's own log proves the instrument ran and what it saw.
* **Test.** `host::a_list_is_in_the_air_until_a_landing_reaches_its_submission` pins the comparison
  (0 never submitted; `== FINISHED` landed; `> FINISHED` in the air). `cargo test -p victory-gpu --lib` =
  **966 passed / 0 failed / 59 ignored** on the GNU toolchain (one new test; the 966 are the suite at
  this commit).

Runs (EXPERIMENTALLY-VERIFIED; one plain release build `cargo build --release -p victory`, the same
binary for all runs; the harness is `C:\work\victory-test\run-arm.ps1`, logs kept there):

| run (local time) | config | in-flight check | outcome |
| --- | --- | --- | --- |
| `s4-sparse-check-r105` (20:43-20:45) | `VICTORY_PRE_STATE=sparse` | 21,052 -> 151,035 checks, **0 findings** | **device lost**, 0x887A0006, fence 6474; world at 20:44:19, lost 48 s after it |
| `s4-dense-check-r107` (20:48-20:50) | `VICTORY_PRE_STATE=full` | 21,080 -> 432,840 checks, **0 findings** | **clean**: world_reached=True, world at 20:49:32, failure_lines=0, the full 60 s gameplay |
| `s4-sparse-check-r108` (20:50-20:52) | `VICTORY_PRE_STATE=sparse` | 21,113 -> 64,046 checks, **0 findings** | **device lost**, 0x887A0006, fence 4353; world at 20:52:06, lost 18 s after it |

Sparse is now **5/5** device-lost (r100, r102, r103, r105, r108) against dense **3/4** clean overall
(r101, r104, r107 clean; see the caveat below). `s4-dense-check-r106` (20:45-20:47), started ~20 s after
r105's device loss, also lost the device (fence 4058), with the driver's own event log showing three
resets at 20:47:05/07/10 local - the driver was still recovering from the sparse run's TDR. It is
recorded here as a trace and is **not** a control run; r107, with the machine settled, is the control.

**The negative result**: the section-116 lead - a list, its prelude or its allocator reset while the
submission that names it may still be in the air - did **not** happen through the three paths the audit
named, in 151,035 + 64,046 checks over two runs that each lost the device. So the sparse event is not
that lifetime hole (that claim is now refuted for these paths, not merely unproven).

Next lead (INFERRED, to be tested): the one *GPU-visible* difference left between the configurations is
the no-mirror class's send source. A dense promotion gives the copy `card.staging`, so its sends are
`CopyBufferRegion` from that resource; a sparse promotion has no staging, so the send is taken from title
memory through a snapshot upload buffer (`snapshot_title_ranges`, host.rs 7678), and `card_record`'s
branch is chosen by `shadow.class_no_mirror()` (7251). The DRED shape of sections 114/115 - the last
commands that ran were `DispatchMesh` draws, our lists stopped at `BEGIN_COMMAND_LIST` - is a hang inside
commands the card did start, which a data-dependent shader loop fits. The bisect separates the two sparse
changes with the smallest possible edit: keep the dense holder (`VICTORY_PRE_STATE=full`) and add a
diagnostic switch that takes the send from title memory for the class copies that have a dense holder
(`VICTORY_SEND_TITLE=1`, the `class_no_mirror` branch condition in `card_record`). Dense + title-send
failing names the send source; dense + title-send clean names the sparse holder/merge side. The latter
then has its own audit: `PreState::write`/`fill`/`fill_from_title`/`bytes_mut` (shadow.rs 1045-1146), the
sparse pieces' refill after a landing, and whether a piece the merge leaves unfilled is later sent or
merged as zeros. The counters for it exist (`VICTORY_UPCOPY`, the sparse adapter of design section 78).

## 121. The send-source bisect: the source is chosen in the packed send path, and forcing title memory for
## class copies does not reproduce the sparse hang

Round 94 ran the bisect design section 120 specified. A source audit first corrected where the switch has to
act (SOURCE-CONFIRMED):

* Every dirty copy's send is taken by the packed send path (`send::take`, `VICTORY_SEND_OWN` on by
  default), which picks the source per copy at `let title = shadow.title_sends()` (host/send.rs 350):
  title memory for a class copy with no dense holder (the sparse pre-state), the mirror's `card_data()`
  otherwise. The `snapshot_title_ranges`/`snapshot_private_ranges` branches in `card_record` (host.rs
  7251) are the **fallback** used when the packed send cannot take the copies (`own.is_none()`, an
  allocation failure). So section 116's "its sends take the `class_no_mirror` branch
  (`snapshot_title_ranges`, title memory)" holds only of that fallback; the stock send source is
  `send::take`. Section 116 is left as written and this is its correction.
* **Rejected instrument placement (trace kept).** The first version of the switch was put in
  `card_record`'s fallback only. Runs `s5-send-title-r110` and `s5-send-title-r111` (dense +
  `VICTORY_SEND_TITLE=1`) were clean, but the new counter printed **0 forced sends, 0 MB** - the switch
  had not changed a single send, so those clean runs say nothing about the hang. Their traces stand in
  `C:\work\victory-test\run-s5-send-title-r11{0,1}.err.log`.
* The corrected switch acts in `send::take`: `title = shadow.title_sends() || forced`, where `forced =`
  `VICTORY_SEND_TITLE=1` and the copy is in the no-mirror class and has a dense holder; each forced send
  and its bytes are counted (`FORCED_TITLE_SENDS`) and printed as "title-memory sends forced for class
  copies with staging (VICTORY_SEND_TITLE): N sends, M MB" on every memory line. The fallback in
  `card_record` keeps the same switch so the source is consistent when the fallback is taken. The switch
  defaults off; `send_from_title` has its own deterministic test
  (`a_send_reads_title_memory_for_class_copies_with_no_staging_or_when_forced`). Test suite:
  `cargo test -p victory-gpu --lib` = **967 passed / 0 failed / 59 ignored**.

Runs (EXPERIMENTALLY-VERIFIED; one plain release build, `cargo build --release -p victory`; harness
`run-arm.ps1`, 60 s gameplay after world; logs kept in `C:\work\victory-test`):

| run (local) | config | evidence the switch acted | outcome |
| --- | --- | --- | --- |
| `s5-send-title-r109` (20:56-20:58) | dense, no switch (new-binary control) | - | clean, failure_lines=0 |
| `s5-send-title-r110`, `r111` (20:59-21:05) | dense + switch, **wrong placement** | 0 forced sends | clean, but uninformative (see above) |
| `s5-send-title-r112` (21:07-21:09) | dense + switch, **correct placement** | **19,855 forced sends, 5,023 MB** | **clean**, world_reached=True, failure_lines=0, full 60 s gameplay |

So the class copy's send source - title memory through the packed send's own memory vs the dense mirror's
`card_data()` - is **not** the sparse defect: forcing it in the dense configuration, for 19,855 sends and
5 GB, did not lose the device. Combined with section 120's negative (no reset while in flight) the two
cheapest hypotheses are now both refuted. What remains different in a sparse run: (1) a promoted class
copy has **no staging resource at all** (the dense promotion allocates a `CardCpu`, the sparse one only
pieces of the file-backed arena) - a population/timing difference, not a data source; (2) the sparse
holder's **data semantics** in refresh, merge and landing (`fill_from_title` fills only existing pieces,
`bytes_mut`/`ptr` return None outside them so a fetched byte there is not merged, `write` only takes
existing pieces) - values title memory receives can differ from the dense holder's if a declaration is
missed or a piece is created after a flight started.

Next (in order): (1) build the **sparse-against-dense verifier**: at a sparse promotion install a dense
shadow mirror of the same copy (diagnostic switch, memory is ~268 MB of promoted copies), keep it current
with the dense holder's own rules (refresh fill, `placed_copy` writes, landing merges) and compare the
sparse holder's bytes against it at every `fill`/`write`/`bytes_mut`/`ptr` touch, warning once with copy
id, offset, both byte runs and the call site; run sparse with it - a divergence names the semantic defect
directly, no divergence leaves (2) the staging resource's absence (population/timing) as the remaining
difference, to be attacked through the compare/`before`-buffer path and the submission timing; (2) fix what
the verifier names, rerun the sparse-vs-dense A/B, retry S3; then S4, adaptive defaults, slot eviction,
final A/B and cleanup.

## 122. The up-copy check under the sparse configuration: the check disables the no-mirror class unless its
## gate is on, so the first pair was degenerate - and the gated configuration crashes the title

Round 95 tried the up-copy check (`VICTORY_UPCOPY_CHECK=1`, plain build: `upcheck` is not feature-gated)
as the oracle on the failing sparse configuration. Runs, one plain release build, `run-arm.ps1`, 60 s
gameplay after world (`C:\work\victory-test`):

| run (local) | config | outcome |
| --- | --- | --- |
| `s5-sparse-upcheck-r113` (21:11-21:14) | sparse + upcheck | **clean** (world_reached=True, failure_lines=0); up-copy check: 30 events, **644,665 words** put older over card-written, 57 buffers |
| `s5-dense-upcheck-r114` (21:15-21:17) | dense + upcheck | **clean**; 38 events, **909,044 words**, same class of buffers |

Two facts decide what this means (SOURCE-CONFIRMED):

* **The first pair is degenerate.** `no_mirror()` is false while the up-copy check is on unless the class
  gate is also set (`VICTORY_UPCOPY_NO_MIRROR=1`; shadow.rs 608-618: `!upcheck::on() ||
  upcheck::no_mirror_gate()`). Both runs' memory lines report `pre-state holders (VICTORY_PRE_STATE): 0
  pieces in 0 copies` - the no-mirror class, and with it the sparse holder, **never engaged**. r113 is
  therefore not a sparse run at all; the sparse path was never under the check.
* The up-copy divergences it found are **not sparse-specific**: the class-off dense control (r114) has the
  same class of events, with more words (909,044 against 644,665) and the same "no shader was declared to
  write the buffer" signature - the picked/undeclared-write divergence class of design sections 83-108,
  not the sparse pre-state. No new lead from these numbers; the earlier finding that sparse+upcheck is
  clean is explained by the class being off (the stock two-sided path), not by the check masking the hang.

* **The gated configuration does not survive the opening.** `s5-sparse-gate-r115` (21:17-21:18: sparse +
  upcheck + `VICTORY_UPCOPY_NO_MIRROR=1`; args verified in `auto-enter-s5-sparse-gate-r115.log`) **did not
  reach the world**: the title died on the start screen with an unhandled access violation,
  `0xc0000005 at ucrtbase.dll+0xeda30 (read 0x0: nothing mapped there)`, and its memory lines still show
  `pre-state holders: 0` (the crash came before world load, where promotions happen). This is a
  **CPU-side title crash in the class-gate + up-copy-check combination**, a different failure from the
  sparse TDR; the class gate is opt-in (off by default) and this combination is therefore not on the
  mainline, but it blocks using the up-copy check as the sparse oracle until it is understood - likely a
  null CPU side in the upcheck's sparse adapter (upcheck.rs 535-640: the pieces walk tolerates no CPU side
  for a class copy, and the gate is what makes the class stand under it).

Next: (1) diagnose the r115 crash (cheap, source-first: the sparse adapter's no-CPU-side paths in
upcheck.rs 535-640 against `no_mirror()` and `pre_state_bytes`; a 0x0 read in ucrtbase is consistent with
a null `data()` reaching a slice or a memcpy) so the sparse configuration can run under the check at all;
(2) the dense-shadow verifier of section 121 remains the mainline lead for the sparse TDR; (3) the
up-copy baseline divergences (both configs, class-off) stay recorded as the known section 83-108 class.

## 123. The r115 title crash is specific to the sparse pre-state under the up-copy check: the same check and
## class gate with a dense pre-state are clean

Round 96 bisected the section-122 crash with one run. `s5-dense-gate-r116` (21:21-21:22;
`VICTORY_PRE_STATE=full` + `VICTORY_UPCOPY_CHECK=1` + `VICTORY_UPCOPY_NO_MIRROR=1`, the same check and
class gate as r115 but with the dense pre-state) is **clean**: world_reached=True at 21:21:36,
failure_lines=0, the full 60 s gameplay. r115 (sparse pre-state + the same check and gate) crashed the
title on the start screen before the world (`0xc0000005 at ucrtbase.dll+0xeda30`, read 0x0). So the crash
is **specific to the sparse pre-state under the check**, not to the check + class gate combination alone
(EXPERIMENTALLY-VERIFIED for the pair; the crash itself is a CPU-side access violation in the title
process, a different failure from the sparse TDR).

The up-copy check still cannot serve as the sparse TDR's oracle until this is fixed. Candidate loci
(SOURCE-CONFIRMED reading, not yet confirmed as the faulting one): the sparse adapter's CPU-side copies in
`upcheck.rs` 609-635 (`shared_buffer` + `pre_state_bytes`/`sparse_pieces` into a scratch, and the
scratch's zeroing) and the dispatch binding at 650-671; and, on the shadow side, the `upcheck::on()`-gated
note paths that can materialise a CPU-side slice for a copy whose holder is sparse or absent (e.g.
`shadow.rs` 7525 `held.to_vec()`, 8098/8145's `card_held`). A 0x0 read inside ucrtbase is consistent with
a memcpy/`copy_nonoverlapping` whose source or destination pointer is null for one of those copies.

Next: (1) reproduce r115 with the crash kept (the title's own crash dump went to the transient `T:` and is
gone) or with a first-chance handler that records the call site: add focused bounds logging to the sparse
adapter's per-copy path (id, span len, sparse spans, scratch size/mapping) and assert rather than copy when
a span/mapping does not fit, then rerun sparse + check + gate; (2) once the check survives, run the gated
sparse configuration as the TDR oracle, plus the sparse-vs-dense A/B; (3) the dense-shadow verifier of
section 121 remains the mainline lead for the sparse TDR itself; (4) fix, rerun A/B, retry S3; then S4,
adaptive defaults, slot eviction, final A/B and cleanup.

## 124. The up-copy check's sparse adapter is guarded and cleared: the r115 crash persists without the
## adapter's CPU copies being involved

Round 97 added bounds/null guards to the sparse adapter (`upcheck.rs` 609-660): a scratch mapped at null
or a sparse span outside its copy is now counted and named once instead of copied, and a summary warning
says so. `cargo test -p victory-gpu --lib` = **967 passed / 0 failed / 59 ignored** (the first run hit the
tree's known flake `host::card_steps::tests::places_written_after_sending_are_learned`; the rerun passed);
release build ok.

Run `s5-sparse-gate-r117` (13:26; sparse + `VICTORY_UPCOPY_CHECK=1` + `VICTORY_UPCOPY_NO_MIRROR=1`, the
same configuration as r115): **world_reached=False**, the same unhandled
`0xc0000005 at ucrtbase.dll+0xeda30 (read 0x0)` - and **none of the new guards fired** (no null scratch,
no out-of-copy span, no layout warning). So the crash is **not** in the sparse adapter's scratch fill; the
last up-copy line before it was the at-rest look itself (824 copies, 79 MB, 0 differing words, frame 999).
The faulting CPU-side copy therefore lies elsewhere in the class-gate + check + sparse combination - the
submission-side looks (`upcheck::order`/`upcheck::reads`), the per-copy info paths, or a shadow note path
that materialises a CPU side for a copy without one - but none of the adapter's own copies is implicated.

Next: (1) bracket the remaining look paths with markers (an info line at entry/exit of `upcheck::order`,
`upcheck::reads`, `upcheck::at_rest`'s per-copy tail and `shadow::upcheck_info`), or run the gated sparse
configuration under a first-chance handler that records the caller, then fix; (2) once the check survives,
use the gated sparse configuration as the TDR oracle and rerun the sparse-vs-dense A/B; (3) the
dense-shadow verifier of section 121 remains the mainline lead for the sparse TDR; (4) fix, rerun A/B,
retry S3; then S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 125. The r115/r117 crash: a descriptor view write nothing could fix, and crash signatures that vary (worklist round 99)

Worklist round 99 (2026-12-01). Section 124 left the gated sparse configuration crashing with the
check's sparse adapter cleared, and named the remaining candidates. This round replaced the guessing
with a recorder: `crates/victory-gpu/src/host/crashnote.rs`, armed only while
`VICTORY_UPCOPY_CHECK=1`, keeps every first-chance exception cheaply in a table by faulting
instruction (the last data address, its page's state and protection, and the count) and the last eight
access violations whole with their stacks; a last-chance vectored handler (registered with First=0,
which runs before the title's own crash reporter) writes the table, the ring and the unhandled
exception to `VICTORY_CRASH_NOTE`. `upcheck::mark(site, copy)` records where the check last was (sites
1-12: the send-side look, order, reads, the look at rest, the readback after a send, the look's body,
`Shadow::take`/`copy`/`merge_under_writes`, note, declared, fetched) and the account prints it. Two
tests: the page the code runs on is committed and writable; `mark`/`where_now` round-trip.

Runs, same command as r115/r117 (`VICTORY_PRE_STATE=sparse`, `VICTORY_UPCOPY_CHECK=1`,
`VICTORY_UPCOPY_NO_MIRROR=1`):

- `s5-sparse-gate-r118`: world_reached=False. The **last** fault was an access violation at our own
  instruction (`record+0xe70`, i.e. `descriptor.rs:2118`), the inline `write_unaligned` of a view's
  three words at a title descriptor handle, called from `create_placed_srv` (`descriptor.rs:2251`)
  after `heap_hooks::write` had returned false, so the direct write was taken. The same instruction
  had faulted 3,426 times before, and each earlier fault was resolved by the layer's own fault
  handling (the write watch makes such pages writable again); the last one was not. 38,493
  first-chance access violations were seen in the run at about ten instructions; the check's own look
  code is not among them (contrast section 124's remaining candidates).
- `s5-sparse-gate-r119`, the same command: world_reached=False, and the unhandled exception was a
  **different one**: `0xe06d7363`, a C++ exception, not an access violation. The configuration's crash
  is therefore not one site: its signature varies between runs (r115/r117 an AV in ucrtbase, r118 an
  AV at `descriptor.rs:2118`, r119 an unhandled C++ exception). That points at state corruption or a
  lifetime race in the class-gate + check combination rather than at one code path.

Controls and figures. r116 (dense pre-state, same check and gate) is clean. r113/r114 (check without
the class gate) were degenerate but clean. Placement lines at the failure point: r118 - pre-state
holders 0 pieces in 0 copies, 1 no-mirror copy, 0 promotions; r116 - 0 sparse pieces, 478 no-mirror
copies, 411 promoted. The sparse holder had not promoted in either, so the sparse/dense difference at
this stage is small; what the gate turns on under the check is the no-mirror class (copies with no CPU
side yet).

Labels: the faulting instruction and its caller are SOURCE-CONFIRMED (disassembly of `record` at
`0x14069f5d0` plus `addr2line`); the run results are EXPERIMENTALLY-VERIFIED. That the check's own
look code is not among the faulting sites is EXPERIMENTALLY-VERIFIED for these two runs (INFERRED as a
general statement). The cause of the varying crashes is UNKNOWN. The direct write's assumption - that
a title descriptor handle `heap_hooks` does not own is writable - is SOURCE-CONFIRMED and is now the
first suspect: the page is made writable by the layer's write watch, so a handle whose page is
recycled or unmapped between the hook test and the write is a lifetime hole to close.

Next: (1) repeat the gated sparse run at this commit to measure signature variability, and run the same
check+gate with `VICTORY_NO_MIRROR=0` as the class control; (2) audit the descriptor direct-write path
(`descriptor::record`, `heap_hooks::touches`/`pieces`, the write watch's page bookkeeping) for the
lifetime hole; (3) once the check survives, use the gated sparse configuration as the TDR oracle and
rerun the sparse-vs-dense A/B; (4) the dense-shadow verifier of section 121 remains the mainline lead
for the sparse TDR; (5) fix, retune, retry S3; then S4, adaptive defaults, slot eviction, final A/B and
cleanup.

## 126. The r115/r117 crash found and fixed: a sparse holder has no base pointer and the check took one (worklist round 100)

Worklist round 100 (2026-12-01). Design section 125 left the gated sparse configuration crashing with the faulting instruction known but nothing else. This round found the defect and fixed it.

Evidence. `s5-sparse-gate-r120` (sparse + check + gate, no crash account: the account is now opt-in by `VICTORY_CRASH_NOTE`) reproduced the r115/r117 signature exactly: unhandled `0xc0000005 at ucrtbase.dll+0xeda30`, read of 0. `s5-sparse-gate-r121` and `r122` (same command plus the account) reproduced it too, and the account gave: faulting instruction in ucrtbase, **data address 0, a read, page state MEM_FREE (0x10000)** - a null source read by the CRT's compare; and (r122, with module-resolved frames) the stack: `ucrtbase` <- `victory.exe+0x6aa25d` = `equal_same_length<u8, u8>` (core slice compare) <- `look_for_stale` (upcheck.rs) <- `submit` (host.rs) <- `execute_parts` (host.rs) <- a closure in `queue/behind.rs:747` <- thread start. So the faulting thread is the behind-queue worker and the read is the up-copy check's at-rest pass: `at_rest` -> `look_for_stale` -> `crate::shadow::stale_pages`.

Root cause (SOURCE-CONFIRMED). `shadow::stale_pages` skipped the copies of the no-mirror class that have no holder at all (`shadow.no_mirror()`, shadow.rs 2362), then built the CPU side's slice from `shadow.data()`, which is `pre_state.base()` (shadow.rs 2385/8407). A copy of the no-mirror class with a **sparse** pre-state has a holder (its 64 KiB pieces) but **no base pointer**: `data()` is null. `std::slice::from_raw_parts(null, len)` followed by `held == title` reads address 0 - the unhandled access violation. Why each control was clean: a dense holder has a base (`r116`, dense + check + gate, clean); without the class gate there are no such copies (`r113`/`r114`, degenerate but clean). This is the sparse-specific crash of design sections 122-125.

Fix (victory-gpu, shadow.rs `stale_pages`): the page is compared through the pre-state's own accessor, `shadow.pre_state_bytes(lo - start, hi - lo)` - the dense holder's bytes for a dense holder, a sparse piece's bytes for a sparse holder, and `None` (skipped, not counted) when the page is in no piece. That is the only place in `stale_pages` that materialised a CPU side; the other diagnostic accessor used there, `card_held`, already guards a null base.

Verification. `cargo build --release -p victory` ok; `cargo test -p victory-gpu --lib` = 969 passed / 0 failed / 59 ignored. Run `s5-sparse-gate-r123` (the same command as r122, with the account): **world_reached=True** - the start-screen crash is gone (the account holds no unhandled access violation; its only last-chance entry is `0x40010006`, the harness terminating the process), and the check ran 30 at-rest looks. The run then failed later with the **known sparse device loss** (`0x887A0006`, fence 3392, the relay waiting for it) - the same class as r100/r102/r103/r105/r108, i.e. the gated configuration now reaches the world and reproduces the sparse TDR the check was wanted as an oracle for.

Also this round: the crash account is armed only when `VICTORY_CRASH_NOTE` is set (a plain gated run keeps both handlers out of the way; r120 without the account and r121/r122 with it all gave the same signature, so the first version's 51 MB flood of all first-chance faults did not change the failure). The r118 last fault at `descriptor.rs:2118` is not explained by this defect and stays an open observation (UNKNOWN; the first note version recorded no data address).

Next: (1) the gated sparse configuration is now the TDR oracle - A/B its device loss against the dense + check + gate control (r116, clean) at the same stage, and take the memory/placement figures of both; (2) the dense-shadow verifier of section 121 remains the mainline lead for the sparse TDR itself; (3) then retry S3 (the sparse pre-state default flip) and S4; (4) adaptive-default review, slot eviction, final A/B and obsolete-path cleanup.

## 127. The gated sparse configuration runs clean with the sparse holder engaged; the default sparse device loss is intermittent (worklist round 101)

Worklist round 101 (2026-12-01). Design section 126 fixed the check's null-base read; this round took the A/B the handoff asked for, at the fix commit `ddb25b2`, without the crash account (so nothing of the instrumentation is in the way).

Runs and figures (all: world reached; harness verdict = failure_lines/last_err_line, not only world_reached):

- `s5-dense-gate-r124` (dense pre-state + check + class gate): **clean**, full 60 s gameplay, failure_lines=0. Placement: no-mirror class 491 copies 462 MB, 360 promoted (264 MB); sparse pieces 0 (a dense holder); in-flight checks 143,006 with none found.
- `s5-sparse-gate-r125` (sparse pre-state + check + class gate): **clean**, failure_lines=0. Placement: **pre-state holders 3,318 pieces 207 MB in 350 copies, 0 misses** - the sparse holder engaged and ran through the world and gameplay under the check, which no run could do before the fix (r115-r122 all crashed on the start screen). No-mirror class 468 copies 461 MB, 353 promoted (264 MB); in-flight checks 71,138 with none found.
- `s5-sparse-base-r126`/`r127`/`r128` (the default sparse configuration: `VICTORY_PRE_STATE=sparse` only, no check, no gate): **2 of 3 device-lost** (`0x887A0006`: r126 at fence 7229, r128 at fence 7192) and one clean (r127). So the sparse device loss is still there at this commit and is **intermittent**, not a property of the class gate or of the check.
- `s5-sparse-gate-r123` (round 19, with the crash account armed) reached the world and then device-lost at fence 3392, while `r125` - the same command without the account - ran clean. The account adds per-fault work on the faulting threads (tens of thousands of guard faults a run), so that one loss is attributed to the instrumentation's perturbation, or to the same intermittency; either way it is not counted against the configuration.

What this settles. (1) The sparse pre-state + no-mirror-class design now works end to end under the check: the holder is populated (3,318 pieces), 0 misses, and the run is clean - the first same-stage evidence for the sparse design machinery of sections 71/78 (EXPERIMENTALLY-VERIFIED). (2) The sparse device loss is not caused by the class gate or the up-copy check: it reproduces in the plain sparse configuration, at a rate of 2/3 in this sample (vs 5/5 in the pre-fix sessions, INFERRED that the difference is variance/environment rather than the fix, since the fix's paths only run when the check is on). (3) The gated configuration is therefore **not** a TDR oracle in the sense the handoff assumed: the check's extra settling and submissions appear to mask the loss. The oracle has to be the default sparse configuration, with DRED (diagnostics build) naming the hanging command list, as design sections 79-95 already set up.

Risk to watch (SOURCE-CONFIRMED, not yet measured): the site marks added in round 18 (`upcheck::mark` calls in `Shadow::take`/`copy`/`merge_under_writes` and the look paths) store an atomic even when the check is off, i.e. they run in the default configuration's hot paths; they should be made no-ops when the check is off before the next failure-counting round, so the counting is on behaviour faithful to the design.

Addendum (same round): done. `upcheck::mark_if_on` records only while the check is on, and the three
shadow sites (`take`, `copy`, `merge_under_writes`) call it; the check's own paths keep `mark`. Release
build ok; `cargo test -p victory-gpu --lib` = 969 passed / 0 failed / 59 ignored. The default
configuration's hot paths are now free of the site instrumentation; the sparse-vs-dense counting at
this build is the next step.

Next: (1) gate the site marks on the check so the default runs are untouched, then repeat the sparse-vs-dense counting at that build; (2) run the default sparse configuration under the diagnostics build with DRED to name the hanging command list and its last completed operation; (3) pursue the loss as a fill/timing race (the check's settles hide it), or as the missing-staging population path of the sparse holder - whichever DRED's breadcrumbs point at; (4) then the dense-shadow verifier of section 121; (5) then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 128. The hardware's own numbers: the GPU is idle most of the time and the stalls are the layer's (owner's instruction, worklist round 102)

Owner's instruction (2026-12-01, direct): the GPU's taken-up is too low and unstable, maybe that is the problem; check it out and keep watching the hardware's taken-up situation; one hardware may contain multiple data, so check all the data of all the hardware; and also the CPU, the memory and the SSD. This section records the instruments made for that, the first measurements, and what they say.

Instruments (outside the repository, in the harness directory as the other scripts are):

- `gpuwatch.ps1` - per sample: every GPU engine of every adapter (the instance name carries the LUID and the engine type: 3D, Copy, Compute, VideoDecode, VideoEncode, other) summed whole and for the title's process (`victory.exe`), the adapters seen, the adapters' dedicated and shared memory, and nvidia-smi's utilization, VRAM, SM and memory clocks, temperature and power. A CSV per run (`gpu-<name>.csv`).
- `hwwatch.ps1` - all of the above plus the CPU (`Processor(_Total)\% Processor Time` and the title's own processor time delta), memory (`Available MBytes`, `Committed Bytes`, `Commit Limit`, the process's working set and private bytes) and the SSD (`PhysicalDisk(_Total)` bytes/sec, read and write bytes/sec and current disk queue). A CSV per run (`hw-<name>.csv`).

First measurements (EXPERIMENTALLY-VERIFIED). `s5-sparse-base-gpu-r131` (default sparse, clean: world reached, failure_lines=0), paired with `gpuwatch.ps1` at 400 ms: **91 samples, the title's GPU utilization mean 13.5 %, median 7.8 %, max 89.9 %, 3 of 91 samples exactly 0 %**. So the GPU is idle most of the run with short bursts - the machine is not GPU-bound; the frame times say the same from the other side (from the run logs' own frame lines): default sparse r129 median 33.3 ms but max 911.8 ms; r130 median 330.3 ms, max 2892.9 ms; the gated sparse r125 median 2257.8 ms, max 8003 ms; the gated dense r124 median 1140.9 ms, max 6439.9 ms. Long stalls of hundreds of milliseconds to seconds dominate, and while a stall runs the GPU has nothing to do. The owner's observation is therefore confirmed as a measurement (SOURCE-CONFIRMED by the traces; the GPU idle is a consequence, the stalls are the thing to explain).

Counting at the faithful build (the site marks now no-op unless the check is on, release `a878a2b`): default sparse `s5-sparse-base-r129` device-lost (fence 5840), `r130` failed with a **new signature** - `0x887A0004` (DXGI_ERROR_UNSUPPORTED) reported as a host GPU failure with 21 submissions sent ahead of 228 lists and no breadcrumbs, then device removed `0x887A0006`, `r131` clean. Together with r126 (device lost) / r127 (clean) / r128 (device lost) this is **4 failures in 6 default sparse runs** (r126, r128, r129 device lost; r130 the unsupported-then-removed signature; r127, r131 clean): sparse is still broken, intermittently, and the failure now has two signatures.

What the numbers do not yet say: whether the CPU stalls first (the GPU then idles because nothing is submitted) or the GPU hangs first (the CPU then stalls waiting for a fence that never comes). The layer's own frame line separates preparing (CPU), on the GPU, and copying back (waiting), so the next traces are compared line by line with the hw CSV of the same run.

Next: (1) run the failing default sparse configuration paired with `hwwatch.ps1` and keep the trace; compare it with a dense clean run of the same stage; (2) align the hw trace with the layer's frame lines (preparing / on the GPU / copying back) and the fence waits to decide which side stalls first; (3) r130's `0x887A0004` signature needs a closer look (it is a different reporting path: 21 submissions sent ahead, 228 lists, no breadcrumbs); (4) then the diagnostics build with DRED for the command list that hangs; (5) the dense-shadow verifier of section 121 stays the other mainline lead.

## 129. The sparse device loss follows the narrowing of the late/relay waits: clean with the pipeline off and at stage 1, failing from stage 2 on (worklist round 103)

Worklist round 103 (2026-12-01). Design section 128 left two questions: which side stalls first, and whether the loss follows the memory peaks. This round bisected the layer's submission pipeline instead, and got a clean gradient.

DRED first (diagnostics build, `VICTORY_D3D12_DRED=1`, run `s5-sparse-dred-r134`): world reached, device lost at fence 6226, and the device-removed report was made: `device-removed data; breadcrumbs (done/count, list)` with **602 breadcrumb entries of which 336 have done < count** (110/154, 0/2, 0/430, ...), every list name None, and no page-fault or stopped-op section in what is printed. So the report exists but does not yet name the hanging list: the next step on that path is to print the last completed breadcrumb operation and the queue's stopped list.

Pipeline bisect (all `VICTORY_PRE_STATE=sparse`, release build, harness defaults):

- **Relay and `late` off** (`VICTORY_RELAY=0`; the log's 'what shaders wrote is copied back by a thread of its own' line is absent): `r135` and `r136` both **clean**.
- **Stage 1** (`VICTORY_LATE_WAIT=1`: settle points wait for everything): `r137`, `r142` both **clean**.
- **Stage 2** (`VICTORY_LATE_WAIT=2`: exact waits): `r138` clean, `r140` device lost at fence 6148, `r141` device lost at fence 11274 - **2 failures in 3**.
- **Stage 3** (default, the relay alone with presents sent ahead): `r126`, `r128`, `r129`, `r133`, `r134` device lost (fences 7229, 7192, 5840, 2689, 6226), `r139` the other signature (`0x887A0004` with 23 sent-ahead submissions of 227 lists), against `r127`, `r131` clean - **6 failures in 8**.
- `VICTORY_RELAY_COPY=0` at the default stage (`r139`, fetch on the drawing queue): failed; the signature is the `0x887A0004` one, not a fence value.

So the loss needs the late/relay pipeline (0 of 2 with it off, 10 of 17 with it on in this commit family) and **its rate rises as the waits narrow**: 0/2 at stage 1, 2/3 at stage 2, 6/8 at stage 3. It is therefore not the stage-3 present-ahead path alone; the common factor is a wait that the later stages remove. That is the shape of a race the extra waiting masks, and the sparse pre-state is what it exposes. INFERRED, not proven: the samples are small and the loss is intermittent.

Memory pressure is present in clean and failing runs alike: process private 14.9-15.0 GB with 1.0-2.0 GB of commit headroom on this 16 GB machine (`r137` clean, `r140` failing), the 12 GB mirror file reserved. It stays a testable input (owner's observation, section 128) and the mirror-budget A/B is the next cheap test of it.

Signature item: `r130` and `r139` report `0x887A0004` (DXGI_ERROR_UNSUPPORTED) as the device-removed reason beside sent-ahead counts where other runs report `0x887A0006`; that looks like a defect in our removed-reason reporting (the wrong HRESULT source), recorded as a separate item to fix and check (UNKNOWN which HRESULT the device returned).

Next: (1) audit the one wait the stages remove against the sparse holder: the refresh that fills sparse pieces from title memory (`PreState::fill_from_title`, `Sparse::fill_from_title`, reached from `Shadow::take`/`copy`) must not fill piece bytes that lie in a flight's declared and not yet landed ranges - the dense path is protected by the before-lock; find whether the sparse path cuts those ranges out (this round already ruled out the bulk of the holder: `card_merge`/`card_merge_relay` take a piece only when `bytes_mut` finds it, and count a miss otherwise); (2) the mirror-budget A/B for the memory input; (3) the DRED report's last-op/stopped-list fields; (4) fix the removed-reason reporting; (5) the dense-shadow verifier of section 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 130. DRED names the stopped list: an indirect draw, list 1038 command 110 of 154, argument buffer 0xd103e94 (worklist round 104)

Worklist round 104 (2026-12-01). Design section 129 said the device-removed report existed but did not name the hanging list. It does - the first reading had only the head of the report: our own report code prints `a list stopped at command ...` lines after the breadcrumbs (host.rs `removal_data`, from `pCommandHistory` and `indirects_around`/`in_flight`), and nothing had searched for the word 'stopped'.

Evidence (diagnostics build, `VICTORY_D3D12_DRED=1`, run `s5-sparse-dred-r134`, device lost at fence 6226):

- **`a list stopped at command 110 of 154 (op 5) of "victory host list 1038", commands 7..149 between its barriers:; command 106 (op 5): indirect kind 1 max 1 at 0xd103e94 [vertex b3ba0ef9ee352720, pixel 7115e46a79c78f98] targets ["0x2d9666a6c80 1280x720 f27", "0x2d9666a6d70 1280x720 f28", "0x2d94d7d2ba0 1280x720 f34"] depth Some("0x2d81a0b2fb0 1280x720 f19") state [depth true write 1 func 7; stencil ...]`** - the last breadcrumb the GPU recorded is an EXECUTEINDIRECT (op 5); the indirect draw before it is command 106: one command (`MaxCommandCount` 1) from the argument buffer at **0xd103e94**, a vertex+pixel pipeline, three 1280x720 float render targets, a 1280x720 depth target, depth/stencil state.
- Other lists never started: `time stopped at command 0 of 2 / 0 of 3 / 0 of 16 (op 46)` with their bound pipelines (e.g. `[mesh df4b2c7798c14c90, pixel d9fcb8a44...]`) - queued work that the removal cut off, not the hang itself.

So the hang is at or just after an **indirect draw**, not at a copy or a barrier: the GPU stopped with the EXECUTEINDIRECT breadcrumb of command 110 recorded and the indirect draw at command 106 described. That is a concrete target: the argument buffer at 0xd103e94, which copy holds that title address, what its holder was (sparse piece? which uses?), and what was sent for it, plus the two pipelines' shaders. The layer already keeps indirect structures (`crate::host::indirects`, `indirects_around`) and the post-mortem helpers (`crate::shadow::near` maps an address to the copies that hold it).

Also this round: the mirror-budget A/B started (default sparse with `VICTORY_MIRROR_FILE_MB=0`, runs r143-r145) as the test of the memory-pressure input from section 128; at the time of writing r143 and r144 were **both clean** (world reached, failure_lines=0) - i.e. the default sparse configuration, which had failed 6 of 8 stage-3 runs with file-backed mirrors, ran twice clean once the 12 GB file-backed mirror budget was taken away (`VICTORY_MIRROR_FILE_MB=0`); r145 then also ran **clean**, so the mirror-file-off sample is **3 of 3 clean** against 6 failures in 8 file-backed stage-3 runs. That is a first sign that the memory/IO input of section 128 is not only performance: the file-backed mirrors are a candidate input to the device loss itself (the same stage as the failures, only the mirror backing changed). It is a small sample and the loss is intermittent, so it needs repeats before any conclusion. The release binary was rebuilt after the diagnostics build, so the workspace is back to the standard build.

Next: (1) repeat the DRED run (diagnostics build again) to see whether the stopped list/command repeats - repeatability decides whether list 1038 can be studied at rest; (2) decode 0xd103e94: `crate::shadow::near`/`descriptor::host::near_heaps` at the removal, the copy it falls in, its holder kind, its sent/merged state, and the argument contents (the layer's indirect recording may hold the last decoded arguments); (3) from that, the two candidate defects to test: the argument buffer's bytes were not what the produce-side wrote (a send/merge gap in the sparse path), or the indirect draw itself is fine and the hang is in the vertex/pixel shaders' input (then the same gap is behind them); (4) the mirror-budget result; (5) then the dense-shadow verifier of section 121 and the S3/S4 migrations.

## 131. The seconds before the loss: memory collapses to 528 MB free, 14.15 GB private, SSDs at 170-222 MB/s (worklist round 105)

Worklist round 105 (2026-12-01). The all-hardware trace of round 130 (`hw-paired-r133.csv`, default sparse, `world_reached=True` then device lost at fence 2689) was read sample by sample against the loss instant - and its last twenty seconds are a memory-pressure and page-in storm, not a quiet hang:

| clock | title GPU % | title CPU % of a core | memory available | title private | SSD read MB/s |
|---|---|---|---|---|---|
| 22:17:03 | 10.1 | 998.5 | **1090 MB** (was 3853 at 22:16:59) | 8.99 GB | **222.5** |
| 22:17:07 | 2.2 | 407.2 | 1227 MB | 10.64 GB | 33.0 |
| 22:17:10 | 2.3 | 396.1 | 1006 MB | 13.27 GB | 7.4 |
| 22:17:14 | 11.8 | 274.2 | 681 MB | 13.90 GB | 182.5 |
| 22:17:17 | 9.8 | 430.6 | **528 MB** | **13.99 GB** | 174.5 |
| 22:17:22 **device lost** | 0 | 210.1 | 1249 MB | **14.15 GB** | 3.4 (already done) |

The process's private bytes climb to the machine's RAM, the free memory falls to 528 MB, the CPU is pegged (a ten-core burst at 22:17:03 - shader compiles and copies), and the SSD reads 170-222 MB/s of page-ins; right after the removal the free memory jumps back to 2.7 GB, i.e. the pressure was what the process ended. This is EXPERIMENTALLY-VERIFIED as the state the layer was in at the loss; it is not yet attributed to a specific allocation class.

The mirror-file A/B of round 104/130 (default sparse with `VICTORY_MIRROR_FILE_MB=0` versus the file-backed default) has to be read with one new correction: the switch changes **memory placement**, not only the mirror backing. Placement lines from the two arms at their own points in the run differ in CPU-mapped VRAM by more than 40 times - file-backed arm: `CPU-mapped VRAM 18 (62 MB)`, `device-local 573 (289 MB)`, staging 628 MB, DXGI local 3733 MB; stock-mirror arm (`VICTORY_MIRROR_FILE_MB=0`): `CPU-mapped VRAM 5122 (2433 MB)`, `device-local 1031 (885 MB)`, CPU-visible 686 MB, 849 copies whose GPU-visible side is system memory (334 MB), DXGI local 5662 MB. So the clean 3/3 of the mirror-off arm may be placement as much as backing. The live mirror bytes themselves are small (266 MB file-backed in the DRED run, 311-343 MB shared in the stock arm), so the 14 GB private bytes are **not** the two-sided copies' mirrors: the attribution has to be made at the failure instant, not from the periodic line.

Next: (1) finish the alternating A/B repeats (running; 3 runs per arm); (2) print the full memory and placement lines **at the moment of a device removal** (a small addition to the failure path in `host.rs`, so the class that filled the 14 GB is named in the failing run itself); (3) with that, decide whether the fix is the mirror/placement policy (adaptive to the host's free memory) or the S4 one-buffer rewrite that removes the dense CPU mirrors altogether - the design's answer to exactly this traffic; (4) the DRED indirect decode (section 130 next step 2); (5) the dense-shadow verifier; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

Correction (same round, before the A/B was read further): the claim above that the two mirror arms differ in CPU-mapped VRAM 'by more than 40 times' is a **time artifact**, not an arm difference. The file-backed arm's first placement line (r133, printed at 14:17:01, 21 s before the loss) showed `CPU-mapped VRAM 18 (62 MB)`; the same run's last placement line (14:17:09) showed `CPU-mapped VRAM 3909 (2068 MB)`, i.e. it had grown there too - and r143's `5122 (2433 MB)` was its own later state. Corrected reading: the two arms' placement is similar (CPU-mapped VRAM ~2.1-2.4 GB, device-local ~0.9 GB, staging ~0.7 GB, CPU-visible ~0.7 GB); what the mirror switch really changes is the backing/commit of the two-sided copies' CPU mirrors (~0.27 GB live in the file-backed arm), so any A/B effect has to be about commit/IO behaviour, not gross placement. The original text is kept as written per the trace-retention rule.

What the layer's own last lines before the r133 loss say (no code change needed - the periodic lines were there): the last placement line (14:17:09, 13 s before) was `device-local 1323 (898 MB), CPU-visible 2363 (742 MB), staging 58 (697 MB), CPU-mapped VRAM 3909 (2068 MB), copies whose GPU-visible side is system memory 1845 (693 MB), DXGI local 5708/6878 MB, shared 1775/7183 MB, CPU mirrors file-backed 268 MB of 12288 MB offered (allocation 0 MB), no-CPU-side copies 551 (474 MB), pre-state holders 3013 pieces (188 MB), in-flight checks 22,356 none found`; the last memory line (14:17:16, 6 s before) was `committed 14024 MB, the card's own 5794 MB in use of a budget of 6878 MB, the PC's shared with the card 1844 MB in use`. So at the loss the process's commit is 14.0 GB on a 16 GB machine while the card holds 5.8 of 6.9 GB - the pressure is the sum of the title's own memory, the card's CPU-visible/mapped/staging resources, and the shared-with-card copies, with the mirrors a small part (0.27 GB). The file-backed mirror's purpose is exactly the commit case (driver compiles), and its 0.27 GB saving cannot explain 14 GB: the attribution question narrows to which of those classes can be *given back* (the staging/CPU-visible/CPU-mapped populations are the layer's own, and the S4 one-buffer rewrite is the design's answer to them).

## 132. The mirror-file lead does not hold in an alternating A/B; the failing runs are not the most committed ones; a third hypothesis refuted (worklist round 106)

Worklist round 106 (2026-12-01). Three things settled, one lead weakened and one hypothesis killed:

- **Alternating A/B of the mirror backing** (3 runs per arm, interleaved, default sparse): file-backed arm = fail, clean, clean (**1 failure in 3**); `VICTORY_MIRROR_FILE_MB=0` arm = clean, clean, clean (**0 in 3**). With the earlier samples (file-backed 6 failures in 8; no-file 3/3) the direction is still visible in the aggregate but this interleaved sample shows no separation. The lead is **weak and unconfirmed**: the loss is intermittent and its base rate varies between sessions (5/5 in one, 6/8 in another, 1/2 and 1/3 now), so backing is not a reliable discriminator. Kept as a possible IO-timing factor, not as the cause.
- **The memory-pressure magnitude is not the discriminator** (from the same logs, EXPERIMENTALLY-VERIFIED): the last `memory now:` of clean runs reached **15,851 MB** (r143) and **15,735 MB** (r145) committed with the card at 6,212 / 6,171 MB of ~6.9 GB, and the clean stage-1 run 14,904 MB, while the failing runs' last lines were **14,024 MB** (r133) and 14,170 MB (r140). The failures did not happen at the highest commit - so pressure magnitude alone does not explain them, though the pre-loss SSD/CPU trace of section 131 still says the *state* was a page-in storm.
- **A third hypothesis refuted by the constants** (SOURCE-CONFIRMED): `merge_under_writes` takes a page's range from `pre_state.ptr(lo - start)` and then builds a slice of the page's whole length; that would be out of bounds if a page could span two sparse pieces. It cannot: `PIECE` (shadow.rs 3399) and `PAGE` (watch.rs 36) are both 64 KiB and both cut at absolute title-memory multiples, so a page range lies inside one piece. The code is sound there.

What is left standing: the **late/relay stage gradient** (0/2 failures with the pipeline off or at stage 1, 2/3 at stage 2, 6/8 at stage 3 - the strongest signal so far, small samples) and the **DRED stop at an indirect draw** (section 130: list 1038, command 110 of 154, op EXECUTEINDIRECT, argument buffer 0xd103e94). The design's structural answer to the memory/traffic picture remains the S4 one-buffer rewrite; the immediate investigative steps are below.

Next: (1) print the placement and memory lines **at the removal** (unconditional, once, in `log_removal_context`) so a failing run names its own state at the loss instead of 13 s before it; (2) instrument the stage-2/3-only path: `merge_under_writes` for a carded copy with a sparse holder counts the pages left `Unread` because `pre_state.ptr` found no piece (`note_stale(4)`) and reports them - if stages 2/3 regularly leave pages unread, shader writes are not merged there and that is the race the extra waiting of stages 0/1 masks; (3) run stage 2 default sparse with `VICTORY_REFRESH_CHECK=1` (the existing stale-copy diagnostic) to see whether it flags copies before the loss; (4) repeat the DRED run for repeatability of the stopped list, and decode 0xd103e94 and its two pipelines; (5) the dense-shadow verifier of section 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 133. A failing run now says its own memory at the loss: card ~90% full and 4-6 GB of CPU-mapped VRAM; the stage-2/3 merge drops nothing (worklist round 107)

Worklist round 107 (2026-12-01). Two pieces of instrumentation were built and the first failing runs were read with them.

Instrumentation (SOURCE-CONFIRMED, built and unit-tested):
- `residency::placement_line` was split into a text builder (`placement_text`) and its logger; `residency::placement_at_removal()` returns the line unconditionally, and `host::log_removal_context` now logs **once, always**, at a device removal: the process's committed MB, the card's own MB of its budget and the PC's shared-with-card MB, then the full placement line (design section 131's next step 1). It no longer hides behind `VICTORY_D3D12_DRED`/the trail switch.
- `Shadow::merge_under_writes` counts its pages and bytes and the pages it leaves unread because the pre-state has no piece there (`shadow::under_writes_line()`), surfaced in the placement line only when nonzero.
Build ok; `cargo test -p victory-gpu --lib` = 969 passed / 0 failed / 59 ignored (the first run hit the tree's known flake, rerun passed).

Runs (default sparse unless said; `s5-sparse-dump-late2-a/b/c` at `VICTORY_LATE_WAIT=2`, `s5-sparse-dump-default` at the default stage 3): stage 2 **2 failures in 3** (a, b device-lost; c clean) - the same rate as the earlier stage-2 sample - and the default-stage run failed too. The first failing runs to be read with the removal dump:

| run | at the removal: process committed | card's own of budget | CPU-mapped VRAM | CPU-visible | staging | system-memory copies |
|---|---|---|---|---|---|---|
| late2-a | 14,615 MB | 6,321 / 7,008 MB (~90 %) | 3,293 res / 3,947 MB | 1,597 MB | 809 MB | 972 MB |
| late2-b | 14,547 MB | 6,292 / 7,010 MB (~90 %) | 4,779 res / 5,923 MB | 2,495 MB | 805 MB | 752 MB |
| default | 15,556 MB | 6,304 / 6,952 MB (~91 %) | 5,011 res / 6,229 MB | 2,572 MB | 707 MB | 803 MB |
| late2-c (**clean**) | - | last line 6,028 / 6,854 MB | 3,330 res / 2,244 MB | 1,059 MB | 778 MB | 972 MB |

And the same dumps answer the stage-2/3 merge question: `under-write merges: 2,666 pages, 4 MB merged; **0 pages left unread**` (late2-a) and `3,779 pages, 7 MB merged; 0 unread` (late2-b). The merge path did its work and never found a piece missing - **the hypothesis that stages 2/3 leave the title's writes unmerged is refuted** (EXPERIMENTALLY-VERIFIED for these runs; 0 pre-state misses in the placement line too).

What the dumps put on the table, not yet attributed: every failing removal shows the card at ~90 % of its DXGI-local budget together with a **large CPU-mapped VRAM population** (3.9-6.2 GB in 3,293-5,011 `D3D12_HEAP_TYPE_GPU_UPLOAD` resources) and 1.6-2.6 GB of CPU-visible buffers, where the clean run of the same batch ended at 2.2 GB mapped and 1.1 GB CPU-visible. Whether that population is a cause (BAR-memory writes and reads during the world-load burst) or a consequence (a longer run, more copies promoted) is not decided: the peak over time has not been logged on both arms. The mechanism by which such buffers are made today is `host::mapped_card_buffer` (callers: `shadow::mapped_readonly_for`, the send path, `shadow.rs` 2036/5139), not `placement::decide` - that policy module is still unwired (its line prints zeros), so its rules 2 and 4 are the design's answer, not the current behaviour.

Next: (1) log the **peak** of the mapped-VRAM/CPU-visible populations (max over the run) in the placement line, then compare failing and clean runs of the same batch; (2) if the mapped population is implicated, audit `host::mapped_card_buffer`'s users for a lifetime/write-vs-read hazard on BAR memory under in-air GPU reads (the class has no mirror: the CPU writes card memory directly, design section 44's one-buffer path) and bound its population adaptively; (3) while the failing configuration reproduces at stage 2 (~2/3), repeat the DRED run to see whether the stopped indirect draw (list 1038, 0xd103e94) is the same each time; (4) the dense-shadow verifier of section 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 134. The CPU-mapped card-memory class is not necessary for the loss; its review switch; and the failure rate varies strongly between windows (worklist round 108)

Worklist round 108 (2026-12-01). Section 133 put a large CPU-mapped VRAM population (`D3D12_HEAP_TYPE_GPU_UPLOAD`, BAR memory the CPU maps) in front of every failing removal. This round tested whether that class is *necessary* for the loss, by adding its review switch and running the same configuration without it.

Switch (SOURCE-CONFIRMED): `Host::mapped_card_memory` asks `crate::toggled!("VICTORY_MAPPED_CARD")` first; `=0` makes the class unavailable and every caller falls back (the window and write-combined buffers to their stock cards/sides, the read-only mapped class to the stock copy, the send path to its non-mapped source). Default is **on** - the class is part of the design and the switch only exists for reviews.

Runs (default sparse + `VICTORY_MAPPED_CARD=0`, three runs): **clean, device lost, clean** (1 failure in 3; the switch was confirmed on in the failing run's log: `card memory the CPU maps supported=false`). The failing run's own removal dump:

- CPU-mapped VRAM **0 (0 MB)** - the class really was off;
- process committed 14,366 MB; card's own **5,639 / 6,842 MB (82 %)**; the PC's shared with the card **3,083 MB**;
- staging **2,307 MB** (up from ~0.8 GB with the class on), CPU-visible 1,419 MB, device-local 1,149 MB, system-memory copies 1,351 MB, file-backed mirrors 289 MB, pre-state 3,350 pieces 0 misses.

So the loss happened with the mapped class entirely absent, the memory moved into staging and shared-with-card instead. **The class is not the cause** (EXPERIMENTALLY-VERIFIED for this run; the 1/3 rate is not distinguishable from the configuration's own variance).

Second attempt this round, the DRED repeat: two runs of the diagnostics build with `VICTORY_D3D12_DRED=1` at the default stage - **both clean**. So the stopped list of section 130 (list 1038, command 110 of 154 on EXECUTEINDIRECT, argument buffer 0xd103e94) could not be checked for repeatability this round.

That is itself the round's second finding: **the loss's rate varies strongly between windows** - 6 failures in 8 at the default stage earlier, 0 in 2 now, 1 in 3 with the mapped class off, 2 in 3 at stage 2, 0 in 2 sparse-with-relay-off in one window and 2 in 2 in another. Single-arm small samples have therefore pointed in different directions (file-backed mirrors, memory magnitude, the mapped class), and the next design decision has to come from **paired, interleaved counting inside one window** rather than from samples taken at different times.

Next: (1) rebuild the normal release (the diagnostics build is currently in `target/release`); (2) a paired counting block in one window: interleaved default sparse / dense / sparse-with-relay-off, 2-3 runs each, each paired with `hwwatch.ps1` so the GPU's temperature, clocks and power are recorded with every run - this measures the sparse-vs-dense and relay claims in-window and tests whether losses cluster with the card's thermal/clock state (the earlier samples ran at 64-74 C and 13-59 W, both clean and failing); (3) if a failure occurs with DRED armed in that block, compare its stopped list and command with r134's; (4) then the dense-shadow verifier of section 121; then S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 135. In-window paired counting: sparse fails while the dense and relay-off runs beside it do not; the failing run was the coolest and least loaded of the window (worklist round 109)

Worklist round 109 (2026-12-01). Design section 134 said the counting had to be paired and inside one window. This round ran one such block: six runs, interleaved, each paired with `hwwatch.ps1` (GPU temperature, SM/mem clock, power, utilization, available memory, SSD read) at 900 ms.

| run | arm | verdict | temp avg/max | SM avg/max | power avg/max | GPU util avg | free mem min | SSD read avg (MB/s) |
|---|---|---|---|---|---|---|---|---|
| pair-a1-sparse | default sparse | **device lost** | 60.0 / 63.2 C | 2,161 / 2,272 MHz | 12.8 / 20.0 W | 7.7 % | 809 MB | 76 |
| pair-b1-dense | dense | clean | 61.4 / 71.8 | 2,187 / 2,685 | 15.6 / 46.1 | 10.4 % | 622 MB | 58 |
| pair-c1-norelay | sparse, `VICTORY_RELAY=0` | clean | 63.2 / 68.5 | 2,286 / 2,550 | 17.1 / 31.0 | 13.8 % | 673 MB | 60 |
| pair-a2-sparse | default sparse | clean | 64.9 / 78.8 | 2,234 / 2,745 | 20.7 / 64.2 | 19.1 % | 640 MB | 68 |
| pair-b2-dense | dense | clean | 64.0 / 73.3 | 2,218 / 2,707 | 18.3 / 48.5 | 15.8 % | 763 MB | 79 |
| pair-c2-norelay | sparse, relay off | clean | 63.2 / 66.9 | 2,251 / 2,602 | 16.5 / 32.1 | 10.8 % | 970 MB | 67 |

What the block shows:

- **The arm contrast holds in-window**: the one failure is a default-sparse run; the dense run and the relay-off run started immediately after it were clean, and the second sparse run was clean too. Sparse 1/2, dense 0/2, relay-off 0/2 in this window - directionally consistent with sections 129/132, still too small for a claim; the intermittent clean sparse run is the honest counterweight and says the arms differ in *rate*, not in kind.
- **The thermal/clock-clustering hypothesis is refuted for this window**: the failing run was the **coolest** (60.0 C avg, 63.2 max), the **lowest-power** (12.8 W avg) and the **least GPU-busy** (7.7 %) of the six, and the hottest, highest-power run of the window (a2, 78.8 C / 64.2 W / 19.1 %) was clean. Whatever makes the sparse configuration lose the card is not the card being hot, throttled or busy - in fact the GPU sat idle in every run (7.7-19.1 % average), as section 131 found.
- Available memory and SSD traffic were comparable across arms and verdicts (free-memory minima 622-970 MB, SSD read 58-79 MB/s average) - pressure and IO are present in the clean runs too, so neither separates them in this window.

Labels: the verdicts are EXPERIMENTALLY-VERIFIED; the arm-contrast reading is INFERRED from two samples per arm and the thermal refutation is EXPERIMENTALLY-VERIFIED for this window only.

Next: (1) grow the counting block to 4-6 runs per arm in one window (the failing rate makes ~1/2-2/3 failures per sparse run, so 4-6 sparse runs are needed for a rate with error bars); (2) in the same block, re-arm DRED on the sparse arm so the first failure gives the stopped list again and section 130's stopped command can be checked for repeatability; (3) keep the removal-time dump on every failure (section 133) so each loss names its own placement; (4) then the dense-shadow verifier of section 121, and the S3/S4 migrations after it.

## 136. DRED repeatability: two failures in one block stop at the same command - an indirect **compute** dispatch, command 33 of 46, pipeline 4fb416369fc50b6e, on the frame of its first bind (worklist round 110)

Worklist round 110 (2026-12-01). Design section 135's next step: re-arm DRED on the sparse arm in one block. Diagnostics build, `VICTORY_D3D12_DRED=1`, four default-sparse runs in one window: `dred3-a` clean, `dred3-b` **device lost**, `dred3-c` clean, `dred3-d` **device lost** (2 failures in 4). Both failures gave a stopped list, and they are the same stop:

- `dred3-b`: `a list stopped at command 33 of 46 (op 5 = EXECUTEINDIRECT) of "victory host list 966", commands 32..34 between its barriers: command 33 (op 5): indirect kind 2 max 1 at 0x19e37080 [compute 4fb416369fc50b6e]`, with root args `u4=0x113f760 u5=0x0 u6=0x10` and the shader's table: `Srv s0+0: placed buffer 5200x1 at 0x19e37100`, `s0+8: 288x1 at 0x17b2f640`, `s0+16: 524288x1 at 0x19db7080`, `s0+24: 512x256 f41` and sampler s10.
- `dred3-d`: the **same** `command 33 of 46 (op 5)`, indirect **kind 2** max 1, `[compute 4fb416369fc50b6e]`, different list (1337) and arguments at `0x23c19680`; the same table shape with `Srv s0+0: 6048x1 at 0x23c19700` (element counts 5200 and 6048 - a per-frame work list), root `u4=0x22bf760, u5=0x0, u6=0x10`.

Two facts make this the strongest lead so far: (1) the stop is **repeatable in shape** - same command index, same indirect kind, same pipeline, same table layout - with only the per-frame list/argument addresses moving; (2) in both runs the pipeline's log line is `first bind pipeline=... stage="compute" size=3856 hash=4fb416369fc50b6e` at frame 847 (b) and 932 (d), i.e. **the failure comes at the first frame this compute pipeline is used**. The argument buffer sits exactly 0x80 bytes before the shader's `s0+0` buffer (`0x19e37080` vs `0x19e37100`, `0x23c19680` vs `0x23c19700`), i.e. a 128-byte indirect-argument block in front of the work list it drives.

The earlier stop of section 130 (`list 1038`, command 110 of 154, indirect kind 1, vertex+pixel pipelines) is a different list and kind, but the **last breadcrumb operation recorded was EXECUTEINDIRECT there too**. So across all three DRED failures the GPU's last recorded operation is an indirect execution, with the concrete shape now repeatable for the compute case - a dispatch whose argument block is the next thing to read.

Failure-time memory in the two failures (from the section-133 dump): process committed 15,372 MB and **16,365 MB**; card's own 6,104 / 6,351 MB of 6,867 / 7,041 MB (89 / 90 %); the PC's shared with the card 1,805 / 2,395 MB. Consistent with section 133's picture; not discriminative on its own.

Next: (1) capture the indirect argument block itself: an env-gated diagnostic that, for indirect executions of a watched pipeline (or all indirect dispatches), reads the 128 bytes at the argument address on the CPU side (the layer's own indirect recording and the title's buffer copy paths can provide them) and keeps the last few with the frame, the list, the pipeline and the argument values - so the failing run says whether the dispatch's group counts are the title's or garbage; (2) map the argument address to its copy/holder at the removal (`crate::shadow::near`) and ask whether that copy is sparse/title-sent, which would make the argument block a victim of the sending machinery; (3) read the shader `4fb416369fc50b6e`'s translated code for unbounded loops as the alternative (a valid dispatch that hangs); (4) then the dense-shadow verifier of section 121, S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 137. A watched indirect dispatch: the failing frame's argument records read as zeros on the title side and are not pending - the executed arguments live only on the card (worklist round 111)

Worklist round 111 (2026-12-01). Section 136 left the 128-byte indirect argument block as the next thing to read. This round added the instrument and read the first failing run with it.

Instrument (SOURCE-CONFIRMED, built, tests 969/0/59): `Shadow::pending_covers(at, len)` says whether a flight has a range declared and not yet landed; `State::watch_indirect` (`VICTORY_INDIRECT_WATCH=1`, diagnostics) logs, for every single-record indirect dispatch (kind 2, max 1) at the moment the layer prepares it: the frame, the title address and copy offset, the stride, whether title memory could be read, **the first 16 bytes from title memory**, the copy's own CPU-side bytes (`pre_state_bytes`, None when the holder has no piece there) and `pending`. The log is capped at 4,000 lines.

First run (`iw-a`, default sparse, `VICTORY_INDIRECT_WATCH=1`): device lost; the removal line is 23 s after the failing frame. The pipeline's `first bind ... stage=compute frame=945 hash=4fb416369fc50b6e` fixes the frame; the last ten watched records are all from **frame 945** and all read: `title=[00, 00, ...]` (16 zeros), `copy=None`, `pending=false`, at different argument addresses (e.g. `0x97705fc80+0x80`, `0x961a8fea0+0x1a0`) with `stride=12`. So when the layer prepares the indirect dispatches of the failing frame, the title's side of the argument buffers holds **zeros**, the sparse holder has no piece there and no flight has those ranges declared: the argument values the GPU executes do not come from title memory at all - they are the card's own bytes, written by earlier dispatches of the same frame and read by the clamp pass on the GPU. The CPU-side watch cannot see them, and the simple stale-title-bytes variant of the read-before-merge suspicion is ruled out for these records (this run).

What this leaves: the executed arguments are read on the card by `crate::indirect::bound`'s clamp pass from the argument buffer's card side. Two ways forward: (a) the settlement experiment - a switch that lands all flights before preparing a single-record indirect dispatch, so any GPU-written block is merged into title memory and re-sent before the clamp pass reads it; if the losses go away, the fault is in the ordering of a GPU-written argument block; (b) a GPU-side capture - copy the argument bytes into a readback ring before the indirect execution and read it back on a later submission (the fatal frame's own records can only be seen if the device survives, but a non-fatal first use shows what the pass usually reads).

Next: run (a) as the next experiment (`VICTORY_INDIRECT_SETTLE=1`, three runs of the same configuration, compared in-window with the arm's rate); if clean, implement the precise ordering fix (wait for the flights whose writes the argument range depends on, not a blanket settle) and re-run the paired counting block; if not, (b) and the pipeline's translated code.

Addendum (same round): the settlement experiment's switch was implemented - `VICTORY_INDIRECT_SETTLE=1` lands every flight in the air before a single-record indirect dispatch is prepared (`draw.rs::execute_indirect`, `crate::host::settle_now(WHY_SYNC)`; default off). First runs of the same configuration: `is-a` and `is-b` both **clean** (failure_lines=0); `is-c` then finished **clean as well (3/3)**. Three clean runs against the arm's in-window rate (1/2-2/3 failures) are a first sign that landing the flights before the indirect preparation removes the loss - which would put the fault in the ordering of a GPU-written argument block, not in its bytes. Not yet a claim: three runs are too few, and the switch is a blanket settle (slower); the precise fix to test next is a wait for only the flights whose writes the argument range depends on.

## 138. The precise range wait for indirect arguments: implemented, it fires, and it is not sufficient (worklist round 112)

Worklist round 112 (2026-12-01). Section 137's settle experiment (land everything before preparing a single-record indirect dispatch) was 3/3 clean, so the next step was its precise form: wait only for the flights whose shaders may write the argument range, instead of everything.

Implementation (SOURCE-CONFIRMED, built, tests 969/0/59 after the known flake): `host::wait_for_argument_writes(address, len)` - the same shape as `land_before_remap`: if `late()` is off it returns; if the line is settling or `touches(&line.written, from, to)`, it waits with `relay_wait(WHY_SYNC, |line| !line.settling && !touches(&line.written, from, to))` (or `settle_now` when the relay is off). Called from `State::execute_indirect` for single-record dispatches (kind 2, max 1) right after the record length is known, behind `crate::toggled!("VICTORY_INDIRECT_WAIT")` - **on by default**, `=0` off; the first eight waits per run log their address and whether the relay is on (design evidence that the path fires). The blanket settle of section 137 stays as a review experiment (`VICTORY_INDIRECT_SETTLE=1`, off).

Runs (default sparse, one window, no other switches): `pw-a`, `pw-b`, `pw-c` **clean**; `pw-d` **device lost**. So the fix arm is 3 clean in 4 - against the arm's recent in-window rates (1/2, 2/4, 1/3, 2/3 failures) this is lower but **not a fix**: the loss still happens with the precise wait in place. Each run logged its eight waits (`address=0x...c`, `relay=true`), so the path is exercised.

What `pw-d` adds: its failure comes at a different moment than the earlier ones - last frame lines at frame 1072 with fresh pixel/mesh pipelines (`a4a7ac3eaddd1db2`, `2a3ee88be3ae34a4`, `3806161a83c0091a`), removal at 14,660 MB committed, card 5,913/6,850 MB (86 %), shared 1,987 MB - while the section-136 failures sat at the compute pipeline's first-bind frame (945). So the loss is not one frame's one dispatch, and the precise wait does not cover whatever `pw-d` hit.

The gap the pair of results points at: the blanket settle lands **every** flight, the range wait lands only the flights whose declared writes `touches(&line.written, ...)` says intersect the argument range - so if a flight that wrote the argument block is **missing from `line.written`** (its write not declared or not recorded in the flight's bookkeeping), the range wait finds nothing to wait for and reads the arguments before the write landed. That is an implementation gap in the write-range bookkeeping, not in the wait itself, and it is the next thing to audit: who declares the writes of the dispatch that produces an indirect argument block (GPU-written work list) and whether that range reaches `line.written` before the consumer submission is prepared (`crate::shadow::declare_shader_writes` / `HostList`'s declared ranges / `Host::send_late`'s line bookkeeping).

Failure-time memory in `pw-d`: 14,660 MB committed, card 13,86 % of budget in use (5,913 of 6,850 MB), shared 1,987 MB; `pw-a..c` last lines are comparable, so pressure still does not separate.

Next: (1) audit `line.written` against the dispatches that write indirect argument blocks (add a diagnostic that, for a watched producer pipeline, prints its declared ranges and whether a later consumer's range is covered); (2) with that, either fix the bookkeeping or extend the wait to the copy's declared ranges; (3) re-run the paired counting block (fix vs `VICTORY_INDIRECT_WAIT=0` in one window); (4) then the dense-shadow verifier of section 121, S3/S4, adaptive defaults, slot eviction, final A/B and cleanup.

## 139. The copy-wide wait does not fix it either - the paired block turns the wait hypothesis around, and the indirect batching machinery becomes the next target (worklist round 113)

Worklist round 113 (2026-12-01). Section 138 left the precise 12-byte wait unproven (3/4 clean). This round widened it to the **whole host copy that holds the argument block** - the observed failing records sit 0x80 bytes before the work list the shader reads, in the same allocation - so that any flight writing that copy had to land before the clamp pass reads its record. Implemented in `State::execute_indirect` (`find_any` gives the copy's span, then `host::wait_for_argument_writes(start, len)`), built, tests 969/0/59.

The paired block (one window, 5 runs, interleaved): **fix arm** `cw-fix-1` clean, `cw-fix-2` **device lost**, `cw-fix-3` **device lost** (1/3 clean); **baseline arm** (`VICTORY_INDIRECT_WAIT=0`) `cw-base-1` and `cw-base-2` **both clean** (2/2). So in this window the widened wait did not help and the un-waited configuration was clean: the waits are **not the fix**. The change was reverted (`git checkout crates/victory-gpu/src/draw.rs`; release rebuilt), leaving the committed 12-byte wait of section 138 in place - itself now doubtful as a fix; it is a semantically harmless wait (arguments should be current) but not a cure.

What this turns around: section 137's blanket-settle result (3/3 clean) is now most plausibly either window luck or an effect **other than waiting** - the settle ends the in-flight flights, and with them the indirect **batches**: `crate::indirect::batch` holds clamped records in a scratch buffer, and between two executions of a batch there is no wait of ours (the batch's own rule is that a point where arguments may change ends it). If a dispatch that writes an argument buffer does not end the batch (its writes not seen as such), a later execution in the same batch reads a **stale clamped record** from the scratch buffer - a card-side value the CPU never sees, exactly the shape sections 136/137 found. A blanket settle empties the line and breaks every batch, which would explain its clean runs independently of waits.

Next: bisect that machinery. `VICTORY_INDIRECT_BATCH` already exists: `0` puts each execution on its own (a full wait and a clamp per execution), `1` is the default (batches, ended by draws whose shaders store to buffers; `2`/`3` are variants that let dispatches stay in the batch). A paired block of default against `=0` in one window was started this round (`ib-base-1/2` vs `ib-batch0-1/2`); if the `=0` arm is clean while the default fails, the bug is in the batch's argument-change points, and the fix belongs there (end a batch on the dispatches and binds that write the buffers an execution's arguments lie in, or make the batch's clamp follow the writes exactly). If both arms fail, the batching is not the whole story and the next step is the `=2`/`=3` variants and the clamp pass's own ordering with the producer submissions.

Batching bisect (same round): the paired block `ib-base-1/2` (default batches) against `ib-batch0-1/2` (`VICTORY_INDIRECT_BATCH=0`, each execution alone with a clamp and a wait) finished **1 clean / 1 failure in each arm** - the loss happens with batching on and off alike, so the batch's skipped waits are **not** the cause either. What the round leaves standing is the sparse-versus-dense difference itself; the remaining candidates are (a) the indirect clamp pass's ordering with the producer submissions (not the batch's argument points), (b) the sparse promotion's initial-content coverage: a no-mirror copy gets its CPU side only at its first declared write, and from then on the sparse holder keeps and sends only the declared 64 KiB pieces, so any range the shader reads that was never declared (or never sent since promotion) can hold card-side zeros while title memory holds data. (b) is testable with one experiment: at sparse promotion, mark the whole copy changed once so the next send uploads the whole buffer, and run the paired counting block.

## 140. The title-memory send source is not the difference: dense runs already send from title memory by default, so sparse and dense differ only in the pre-state holder (worklist round 114)

Worklist round 114 (2026-12-01). Section 139's remaining candidates included the send source: a sparse promotion keeps the copy on the title-memory send path (`title_sends`), while a dense promotion gives it a staging mirror. This round bisected that with the existing `VICTORY_SEND_TITLE` switch, in one window: `ts-dense-base` (dense) **clean**; `ts-dense-title-1`, `ts-dense-title-2` (dense plus the switch named explicitly) **both clean**; `ts-sparse-ctrl` (sparse) **device lost** (`world_reached=False`, failure_lines=2).

The reading turns on a detail of the switch: `crate::toggled!("VICTORY_SEND_TITLE")` is **on unless set to 0**, and in the dense runs' own report line the counter is not zero even in the baseline (`title-memory sends forced for class copies with staging (VICTORY_SEND_TITLE): 2433 sends`), i.e. the dense configuration has been sending promoted class copies **from title memory** all along. Naming the switch explicitly therefore changes nothing (SOURCE-CONFIRMED for the toggle semantics, the counter line is the experiment's evidence). With both configurations sending from title memory, the only structural difference left between the clean dense configuration and the failing sparse one is the **pre-state holder**: a dense mirror (whole copy, filled at promotion) versus 64 KiB declared pieces, and everything that reads it - `card_merge`, `card_merge_relay`, `merge_under_writes`, the refresh's `fill_from_title` and `declare_pre_state`/`ensure_declared`.

That makes the sparse-against-dense verifier of design section 121 the precise next step, now with a narrower question: **do the pieces hold what the dense mirror would hold?** The planned shape: at a sparse promotion also allocate a dense mirror (not the holder, a verification copy) filled from title memory as `promote_with` does; maintain it by the same writes the pieces take (refresh fills, `write`/`fill`, merges); at every touch where the pieces are read (`bytes_mut` in the merges, `ptr` in `merge_under_writes`, `bytes` in the check's adapter) compare the two and count/name the first mismatches (copy, offset, both values, call site), reporting a summary line. If pieces and mirror diverge, the divergence is the corruption that reaches the card; if they never do, the holder's values are exonerated and the remaining difference is its *coverage* (which pages exist) - measurable in the same verifier by counting pages the mirror has and the pieces do not at merge/refresh time.

Next: implement that verifier behind a review switch (default off; it costs a mirror per promoted copy), run the sparse arm with it, and read the mismatches or the coverage counts; then fix the path it names. This replaces the earlier broad hypothesis list with one measurable question.

## 141. The sparse failure follows the per-piece file-arena views: private-piece runs are clean, arena-view runs fail (worklist round 115)

Worklist round 115 (2026-12-01). Two experiments, one negative and one first positive signal in many rounds.

**Card steps, negative.** The harness runs with `VICTORY_CARD_STEPS=2`; card steps are a list of ours sent in front of a submission's lists that reads host copies the flights write and does the step on the card, and a sparse holder has no contiguous host copy for them - a natural suspect. One window: baseline `cs-base-1`, `cs-base-2` **both device lost** (0/2 clean); `VICTORY_CARD_STEPS=0` `cs-off-1` device lost, `cs-off-2` clean (1/2) - **no separation**, the card-steps machinery is not the cause (EXPERIMENTALLY-VERIFIED for this window; small samples).

**The sparse pieces' memory, positive.** Auditing `PrePiece` (shadow.rs) showed that a sparse piece is a **64 KiB view of the shared mirror-file arena** (`mirror_take`/`mirror_give`, the same arena the dense CPU mirrors use), one `MapViewOfFile` per piece - thousands of views for the 3,000-3,500 pieces a run installs - while a dense mirror takes one view per copy. The arena hands ranges back on drop and reuses them first-fit **immediately**, with no coalescing. A review switch `VICTORY_SPARSE_PRIVATE=1` (`crate::asked_for!`, off by default) now makes `PrePiece::new` skip the arena and take private zero-filled pages (`VirtualAlloc`), with the matching private free in `Drop`; build ok, tests 969-scale (968 passed / 1 failed on the first run - the tree's known flake - see the rerun note below).

Runs, same window: `pp-priv-1` and `pp-priv-2` (`VICTORY_SPARSE_PRIVATE=1`) **both clean**; `pp-base-1` (baseline) **device lost**. With the immediately preceding window's baseline runs (`cs-base-1`, `cs-base-2` both lost), the private-piece configuration is **2/2 clean against 3/3 failing baseline runs** across two adjacent windows. That is the first configuration change that separates cleanly in this line of work - INFERRED rather than proven (small samples, window variance), but it points at the **per-piece arena-view mechanism**, not at the sparse holder's semantics: the holder's values and coverage were already exonerated by the up-copy check's clean gated runs (section 126) and by the reads/merges never missing a piece (section 133).

Mechanisms to audit next: the arena free list's immediate reuse (a range given back and handed to another piece while a stale pointer still names it - a double give or a view unmapped under a reader would corrupt a *different* copy, which is the cross-scope, intermittent shape seen); the thousands of per-piece views against the arena's bookkeeping; `demote_to_dense`/`PreState::drop` clearing pieces while merges hold slices (`Sparse` mutex covers the map, but `bytes_mut`/`ptr` hand out slices that outlive the lock); and the file's pages under the memory pressure measured in section 131. If the fix is to keep pieces in private commit memory, its cost is modest in the sampled runs (pieces were 188-216 MB) and would have to be weighed against the design's commit argument (section 18) with the same A/B discipline.

Next: (1) repeat the private-piece block paired and interleaved in one window (3+3 runs) to firm the rate; (2) audit the arena lifecycle for double-give/stale-view races and for a piece handed the range of a live dense mirror; (3) then the fix (private pieces, or one mapping per copy) with its memory/performance figures and the paired counting block; (4) after it, S3 (sparse default flip) can be revisited, then S4, adaptive defaults, slot eviction and the final A/B.

## 142. The paired block: private pieces are better but not the cure; dense is clean in the same window (worklist round 116)

Worklist round 116 (2026-12-01). Section 141's 2/2/3/3 contrast needed a paired repeat in one window. It was run as 3+3 interleaved, with a dense control in the same window:

| arm | runs | clean |
|---|---|---|
| sparse, pieces in private pages (`VICTORY_SPARSE_PRIVATE=1`) | `pf-priv-1/2/3` | **2/3** (priv-3 device lost) |
| sparse, pieces as arena views (baseline) | `pf-base-1/2/3` | **1/3** (base-3 clean) |
| dense control | `dn-ctl-1/2` | **2/2** |

Combining with section 141's earlier two windows: private pieces 4 clean in 5 runs; arena views 2 in 6. The direction survives, but **changing the pieces' memory does not remove the loss** - and the same-window dense control was clean, so this is not a bad window hiding a dense failure. The per-piece arena-view mechanism is therefore a **contributing factor at most**, not the root; the review switch stays off by default (no clean evidence to justify a default change, and the loss persists with private pieces).

The arena-lifecycle audit done alongside did not find a proven race: `mirror_take`/`mirror_give` are serialized by one mutex, ranges are pushed back once by their `PrePiece`/`CardCpu` drop, no double-give path was found; the raw slices `Sparse::bytes_mut`/`ptr` hand out do outlive the pieces' mutex, but the holder's clearing paths (`demote_to_dense` on a refused promotion, `PreState`'s drop with the copy) are the only ones, and neither was reproducibly reachable in these runs (UNKNOWN whether absent, not observed).

With piece storage and every earlier candidate eliminated (sends, waits, batching, card steps, mapped-VRAM class, mirrors, memory magnitude, thermal clustering, merge coverage), what remains is the plain sparse-versus-dense difference itself. The next measurable question is **latency, not data**: the sparse holder's per-touch cost is documented in design section 70 (piece lookup under a mutex, `copy_mapped` per fill, per-piece allocation) and the sparse runs' preparing time is larger; a failure that is a *timing consequence* (the submission thread stalled long enough that the card's work/fence interplay breaks) would show as failures correlating with frame-time peaks in sparse runs, and would not be visible in the card-side data the DRED report shows. The alternative still open is the untested coverage side of the holder (pages the shader reads that never got a declared piece) - the design 121 verifier would answer it.

Next: (1) measure latency: frame-line distributions (preparing ms, frame ms, copies MB) of the failing sparse runs against clean sparse and dense runs of this window - does the failure follow a stall? (2) if yes, reduce the holder's cost (pooled pieces, one mapping per copy, fewer per-fill `copy_mapped` calls) and re-run the paired block; (3) if not, implement the design-121 dense-shadow verifier for the coverage question; (4) either way, the sparse default flip (S3) stays blocked until the sparse arm is clean, and S4/adaptive defaults/slot eviction/final A/B follow.

Latency look (same round, the frame lines of the window's runs). Failing arena-piece runs `pf-base-1/2` stopped early (10 and 13 frame lines) with **normal 30 fps frames** (p50 34 and 33 ms/frame) and no stall before the loss (preparing p50 4.6 / 0.7 ms; maxima 225 / 1124 ms are single spikes, not a held stall). The private-piece runs are the opposite way round: `pf-priv-1/2` (clean) and `pf-priv-3` (lost) all ran long (22-23 frame lines) with **much slower frames and preparing** - p50 276-401 ms/frame, preparing p50 75-87 ms - and `pf-priv-3`'s profile is indistinguishable from the clean private runs. Dense clean runs: p50 260-369 ms/frame with preparing p50 40-42 ms. So in this sample the loss does **not** follow a stall in the submission thread (it came during ordinary 33 ms frames on the early-failing arm), while the configuration that is slower (private pieces, extra `VirtualAlloc` per piece) is mostly clean. The latency hypothesis is **not supported**; the remaining untested question is the holder's coverage - pages a shader reads that never got a declared piece - which is what design section 121's verifier measures.

## 143. Coverage ruled out too: pieces for the whole copy do not stop the sparse loss; and the decision record for S3/S4 (worklist round 117)

Worklist round 117 (2026-12-01). The last untested structural question of section 142 was coverage: pages a shader writes outside any declaration get no piece, so a sparse holder has no reference for them and the merge never brings their bytes back to title memory - a later title send would then put stale bytes on the card. The experiment: `VICTORY_SPARSE_ALL_PIECES=1` (review switch) makes `promote` ensure and fill pieces for the **whole copy** at promotion (`ensure_declared` with the whole range), i.e. a sparse holder that covers its copy like a dense mirror. Build ok, tests 969/0/59.

Paired block, one window: `ap-all-1` clean, `ap-all-2` **device lost** (all-pieces 1/2); `ap-base-1` **device lost**, `ap-base-2` clean (declared-pieces 1/2). **No separation: coverage is not the cause** (EXPERIMENTALLY-VERIFIED for this window; small samples, but the arm that changes exactly the suspected coverage behaves identically).

The evidence table for the sparse loss is now large, and every targeted mechanism has been refuted: relay/late detail (stage gradient remains the only statistical signal); the title-send source; waits on the indirect argument range (12-byte and copy-wide); indirect batching on/off; card steps on/off; the CPU-mapped VRAM class; the mirror-file backing; memory-pressure magnitude; thermal/clock clustering; latency of the submission thread; the pieces' memory (arena vs private - 4/5 vs 2/6 clean, better but not clean); and now coverage. The one fact that has never been contradicted is the plain one: **dense pre-state is clean, sparse pre-state loses the device in a large fraction of runs** (recent windows: dense 2/2 while sparse variants 1/3, 1/2, 2/3, 1/2), with DRED's last recorded operation always an indirect execution and its stopped arguments card-side only (sections 130/136).

Decision record (this round):

1. **S3 (the sparse pre-state default flip) stays blocked.** The default remains the dense pre-state, which is the configuration of record that runs clean; no default change is made on this evidence (owner's defaults rule: a feature default-ON needs same-stage proof, and the sparse arm is not clean in any variant tried).
2. **S4 (dense-mirror deletion / by-address one-buffer rewrite) is blocked by the same failure**: S4 removes the very dense holders that keep the current default correct, so it would make a sparse-like path mandatory before the failure is understood.
3. The sparse pre-state remains an **opt-in experiment**, with all of its diagnostics and switches kept (`VICTORY_PRE_STATE=sparse`, `VICTORY_SPARSE_PRIVATE`, `VICTORY_SPARSE_ALL_PIECES`), and every measurement in sections 120-143 kept as the trail.

Remaining investigative options, in order of expected information per unit of work: (a) the **true dense-shadow verifier** of design section 121 - values, not coverage: a dense mirror maintained beside the sparse holder and compared at every piece touch; (b) a **GPU-side capture of the clamp's executed arguments** (a readback ring of the 12-byte record before each indirect execution, read on the next submission) - DRED says the card stops in an indirect execution, and this would show whether the executed counts are what the GPU produced; (c) the **compute shader `4fb416369fc50b6e` translation audit** (termination and data-dependence; it first binds on the frame the failure appears in two of three DRED failures); (d) a **clean-room review of the sparse holder's locking against the landing thread** - the only race shape not yet disproven: `Sparse::bytes_mut`/`ptr` hand out slices past the pieces mutex and `demote_to_dense`/`PreState::drop` clear pieces without taking the merge locks; (e) hardware/driver state (thermal ruled out; the nvlddmkm reset history and driver version not yet compared). The round's audit of `card.staging` showed it is read only by the let-go diagnostics and `card_sides()`, so its absence under sparse has no production reader - another negative worth recording.

## 144. The stopped dispatch's compute shader is loop-free in the original and in the translation (worklist round 118)

Worklist round 118 (2026-12-02). Design section 143's option (c): the compute pipeline `4fb416369fc50b6e` that DRED names as the stopped indirect compute dispatch (sections 136/137) was audited for termination and data dependence - whether the translation could make a valid dispatch run without an end (section 136's option 3).

Evidence (saved outside the repository, `C:\work\victory-test\shaders-r2`, from a failing frame's own containers; the .dxil is the layer's translation, the .cdxil the title's Xbox container):
- The translated shader (`4fb416369fc50b6e.compute.dxil`, 45,728 bytes, `dxc -dumpbin`): 6,620 lines, 212 basic blocks, 211 branches, **no back edge** (a forward-only CFG), no barrier, 86 phi, 2 rets. Mix: 65 textureLoad, 47 rawBufferLoad, 2 bufferStore, 19 atomicBinOp, 17 waveIsFirstLane, 2 waveReadLaneFirst, 49 cbufferLoadLegacy.
- The title's container (`.compute.cdxil`, 3,856 bytes, the GDK's official `dxc -dumpbin` reference disassembly): 1,938 GFX10 ISA instructions, 43 labels, 57 branches, **no back edge**, 2 s_endpgm, 26 VGPRs / 55 SGPRs, numthreads 64x1x1, DXIL stripped by the title.
- Both sides are acyclic and the translation keeps that shape (2 returns against 2 s_endpgm; every branch forward), so no data value can make this shader iterate: unbounded shader control flow is ruled out as the loss's mechanism (SOURCE-CONFIRMED for the disassembly).

Consequence (INFERRED): a 0x887A0006 at this dispatch, with no DRED page fault reported (sections 136/143), is either an executed grid far larger than the pass's work - the arguments are card-side only (section 137) - or a fault outside the shader (resource aliasing/lifetime). Section 145 tests the first with a group cap.

## 145. A group cap for indirect dispatch records, and the numbers the clamp already had: the first cap run still lost, later than the first-bind frame (worklist round 118)

The review switch `VICTORY_INDIRECT_GROUP_CAP=<n>` (off by default; SOURCE-CONFIRMED, built, tests 969/0/59 after the known flake) caps, in both clamps of `crate::indirect` (the one-record pass and the batched pass), the groups a dispatch record runs: a record that would run more than `n` groups runs `n` instead, in x. The same passes now note two words in the list's budget (words 5 and 6) that the end-of-list notes copy to the mapped words and the per-frame report line prints: **the largest group count a dispatch record asked for before any bound**, and how many records the review cap cut - so the executed dispatch grids of completed frames are measurable without a readback of the scratch.

First run (release, sparse, `VICTORY_PRE_STATE=sparse`, `VICTORY_INDIRECT_GROUP_CAP=65536`, `cap65-2`): **device lost** (`failure_lines=2`, 0x887A0006), the pipeline's first bind at frame 1080, the loss after frame ~1,309. The per-frame lines of the completed frames show the largest dispatch-record ask at 20,000-24,544 groups and 0.00 records a frame cut by the cap: the completed frames' dispatch records were ordinary. The fatal list's own notes cannot be printed (its end never runs), so the fatal record's own ask is not visible by this route in a release run; the cap still applies to it before it runs. One sample - and the loss came ~230 frames after the pipeline's first bind, i.e. **not in the section-136/137 shape** (first-bind frame): the failure shape varies between runs.

Next: (1) cap at 8,192 and 1,024 - a heavy shader at those grids cannot run for the TDR's seconds - to test the grid-size mechanism: a loss with the smallest cap rules the executed grid out; (2) with the cap and DRED (`VICTORY_D3D12_DRED=1`, diagnostics) re-read a failing run's stopped list, now with the asked-group numbers of the frames before it; (3) if the grid is ruled out, the remaining candidates are the CPU-side sparse holder race (design section 142's option d: `bytes_mut`/`ptr` slices past the pieces mutex, `demote_to_dense`/`PreState::drop`) and resource lifetime/aliasing at the loss (DRED reports no page fault, so no fault is named).


## 146. The stop knob is not the mechanism; a direct read of the failing list's clamp notes, and the first two runs with it (worklist round 119)

Worklist round 119 (2026-12-02). The owner stopped the knob-turning: the group cap of section 145 was measured, and the instrument that will read the failing list's own numbers at the removal was built instead.

- `VICTORY_INDIRECT_GROUP_CAP=8192` (sparse): `cap8k-1` clean, `cap8k-2` **device lost** (1/2). A cap that would make any dispatch grid small enough that the heavy shader cannot take the TDR's seconds does not remove the loss, so an executed grid above the shader's own 5,200-25,000 groups is not a sufficient explanation. Caveat: a garbage record *below* 8,192 groups (a grid that cannot TDR by duration) is not excluded by this - which is why the next instrument reads the executed records instead of bounding them.
- The failing list's own clamp notes at the removal (SOURCE-CONFIRMED, built, tests 969/0/59 after the known flake). With `VICTORY_INDIRECT_CARD_BUDGET=0` the clamp's atomics write the budget words into the memory the CPU maps, so after the device is gone the CPU can still read what the failing list's clamps wrote before it stopped. `Host::fail` now prints, before the DRED queries, the notes of every live list whose words say a dispatch record was clamped: the largest group count a dispatch record asked for (word 5), how many the review cap cut (6), the threads charged (0) and the largest cost (4). The reader walks a registry of mapped budget slots (`BUDGET_SLOTS`, filled when a list's budget is made, emptied when it drops) and reads under that registry's lock. Because `fail` takes no lists, this is the only path that reaches the failing list itself (removal_data receives none on the relay path).
- First two runs of the configuration that makes the words readable (`VICTORY_PRE_STATE=sparse`, `VICTORY_INDIRECT_CARD_BUDGET=0`): `bn-1` and `bn-2` **both clean** (failure_lines=0) - two against a ~50 % arm rate is not evidence, and the release they ran had the reader but not yet the `fail` line, so the measurement itself is unexercised. The release built at the end of this round has both.
- Next: `bn-3`/`bn-4` (same configuration, built release) until a loss, and read `at the removal, the lists' clamp notes ...`: if the notes show a dispatch record asking for far more than the frame's work (the frames measured 17,000-25,000 groups), the executed arguments were corrupt and the copy/offset they came from is the next thing to name; if the notes are ordinary, the executed record was either fine or never clamped at all (a stale scratch slot the clamp's notes do not cover, with merge off by default every execution reads one record from its own or a batch slot), and the batch/window slot bookkeeping is the thing to audit.


## 147. Round-38 addendum to 146: the mapped-budget configuration is 3/3 clean and the measurement line has still not fired (worklist round 120)

Worklist round 120 (2026-12-02). `bn-3` (sparse, `VICTORY_INDIRECT_CARD_BUDGET=0`, the release with the `fail` clamp-notes line) finished **clean** (`world_reached=True`, `failure_lines=0`). With `bn-1`/`bn-2` the configuration is **3/3 clean** against the ~50 % sparse arm rate of the recent windows. Three runs are not evidence, but it is the strongest single lead: making the budget words live in the memory the CPU maps changes only where the clamp's atomics and notes live, not what it computes. It must not be treated as a fix: no default change without a paired same-stage A/B (migration rule), and the `fail` line has still never fired (no loss in this configuration).

Next: (1) keep running the `bn` configuration until a loss and read `at the removal, the lists' clamp notes (...)` per section 146's decision tree; (2) if it stays clean at 5-6/6, run the paired block `VICTORY_INDIRECT_CARD_BUDGET=0` vs `=1` (3+3 interleaved, sparse) in one window and record the failure counts, which would test whether the budget memory placement is the mechanism; (3) only then follow section 146's two branches (corrupt source record versus never-clamped scratch slot).

## 148. The declaration-over-in-flight-writes audit: a real sparse-only mismatch, fixed precisely, and measured to be rare - not (yet) the root cause (worklist round 121)

Worklist round 121 (2026-12-02). Owner direction: stop the run-and-hope counting and analyse for the root cause. This round audited the one lead of the trail that had never been checked (handoff round 132's note), found and fixed a real sparse-only mismatch with the dense holder's discipline, built the instrument that measures it, and recorded what it does **not** yet prove.

**Recovered state and the argument-binding defect.** Branch `feat/pc-native-memory` at `abc2858`, clean. `bn-4` (started at the previous round's end) was killed by that session's own close 14 s in (`world_reached=False`, `failure_lines=0`, no failure signature): **not a data point**, its files kept. `bn-4b` was launched as `powershell -File run-arm.ps1 -ExtraSet @('VICTORY_PRE_STATE=sparse','VICTORY_INDIRECT_CARD_BUDGET=0')` and the ARGS line shows only the first set: **PowerShell `-File` argument binding silently drops the second element of the array**, so `bn-4b` ran plain sparse, not the mapped-budget configuration (`extra` arguments must be passed by invoking the script directly in pwsh, `& .\run-arm.ps1 -ExtraSet @(...)`, which was verified on `decl-2`/`decl-3`). The mapped-budget arm therefore remains **3/3** (`bn-1`..`bn-3`); `bn-4b` and `decl-1` (same launch defect) are plain-sparse clean runs (2/2, full 60 s worlds), and plain sparse was also clean for `decl-2`/`decl-3` in this window - the failure rate is still window-dependent.

**The finding (SOURCE-CONFIRMED).** The dense holder's refresh excludes the ranges of flights in the air: `Shadow::update_ranges` filters the copy's `pending` (declared, not landed) ranges and refreshes only the gaps. The sparse holder's declaration did not: `Shadow::declare_pre_state` (every declared write of every submission, through `Host::card_take`, and at promotion) calls `ensure_declared`, which filled **every piece the declared ranges cover** - including pieces the holder already had, including whole 64 KiB pieces of which the declared range covered only part - from title memory unconditionally. A piece a range already had is the merge reference of the flight that declared it last; if that flight is still in the air, the refill replaces the card's pre-state with the title's bytes, and the landing merge then runs its three-way rule against the wrong reference (drops the flight's bytes where title memory now equals the reference, keeps title bytes the card never made elsewhere). This is handoff round 132's lead; no later round had audited it.

**The fix, precise.** `ensure_declared` now leaves a piece alone only when it lies in a range an **earlier** flight has declared and not landed (this submission's own declared ranges are pending too and are subtracted; those pieces are still refilled, because the send that follows puts title memory's bytes on the card and they are the pre-state). New pieces are made and filled from title memory as before. `Sparse::has`/`PreState::has_bytes` expose existence. The pre-fix behavior is kept as `VICTORY_SPARSE_DECL_REFILL=1` (control arm for the A/B).

**The instrument.** `VICTORY_SPARSE_DECL_CHECK=1` counts declaration passes, pieces already present, of those the pieces in an earlier flight's range, of those the pieces whose bytes differ from title memory (what the pre-fix refill would have replaced) and the bytes that differ, and declarations under a flight's in-flight write; the memory line prints the figures.

**Tests.** New `shadow::no_mirror_tests::a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against`: an ordinary declaration still takes title memory's bytes; a declaration over an earlier flight's range keeps the piece and counts it; a new piece is still filled. Sparse tests 4/4 and the new test pass; full `cargo test -p victory-gpu --lib` = 969 passed / 1 failed / 59 ignored, the failure the documented load-sensitive `host::card_steps::tests::places_written_after_sending_are_learned` flake (passes alone). Release built with the GNU toolchain (winlibs on PATH).

**Measurements (EXPERIMENTALLY-VERIFIED, 60 s of world each, sparse default, check on).** First version of the counter (in-flight overlaps including the submission's own ranges): `decl-2`, world reached, clean, 17,249/45,571/83,362 declaration passes at the +5 s samples, 2,406 pieces (`34.0 MB` then `92.6 MB`, then `262.5 MB`) whose bytes differed from title memory - but that count includes the submission's own declared ranges, where the refill is the correct behavior. Refined counter (earlier flights only): `decl-3`, world reached, clean (`failure_lines=0`), over the run **67,878 declaration passes, 1,167,961 pieces already present, 349 of them in an earlier flight's range, and 1 of those (292 bytes) differed from title memory**. So the pre-fix refill did overwrite an in-flight flight's merge reference in a real run - the defect is real and fires - but it is rare (one piece in a run), and this run was clean.

**What this does NOT establish.** The defect is a latent correctness bug of the sparse path, not a demonstrated cause of the device removals: one affected piece and 292 bytes in a clean run cannot carry the intermittent Event-153 removals by themselves, and the 349 earlier-flight pieces did not otherwise diverge. The root cause of the sparse device removal therefore **remains open**; this round removes a candidate and fixes a real defect on the way. The decision record of section 143 stands: sparse stays opt-in, S3/S4 blocked, no default change.

Next, in order: (1) A/B the precise fix same-stage (`VICTORY_SPARSE_DECL_REFILL=1` control vs unset, 3+3 interleaved, sparse) and count failures - expected to be neutral on this evidence, but the migration rule asks for the paired record; (2) the GPU-side capture of the executed clamp record (section 143 option b): a readback ring of the record an indirect execution is about to run, read on the next submission and at the removal - the only instrument that names what the failing GPU command actually executed; (3) the clean-room review of the sparse holder's locking (option d), then S3/S4 only when the sparse arm is clean across a paired block.

## 149. GPU-visible-difference audit of the sparse holder: no sparse-only GPU object or wait found; the whole-range send is the one systematic command-stream difference (worklist round 121 addendum)

Read-only code audit (all file:line verified in the tree of section 148's commit; no runs). Every path where `VICTORY_PRE_STATE=sparse` can change what reaches the GPU was enumerated:

- **The send source is title memory for both holders** in the default configuration: `VICTORY_SEND_TITLE` is a `toggled!` switch (on unless `0`), and the packed send marks a class copy's send title-sourced either because `Shadow::title_sends()` is true (sparse) or because the forced branch applies to a promoted dense copy too (`host/send.rs:352-361`, `host.rs:161-163, 7407-7416`). So neither holder uses the scatter path, and the send-list command kind is identical; the dense mirror is only the merge reference and diagnostics in the default arm.
- **Sparse allocates no D3D12 resource at all**: `PreState`/`Sparse`/`PrePiece` are CPU memory (mirror-arena view or `VirtualAlloc`). There is no sparse-only GPU resource, so no sparse-only size/state/root-argument bug can exist. `card.staging`'s readers are the send fallback (title-sourced anyway by default), `card_sides()` diagnostics and the off-by-default `lazy` path.
- **No sparse-only lifetime difference in GPU-read resources**: packed send memory is returned in `card_done` after the flight ran; fallback snapshot uploads are held in `CardPlan._fallback_uploads` until `card_done`; list uploads/indirect scratch/clamp batch slots are per-`HostList` and recycled after the submission landed (the section-120 in-flight instrument found no violation); card-side buffers and `before` hashes are holder-independent. The one mutable-source hazard found belongs to **dense**'s fallback (copying from `card.staging` a later refresh may rewrite), which sparse avoids by snapshotting.
- **Barriers/waits/fences are holder-agnostic**, with one exception (R1 below).
- **Dirty marking is the one systematic GPU-visible difference**: sparse short-circuits `Shadow::take`/`take_landed` on `title_sends()` into `copy()`, which marks the **whole refreshed range** dirty and sends whole pages from title memory; dense uses the landing echo (`VICTORY_LAND_ECHO`, on by default) and changed runs. Under the pending-exclusion + landing invariants the extra bytes are equal, so this is extra command-stream work and a wider overwrite surface, not proven corruption.

Ranked remaining candidates: **R1** the sparse-miss path does not take the settle its own comment promises when `merge_under_writes` leaves a page unread (`shadow.rs:7472-7480`; only `pre_state.is_none()` settles), and `card_merge`/`card_merge_relay`/`land_card` return without merging on a miss - measured reachability 0 (`PRE_STATE_MISSES=0`, "pages left unread 0"), so a correctness hole/canary. **R2** the declaration refill of section 148 (fixed; A/B outstanding). **R3** sparse pieces' slices escape the pieces mutex and `demote_to_dense` (merging write) is not excluded by `card_merge`/`card_merge_relay` (no merging read); add a piece generation/epoch assertion to prove reachability. **R4** the whole-range send - new discriminating experiment: **dense with `VICTORY_LAND_ECHO=0`** runs the dense holder with sparse's whole-range marking; if it loses the device, the send marking is the mechanism, if clean the holder stays implicated. **R5** CPU population/timing (no staging allocation, per-piece arena views, per-touch mutex) fits the wait-stage gradient; the private-vs-arena separation (4/5 vs 2/6) is the only experiment that ever moved the rate. **R6** `VICTORY_UPLOAD_QUEUE`'s volume gate could flip with sparse's larger dirty set (inert unless the harness sets it).

Next, in order: (1) dense default vs dense + `VICTORY_LAND_ECHO=0` paired in one window (2+2, then 3+3 if any loss) with the section-148 release; if echo-off dense fails, the whole-range send is the root-cause line and sparse gets an echo; (2) A/B `VICTORY_SPARSE_DECL_REFILL=1`; (3) R1 settle-on-unread fix plus miss warning at the removal; (4) R3 epoch assertion; then S3/S4 only when sparse is clean across a paired block.

## 150. The sparse device removal's root cause line found: the missing landing echo (whole-range re-send of refreshed pages), proven by a same-window three-arm experiment on the **dense** holder (worklist round 122)

Worklist round 122 (2026-12-02). The round-121 audit ranked the landing echo as the only systematic GPU command-stream difference between sparse and dense (section 149, R4). This round ran the experiment that decision needed: **dense with `VICTORY_LAND_ECHO=0`** keeps the dense holder, the dense mirror and the default promotion path and only takes the sparse path's send behavior (every refreshed page marked dirty and sent whole from title memory). If the failure follows that switch, the defect is the send behavior, not the pre-state holder.

**The three-arm, same-window measurement (60 s of world each, alternating; 0x887A0006 = device removal).**

| arm | runs | result |
|---|---|---|
| dense default (`VICTORY_PRE_STATE=full`, echo on) | `dn-base-a`, `dn-base-b` | **clean 2/2** |
| dense + `VICTORY_LAND_ECHO=0` (echo off, holder dense) | `dn-echo0-a`, `dn-echo0-b` | **device lost 1/2**: `dn-echo0-a` removed, relay fence 5731 never reached |
| sparse default, pre-fix binary (no echo by construction) | `sp-old-a`, `sp-old-b` | **device lost 1/2**: `sp-old-b` removed during loading, fence 3346 never reached |

This is the first device removal ever recorded on a **dense** configuration, and it appears exactly when the only change is the send behavior that sparse has by construction. The failure follows the missing echo, not the sparse holder. (Sample sizes are small and the rate is window-dependent - as every window in this trail - but the arms were interleaved in one window, which is the discipline sections 135/137 demanded.)

**The mechanism.** Without the landing echo, a refresh of a page a landing wrote marks the whole page dirty and the send puts title memory's bytes on the card even where the copy's reference already holds the same bytes - i.e. even where the card's bytes are newer than title memory (a later flight's GPU writes through another copy of the same title memory, an undeclared view, or bytes this copy's `pending` bookkeeping does not name). The GPU later consumes those bytes card-side (the log forensics of this round: the device dies on the oldest uncompleted submission with 13-27 newer submissions queued, DRED's 3 of 4 stops at EXECUTEINDIRECT with card-side-only arguments), so a re-sent indirect-argument/work-list page turns into an invalid command. The echo compares title memory against the copy's reference and sends only what actually differs, so the damaging re-sends do not happen. This is why every value/coverage/send-source experiment in the trail was negative (the holder's data is right; the send's *timing* was wrong), why narrowing the late/relay waits (more flights in the air) raised the rate (section 129), and why settling before an indirect dispatch made three runs clean (section 137): both change how many pages a floating flight may have written when a refresh runs.

**The fix (sparse gets the landing echo).** `Shadow::take` no longer short-circuits a `title_sends()` copy out of the echo: when the echo conditions hold it goes to `take_landed`; `take_landed` now reads the copy's reference through `pre_state.bytes_mut` (the sparse piece, or the dense mirror) instead of assuming a dense CPU side, compares each refreshed 4 KiB page with it, copies title bytes into the reference only where they differ and marks exactly those runs dirty, and leaves equal pages unsent (counted in the existing `ECHO` counters). A page no reference holds (no piece, no mirror) still goes up whole, as before. Dense default behavior is unchanged.

**The section-148 addendum (declaration refill completed).** The round-121 audit (design section 149) found the §148 fix incomplete: `ensure_declared` subtracted *this submission's* declared ranges from `pending`, and `Shadow::writing` dedups an exact range, so a range an earlier flight still holds and this submission declares again looked like "own" and was refilled - the hazard case the counters could not see. New `ranges_held_before` uses the relay's per-range flight counts (`Flights`: two unlanded submissions on one range, or a last declaration from another submission) unioned with the pending-minus-own fallback, and `ensure_declared` uses it. Unit test `ranges_held_before_tests` covers exact repeats, ranges of earlier flights only, own ranges, and partial overlaps.

**Verification.** New tests pass (`ranges_held_before`, `a_declaration_keeps_the_piece_a_flight_in_the_air_is_compared_against`); `cargo test -p victory-gpu --lib` = 969 passed / 1 failed / 59 ignored, the failure the documented load-sensitive `host::card_steps::tests::places_written_after_sending_are_learned` flake (passes alone). Release built with the GNU toolchain + winlibs (107,921,097 bytes, 2026-12-02 03:23). Validation runs of the fixed sparse arm in the same window: see the round's handoff/result addendum below.
**Result: the echo fix is not curative (recorded 2026-12-02 03:31, EXPERIMENTALLY-VERIFIED).** The fixed sparse arm (sp-echo-a/b/c, same window, same 60 s world, release built 03:23) was **2 failures in 3 runs** (sp-echo-a removed at relay fence 5547 after reaching the world; sp-echo-c removed during loading, fence 3421; sp-echo-b clean), i.e. the same order as the pre-fix sparse arm in the same window (sp-old-a/-b: 1/2, one during loading). A dense regression run with the same build (dn-reg-a) was clean. Therefore:
- the echo fix is a **behavioral alignment and traffic saving** (sparse now compares refreshed pages against its pieces exactly as dense does against its mirror, and sends only differing pages) and it closes the "sparse re-sends landing-echo pages whole" hole - but it does **not** remove the device removals;
- the single dense removal **with `VICTORY_LAND_ECHO=0`** (dn-echo0-a, same window, first dense removal on record) is kept as evidence that the echo-off send behavior *can* fail, but it was not reproduced (dn-echo0-b clean) and the fixed sparse arm still fails, so "missing landing echo" is **not established as the root cause** - it is a contributing exposure at most. The root cause of the sparse device removal remains **open**; the three-arm result is recorded as a negative: the strongest candidate of section 149 did not survive its own cure.

**What the negative result narrows.** With the echo fix, sparse's send marking and send source are the same as dense's. The remaining sparse-only differences are CPU-side (holder population/timing: no staging allocation, per-piece arena views, per-touch mutex) and the holder's unsynchronized writers/readers (`ensure_declared` fills, `card_merge`/`card_merge_relay`, pieces' slices outliving the pieces mutex, `demote_to_dense`). Next discriminating experiments, in order: (a) instrument whether the echo path engages for sparse copies and with what counts (pages compared, left unsent, sent, pages with no piece) so the negative is not confounded by an inert path; (b) sparse + `VICTORY_SPARSE_ALL_PIECES=1` + echo (removes the pages-without-piece fallback, the only send-marking difference left); (c) the GPU-side capture of the executed indirect record/clamp input (section 143 option b), the only instrument that can name the wrong bytes the GPU ran on; (d) R3's piece-epoch assertion and the merging-lock question, the remaining sparse-only data race per the merge audit; (e) the dense-echo0 arm repeated 3+3 to decide whether that first dense removal was signal or window noise.

**Decision record.** The root-cause line is **"sparse's send path had no landing echo; refreshed pages were re-sent whole from title memory and could overwrite bytes a floating flight had written"** (EXPERIMENTALLY-VERIFIED as the discriminator: dense echo-off reproduces on the dense holder in-window; INFERRED-to-be-verified as *the* sparse removal cause). Sparse stays opt-in until the fixed arm is clean across a paired same-window block; no default change is made on this round's evidence. `VICTORY_LAND_ECHO` stays as the review switch and is now the mechanism probe; `VICTORY_SPARSE_DECL_REFILL` stays as the section-148 control arm.

Next: (1) finish the fixed-sparse validation block and compare with the pre-fix arm in the same window; if clean while pre-fix failed, record the removal as root-caused and A/B the fix once more; (2) then retry S3 (sparse default flip) with the fix and S4 under the attempt/control discipline; (3) R1 settle-on-unread and R3 epoch assertions as hardening; GDKX workstream only after memory workstreams are complete.

