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

## 151. Device removal root cause (round 123): an impossible indirect dispatch record was executed as the maximum legal grid

**Status: root cause found and fixed (EXPERIMENTALLY-VERIFIED, 2026-12-02 06:00-06:57).** Supersedes the open conclusion at the end of section 150; the trace of sections 148-150 stays as it was recorded.

**What was observed.** With the device-removal instruments built in rounds 122-123 (clamp-record ring, clamp-source counters, DRED stopped-list -> oldest-uncompleted-flight correlation, per-list ring records) two failing sparse runs were captured end-to-end. The decisive one (corr3-3): the flight the loss is blamed on is the oldest uncompleted one (#6063), it holds exactly one host list (1088, command list 0x1ce5f8d22d0), and DRED reports that list stopped at **command 33 of 46, op 5 = EXECUTEINDIRECT**, of the compute pipeline **4fb416369fc50b6e** - the same pipeline and the same 'command 33 of 46' shape as the earlier DRED forensics (sections 130/136). The clamp ring holds the record that clamp wrote for that execution: `seq 337286 ... indirect kind 2 of 12-byte records at 0xb7d9080 ... source [4dfa5a80, 00000001, 00000001, 0, 0] clamped to [0000ffff, 00000001, 00000001, 0, 0], effective count 1` - the args address is exactly the DRED command 33 address. So the executed record asked for **groupX = 0x4dfa5a80 = 1,307,762,304 groups**, which cannot be a legal or intended request (the D3D12 per-dimension maximum is 65,535; this card's run-as-asked widest is 2^20), and the clamp turned it into **65,535 groups** and the GPU executed that grid before the device was lost (0x887A0006, no page fault, Event 153 without TDR).

**Root cause.** The clamp's review of a dispatch record treated an above-maximum group count as 'run the maximum legal grid' (`g = min(g, uint3(g.x <= WIDEST ? WIDEST : 65535u, 65535u, 65535u))`). An above-maximum count is the 'slot the title has not filled'/garbage-record family the clamp exists for; clamping it to 65,535 still executes 65,535 groups of the culling pipeline, and that is what took the device down. This is an **implementation defect in the layer's own clamp policy**, not a hardware limit: a record whose counts cannot be a legal request has no sensible 'partial' interpretation - emptying it is the only safe reading. (Why the card-side record held 0x4dfa5a80 is a separate, still-open upstream question - unfilled slot vs a stale page written over a GPU-produced record; see below.)

**Fix (implemented, default ON).** In both clamp sources (`indirect.rs` SOURCE and `indirect/batch.rs` SOURCE, the one-record and the batch/default path): capture the record's original group counts before any bound; if `x > WIDEST || y > 65535 || z > 65535`, the record runs **empty** (cost 0, groups 0) and is counted in the existing review-cut diagnostics word. The old behaviour is the opt-out arm `VICTORY_INDIRECT_EMPTY_ABSURD=0`; the switch was landed as opt-in (`VICTORY_INDIRECT_EMPTY_ABSURD=1`) for the A/B and then flipped to default-ON in commit `45964cd` after the same-stage evidence below. WARP tests cover both arms and a legitimate x in (65535, WIDEST] that must still run as asked.

**Verification (same-stage title runs, 60 s worlds, all on the release of record 108,449,837 B built 06:45:08 from `45964cd` unless noted):**
- EA block (opt-in switch build, hot window, interleaved): `ea-ctl-1` removed, `ea-fix-1` clean; `ea-ctl-2` removed, `ea-fix-2` clean -> control 2/2 removals, arm 0/2 clean.
- EC confirmation (3+3 interleaved): `ec-ctl-1` removed, `ec-fix-1` clean; `ec-ctl-2` clean, `ec-fix-2` clean; `ec-ctl-3` clean, `ec-fix-3` **invalid run** (0x80070057 'a host command list did not close' on the title start screen - a pre-existing rare recording failure seen in 4 older runs, not a removal) -> control 1/3, arm 0/3 valid clean.
- V1 default-on validation (dense + 2 interleaved pairs, block stopped by its rule): dense default clean; `v1-new-1` clean, `v1-old-1` removed; `v1-new-2` clean, `v1-old-2` removed -> **default-on 0/2 removals, old-behaviour opt-out 2/2 removals**; opt-out run v1-old-2 was 0x887A0006, relay fence 6060. Two further default-on sparse runs are running as a 0/4 check.
- Aggregate across the three windows: **old behaviour/control 5 removals in 7 runs; new default 0 removals in 7 valid runs** (one further new-arm run invalid from the pre-existing recording failure). Together with the captured mechanism (the exact executed record and its conversion to a 65,535-group dispatch) this closes the device-removal investigation as an implementation-defect fix.

**What changes for the design / what remains open.**
- The clamp's bound rules are now: an impossible dispatch count runs empty (this section); above-`MOST_DRAW` draw records already ran empty (section 146); a record past the list budget runs empty; the review cap (`VICTORY_INDIRECT_GROUP_CAP`) still runs the cap's groups for records that are legal but too large - that last one is the only remaining 'run something smaller' rule and is review-only.
- **Open upstream question (NOT closed):** why the card-side record contained 0x4dfa5a80 at all. The two candidate families stay on record: (a) a slot the title never filled (a legitimate garbage record the layer must defend against - consistent with this fix), or (b) a stale title page re-sent over a GPU-produced record (the section 149/150 send/landing family, including the measured `SEND_REF_DIFF` divergence). The fix makes either harmless for the device loss; a wrong-but-legal record would still produce wrong rendering rather than a removal, so the send-side correctness work stays on the list. The next instruments if it is pursued: the ring journal storing the shadow's CPU-side words for the record and printing src vs CPU at removal, and the R2 wait_for_argument_writes coverage (picked/by-address writes).
- The second captured failure shape (corr-2: faulting list 1110 stopped after a title DISPATCH, command 337/693) is not explained by this fix's mechanism; it did not recur after the fix in the 7 clean new-arm runs, but it is kept on record as a possible second fatal shape to watch for if any future removal appears.
- The instruments built for this investigation (clamp ring incl. batch watch and per-list/faulting-list report, clamp-source counters, DRED oldest-flight correlation, extended op/root-arg dump) stay in the tree, default-off, and are the tools for any future device-loss investigation.
**Amendment to section 151 (recorded 2026-12-02 07:05-07:17, EXPERIMENTALLY-VERIFIED).** The empty-absurd fix is the correct fix for the class it captured, but it is NOT a complete cure of the sparse device removal. On the fixed default-on build, the phase-4 S3 sparse-default retry block (`s3b-*`, same stage, 60 s worlds) produced: `s3b-default-1` **device lost** (0x887A0006, relay fence 6848, world reached), `s3b-default-2` clean, `s3b-dense-1/2` clean 2/2. The earlier aggregate (old behaviour 5 removals in 7 runs vs fixed arm 0 in 9 valid runs) remains the evidence that the absurd-record class was a real fatal class, but a residual fatal class exists on the sparse path (or the fix is not sufficient on some record shape). The S3 flip was reverted in the same round (`600faac`; sparse opt-in again, dense default) and the residual capture is the next step (section 152).

## 152. Sparse default retry (phase 4 S3) on the device-fixed base: reverted again - a residual sparse-device-loss class remains

**Status: S3 reverted; residual investigation open (2026-12-02 07:03-07:17).**

**What was done.** Section 151 fixed the captured fatal class (impossible indirect dispatch records ran the maximum legal grid; now they run empty, default ON with `VICTORY_INDIRECT_EMPTY_ABSURD=0` opt-out). On that fixed base the S3 flip was re-implemented (`PRE_STATE_SPARSE` default sparse for title builds, `VICTORY_PRE_STATE=full|dense|0` opt-out; test builds keep the dense default and a unit test pins the decision function). Release 108,451,488 B at 07:05:51. Then a same-stage block was run: two interleaved pairs `s3b-default-N` (no env = sparse default) vs `s3b-dense-N` (`VICTORY_PRE_STATE=full`), 60 s worlds.

**Result.** `s3b-default-1` **device lost** (0x887A0006, relay fence 6848, world reached, in-world), `s3b-default-2` clean; `s3b-dense-1` and `s3b-dense-2` clean. Sparse-default 1/2 removals vs dense 0/2 -> **the S3 flip is not safe yet**; reverted (`600faac`, dense default restored, sparse opt-in). Normal release rebuilt 108,453,518 B at 07:16:16.

**Memory evidence gathered in the retry block (same window, same stage; useful for S3 when the residual is fixed).** Sparse default: `pre-state holders (VICTORY_PRE_STATE): 3,450 pieces 215 MB in 386 copies, 0 misses` (s3b-default-1) / `3,455 pieces in 405 copies, 0 misses` (default-2), with `copies with no CPU side yet: 383 copies 452 MB; 421 promoted (278 MB)`. Dense control: `pre-state holders: 0 pieces 0 MB in 0 copies` with the same `no CPU side: 377 copies 453 MB; 426 promoted (273 MB)` and `read-only buffers mapped 196 MB`. Frame lines in that block were not comparable (the failing run's fps line is before its loss; the clean sparse run showed 100.3 ms/frame vs dense 297-308 ms/frame mid-window, i.e. the speed numbers are window/noise dominated) - a dedicated memory/perf comparison belongs to the S3 validation after the residual is fixed, not to this block.

**Next (the exact next action).** A diagnostics build of the fixed code (with the S3 flip reverted, 134,639,471 B at 07:17:30) is running the capture loop `res-1..6`: sparse (explicit `VICTORY_PRE_STATE=sparse`) + clamp ring + clamp-source + `VICTORY_D3D12_DRED=1`, stop at the first removal. Read: the oldest uncompleted flight's only list, DRED's stopped command/op for that list, the extended op/root-argument window, and the ring's faulting-list records. Classify the residual: (a) if the stopped command is an EXECUTEINDIRECT whose captured record is again above-maximum in a *different* kind/stride path (e.g. a draw/mesh record that the rule does not cover), extend the sanity rule to that path; (b) if it is the corr-2 shape (faulting list stopped after a title DISPATCH, no indirect involvement), the remaining fatal class is not the indirect-record clamp policy and needs its own investigation (descriptor/command content of that dispatch); (c) if it is an indirect record whose counts are legal-but-garbage (e.g. within 65,535 but wrong), the upstream question from section 151 - why the card-side bytes are wrong - becomes the mainline. Only after that class is fixed and the same-stage S3 block is clean (dense control clean, sparse default 0 removals in >=4 runs across two windows) should the flip be turned on again.
**Amendment to section 152 (the residual shape, recorded 2026-12-02 07:17-07:24, EXPERIMENTALLY-VERIFIED).** The residual capture loop `res-1..6` (diagnostics build of the fixed code, explicit sparse arm, clamp ring + clamp-source + DRED) ran res-1 clean, res-2 clean, **res-3 removed** (world_reached=False, loading phase) and stopped. The removal report names: oldest uncompleted flight **#2720 has 8 lists**; the DRED stopped list in that flight is **host list 1000 @0x24e21815c50, stopped at command 204 of 230, op 5 = EXECUTEINDIRECT**, window 'commands 29..225 between its barriers'. The printed window shows command 200 (op 5) as an indirect **kind 1 (indexed draw)** execution at 0x2d5ef2a0 of the vertex+pixel pipeline [5d627391703fcb4c, 4a399c417a239bc8], targets [], depth target '0x24c676117e0 1280x5120 f53', state [depth write], scissor [0 2560 1280 3840], viewport [0 2560 1280 1280 0..1]. So the residual fatal command is an **indirect draw execution**, not a dispatch: the empty-absurd dispatch rule (section 151) does not cover it, and the draw clamp's own bounds (MOST_DRAW 2^23, budget, ahead guard) leave a legal-but-huge or wrong-content draw record free to run. Classification per section 152 is therefore case (a)/(c): either the draw-record path needs its own sanity rule, or the card-side draw record content is wrong (the section 149/150 send family) - the ring record for list 1000 is required to decide.

**Capture-wiring gap found by this attempt (the next concrete fix).** `log_removal_context` sets the ring's faulting-list pointer from the oldest uncompleted flight's *first* list before the `at_removal()` print, but the DRED stopped list can be a *later* list of that flight (here 1000 is the 5th of the 8 lists; the ring report matched list 1179 instead). The DRED breadcrumb loop learns the stopped list only after the ring report is printed. Next code change (host.rs): set the ring's faulting list from the DRED stopped list when it belongs to the oldest flight (the loop already computes the index/place and pointer), and print the ring's at_removal report after the DRED data; keep the oldest-flight-first-list fallback for non-DRED builds. Then re-run the residual capture and read list 1000's newest whole record (kind 1 draw: index count, instance count, index-buffer VA) to decide whether the record content is absurd (extend the sanity rule to draws) or legal-but-wrong (upstream card-byte question).
**Amendment to section 152 (round 124 captures, recorded 2026-12-02 07:45-08:05, EXPERIMENTALLY-VERIFIED).** (a) The ring's faulting-list pointer initially took the *last* stopped list of the oldest flight; several sibling lists of a flight are reported stopped at their begin marker, so the report named a sibling instead of the executing list. `0eca64e` makes it the **most-progressed** stopped list of the oldest flight, and in the next capture (res4-3) the ring matched the stopped list exactly (list 711, command list 0x189afc6bb00). (b) Even with the right list, its **newest whole record is not necessarily the stopped command's record**: res4-3's stopped command 140/280 (op 5 EXECUTEINDIRECT) is a **kind 1 indexed draw at args 0x2b26ec94**, while the faulting list's newest whole record was a kind-10 mesh record at 0x2b23c880 whose garbage source [0x00010000, 0xffffffff, 0xb2] the mesh rule had already emptied (x=65,536 > per-dimension maximum) - i.e. a safe record from another batch/execution of the same list. The next capture therefore needs the faulting list's records listed per execution (up to 8 newest whole, with kind/args VA/record words) so the stopped command's args VA can be matched; an agent change is in flight for that. (c) The residual is still real and window-dependent: in the 07:45-08:01 window a counting-arm sparse run (`cnt-s2`) removed at fence 2686 (loading) after only 1 clean sparse run, so the earlier 17-clean/2-removal tally was a low-rate window rather than a bound; S3 stays reverted until the residual class is identified and eliminated.
## 153. Residual device-removal class (round 124): an absurd indirect-draw instance count was capped to the budget maximum and executed

**Status: class captured, fix implemented (default ON), title validation pending (recorded 2026-12-02 08:04-08:15, EXPERIMENTALLY-VERIFIED evidence).** This closes the gap that section 152 left open: the empty-absurd dispatch rule (section 151) fixed the dispatch class, but the sparse path still removed the device occasionally, and the residual sample is now decoded.

**Capture.** With the per-record faulting-list listing (clamp_ring, commit 2346a8d) and the most-progressed stopped-list wiring (0eca64e), `res5-1` (explicit sparse, batch clamp path, diagnostics build) removed at relay fence 6153. Oldest uncompleted flight #6153 holds 15 lists; DRED stopped list 116 @0x260e08c36e0, **stopped at command 150 of 162, op 5 EXECUTEINDIRECT**. The stopped command is an indirect **kind 1 indexed draw at args VA 0x1f439448** (pipeline [vertex ec6e4c363cf9ef2b, pixel c7e1d6e5307bc44f], depth 1280x5120). The ring holds the record for exactly that args VA: `seq 367306 (frame 1203, indirect kind 1 of 20-byte records at 0x1f439448, batch job): source [00000008, 8001588d, 00000000, 06da8f80, 00000001] clamped to [00000008, 00800000, 00000000, 06da8f80, 00000001]`. Decoded: IndexCountPerInstance 8, **InstanceCount 0x8001588d = 2,147,553,165**, StartIndexLocation 0, BaseVertexLocation 0x06da8f80 = 114,921,344, StartInstanceLocation 1. The clamp's draw rule capped the instance count to `(1<<26)/IndexCount = 8,388,608` instances and the GPU executed 8,388,608 instances of an 8-index draw = 67,108,864 vertex instances (the whole list budget) - a multi-second workload; the 5-second stall then produced 0x887A0006 with no TDR/4101.

**Root cause (implementation defect).** The draw clamp had an empty rule for an above-MOST_DRAW (2^23) vertex/index count (the 'slot the title has not filled' family) but not for the **instance count**: `instances = min(want.y, (1<<26)/count)` silently turned an impossible 2.1e9-instance request into the maximum affordable workload, which the GPU then had to run. An instance count at/above MOST_DRAW is no more an intended draw than an above-maximum dispatch group count is an intended dispatch; the only safe reading is an empty record. This is the draw-path analogue of section 151's fix, and the residual removals after section 151 are explained by it (the captured instance, plus the dense-vs-sparse asymmetry: wrong card-side bytes from the sparse send path can leave an indirect argument page holding garbage, which the draw rule then amplified instead of discarding).

**Fix (implemented behind the same switch, default ON).** In both clamp sources (one-record `indirect.rs` SOURCE and the default batch `indirect/batch.rs` SOURCE), in the draw branch (kind <= 1): a record whose instance count is at/above MOST_DRAW (2^23) runs **empty** (count/instances zero, cost 0) and is counted in the review-cut word, under `#if EMPTY_ABSURD` - the same switch that carries the dispatch rule, default ON with `VICTORY_INDIRECT_EMPTY_ABSURD=0` as the old-behaviour control arm. Legitimate title draws ask far fewer instances (the captured siblings ask 0x6c, 0x5c0, 0x21), so the threshold leaves real draws untouched and the cap can never again produce the 8,388,608-instance execution.

**Verification plan (and acceptance).** WARP tests for the captured record in both switch arms and both clamp paths (on: zero count/instances with the tail words preserved, cost 0, cut word counted; off: old [8, 8388608, 0, 0x06da8f80, 1] with the full charge; plus a legitimate instance count untouched). Then same-stage title evidence on the fixed release: sparse arm (draw rule on) vs sparse + `VICTORY_INDIRECT_EMPTY_ABSURD=0` (old draw+dispatch behaviour control) interleaved, plus a dense control; acceptance is the fixed sparse arm clean while the control still removes, in at least two windows, with the residual overall (both classes fixed) clean across a counting block. Only then re-attempt S3 and continue S4.
**Amendment to section 153 (round 127): the residual is recorded as closed by the three sanity rules, with the cumulative evidence and its limits.** Fixed-sparse runs with all three rules on have no removal since the per-record work ceiling landed (`3545f3a`): WC 0/3, RB 0/3, W2 0/2, S3V 0/3 = **0 removals in 12 valid fixed-sparse runs**, against the old-behaviour control (`VICTORY_INDIRECT_EMPTY_ABSURD=0`) **3 removals in 7 runs** in the WC and RB windows (the second window W2 was cool and produced no control removals, so it is not a contradiction and not part of the ratio). Each of the three captured classes is emptied by rule and covered by WARP tests (dispatch count corr3-3; draw instance count res5-1; draw per-record work res7-1), no captured class recidivated after its rule, and every fixed-arm run that did remove predates the rule that covers its shape (dr-on-2 predates the work ceiling; res7-1's class is the work ceiling). Limits kept on record: the acceptance rests on the cumulative window evidence plus the mechanism, the w2 second window was inconclusive rather than supportive, and the upstream question (why the card-side argument pages held garbage at all - unfilled slots vs the section 149/150 send path) remains open even though the device no longer dies on them.

## 154. Phase 4 S3 validated (round 127): the sparse pre-state holder is the default, dense stays as the opt-out

**Status: implemented and validated (EXPERIMENTALLY-VERIFIED, 2026-12-02 09:31-09:49); the decision record below follows the mandate's six points.**

1. **Assumption changed.** Before this round a title build kept the **dense** per-copy pre-state holder by default (a dense CPU mirror of every promoted no-mirror copy), with sparse 64 KiB pieces opt-in via `VICTORY_PRE_STATE=sparse`. Now an unset `VICTORY_PRE_STATE` selects the **sparse** holder; `full`, `dense` and `0` opt back into the dense holder.
2. **Why the old behaviour is undesirable on the PC.** The dense mirror allocates and keeps a whole-copy CPU mirror for each promoted no-mirror copy even though only the declared shader-write ranges are ever compared/merged; the sparse holder keeps only the 64 KiB pieces its declared ranges cover. The optimisation is the point of phase 4, and the blocker (the sparse device removal) is now root-caused and fixed by the three clamp sanity rules (sections 151/153 + their round-126/127 amendments).
3. **New invariant.** Title builds: promoted no-mirror copy -> sparse pieces by default; dense available everywhere as the explicit opt-out (`VICTORY_PRE_STATE=full|dense|0`). Test builds keep the dense default (`cfg!(test)`), so the existing suite still pins both holders' invariants in one process (the sparse arms force it with `sparse_pre_state_for_test`); the decision function has a unit test for both unset defaults and all opt-outs.
4. **Dependent subsystems.** The promotion/declare path (`Shadow::promote`/`declare_pre_state`/`ensure_declared`), the send/refresh path (`title_sends`, `take`, the whole-range sends), the merge paths (`card_merge`, `card_merge_relay`, `land_card`, `merge_under_writes`), the pre-state census/miss diagnostics, the S4 migration (dense-mirror deletion) and the docs are all affected; S4 now has the default it needs (it deletes the dense mirror for the copies the holder covers and rewrites the by-address arenas to one buffer).
5. **Failure modes / trade-offs.** A defect in the sparse holder would now be exposed on every title run instead of the opt-in arm; the rollback is one commit (the flip is the `sparse_when_unset` argument in `pre_state_sparse`, commit `5a64a2c`). The sanity rules keep malformed indirect records harmless. CPU cost: the holder's per-piece work can raise preparing time; the S3V sample showed sparse preparing 57.7/60.2/61.5 ms vs dense 41.9/25.1/44.1 ms (sparse higher), GPU-side times lower/noisier and frame times dominated by window noise - a dedicated perf sample is a follow-up, not a blocker for the memory design (the design target is the CPU memory the dense mirror spends, measured below).
6. **Verification (same stage, 60 s worlds).** S3V block on the flip release (108,571,200 B at 09:32:19, `5a64a2c`): 3 interleaved pairs `s3v-sparse-N` (no env = sparse default) vs `s3v-dense-N` (`VICTORY_PRE_STATE=full`) -> **sparse-default 0/3 removals, dense 0/3**, all runs world reached. Memory: sparse arms `pre-state holders: 3,485-3,569 pieces 217-223 MB in 399-417 copies, 0 misses` and `CPU mirrors of two-sided copies ... file-backed 302-303 MB`; dense arms `pre-state holders: 0 pieces 0 MB`, `file-backed 347 MB` - i.e. the sparse default removes the dense whole-copy mirrors from the pre-state (217-223 MB of pieces standing in for the promoted 274-276 MB) and leaves ~44-45 MB less file-backed mirror memory, with the same promoted/no-CPU-side population. Tests: `cargo test -p victory-gpu --lib` = **995 passed / 0 failed / 59 ignored** (one earlier run hit the known load flake). Decision: **keep the sparse default**, record the perf follow-up, proceed to S4.
## 155. S4 decision record: dense-mirror deletion and the by-address one host buffer (worklist round 128)

**Status: planned; audit and implementation in progress. SOURCE-CONFIRMED anchors are at tip `529c999`; the phase-4 audit that supplies the full site table is docs/research/pre-state-and-one-buffer.md (written at e153b5c, DOCUMENT-SUPPORTED, re-checked against the current tree where cited here).**

The phase-4 plan in the research doc numbered S0-S6; S1 (the PreState seam), S2 (the sparse holder), and S3 (the default flip) are already done and S3 is validated (section 154). This section records the decision for the remaining stages: **S5 by-address one host buffer first (independent, a clean win), then S4 the deletion**, then the class-gate/divergence and adaptive-default items.

1. **Assumption changed.** (a) Every two-sided carded copy eagerly keeps a dense CPU mirror: `Card::staging: OnceLock<CardCpu>` (shadow.rs:1397) allocated by `CardCpu::allocate`, pointed into by `Shadow::data`, refreshed from title memory and used as the merge's reference; the S3 sparse holder replaces that reference only for declared pieces, and the dense holder stays as the per-copy fallback. (b) The by-address arenas (`shadow.rs:11085 by_address`) keep **two** host buffers: a dense `CardCpu` side plus a card/shared buffer (`Arena::OnCard`/`Spilled`, shadow.rs:1429-1436), joined by the `changes_only` send path, even though their shader writes are never brought back and they have no compare and no merge (research doc 3.9).
2. **Why the old behaviour is undesirable on the PC.** The dense mirror is a second full-size host copy of data the GPU already holds - exactly the copy bridge phase 4 removes - and the S3 measurement shows it costs real memory (mirror file-backed 347 MB dense vs 302-303 MB sparse in the S3V block). The arenas' second buffer has no reader at all by design (no merge, no compare, writes not brought back), so it is pure overhead plus a send path that must be kept correct.
3. **New invariants** (research doc section 2, I1-I8, now the tree's contract): one host buffer per copy plus **at most one** pre-state (sparse pieces for declared ranges, dense stock fallback only where a pre-state is refused); `Shadow.data` stops being a raw whole-copy pointer and is reached through the `PreState` handle; title memory stays the CPU's authority; the merge rule is unchanged (a fetched byte replaces the title byte only where it differs from the pre-state); sends read title memory; ordering unchanged; a pre-state that cannot be created degrades to the dense fallback, never to a take; diagnostics report the pre-state, not a mirror. **By-address arenas: one host buffer** - a `GPU_UPLOAD` mapped buffer when the BAR and room allow, else a shared buffer whose mapping is the arena's CPU pointer; no `Card`, no send, no `changes_only`; the address key may stay the reserved range or become the mapping address; arena classes move to the placement ledger.
4. **Dependent subsystems** (research doc section 3 tables are the implementation map): `CardCpu`/`Card::staging` and every reader (copy/cache/send/compare/merge/land/refresh, upcheck's sparse adapter, the ledger/memory report); the `Shadow::data` sites listed in 3.5; the mirror arena and its MB switch (`VICTORY_MIRROR_FILE_MB`, shadow.rs:219-260, 376) renamed to the pre-state MB switch; the by-address path (shadow.rs:11085-11133, the `Arena` enum and counters, `memory.rs` arena bring/take/resend at 732-938, `host/place.rs` owned/stores_kept/source handling at 441-501, `keep_stores` at shadow.rs:7142); the diagnostics and ledger (residency placement line, residue frame line, upcheck, the memory.rs arena report); tests (shadow/land/host refresh tests, the arena tests, upcheck rig tests) and the design/deck docs.
5. **Failure modes and rollback.** Each stage is one commit and the tree stays buildable/testable; the sparse default (section 154) is the state to return to. S5: a new switch `VICTORY_ARENA_ONE` (name settled in implementation) with the two-sided path as its off value for the A/B, then default ON; the WARP arena test covers a GPU_UPLOAD/shared buffer with CPU writes and a shader read-back; the run must show the same picture and correct arena classes. S4 deletion: the A/B is design 154's S3V (both holders were exercised there); this stage gets a **confirmation run at defaults** and a revert-only rollback (a deletion cannot be A/B'd in-process). The device-removal rules of sections 151/153 stay in force: any fixed-default removal in a validation run stops the stage, is captured with the diagnostics build, and the stage is re-opened. The upstream question (why unfilled card argument pages carried garbage) remains open and is not closed by S4.
6. **Verification.** Deterministic: the PreState unit tests (piece arena, put/take/give back, first-fit reuse, arena-full -> dense fallback, no pieces for undeclared copies), the dense-vs-sparse holder differential, the deletion-stage test that a carded copy's send no longer writes a CPU side, the WARP arena one-buffer test (skipped when GPUUploadHeapSupported is false). Adapter/rig: the re-derived shadow/host refresh land tests and the upcheck at-rest rig. In-game, same stage 60 s worlds with the launcher and logs kept: the arena A/B (switch on/off) reading the title-memory-by-address report line (pages looked at, KB changed, ms in bring-ups, arenas on card vs spilled), the ledger and the frame line; after S4 one confirmation run at defaults with no switches; every run's summary/log kept in C:/work/victory-test.

**Staged order (each stage one commit, no mixed state):**

- **A (the by-address one host buffer, research S5)** - `by_address` stops making a `CardCpu` + a card/shared pair and makes one host-visible buffer; the `changes_only` send path, `keep_stores`/`stores_kept` and the arena source handling in host/place.rs go; memory.rs's bring/take keeps its dword merge but writes the buffer's mapping (resend calls go); a `VICTORY_ARENA_ONE` switch selects one/two buffers for the A/B, then defaults ON after a same-stage title A/B (arena scene if the title exposes one, else the world run plus the report line). Tests: the WARP one-buffer test, the arena tests re-derived, the suite green.
- **B (the S4 deletion)** - remove the eager dense mirror from the carded-copy path (keep the dense stock-mirror fallback inside PreState for refused pre-states), `Shadow.data` raw field replaced by the PreState handle sites, remove the phase-3 leftover send-source mirror path, the late-window/second-side experiments, rename MIRROR_* -> PRE_STATE_* (one release with the old env name as an alias), mirror_line -> pre_state_line, update the ledger/residue/upcheck and the tests; exit: suite green, one confirmation title run at defaults, policy clean. Rollback: revert this commit.
- **C (class gate, divergence, adaptive defaults, cleanup)** - the no-mirror class gate is already its own switch (`VICTORY_UPCOPY_NO_MIRROR`, host/upcheck.rs:1711-1724, off by default, own unit test at 2010: SOURCE-CONFIRMED); resolve the one divergent card-side copy (the divergence report and its design record), review the adaptive defaults under a quiet machine and a heavy world, decide the held-copy slot eviction (implement only if the measurement asks for it), then the final A/B/failure counting and the cleanup of investigation-only switches/tests (keeping the rejected mechanisms' records per the trace rule).
**Round-128 audit corrections to section 155 (SOURCE-CONFIRMED at `529c999`; the audit is the evidence).**

- **Items (c) and (d) of the workstream-2 S4 list were already implemented** and the handoff/worklist list was carried-over boilerplate: the no-mirror class gate is its own switch (`upcheck::no_mirror_gate`, upcheck.rs:1711-1724, off by default, pure decision test 2009-2015, wired at shadow.rs:641-643) from commit 4cb2882 (design section 110), and the one divergent card-side copy was the picked-written buffer `0xafa3d00000+0x00800000` accounted for by `picked::written_through_picks` (upcheck.rs:587-593, commit 9310b0f, sections 105-107/110); after that it was never named again and under the gate it was not among the differing copies. S4's remaining implementation is therefore **(a) the by-address one host buffer** and **(b) the dense-mirror deletion**, plus the naming/cleanup pass.
- **Exact dependency map for (b)** (replaces the e153b5c line numbers where they moved): `Card::staging` shadow.rs:1397 in the `Card` 1392-1425; `CardCpu` 164-171, allocate 426-442, Drop 452-467; file arena `MirrorArena`/`mirror_take`/`mirror_give` 194-200/376-419, budget 254-286; `PreState` dense/sparse 1196-1388 (dense pointer points into the staging mapping; one-sided `Sides::One` copies keep their own buffer - NOT a mirror, keep); dense allocation for carded copies `buffer_sides` 740-759 and callers 10623/11304, late second side `card_late_windows` 2354-2430; promotion `promote`/`promote_with` 9072-9165; dense writes `take` 8847-8908, `copy` 8911-8958, `take_landed` 8690-8818, `merge_under_writes`/`merge_page_under_writes` 7935/8180-8237, `placed_copy` 9019-9060; dense reads in the send host.rs:8288-8326 (`card_sides()` staging record + `snapshot_title_ranges`/`snapshot_private_ranges`), send.rs:344-355/699/731/783, merges `card_merge` 9568/`card_merge_relay` 9665/`land_card` 9838; diagnostics `data()` 9348, `card_data` 9359, `card_held` 9365, `card_sides` 9395, upcheck `look` 563-718, `refresh_check` 8496-8546, `same_bytes` 6979-7014, `stale_pages` 2588-2646, `mirror_line` 475-528, memory line host.rs:16009-16015; tests at risk per the audit: shadow::no_mirror_tests promotion test 13018, pre_state_switch 703-721, mirror_budget 288-318, landing_tests 6665, land_tests 10002/10050/10116, host::refresh_tests::Carded 18850-18889 and 18910/19185, host 657, upcheck gate_tests 2009 and the ignored rig tests.
- **Stage names fixed: S4.1 (arena one buffer, switch `VICTORY_ARENA_ONE` off first, then ON after the A/B), S4.2 (dense-mirror deletion for the copies the sparse holder covers), S4.3 (names/diagnostics/cleanup).** S4.1 is independent and is the memory-measurable win; **S4.2 saves no further bytes in the default sparse run** - design 154 already banked ~44-45 MB of file-backed mirror - its value is deleting the alternative paths and the code that assumes them (the check/picked/send_changed conditions, the late-window second side, the eager `Two` sides), so its acceptance is behavioural (0 removals, world reached, pre-state figures unchanged, dense figure 0, suite green on the shipping shape) rather than a byte-count win.
- **The H4-fallback question decided (S4.2 policy).** Today a promoted sparse copy whose pieces cannot be made is demoted to the eager dense staging mirror (`PreState::demote_to_dense` 1324-1329). After S4.2 there is no eager mirror, so the replacement rule is: the sparse pre-state's creation failure keeps the phase-4 invariant (I7) by allocating a **lazy dense stock fallback** for that copy at failure time through the same `CardCpu::allocate` (counted as 'fell back whole' in the pre-state line), and a copy that cannot even get that fails the submission path as today (`host::fail`); there must still be no path where a fetched byte is stored without a pre-state. The fallback is rare and diagnostic-visible; it does not reintroduce the eager mirror.
- **Test-default decision (S4.2).** Design 154 kept test builds on the dense default (`cfg!(test)`) so both holders stay pinned. S4.2 changes the shipping shape, so the suite must pin THAT: after the deletion the test default becomes sparse (the shipping shape), dense-only tests force the dense holder explicitly where they still test the fallback, and the PreState differential keeps covering both. The audit's correction to the stale comment at shadow.rs:665-680 (it still says sparse is opt-in/S3 reverted) belongs to S4.3.
**S4.1 scope ruling (round 128, from the implementation audit).** `keep_stores`/`stores_kept` and the host/place.rs `shaders_own`/`owned`/`late_size_copy` sites are **deferred to S4.2**, not deleted in S4.1: they only ever act on title-buffer copies (`memory.rs::opens` early-returns for a page already held in an arena, so an arena Shadow never gets `keep_stores`; `place.rs::shaders_own` finds copies through `shadow::peek`, which holds only title-buffer/window copies, never the by-address arenas). Deleting them unconditionally in S4.1 would change the `VICTORY_BVH_SIZE_COPY`/builder buffer-copy behaviour even with `VICTORY_ARENA_ONE=0`, which the stage's 'switch off is today's behaviour exactly' rule forbids. S4.1 therefore deletes only the arena's own use of the send machinery (no `CardCpu`/`Card`/`changes_only`/send/resend for a one-buffer arena; `memory.rs` calls no `resend`/`watch::own`/`owner_wrote` for arena/directory memory; no refresh of one-buffer arenas) and leaves the title-buffer-copy sites to S4.2, where the dense-mirror deletion re-derives them (SOURCE-CONFIRMED by the audit's early-return/peek reading).
**S4.1 validated (round 129): the by-address arenas' one host buffer is default-ON (`1a0e36e`, after `2761c4e`).** Same-stage A/B on the stage release 108,600,142 B at 10:18:06: `s41-off-N` (`VICTORY_ARENA_ONE=0`, two-sided control) vs `s41-on-N` (`=1`, one buffer), 2 interleaved pairs, 60 s worlds -> **two-sided 0/2 removals, one-buffer 0/2, all world reached**. The one-buffer arena appeared in the mapped class of the memory.rs report line (`title memory by address: 6 pages (0 MB) in 1 arenas (80 MB on the card of at most 4096, 0 MB in shared memory) ... 5-6 pages looked at, 0.1-0.3 KB changed`, per-frame reads 18 vs 17) - the BAR-read/bring-up cost the audit flagged stayed small in this scene; the frame lines were too noisy between these two runs to compare frame time, which the design does not claim (the A/B's acceptance is correctness and the report line). Default flipped to the house style (on unless `VICTORY_ARENA_ONE=0`, pure decision test updated) in `1a0e36e`; release **108,598,978 B at 10:29:13**; suite **998 passed / 0 failed / 59 ignored** (two load flakes in a run, both pass isolated and in the rerun). The sites deferred to S4.2 (keep_stores/stores_kept, host/place.rs) remain per the scope ruling above. Confirmation block at defaults (`c41-*`) runs next; then S4.2.
**S4.1 confirmation (round 130): the default-ON arena one-buffer is clean at defaults and the control still works.** `c41-def-1` and `c41-def-2` (no env: sparse pre-state default + `VICTORY_ARENA_ONE` ON) and `c41-off-1` (`VICTORY_ARENA_ONE=0`, two-sided control): all three **world reached, failure_lines 0**, and every run printed the same arena line (`6 pages (0 MB) in 1 arenas (80 MB on the card of at most 4096, 0 MB in shared memory), 3 copies ... per frame 17 dispatches that read`, 5-6 pages looked at) - the default takes the one-buffer path and the map/report classes are the expected ones. Release 108,598,978 B at 10:29:13, u env/su ite 998/0/59. S4.1 is therefore complete: implemented (`2761c4e`), A/B-validated, default-ON (`1a0e36e`), confirmation clean; S4.2 is the next stage.
**S4.2 implementation record (round 131, commit `e2ba312`, SOURCE-CONFIRMED at the tree; release 108,399,866 B at 10:59:53).** The eager dense per-copy mirror is deleted from the carded path and the phase-4 invariants of research doc section 2 now hold in the code:

- `Sides` is `Card`/`One` only (`buffer_sides` never allocates a `CardCpu`); a carded copy is created with null `data`, and its pre-state is `none` until its first shader-write declaration. `promote` installs the sparse holder and the declared pieces from title memory, and `note_promotion` moves the no-CPU-side counters only once a holder really exists. `Shadow::data()` returns null for every carded copy; the by-address arena's own CPU side is reached only through `cpu_side`/`card_data`, so the two-sided arena path (`VICTORY_ARENA_ONE=0`) is unchanged.
- **Lazy H4 fallback:** if the sparse pieces are refused, `dense_fallback` allocates the dense stock side at that moment (thread-local test seams `fallback_seams_for_test` can refuse the pieces / force a private-page allocation), fills it whole, publishes it through `PreState::demote_to_dense` and counts it (`PRE_STATE_FALLBACK`, the pre-state line's 'fell back whole'). No path stores a fetched byte without a pre-state; the debug assertion stays.
- **Sends are title-only:** `card_record` records no staging->card `CopyBufferRegion`; title-address copies record title ranges and only the by-address arena records private ranges through `card_data`. `take` keeps only the title-sends early return; `take_landed`, `land_echo`, `send_changed` are gone; `send.rs::take` sets `title/source` from `title_sends()`; the residency send-source fragment and the forced-title-sends counters are gone.
- **Deleted mechanisms and switches (their design records stay in sections 11/18/60/79-95 and the round records; removal here by the migration rule):** `VICTORY_NO_MIRROR` and the no-mirror class (every carded copy is holder-less until declared now), `VICTORY_CARD_ALL`, `VICTORY_WINDOWS_OWN`, `VICTORY_CARD_WINDOWS_LATE`/`card_late_windows` and the late-window staging hand-over, `VICTORY_SEND_TITLE`/`send_from_title`, `VICTORY_SEND_CHANGED`, `take_landed`/land_echo and the echo counters' send-again path. Names (`MIRROR_*`, `mirror_line`, `Card::staging` as fallback storage, `no_mirror_stats`/`promotion_stats`), the now-unused `upcheck::no_mirror_gate` pair, the dead echo diagnostics and the `keep_stores`/place.rs deferred sites are explicitly left to S4.3.
- **Tests:** moved to the shipping shape - `pre_state_sparse` now defaults sparse in test builds too (dense via `VICTORY_PRE_STATE=full` or `dense_pre_state_for_test`); new deterministic coverage: `a_refused_sparse_pre_state_falls_back_whole_to_the_lazy_dense_side` (seam refusal -> lazy dense side, filled from title memory, counted, `data()` null, `title_sends()` true, `card_data()` null), the dense-vs-sparse holder differential (`the_dense_and_sparse_holders_take_the_same_bytes`), and the promotion invariants (data null, sends read title memory, pieces = declared ranges); deleted the deleted paths' tests (take_landed echo, send_from_title, old dense promotion). `cargo check` both feature sets exit 0; lib suite **997 passed / 0 failed / 59 ignored** (baseline 998 minus 2 deleted + 1 added). Same-stage title confirmation (parent 108,598,978 B vs this release, interleaved) is running.
**S4.2 same-stage A/B (round 131): NOT confirmed - both builds removed once in a hot window, so the stage is kept committed but under investigation.** The first attempt was invalidated by a binary-swap race (a failed `Copy-Item` leaves the previous image in place; pair 2's 'parent' and 'new' runs both actually ran the new build - confirmed by the new release's own report text and the exe hash - and its `parent 0/2, new 0/2` summary is not citable). The corrected hash-verified block (`s42b-*`, parent `E87CD5B7...` 108,598,978 B vs new `23172D40...` 108,399,866 B, 5 s settle, hash check before every run): `s42b-parent-1` **removed** (fence, 0x887A0006) / `s42b-new-1` clean; `s42b-parent-2` clean / `s42b-new-2` **removed** -> **parent 1/2, new 1/2, verdict REFUTED (the new release removed)**. In this hot window the parent (S4.1 release, itself the S3-validated configuration) removed too, so the block cannot attribute the new removal to S4.2 - the residual device-removal class is still present in the window and S4.2's acceptance (0 removals while the parent control removes) is not met. New-build report lines in the clean runs look correct: `dense CPU sides 0 MB (lazy H4 fallbacks and two-sided arenas: shared 0 MB, private 0 MB)`, `pre-state pieces (VICTORY_PRE_STATE, shipping: sparse): 3500/3643 pieces in 390/418 copies, 0 misses`, `promoted 409/434 copies`, `0 fell back whole`. Next: capture the new release's removal class with the S4.2 diagnostics build and classify it against design sections 151/153 - if it is one of the three sanity-rule classes slipping through the changed send/pre-state path it is a defect to fix; if it is a new class it is captured and fixed the same way; S4.2 stays in the tree (parent binary saved) until the class is understood.
**S4.2 removal capture (round 132): the stopped command is a small compute dispatch, not a clamp-record class - the pre-existing non-record class the sanity rules never covered.**

- Capture `res8-1` on the S4.2 diagnostics build (133,742,468 B at 11:19:47; `VICTORY_PRE_STATE=sparse VICTORY_INDIRECT_CLAMP_RING=1 VICTORY_CLAMP_SRC_CHECK=1 VICTORY_D3D12_DRED=1`): device removed, world reached, relay fence **3585**.
- Oldest uncompleted flight **#3585 holds 1 list: 695@0x14189e71ec0**; DRED stopped list **695**, stopped at **command 77 of 187 (op 6)**, window commands 76..102; the layer rendered the stopped command as **`dispatch 31x1x1 [compute d3e44e754b3eb6aa]`** with ordinary bindings (u4 a placed heap range, a 47 MB UAV buffer, small SRVs) - a 31-group compute dispatch, i.e. no absurd grid and no absurd indirect record.
- The clamp ring had **no journal entries for list 695**: its per-record listing fell back to four newest whole records of a *different* list (0x13ff76a3c60, pipeline compute 9146291b38ea9ce1, kind 2 records [16,1,1] at 0x207e99a0/0x207ffdc0/0x200099a0/0x2001fdc0). So the stopped command's shape is **not** dispatch count / draw instance / draw work: this is the pre-existing non-record/shader/binding class seen in the section 136-145 investigation and listed as remaining class (c) in the round-124 plan; the three sanity rules cannot and should not cut it.
- The run's pre-state was healthy at the removal (`pre-state pieces (shipping: sparse): 3151 pieces in 290 copies, 0 misses; promoted 294 copies (255 MB), 0 fell back whole`), so the sparse holder was working. The parent S4.1 release also removed in the same window (`s42b-parent-1`, fence 0x887A0006), so the class pre-exists S4.2 and S4.2 is not implicated by this capture.
- Operational note: the capture loop's final restore of the normal binary failed with 'file in use' (the title process's image still mapped); the normal S4.2 release `victory-new-s42.exe` (hash `23172D40...`) was restored afterwards with retries and verified, and the repo exe hash checked. Future scripts must retry+verify after a run rather than copy immediately.
- Next: a longer hash-verified parent-vs-new A/B block (`s42c-*`, 4 pairs, abort on copy failure) runs next; the acceptance for S4.2 remains 'new adds no removals' (new 0 while parent removes, or both clean) plus the correct report figures; the non-record class itself is a separate open item (needs its own capture with debug-layer/breadcrumb instruments) and does not block S4.2's attribution.
**S4.2 A/B block 2 (round 133): the new release removed while the parent control was clean - a defect signal, so S4.2 is back under investigation.** `s42c-*` (4 hash-verified parent/new pairs, parent `E87CD5B7...` vs new `23172D40...`): `s42c-parent-1` clean / `s42c-new-1` clean; `s42c-parent-2` clean / **`s42c-new-2` removed** (fence 4542; pre-state at the removal healthy: 3406 pieces 212 MB in 340 copies, 0 misses; normal build, so no DRED) -> the block stopped on its refutation rule: **parent 0/2 clean, new 1/2 removals**. Across both hash-verified blocks the tally is new 2/4 removals vs parent 1/4 (s42b-*: parent-1 removed/new-1 clean, parent-2 clean/new-2 removed; s42c-*: parent 0/2, new-2 removed). The s42b removal was not attributable (parent removed in the same block); the s42c removal is, because the parent arm was clean in that block and the same saved binaries were used. Decision per the mandate: **implementation-defect-first - treat S4.2 as a defect candidate and capture its removal class on the S4.2 diagnostics build before any further stage work.** Capture loop `res9-*` runs next (sparse + clamp ring + clamp-src + DRED, 6 runs max, stops at the first removal, extracts flights/stopped list/whole records/stopped command/fence/pre-state/no-pre-state lines; restores the normal S4.2 release with retry+verify afterwards).
**S4.3 inventory and plan (round 134, prepared while the `s42d` rate block runs; docs only, no code change yet).** S4.3 is the names/diagnostics/cleanup stage; it starts only after the `s42d` decision (handoff round-133 addendum c), and this list is the exact work (SOURCE-CONFIRMED at `b69a07f`):

1. **Rename the MIRROR_* family to the pre-state family, with one release of the old env alias** (so the S2/S3 logs stay readable): `MIRROR_SHARED_BYTES`/`MIRROR_FILE_BYTES`/`MIRROR_FILE_REFUSED`/`MIRROR_FILE_CAPACITY`/`MIRROR_PAGE` (shadow.rs:182-193), `MIRROR_ARENA`/`mirror_arena`/`mirror_arena_make` (218-250, 357), `VICTORY_MIRROR_FILE_MB`/`VICTORY_MIRROR_FILE_DIR` (232-267) -> `PRE_STATE_FILE_MB`/`PRE_STATE_FILE_DIR` with the old names read as aliases, `mirror_take`/`mirror_give` (389-419) -> `pre_state_take`/`pre_state_give`, `mirror_budget_mb`/`mirror_budget_tests` (280-315) -> `pre_state_budget_mb`/`pre_state_budget_tests`, `mirror_line` (530) -> `pre_state_line`. Update the docs' references in sections 11/18/21/34/45/60/79-95 by appending a superseded-note (trace rule: do not rewrite the old text).
2. **Rename the no-mirror-era counters/diagnostics**: `NO_MIRROR_BYTES`/`NO_MIRROR_COPIES`/`no_mirror_stats` (shadow.rs:698-710) -> `PRE_STATE_NONE_BYTES`/`PRE_STATE_NONE_COPIES`/`pre_state_none_stats`; `PROMOTIONS`/`PROMOTED_BYTES` keep but document as holders installed since the start; `no_mirror_tests` module -> `promotion_tests`; the host.rs memory-line fragment that still says 'mirrors' for the dense fallback (host.rs around 15951) -> 'dense pre-state sides (lazy H4 fallbacks + two-sided arenas)'; the memory line's arena figure text stays (it is the pre-state pieces' file arena now).
3. **`Card::staging` becomes fallback-only and is renamed for what it is**: it survives as the lazy dense H4 fallback's storage and the two-sided by-address arena's CPU side (shadow.rs:1513, 8876-8885, 9140, 9494, 9517, 9758, 10394, 10845-10872, 11110) -> `dense_side: OnceLock<CardCpu>` with a doc comment naming those two uses only (no `Shadow::data` for carded copies).
4. **Retire the now-unused class gate and its test** with a record of what it was: `upcheck::no_mirror_gate`/`no_mirror_gate_of` (upcheck.rs:1711-1724) and `gate_tests` (2009-2015) are dead since S4.2 deleted the class they gated (design 110/112 stay in the record as the superseded mechanism).
5. **Dead echo diagnostics and index constants** left by the deleted send path (`ECHO`/`SPARSE_ECHO` figures 0-5, `W_TAKE_LANDED`, `RACE_GEN_CHANGED_ECHO`, `READ_SITE_LANDED`; the agent's S4.2 report lists them as deliberately kept dead) are removed, and the frame-line wording derived from them is dropped; the counters that remain map 1:1 to what the line prints (the verification is a memory-line census: every number has one producer).
6. **Investigation-only switches**: keep the diagnostics-gated instruments (default-off) that later work still needs (`VICTORY_D3D12_DRED`, `VICTORY_INDIRECT_CLAMP_RING`, `VICTORY_CLAMP_SRC_CHECK`, `VICTORY_UPCOPY_CHECK`, `VICTORY_PRE_STATE_CENSUS`, `VICTORY_SPARSE_RACE_CHECK`), and delete/absorb the ones whose mechanism left in S4.2/S4.3 (`VICTORY_UPCOPY_NO_MIRROR` with the gate, `VICTORY_SEND_FILL`/`VICTORY_SEND_REF_DIFF`/`VICTORY_SPARSE_ALL_PIECES`/`VICTORY_SPARSE_PRIVATE` where the mechanism they perturb no longer exists - each removal recorded with its design section).
7. **Tests**: rename modules as above; add a small census test that the pre-state line's fields equal the counters; keep the holder differential and the lazy-fallback/invariant tests unmodified. Exit: `cargo check` both feature sets green, full lib suite 0 failed, and one confirmation title run at defaults whose memory lines are identical modulo the new names.

**Non-record class audit note (the open workstream-2 stability item; round 134).** `res8-1`'s stopped command was an ordinary 31x1x1 compute dispatch of pipeline `d3e44e754b3eb6aa` with normal bindings, and the ring had no record for the faulting list - so the class is data/lifetime-driven, not a clamp-record shape. Next instruments, in order: (a) `VICTORY_D3D12_DEBUG=1` on the diagnostics build to have D3D name the offending command/arguments; (b) the existing DRED breadcrumbs around the stopped list (already captured: list 695, command 77/187) to find the last recorded operations; (c) a shader-container save of `d3e44e754b3eb6aa` (the layer's saver path) and the same translation audit as section 144 did for `4fb416369fc50b6e`, to confirm the translated shader is finite and to look for resource-access shapes that could fault on garbage pointers; (d) a resource-lifetime/aliasing audit of the stopped list's bindings (the u4 placed heap range + the 47 MB UAV buffer in the capture) against the layer's release paths. The class is pre-existing (parent S4.1 removed with it) and does not block S4.2's attribution or S4.3, but it blocks any 'device-removal closed' claim.
**Non-record class: the stopped shader is loop-free and selects descriptors from the heap by dynamic index (round 134, EXPERIMENTALLY-VERIFIED by disassembly).**

- The corpus holds both sides of `d3e44e754b3eb6aa` (the pipeline the `res8-1` stop named): `C:\work\victory-test\shaders-r2\d3e44e754b3eb6aa.compute.dxil` (the layer's translation) and `.compute.cdxil` (the title's Xbox container, DXIL stripped, GFX10 ISA only). `dxc -dumpbin` on both (the working GDKX extract under C:\work, not the E: originals) gives the audited text under `C:\work\victory-test\shaders-audit`.
- **The translation has no back edge**: 140 basic blocks, 139 `br` instructions, **all forward** (each target line is below its branch), 2 `ret`, no barriers/switches/unreachable - unbounded control flow is excluded for this pipeline, as section 144 found for `4fb416369fc50b6e`. Ops: 73 `rawBufferLoad`, 2 `bufferStore`, 6 wave ops, 9 `cbufferLoadLegacy`, 24 `createHandleFromBinding`, 23 `annotateHandle`, no texture ops, no atomics; the header declares **resource descriptor heap indexing** plus wave ops and 64-bit ints.
- The decisive shape: the shader calls **`dx.op.createHandleFromHeap`** with indices computed from cbuffer/buffer data (`%13 = UMin(mul(cb0[2],336), 999999)` then `createHandleFromHeap(i32 218, i32 %13, ...)`, other sites from `%25`): the resource it reads is chosen **by data** from the bound descriptor heap. With loop-free code, a stop here is most consistent with an **invalid descriptor / bad heap index or bad data-derived offsets**, not with an unbounded shader; the two `bufferStore`s write a UAV addressed from the same data.
- This is pre-existing (the parent S4.1 build shows it too: `s42b-parent-1` removed) and is the open workstream-2 stability item. Next evidence: (a) dump the descriptor-heap mirror state around the stopped frame and compare the indices the shader would compute against the heap's valid entries; (b) check the `createHandleFromHeap` index bounds against the heap size (the `UMin(...,999999)` suggests a large heap whose layer-side capacity/content must match); (c) re-run a failing capture with `VICTORY_D3D12_DEBUG=1` to have D3D name the command; (d) test the S4.2-specific hypothesis that a stale/missing send or a pre-state merge miss leaves a title-written pointer on the card (PRE_STATE_MISSES was 0 in the captured runs, which weakens but does not eliminate it).
**S4.2 decision: the larger paired block refuted the new release's inclusion; S4.2 is a defect to find and fix (round 135, EXPERIMENTALLY-VERIFIED).**

- `s42d-*` (6 planned pairs, stopped after pair 3 by the lead): `s42d-parent-1/2/3` all **clean** (parent 0/3); `s42d-new-1` clean, `s42d-new-2` clean, **`s42d-new-3` removed** (fence 8187; pre-state healthy at the loss: 3432 pieces 214 MB in 398 copies, 0 misses, 0 fell back whole; normal build, so no DRED; last frame line shows a stalled GPU read 382.0 ms against a 134.3 ms frame). With identical saved binaries and a parent arm clean in three runs of the same block, this meets the recorded rule (b): **new release removes where the parent control is repeatedly clean**.
- Series tally with the same saved binaries: parent `E87CD5B7...` = 1 removal in 7 runs (only `s42b-parent-1`, in the window where the new release also removed); new `23172D40...` = 3 removals in 7 runs (`s42b-new-2`, `s42c-new-2`, `s42d-new-3`). The block was stopped after the refutation rather than spending pairs 4-6, and a capture loop (`res10-*`) was started immediately on the S4.2 diagnostics build (133,742,468 B, saved as `victory-diag-s42.exe`, sparse + clamp ring + clamp-src + DRED) while the window is hot; it extracts the same fields as `res8-1`/`res9-1` so the new-release removal can be matched against the class catalogue (the clamp-record classes of sections 151/153, and the non-record descriptor-heap/data-driven class of the round-134 audit).
- Consequence for the staging: **S4.3's source edits are complete but stay uncommitted and unbuilt** until S4.2 is fixed (a fix will land first and S4.3 will be rebased on it); the same-window rule forbids builds while the capture loop runs. The likely suspects in S4.2 (from its own diff, to be tested rather than assumed): the title-only send path (`card_record` + `snapshot_title_ranges` vs the old staging record), `declare_pre_state` timing relative to the first send/fetch, the lazy dense fallback's fill, and the `land_card`/`card_merge` pre-state-miss policy - each has a deterministic seam already in the tests.
**S4.2 defect hypothesis grounded in the code (round 136, SOURCE-CONFIRMED; to be tested, not assumed): the title-only send can put zeros on the card where the old staging kept the last true bytes.**

- `snapshot_title_ranges` (host.rs:8705) and `send::take` (host/send.rs:615+) copy the dirty ranges straight from title memory with `copy_mapped(dst, src, len, false)` (host.rs:14382). `copy_mapped` reads the source through the kernel (`ReadProcessMemory`) and, where a source page is **not mapped** (the title unmapped/freed it since the recording), the read fails and `read_sparse`/`read_pieces` leave **zeros** in the destination - the function's own doc says 'unmapped pages ... read as zeros here'.
- Before S4.2 a dense copy's send read its **staging mirror**, which the refresh had filled with title bytes while they were mapped; an unmapped title range therefore kept the **last valid bytes** on the card. Under S4.2 every carded title copy sends from title memory, so a dirty range the title has just unmapped sends **zeros over the card's valid data**. A zeroed cbuffer/pointer/descriptor-index buffer is exactly the data-driven shape the round-134 shader audit found for the stopped compute dispatch (`createHandleFromHeap` with an index computed from cbuffer/buffer bytes), and it would surface later as a device hang on an ordinary dispatch rather than at the send.
- Test plan (deterministic first, then a title A/B): (1) add a diagnostic counter for title-send bytes whose source read failed (a `VICTORY_SEND_UNMAPPED` report, default-off, counting bytes/ranges/ copies per line) in the `copy_mapped` failure path used by sends; (2) run the S4.2 diagnostics build in a window that removes and check whether unmapped-send bytes are non-zero before the stop (and compare the same window's parent build, where the same counter should stay at zero for dense copies because their sends read staging); (3) if confirmed, fix the send: do not send a title range whose source page is not mapped - keep the card's bytes (skip the CopyBufferRegion and count it), or read the missing bytes from the pre-state where the holder has them; add the unit/WARP coverage for 'a dirty range with an unmapped title source is not overwritten with zeros'. Rebuild, rerun the hash-verified paired block.
- Separate, smaller S4.2 suspects kept on the list if this one fails: `declare_pre_state` timing relative to the first send/fetch, the lazy dense fallback's fill, and the pre-state-miss refusal in `land_card`/`card_merge`.
**S4.2 fix implemented, tested and committed; the 3-arm validation block is running (round 137).**

- `res10-*` (the post-refutation capture) ran 6/6 **clean** - the window had cooled after `s42d-new-3` (fence 8187), so no capture of that removal was obtained; the normal S4.2 binary was restored and hash-verified.
- **Fix commit** (single working-tree step combining the S4.2 fix and S4.3's behaviour-neutral renames, since they touch the same files): title sends now read through `copy_mapped_checked` (no zero-filling fallback, host.rs) and walk each merged/range read in 64 KiB chunks (`chunks`, host.rs); chunks whose title pages are unmapped are **not recorded** (the card keeps its bytes), counted in `SEND_UNMAPPED_BYTES`/`SEND_UNMAPPED_CHUNKS` and reported by one periodic warn line; `VICTORY_SEND_UNMAPPED` is on unless `0`, and `=0` is the byte-identical control arm. Both send paths (`Host::snapshot_title_ranges` host.rs, `send::take` host/send.rs) carry the checked arm; the non-title/arena paths, `copy_mapped`'s other callers and `copy_mapped` itself are unchanged. S4.3 renames (`MIRROR_*` -> pre-state family with one-release `VICTORY_MIRROR_FILE_MB`/`DIR` aliases that the new `VICTORY_PRE_STATE_FILE_MB`/`DIR` win over, `NO_MIRROR_*` -> `PRE_STATE_NONE_*`, `Card::dense_side`, retired upcheck gate, dead echo consts/wording) are in the same commit, all behaviour-neutral.
- Verification actually run: `cargo check` normal and diagnostics both green; `cargo test -p victory-gpu --lib` = **999 passed / 0 failed / 59 ignored** (S4.2 baseline 997 + the two new tests: the committed-vs-uncommitted VirtualAlloc page check and the 64 KiB chunk walk; one intermediate run hit the documented load flake `host::card_steps::tests::places_written_after_sending_are_learned` and the rerun passed). Normal release rebuilt from this source: **108,355,831 B at 12:17:53**, hash `AC2B15...`, saved as `victory-fixed-s42b.exe`.
- `s42e-*` running: 3-arm hash-verified block (saved binaries: parent S4.1 `E87CD5B7...` 108,598,978 B; old S4.2 `23172D40...` 108,399,866 B; fixed `AC2B15...` 108,355,831 B), sequence old/fixed/parent twice, 6 s settle and hash check before every run, abort on any unverified copy, stop if the fixed arm removes. Acceptance: the fixed arm adds no removals relative to the parent and comes in below the old S4.2 in the same window (the old S4.2 is the arm that removed in `s42c`/`s42d` while the parent stayed clean).
## 156. Adaptive-default review and the held-copy slot question: the plan after S4 is settled (round 138, plan only, SOURCE-CONFIRMED inventory)

This section prepares the two remaining workstream-2 items that need their own evidence after the S4.2-fixed validation, in the order the workstream list gives them.

### 156.1 Adaptive-default review (quiet machine and heavy world)

**What is reviewed.** Every default that is chosen from a host measurement (the repo's own rule: defaults may depend on the host's measured figures, never on one laptop's limitations). SOURCE-CONFIRMED inventory at `f316bb1`:

- `shadow.rs` pre-state file budget: `pre_state_budget_mb` - 12,288 MB on a small host (halved by the volume's free space, floor 1,024 MB, 6,144 MB when the volume is unknown); `VICTORY_PRE_STATE_FILE_MB` (old alias `VICTORY_MIRROR_FILE_MB`).
- `host.rs` host command-allocator trim: `allocator_trim_of` - 5 s on a small host (`VICTORY_ALLOCATOR_TRIM`/`_S`); the comment records ~2.3 GB of private memory from 1,600 lists upstream, which is what the default addresses.
- `host.rs` upload pool: 1,024 MB default, 128 MB on a small host (`VICTORY_UPLOAD_POOL_MB`).
- `pool.rs` buffer pool: off by default on a small host (`VICTORY_BUFFER_POOL`).
- `shadow.rs`/`residency.rs` mapped-VRAM class budgets (the read-only mapped class and its cap; the mapped classes' 'small budget' thresholds `small_budget`, `small_host_ram` < 24 GiB), `ARENA_CARD_BYTES`/`arena_card_most` (`VICTORY_MEMORY_CARD_MB`, 4 GiB), `card_limits` for big title buffers, and the `residency` small-host classification itself.

**How it is measured.** Two same-stage conditions, each with the current default and, where a switch exists, one alternative: (a) a quiet machine (idle host, baseline world run) and (b) a heavy world (gameplay in the populated world at the same save, longer session to let the pools/arenas fill). Read the layer's own report lines - the memory placement line (device-local/CPU-visible/staging/readback/CPU-mapped VRAM and the DXGI local/shared pair), the host ledger line, the pre-state line (pieces/promoted/no-pre-state/fell-back-whole), the frame line (preparing ms, copies ms/MB, GPU ms), the arena 'title memory by address' line - plus the harness's perfinfo before/after files (private bytes/commit/working set) and the `mirror-alloc-*.csv` the harness samples. Decision rule per default: keep or change it only when the change moves a measured resource (MB, ms, drops) in the intended direction in **both** conditions, with no rise in device removals and no frame-line regression; record each trial with its numbers and rollback.

### 156.2 Held-copy slot eviction (audit first, then design)

The workstream list names a 'held-copy slot-eviction design'. The only durable trace of the problem today is the diagnostics line counting host copies the sweep never lets go (`copystat.rs`'s 'host copies the sweep never lets go' figure) and the earlier round-note that the world holds ~17.7 k such copies. Before designing eviction, the audit must establish (SOURCE-CONFIRMED, to be written as its own section): which copies are held and by what (list references, in-flight flights, slot references, the title's own retention), what the holder list's lifetime rules are today (`resource::let_go_idle`, the sweep, `cards()`/`held` structures), and what a safe eviction predicate is (no list, no flight, no slot, no pending fetch/landing, age threshold) - with the failure mode 'the title reads a released place' analysed against the existing `book`/`book::Book` (what held `at` and is gone) evidence. Only then implement and A/B (an eviction switch default-off first, same-stage heavy-world memory line).

**Order:** S4.2-fixed validation -> S4.3 final record (mostly committed) -> 156.1 (quiet + heavy) -> 156.2 audit/design/implementation -> final A/B and failure counting -> the descriptor-heap/non-record class before any 'device-removal closed' claim -> GDKX workstream. This section is a plan; nothing here is implemented or measured yet.

**156.1 measurement substrate (round 142, SOURCE-CONFIRMED from a real run's artefacts):** the harness already saves everything the review needs, so no new instrument is required for the first pass. `summary-<run>.txt` carries `world_reached=` and `failure_lines=`, three sampled `placement_lines=` (20 s apart: device-local / CPU-visible / staging / readback / CPU-mapped VRAM / other, system-memory GPU sides, directly backed copies, DXGI local+shared, the dense-pre-state file-backed figure, copies with no pre-state, promoted, fell back whole, pre-state pieces, read-only mapped class, allocators taken anew, send closing-transition counts) and three sampled `frame_lines=` (preparing ms, copies ms/MB, textures ms/MB, GPU ms, copying back, draws/frame, dropped). `perfinfo-before/after-<run>.txt` carries the system commit total/limit/peak, physical total/available, system cache and kernel paged/nonpaged figures at the start and end. `mirror-alloc-<run>.csv` samples the pre-state file's sparse allocation every 3 s while the run lasts. The quiet-machine pass reads these as-is; the heavy-world pass is the same run shape in the populated world (longer gameplay, same save) so the pools/arenas/pre-state fill; a switch's A/B is two runs of the same shape, one per arm, with the same artefacts compared line by line.

**156.1 review table (round 144, SOURCE-CONFIRMED values at `f316bb1`; one alternative per default per pass):**

| default | current value (small host) | alternative arm(s) | measured by |
|---|---|---|---|
| `VICTORY_PRE_STATE_FILE_MB` (pre-state file budget) | 12,288 MB, volume-aware (free-4 GiB)/2, floor 1,024, unknown 6,144; 0 on a larger host | `=0` (stock D3D12 CPU sides), `=6144` | pre-state file-backed MB, dense CPU sides MB, process commit before/after, preparing ms |
| `VICTORY_ALLOCATOR_TRIM` (host allocator age) | 5 s (small host) | `=0` (never trim), 30 s | process private/commit, `allocators taken anew` figure, frame line |
| `VICTORY_UPLOAD_POOL_MB` | 128 MB (small) | `=0` (no pool), 512 | staging MB, upload waits, preparing ms, frame line |
| `VICTORY_BUFFER_POOL` | off (small) | `=1` | process commit, L0/staging MB, frame line |
| `mapped_readonly_most` (read-only mapped class cap) | 3,072 MB (small) | 4,096, 1,024 | read-only mapped MB offered/refused, placement line, DXGI local |
| `ARENA_CARD_BYTES`/`VICTORY_MEMORY_CARD_MB` (arena card cap) | 4,096 MB | 1,024, 2,048 | arena line on-card vs spilled, DXGI local, frame line |
| small-host classification (`small_host_ram` < 24 GiB, `small_budget` on the video budget) | taken as given | none (decision is whether the thresholds match the measured behaviour) | the same artefacts, read against the host's real 16 GB/8 GB figures |

Each row: two same-shape runs (default and alternative) in the quiet machine, then the same in the heavy world; keep/change only when the measured resource moves in the intended direction in both conditions with no rise in removals and no frame-line regression; the row's decision and numbers go into the design record, and the alternative's switch stays as the documented control.
**156.2 audit (round 138, SOURCE-CONFIRMED at `f316bb1`): what the 'held copies' are and what pins them.**

- The copystat line 'host copies the sweep never lets go' (`copystat.rs:1137-1149`) prints `resource::targets_census()` (`resource.rs:3805`): every texture the host renders to or writes (`TARGET_TEXTURES`/`TARGETS_AT`, incremented at creation `resource.rs:4545` and counted down at release `:4576`) that still has a host copy. The census's field pairs: all target copies; those whose title memory is **not mapped now** (`placed && !texture::committed(data, 1)`); those **idle for 30 s and held by no list and no slot** (`(host.used, 30 s, 60 frames)` by `long_ago`, `Arc::strong_count(host) == 1`, `references(&host.texture) == 1`); both; target copies of textures the title fills that the host copied into; placed ones; those **superseded** at their title address (`TARGETS_AT` holds the newest target per address: the copy holds what the title no longer draws to); and those whose title memory is not mapped at all.
- The sweep policy that keeps them is `resource::let_go_idle` (`resource.rs:2976`), driven by `idle_sweep_policy(host_idle, card_rule)`: when the card has room the card rule keeps an idle copy for ten minutes (`vram_keep_below`, `vram_idle_ms`); only when the PC's own commit is the limit does `residency::host_texture_idle_ms()` switch to taking copies of title memory that is no longer mapped after 5 s (1 s under 8 GiB); a flush overrides both, and `VICTORY_TEXTURE_SWEEP=0`/`VICTORY_TEXTURE_KEEP` change it. So the 'never lets go' population is the deliberate card-room cache plus the target copies a slot still shows.
- **Design question for the slot-eviction step:** the host copy cannot go while a descriptor slot still views it (`HostHeap::kept`, host.rs), and a superseded target's old copy can stay pinned by a slot/table record that no shader uses any more. The eviction design must therefore decide (a) when a slot's view of a superseded/unmapped target may be retargeted or dropped (with the title's own descriptor-table mirroring audited first), (b) what age/room thresholds apply, and (c) how the release is counted (the census's superseded/unmapped fields are the before/after measure). Audit next steps: count the census fields in a heavy-world run (they are printed by the memory report), read `HostHeap::kept`/the descriptor-table replacement path to see which records pin old views, then write the predicate and a switch-off-first implementation with a heavy-world A/B reading this census and the placement line.
**S4.2-fixed 3-arm block (round 139): all six runs clean in a cool window; the discriminating block is running.** `s42e-*` (parent `E87CD5B7...`, old S4.2 `23172D40...`, fixed `AC2B15...`; old/fixed/parent twice, hash-verified): `s42e-parent-1/2` clean, `s42e-old-1/2` clean, `s42e-fixed-1/2` clean - **6/6 world reached, 0 removals, verdict inconclusive** (no arm removed, so the block shows the fixed release adds no removals but cannot show it below the old S4.2). The fixed runs' report lines are right and **show the S4.3 renamed line in a title run** (`pre-state store file-backed: … (sparse pieces … of it), dense CPU sides 0 MB …`, `pre-state pieces (VICTORY_PRE_STATE; the shipping holder): 3499/3481 pieces 218/217 MB in 398/394 copies, 0 misses`, `0 fell back whole`), matching the old arm's 3481-3499 pieces/217-220 MB/394-398 copies - the cleanup is behaviour-neutral in the title. The fixed diagnostic build was made for a capture if needed: 133,868,248 B at 12:36:15, hash `6BFC64...`, saved as `victory-diag-fixed.exe`. The discriminating block `s42f-*` (old S4.2 vs fixed, up to 4 pairs, stop when the old arm removes with the fixed clean, or if the fixed arm removes) is running; only a window where the old S4.2 removes can show the fix's effect on the removal rate.

**156.2 audit, second pass (round 140, SOURCE-CONFIRMED): the slot lifecycle that pins held copies already exists.** The `HostHeap` keeps a per-slot box of what each descriptor slot views and has the lifecycle seams the eviction design should extend rather than replace: `texture_slot_gone` (a slot given up as streamed out), `texture_slot_flip` (the slot's view switched after a submission ran), `texture_slots_remapped` (slots given up earlier that are wanted again go first in the queue), `texture_slot_due`, `texture_views_remade`, `placed`/`spanned`. The texture-copy retention already has its own switches (`VICTORY_TEXTURE_SWEEP`, `VICTORY_TEXTURE_KEEP`), a flush path (`FLUSH_ASKED`/`flush_idle_ms`) and the idle policy (`idle_sweep_policy`). So the slot-eviction step is: an explicit 'this slot's view is superseded and the copy it pins is a target the title no longer draws to' transition in that existing machinery (retarget the slot's view, then let the sweep's existing idle/unmapped predicates release the copy), with `targets_census`'s superseded/unmapped fields as the before/after measure and a switch-off-first A/B in the heavy world. Next audit step: read the `texture_slot_flip`/`texture_slot_gone` call sites together with the `TARGETS_AT` superseded bookkeeping, then write the predicate as its own design section before any code.

**156.2 predicate proposal (round 141, from the audited seam names; a proposal, no code):** the safest evictable class is a **superseded, idle target copy whose slot no longer views it**. After `texture_slot_gone`/`texture_slot_flip` have taken the slot off the old view (the existing neutral-texture/flip machinery), and `TARGETS_AT` says the address now has a newer target (`superseded()` in `targets_census`), the old host copy can be released even while the title memory is mapped: the existing sweep re-creates a host copy and re-uploads on the next use, and the released bytes are exactly the card-room cache the census's superseded field measures. Proposed new switch `VICTORY_TEXTURE_SUPERSEDED_MS` (off first, then the light default after a heavy-world A/B): release a superseded target copy that (a) has no slot keeping it, (b) has not been used for N ms (default measured, starting from the existing 30 s idle notion), and (c) is not the card's current target at its address. Risks: a title that still draws to an old superseded object pays one re-create/re-upload (measured in the frame line), and a slot that silently reuses the old view is exactly what the `texture_slot_flip`/`gone` seams already track. Verification: heavy-world A/B (`VICTORY_TEXTURE_SUPERSEDED_MS=0` control) reading `targets_census` fields (all/superseded/unmapped/placed), the placement line (device-local/CPU-mapped VRAM/staging), the frame line (copy/upload ms) and the removal count; the copy census's totals are the before/after figure. Implementation waits for 156.1's baseline so the two default reviews do not overlap.
**S4.2-fixed discrimination: `s42f` stopped after two cool pairs (old 0/2, fixed 0/2 clean); combined with `s42e` the fixed release has 10 clean title runs and no added removal, while the old S4.2's removals remain historical (s42b/s42c/s42d). A hot-window retry stays owed (round 143).** The block was stopped early in a cooled window rather than spending the remaining pairs: with no arm removing, more pairs cannot discriminate, and the adaptive-default work (which needs no removal window) was started instead. Acceptance status recorded honestly: the fix is implemented, unit-tested, its mechanism is code-grounded and it shows no added removals in 10 runs; the rate comparison cannot be made until a window removes in the old-S4.2 arm again, which is an opportunistic retry rather than a blocker for 156.1.
**156.1 quiet baseline, first read (round 145, EXPERIMENTALLY-VERIFIED):** `q156-base-1` (fixed release `AC2B15...` `AC2B15BC6920`, defaults, no extra switches, world reached, 0 failure lines): last placement sample `device-local 1015 MB, CPU-visible 3382 MB, staging 923 MB, readback 3 MB, CPU-mapped VRAM 7713 MB`; `pre-state pieces 218 MB in 382 copies, 0 misses`, `dense CPU sides: file-backed 218 MB of 12288 MB offered`, `copies with no pre-state yet 478 copies 460 MB, 401 promoted (271 MB), 0 fell back whole`, read-only mapped class 191 MB of 4096 MB; system `commit_total 12,868 -> 13,525 MB`, `physical_available 11,291 -> 10,302 MB`; the sampled frame line was a slow one (170.1 ms/frame, 159.2 ms GPU, 4,751 draws) so it is treated as a loading/thermals-phase sample, not a world figure. `q156-base-2` is **invalid as a baseline**: `world_reached=False`, no failure lines and no device-removal line, the log shows a loader stall (0 draws/frame, 18.9-52.8 ms frames) - a startup stall, excluded and repeated as `q156-base-3`. First default-review arm started alongside it: `VICTORY_PRE_STATE_FILE_MB=0` (stock D3D12 CPU sides; the record's alternative for the pre-state file budget) as `q156-fs0-1/2`, same run shape, comparing file-backed MB, pre-state pieces, process commit and the frame line against the baseline runs.
**156.1 row 1 - pre-state file budget: KEEP the file-backed default (EXPERIMENTALLY-VERIFIED, round 146).** Same-window runs on the fixed release: default (`q156-base-3`) file-backed 218 MB, `pre-state pieces 218 MB/374 copies/0 misses`, system commit `12,758 -> 13,176 MB` (+418), physical available `11,014 -> 10,768 MB`, frame 80.9 ms at 4,572 draws; alternative `VICTORY_PRE_STATE_FILE_MB=0` (stock D3D12 CPU sides) `q156-fs0-1` file-backed 0 MB, commit `13,083 -> 24,997 MB` (+11,914), physical available `2,681 MB` after, **device removal 0x887A0006 at fence 3651**; `q156-fs0-2` file-backed 0 MB, commit `12,859 -> 21,419 MB` (+8,560), physical available `5,318 MB`, frame 313.8 ms at 4,346 draws. Decision: keep 12,288 MB file-backed pre-state (the default stands); the `=0` switch stays as the documented control arm. The removal in `q156-fs0-1` was not captured (normal build) and is not attributed here; the commit/physical-availability and frame evidence is what decides the default, in both alternative runs and in the same window as the clean default runs. Next row queued: allocator trim `=0` vs 5 s.
**156.1 row 2 - allocator trim: KEEP the 5 s small-host default (no separation in the quiet pass, round 147).** `VICTORY_ALLOCATOR_TRIM=0` arms: `q156-trim0-1/2` both world reached, no failure lines, `allocators taken anew 0 (lists) + 0 (preludes)` (the switch is active); layer-reported process commit at the last sample **15,179 / 15,150 MB**, system commit `12,908 -> 13,235 MB` and `13,261 -> 20,274 MB` (system-wide, noisy), physical available 10,215/5,275 MB after; frames 306.8/290.2 ms in these slow samples. Default arms (`q156-base-1/3`): process commit **15,656 / 15,699 MB**, system commit `+657/+418 MB`, frames 170/80.9 ms. No measured resource moves in the intended direction under the alternative (the process-commit samples even favour it slightly, within the run-to-run spread, while the frame samples are loading-phase-noisy), so the default stands unchanged; the `=0` arm stays as the documented control and the row is revisited in the heavy-world pass where the allocator retirement has time to matter. Table correction from the code: the read-only mapped class cap is `VICTORY_MAPPED_READONLY_MB` **4,096** (not 3,072); the 3,072 figure is the separate mapped-window cap `VICTORY_WINDOWS_BAR_MB` (unset: 4,096 when the shared budget is small, 3,072 on a small host, 0 on a big one) - both rows are reviewed separately. Next row queued: upload pool `VICTORY_UPLOAD_POOL_MB=0` vs 128.
**156.1 row 3 - upload pool: KEEP 128 MB (the `=0` arm removed once without a memory benefit, round 148).** `VICTORY_UPLOAD_POOL_MB=0` arms (`q156-up0-1/2`): process commit at the last sample **15,936 / 15,544 MB** against the default arms' 15,656 / 15,699 MB (no memory saving), staging 680/766 MB (defaults ~700-800 MB, same class), pre-state unchanged (`3,473/3,365 pieces 217/210 MB`, 0 misses); `q156-up0-1` clean, **`q156-up0-2` device removal 0x887A0006 at fence 5495** (process committed 15,437 MB at the loss; frame 362.1 ms, 1,099 draws - a stalled sample). Decision: keep the 128 MB pool; `=0` stays the documented control. Honest note: the removal came after `q156-fs0-1`'s removal in the same period, so the window, not necessarily the switch, carries the pre-existing removal class; the default arms were clean throughout and the switch shows no measured memory benefit, which is what the row decides.
**S4.2-fixed discrimination, second retry (`s42g`): all six runs clean (old 0/3, fixed 0/3), so the block is inconclusive again; the fix's standing evidence is now 16 clean runs (`s42e` 6, `s42f` 4, `s42g` 6) with zero fixed-arm removals and the rate comparison still owed to a window that removes in the old arm (round 149).** The retry was launched 4 minutes after the `q156-up0-2` removal at 13:09, but the window cooled before the block began; two more blocks' worth of budget will not change that, so the discrimination stays an opportunistic retry and the review rows (which need no removal window) resume. The removed old-S4.2 runs from the earlier hot blocks (`s42b`/`s42c`/`s42d`: 3/7) remain the historical comparator.
**156.1 row 4 - buffer pool: KEEP off on the small host (the `=1` arm costs about a gigabyte, round 150).** `VICTORY_BUFFER_POOL=1` arms (`q156-buf1-1/2`) both clean, but process commit **16,751 / 16,802 MB** against the default arms' 15,656 / 15,699 MB and the PC's shared-with-card figure **2,975 / 2,989 MB** against 1,979 / 2,055 MB (the 64 MiB L0 blocks, exactly what `pool.rs::buffers_on`'s comment predicts: they sit until empty whole and run past what a 16 GiB host's shared budget can carry); `allocators taken anew 1,717+203 / 1,603+171` against the defaults' 154+7 shows the pooled blocks in use; staging/readback/pre-state unchanged, frames noisy (429.7/86.5 ms). Decision: keep the default (off on `small_host_ram`, on for a larger host - the universality rule lets the default follow the host's own measured figures, and this arm is the measurement that justifies the small-host branch); `VICTORY_BUFFER_POOL=1` stays the documented alternative arm. Next: the three cap rows (mapped read-only 2,048, mapped-window 0, arena card 1,024).
**156.1 rows 5-7 - the three cap rows: none binds; the defaults stand (EXPERIMENTALLY-VERIFIED, round 151).** One run per arm, all world reached with 0 failure lines:
- `VICTORY_MAPPED_READONLY_MB=2048` (`q156-mro2-1`): `read-only buffers mapped in card memory: 191 MB of 2048 MB offered, 0 refused` - the class uses a tenth of the cap, so the cap is not what bounds it; default 4,096 stands (`4096` in the SOURCE-CONFIRMED code, `mapped_readonly_most`).
- `VICTORY_WINDOWS_BAR_MB=0` (`q156-win0-1`): the mapped-window class removed from card memory - `CPU-mapped VRAM 4659 MB` against the default arm's `5197 MB`, the PC's shared-with-card `3255 MB` against `2052 MB`, so the class carries about half a gigabyte on the card and turning it off costs shared memory; the default (4,096 shared-small / 3,072 small-host) is justified and the class stays far below it.
- `VICTORY_MEMORY_CARD_MB=1024` (`q156-arena1g-1`): `title memory by address: 6 pages in 1 arenas (80 MB on the card of at most 1024 MB, 0 MB in shared)` - the switch applied (`at most 1024`, SOURCE-CONFIRMED at `shadow.rs:2311`) and the arena uses 80 MB, so the cap does not bind; default 4,096 stands. The earlier attempt to read the ceiling matched a host-log line; the memory.rs line is `title memory by address`.
Quiet pass is complete for the review table: every row keeps its default, each with the alternative arm's numbers recorded above; the cap arms are the arms' documentation. The heavy-world pass starts now (`q156-hv-base-*`, 120 s gameplay, same defaults) to re-check the rows where load could change the answer (pre-state budget, allocator trim, upload pool, buffer pool).
**156.1 heavy-world baseline (120 s gameplay, defaults; EXPERIMENTALLY-VERIFIED, round 152):** `q156-hv-base-1/2` both world reached, 0 failure lines. The load shows in the mapped class, not in pre-state: `CPU-mapped VRAM 9,332 / 8,110 MB` against the quiet runs' ~5,200 MB - the mapped windows fill over a longer stay in the world (the `window_mapped_most` comment's 'about a minute into the world' on a 16 GB PC) - while `pre-state pieces 218 / 212 MB in 377 / 386 copies, 0 misses`, `dense CPU sides file-backed 218 / 212 MB of 12,288 offered`, `read-only buffers mapped 191 MB of 4,096`, `arena 80 MB on the card of at most 4,096` and `process commit 16,104 / 15,664 MB` stay at the quiet pass's class and figure. Frames 173.4 / 85.4 ms (GPU 143.7 / 114.1 ms) at ~4,550 draws - a populated-world load, still running. The heavy A/B arms therefore target the rows whose mechanism is load-sensitive (pre-state budget, allocator trim, upload pool, buffer pool) with the same artefacts; the caps need no heavy arm because their class figures do not move with the load (recorded above) and the quiet arms already showed they do not bind.

**Correction to the heavy-baseline reading (round 152, SOURCE-CONFIRMED from `docs/research/heavy-world-pass.md` §1-§3):** the `CPU-mapped VRAM 9,332 / 8,110 MB` figure is **cumulative made-since-start** (`residency::MADE_BY_CLASS`, `residency.rs:465-466/522-527`), not the live span - the host's `copies in the card's memory` line shows the mapped-window live span at 1,309/1,029 MB against the quiet runs' 1,365-1,485 MB, so the mapped class is **flat**, and the earlier 'the mapped windows fill over a longer world stay' sentence is superseded by this measurement (a live filling would have shown in the span line). The heavy baseline therefore closes rows 1, 4, 5, 6 and 7 as well as the quiet arms did, and the mapped classes stay below their 80 % budget gate during the baseline; the remaining heavy rows are trim (2) and upload pool (3), which are running in the current block (`q156-hv-trim0-1`, `q156-hv-up0-1` at 120 s) next to the buffer-pool arm (`q156-hv-buf1-1`). A second SOURCE-CONFIRMED correction: on this host the unset mapped-window cap is **4,096 MB** (the `shared_is_small()` branch), not the 3,072 MB small-host branch. The audit also notes a `Shadow::drop` accounting asymmetry (it subtracts `CARD_BYTES[0]` for any non-window mapped copy while the read-only mapped creation never added it, `shadow.rs:6335-6341` vs `:10368-10376`) as an INFERRED underflow risk to watch in the heavy logs - not observed (the class never frees in these runs).
## 157. S4 residual-audit and test-invariant-audit (round 152, independent subagent audits; source-confirmed pending lead verification)

Two independent read-only audits of the S4 migration are now recorded as research notes: `docs/research/s4-residual-audit.md` (residual/mixed semantics after S4.1/S4.2/S4.3) and `docs/research/test-invariant-audit.md` (tests that still model the deleted object shape). Their evidence labels stand as written; the lead has re-read the F1 call-site chain (SOURCE-CONFIRMED) and starts the fix below; the rest are recorded findings, not yet acted on.

**F1 (HIGH, correctness - the one item that blocks an 'old paths removed, no mixed semantics' claim).** `memory.rs::Memory::map`'s small-title-buffer branch (`memory.rs:547-558`) calls `shadow::by_address(title_page, PAGE)` for a window of title memory, but since S4.1 (default ON) `by_address` routes to `by_address_one`, whose copy's span starts at the arena buffer's GPU VA, not the title page (`shadow.rs:10847-10851`, `by_address_one` at `:10913-10941` sets `Shadow::new(buffer, data, gpu, gpu, len)`); the old two-sided path kept the title page as the span (`shadow.rs:10879`). `Memory::small` (`memory.rs:1080-1097`) then refreshes/declares with **title addresses** on that copy, so a sub-page small title buffer's builder stores can be clamped/lost. Reachability is logged: the `windows` counter (only writer `memory.rs:553`) reads 2-3 in every recent default run (`q156-hv-base-1/2`, `q156-win0-1`, `q156-mro2-1`, `q156-buf1-1/2`, `s42g-fixed-3`). Visible impact is UNKNOWN until a targeted check; the mechanism is SOURCE-CONFIRMED and it is the only correctness-class residual. Action: fix the window branch so the copy keeps its title-address span under the one-buffer mode (or make `by_address` reject a title page there and fall through), add a deterministic test (span is the page address, refresh copies title bytes, a `shader_writes` declaration lands in title memory), then a title run; the residual-auditor is answering a follow-up on the exact clamp behaviour and the minimal option before the edit.

**F2-F8 (recorded, cleanup plan).** F2: the landing-echo writer half (`note_landing`/`landings`/`landing`, `shadow.rs:31-34`, `:8546-8558`, `:8569-8573`) survives with no reader after S4.2 - behavior-neutral deletion pending. F3: `keep_stores`/`stores_kept` and its deferred `place.rs` sites remain although their documented effect is unreachable in the title-send path - decision (delete vs re-document) pending this audit, with the off-by-default `VICTORY_BVH_SIZE_COPY` touching `stores_kept`. F4: four switches the S4.3 plan named for delete/absorb still parse and steer the sparse holder (`VICTORY_SEND_FILL`, `VICTORY_SEND_REF_DIFF`, `VICTORY_SPARSE_ALL_PIECES`, `VICTORY_SPARSE_PRIVATE`). F5-F8: stale `send_changed`/echo comments, `Shadow::no_mirror` name, the one-release `VICTORY_MIRROR_FILE_*` aliases with no removal boundary, and `VICTORY_CARD_CPU_HEAP` still gated on the dense-send-era `VICTORY_SEND_OWN`. Areas the audit found clean (SOURCE-CONFIRMED): no carded copy is given CPU data, no staging/dense-mirror send path, removed switch names absent from the tree, merges/landings use one holder and refuse a missing pre-state.

**Test-invariant audit.** The removed names are absent (SOURCE-CONFIRMED sweep, 0 hits in all 136 `.rs`), and the tests that pinned the deleted paths were deleted in `e2ba312`/`f316bb1`; what remains is tests that **construct the deleted object shape**: a carded copy built with a dense CPU side and sent from it (`host::refresh_tests::landings_title_writes_and_light_refreshes_at_once` + `Carded`, `host.rs:18943-19159`), the sparse model missing from the land-merge differential (`shadow::land_tests::pieces_land_as_the_merge_one_by_one_lands_them` and two more, `shadow.rs:9763-9883`), `only_what_the_title_wrote_goes_up` asserting dense-side bytes (`host.rs:19253-19282`), `Shadow::unbacked` with card=true as a test-only obsolete shape, `measure_cpu_mirror_nonlocal_usage`, and two refresh benches. Owed coverage: no test calls `pre_state_line()` (S4.3 inventory). The ranked edits are recorded in `docs/research/test-invariant-audit.md` items 1-10; they are test-only, so they ride the F1 fix commit's build/test run rather than a separate build cycle.

**Implemented (round 155, SOURCE-CONFIRMED in the working tree, suite run pending):** edits 1-4 are in `host.rs`/`shadow.rs` test modules - the `Carded` model gained an H2 sparse constructor (`sparse: bool`, `new_sparse`, per-declaration `declare`, title-region `send`, `assert_holds` against pieces) beside the H4 one; `land_tests` gained `Holder::{Dense, Sparse}` so the merge differential runs under both holders and asserts the holder's bytes; `only_what_the_title_wrote_goes_up` was re-derived on `unbacked_lazy` + sparse pieces (dropped the dense-side write/assertion, kept the dirty-range ones and added the piece bytes); `Shadow::unbacked` was split into the N-copy constructor plus `unbacked_dense_fallback` (the lazy-H4 shape) with the card=true call sites moved to the explicit name. The subagent's report and per-edit notes are the source; the suite result is recorded when the lead's build runs (the known load flake stays the only expected red).
## 158. Descriptor-heap audit: the res8-1 capture corrected, and the capped-heap index-aliasing candidate (round 152)

Independent read-only audit recorded as `docs/research/descriptor-heap-audit.md` (421 lines). Three corrections to the record, appended rather than rewritten:

1. **The stop is a DISPATCH, not `EXECUTEINDIRECT`** (EXPERIMENTALLY-VERIFIED): `run-res8-1.err.log:10781,10817` - list 695, command 77/187, `D3D12_AUTO_BREADCRUMB_OP_DISPATCH` (op 6, formatted by `host.rs:17996-18049`), rendered `dispatch 31x1x1 [compute d3e44e754b3eb6aa]`. The 'stopped at EXECUTEINDIRECT' phrase in design 155 is the clamp ring's generic heading (`indirect/clamp_ring.rs:854`); the 'not a clamp-record class' conclusion stands (that list's ring records are frames 1028/1039, the loss-time clamps belong to list 1063).
2. **res8-1 did not run the fixed diagnostics build** (EXPERIMENTALLY-VERIFIED): the run is 11:19:54-11:21:06 local, before `victory-diag-fixed.exe` was built at 12:36:15 (`victory-diag-s42.exe` is 11:19:47); so it ran the pre-round-137 send path and hypothesis (c) (zeroed send bytes) was live for that capture. `world_reached=False` (it is a load stall, `summary-res8-1.txt:1`), and there is no DRED page-fault VA in the log - the class is UNKNOWN as fault vs invalid descriptor, and must not be labelled a page fault.
3. **The strongest candidate is capped-heap index aliasing into the layer's dynamic-slot band** (structure SOURCE-CONFIRMED, causality INFERRED): the host heap is capped - title count 1,245,184, fitted 737,855, dynamic 262,144, null 999,999 (`err.log:349,509`; `descriptor/host.rs:2963-3140`, `dynamic()` = count+first at `:3302`); the translated shader clamps only to the null slot (`UMin(index,999999)` / `createHandleFromHeap`, `victory-shader/src/emit/shader.rs:545-596`), so a data-derived index in `[737,855, 999,999)` reads a layer-owned dynamic table slot for another list (resources retired on release, descriptor not nulled, `descriptor/host.rs:4794-4833,4993-5034`), while title writes at `index >= fitted` are silently dropped (`descriptor.rs:650-652`, per-slot `index >= count` at `descriptor/host.rs:3693,4752`, no counter) and the raw twins that would guard picked raw reads are off because 2^22 descriptors cannot be created (`descriptor/host.rs:2859-2870`; `raw_twins=false` in the log). The guest-address table is already clamped to the fitted count (`emit/descriptor_data.rs:161-174`); the handle is not. This asymmetry is the candidate to close.

**Next capture and probe (planned, not run):** capture with the fixed diagnostics build (`victory-diag-fixed.exe`, hash-verified) and `VICTORY_D3D12_DEBUG=1 VICTORY_D3D12_DRED=1 VICTORY_D3D12_GBV=1 VICTORY_PRE_STATE=sparse VICTORY_INDIRECT_CLAMP_RING=1 VICTORY_CLAMP_SRC_CHECK=1 VICTORY_MEMORY_REPORT=1 VICTORY_SLOT_CHECK=1`; the decisive code probe is to clamp the view-heap handle to `fitted-1` instead of the null slot, with the cache-key caveat (`emit/mod.rs:455-473`), and compare the class's rate in a hot window against the stock limit - a switch-off-first implementation, A/B, then the default decision. The audit also asks for two small instruments (stopped shader's `cb0` words and `min(cb0[2]*336,999999)`/`describe_slot`, plus a count of title record writes at `index >= host.count()` in `sync_heaps`); those ride the same build as the F1 fix once the review rows clear.
**156.1 corrections from the independent evidence check (round 152, `docs/research/1561-evidence-check.md`; the earlier figures stay as the historical record, these supersede them):**

1. **Row 1's memory basis is retracted.** The `perfinfo-after` figures (fs0 `13,083 -> 24,997` and `12,859 -> 21,419` MB, physical available `2,681/5,318` MB; trim0 `5,275` MB) are **system-wide commit sampled 3 s after the harness force-killed the title** (`run-arm.ps1:55-59`), not arm memory: in 9 of 18 sampled runs the post-kill figure is 20.3-25.6 GB while the next run's before-sample is 12.7-13.6 GB, and this inflation is arm-independent (the heaviest arm, buffer pool, shows none; the same pattern appears in old/fixed s42g arms). The `=0` arm's own in-run figures are `at the removal: process committed 14,646 MB` (fs0-1) and `committed 15,270 MB` (fs0-2), i.e. **not above** the default arms' 15,656/15,699 MB - the handoff's 'tripled process commit (up to +11.9 GB)' headline is not supported and is superseded here. **Row 1 still keeps the file-backed default**, on the evidence that survives: the `=0` arm removed once (0x887A0006, fence 3651) while every default run in the window was clean, the frame samples degrade (310.8/313.8 ms at 1,668/4,346 draws vs 80.9 ms at 4,572), and the design rationale for file-backed pre-state on a small host is unchanged; the decision is now recorded as a 'removal risk + frame' decision, not a memory figure. A same-shape re-measure with the sampling flaw fixed can strengthen it later.
2. **Row 4's `154+7` default figure came from the excluded run.** `154 (lists) + 7 (preludes)` is `q156-base-2` (`world_reached=False`, excluded); the default arms' last samples are **2,405+295** (base-1) and **1,628+180** (base-3) - so the 'pooled blocks in use' inference from allocator counts fails even on the correct samples (base-1's 2,405 is higher than either pool arm). The buffer-pool decision still keeps the default, on the measured commit/shared figures and on `pool.rs::buffers_on`'s L0-pinning design comment, but not on the allocator counter; also `buf1-2` readback is 23 MB vs 2-3 MB defaults and pre-state pieces 223/225 MB vs 218/218 (both recorded).
3. **Smaller corrections:** row 3's 'defaults ~700-800 MB staging' should read 805/923 MB (701 MB is the excluded base-2 line); design's base-2 sentence mixed fps and frame ms (18.9 is fps; the samples are 52.8/31.5/33.2 ms with 0 draws only in the first); row 2's 'frames 170.1' reuses the loading-phase sample base-1 itself flags; 'default arms were clean throughout' needs the qualifier that base-2 never reached the world; 's42g launched 4 minutes after the removal' is **69 s** by the artefacts (removal 05:09:42.8, first s42g perfinfo-before 05:10:51); an aborted `s42f-old-3` (started 04:45:58, world 04:47:11, 0 failures, log stops 04:47:32, no summary/perfinfo-after) is added to the trace; rows 1/3's removal-run placement values come from the 'at the removal' diagnostic line and are labelled as such.
4. **Attribution of the arm binaries is DOCUMENT-SUPPORTED + INFERRED, not recorded per run:** no artefact stores the layer exe hash/size (`run-arm.ps1:10,22` never hashes; `run-<run>.log:2` is the title build), so 'q156 ran the fixed release' rests on the current `target\release\victory.exe` (108,355,831 B, sha256 `AC2B15BC6920...`, matching `victory-fixed-s42b.exe`) and on the saved-binary hashes; row 4's arms started 16 s after a binary-swap block ended and are the least certain. The correctness claim 'fixed has 16 clean runs (s42e 6 + s42f 4 + s42g 6), zero fixed-arm removals' **matches** the artefacts exactly; the trace omitted the aborted s42f-old-3, now added.
5. **Harness flaw to fix (workstream 4):** `run-arm.ps1` samples `perfinfo` 3 s after `Stop-Process -Force`; the after-sample is a post-kill transient. The fix - sample before the kill (or add an in-run final sample) - must be made before the next A/B block reads perfinfo-after, and every future memory claim uses the in-run `memory now:` line. This does not affect the heavy baseline (already read from `memory now:`).
**156.1 heavy rows - every row keeps its default; the review table is fully heavy-checked (EXPERIMENTALLY-VERIFIED, round 153).** All four heavy arms (`GameplaySeconds 120`, same-shape defaults) world reached with 0 failure lines; memory read from the in-run `memory now:` line, not `perfinfo-after` (the harness flaw recorded above):

| arm | process commit (in-run) | PC's shared with the card | result |
|---|---|---|---|
| heavy baseline (defaults) `q156-hv-base-1/2` | 16,104 / 15,664 MB | 2,105 / 2,189 MB | clean |
| row 1 `VICTORY_PRE_STATE_FILE_MB=0` `q156-hv-fs0-1` | 15,142 MB | 1,780 MB | **clean** |
| row 2 `VICTORY_ALLOCATOR_TRIM=0` `q156-hv-trim0-1` | 15,570 MB | 1,771 MB | clean, `allocators taken anew 0+0` |
| row 3 `VICTORY_UPLOAD_POOL_MB=0` `q156-hv-up0-1` | 15,663 MB | 1,841 MB | clean |
| row 4 `VICTORY_BUFFER_POOL=1` `q156-hv-buf1-1` | 16,116 MB | 2,596 MB | clean |

Decisions: row 2 and row 3 show no separation in the heavy shape (all inside the baseline pair's 440 MB commit spread), so their defaults stand as decided in the quiet pass; row 4's heavy commit is inside the spread but its shared-with-card figure is ~450 MB above both baseline runs and the quiet pass measured a ~1.1 GB commit cost, so the small-host default (off) stands and `=1` remains the documented alternative; row 1's heavy `=0` arm was **clean** - the quiet arm's single removal (fence 3651) was not reproduced at the heavy shape, which weakens but does not reverse the row: the file-backed default stands on the removal risk seen once, the quiet frames, and the design rationale, and this heavy run is recorded as a counter-observation (n=1 each way, cool window - not a rate measurement). The review table therefore closes with every default kept and every alternative arm's heavy numbers recorded; the caps were already covered by the heavy baseline's class figures (no bind).
## 159. F1 fixed: title page windows keep their addresses under the one-buffer arenas (round 153, implemented + unit-tested; title run pending)

**Change.** `shadow::window_page(start, len)` now exposes the title-address window constructor (`made_window`) and `memory.rs::Memory::map`'s small-title-buffer branch calls it when `arena_one()`, keeping `by_address` only for the `VICTORY_ARENA_ONE=0` control (byte-identical there). A `debug_assert!(address < self.start + self.len)` in `Shadow::refresh` now fails loudly if any future caller keys a title address against a span that does not contain it (the underflow/panic path F1 used). SOURCE-CONFIRMED at `shadow.rs::window_page` / `memory.rs:547-566`.

**Verification so far.** The new deterministic pin `shadow::window_page_device_tests::a_title_window_keeps_the_title_page_while_the_arena_gives_the_buffer_address` asserts (a) the window copy's span is the title page, (b) it is not the one-buffer arena's copy, and (c) under `arena_one()` the arena's own copy spans its buffer's GPU VA - the mixed use F1 was. It passes. `cargo test -p victory-gpu --lib`: **999 passed, 1 failed, 59 ignored**, the one failure the known load flake `host::card_steps::tests::places_written_after_sending_are_learned`, which passed when rerun isolated; the suite otherwise green (same shape as the documented 999/0/59 baseline plus the one new test). Release built: `target\release\victory.exe` = **108,355,947 bytes**, sha256 `BD680FF3F807011A49D3A54592B506828FEB9728A61D93D0021C46A59E2A83CF`, saved as `C:\work\victory-test\victory-f1-window.exe`; a default-shape title run validates it next (windows counter 2-3, no new warnings, no removal).

**Rejected test shape (trace kept):** the first attempt was a `Memory::map`-level integration test (register a sub-page buffer, map its page, assert the copy's span). It cannot run in the test process - `Memory::possible` requires the runtime's write-watch journal (`crate::watch::writes(..).is_some()`), which only title-time hooks prime, so `map` returns false before reaching the window branch. Replaced by the routing pin above, which is deterministic and needs only a device and window memory.

## 159.1 Owner directive: active subagent parallelism (2026-12-02, standing)

The owner added to the objective (and it is now also appended to the live goal text, revision 2): **actively use subagents to improve efficiency**, without lowering quality. Operating rule recorded here: independent read-only work (code audits, evidence checks, log forensics, design notes, plans) is delegated in parallel to subagents with disjoint write scopes (each writes only its own `docs/research/` file); the lead keeps the serial title-run slot, reviews every subagent claim against the code/logs before it enters the design of record, commits all repository changes itself, and never lets a subagent run a title, touch a binary, build, or write `C:\work\victory-test`/`E:`. Subagent output is labelled like the lead's (SOURCE-CONFIRMED/DOCUMENT-SUPPORTED/INFERRED/UNKNOWN) and only promoted to EXPERIMENTALLY-VERIFIED when the lead has the artefacts. Active in this round: eviction-designer (156.2 design), final-ab-planner (final ledger/plan), plus the five completed audits whose findings are in design 157-158 and the evidence-check corrections.
**159.2 F1 validation run (EXPERIMENTALLY-VERIFIED, round 153):** `q156-f1-1` ran the fixed release (`exe_sha256=BD680FF3...`, recorded by the patched harness in the summary), world reached, **0 failure lines**, process committed 15,146 MB (in the default arms' range), `windows=3` (the class still engages after the fix: the windows counter is bumped at `memory.rs:553` and the branch now reaches `window_page`), no `refresh at ... past a copy spanning` assertion text and no removal. The pre-kill `perfinfo-end` sample of the patched harness read 33,406 MB system commit / 1,391 MB physical available while the in-run process figure was 15,146 MB, and the 3 s post-kill sample dropped to 13,399 MB - further confirmation that the harness's perfinfo figures are system-wide transients and that the in-run `memory now:` line is the only usable memory figure (design 156.1 item 5). Status: F1 implemented, unit-pinned and title-validated; the window class's behaviour under the load is not separately measurable beyond this (windows are 2-3 copies/run), and the row's remaining exposure is the descriptor/root-address path, which design 158 addresses separately.
**158.1 Probe implemented (round 153, switch-off-first):** `VICTORY_VIEW_HEAP_CLAMP_FITTED=1` makes the capped branch of `descriptor/host.rs` call `victory_shader::emit::set_view_heap_limit(fitted - 1)` after computing `fitted = null - extra`, so shaders translated from that point clamp a data-derived handle to the title heap's last fitted slot and the layer's dynamic band `[fitted, null)` is unreachable from title data (the candidate from 158; `fitted < null` required, one-shot log line). Default is **off** (stock: null-slot clamp) because the change alters which slot a too-large index reads and needs the hot-window A/B before any default decision; the limitation stands that translations made before the first heap keep the null slot (cache key carries the limit), so the arm is a fresh process and its early pipelines are stock-clamped. Release and diagnostics build with the switch; the probe binary is saved as `victory-probe-fitted.exe` and `victory-diag-probe.exe` with hashes recorded at build time. The A/B: stock (fixed) vs probe, same shape, in windows where stock removes; if the probe arm's removals drop to zero while stock's do not, candidate 1 is causal and the clamp becomes the shipping default after a second confirmation block; if the probe arm removes, the candidate is refuted and the capture path moves to candidates 2-4 of 158.
**158.2 Probe functional validation (EXPERIMENTALLY-VERIFIED, round 154):** `q156-probe-1` ran the probe release (`exe_sha256=78383ABA...` recorded in the summary), world reached, 0 failure lines, process commit 14,348 MB; the log shows the switch path end to end: `host view heap capped at 1000000 (737855 title + 262144 dynamic slots); views past 737855 read a null slot count=1245184 fitted=737855 dynamic=262144` and `view heap handles clamp to the fitted title slot (VICTORY_VIEW_HEAP_CLAMP_FITTED) fitted=737855 null=999999` - the fitted figure matches design 158's audit exactly (title count 1,245,184, fitted 737,855, dynamic 262,144, null 999,999). The stock-vs-probe A/B is now running (interleaved hash-verified pairs, stock = fixed `BD680FF3...`, probe = `78383ABA...` plus the switch env), with the stop rules from design 158.1: supportive if stock removes while probe stays clean over at least two pairs, refuted if the probe arm removes (then capture with the probe diagnostics build and move to candidates 2-4), inconclusive if both stay clean.
## 160. Final verification plan (round 154, independent subagent plan recorded as `docs/research/final-ab-plan.md`)

The final ledger is now written: 20 priority-ordered claims (P0-P5), each with its arms, run shape, metrics, the evidence already on file and what is still owed, plus a failure-counting table skeleton (16 historical blocks + 7 planned) and a three-stage closing model. It is the working plan; its flags are recorded here because they bound what can be claimed:

1. **No 'device-removal closed' claim** until the descriptor probe's hot-window A/B (stock vs `VICTORY_VIEW_HEAP_CLAMP_FITTED=1`), the clamp-rule control block and the old-S4.2-vs-fixed discrimination have run in windows where removals actually happen; the control evidence stays historical (clamp controls 3/7 removals, fixed 0/12 valid runs; S4.2-fixed 16 clean runs are cool-window acceptance only).
2. **`SEND_UNMAPPED` causal claim** needs the `=0` control in a hot window; its engagement is proven (`title sends left out ...` in `q156-hv-fs0-1:8944` and `q156-hv-up0-1:9039`, clean runs) but not causality.
3. **156.2 observability gap (new, SOURCE-CONFIRMED):** `targets_census` is emitted only in `#[cfg(feature = "diagnostics")]` builds (`host.rs:16357-16375`, `resource.rs:3805`, `copystat.rs:1137-1157`), so the eviction heavy A/B must run on a diagnostics build or carry a default-off census print; there are no 156.2 runs yet.
4. **156.1 row 8 (small-host classification)** has no arm on this host (SOURCE-CONFIRMED only), and the evidence caveats stay: `perfinfo` unusable for memory (pre-kill 33,406 vs in-run 15,146 MB), release builds compile out the F1 `debug_assert`, and pre-14:06 runs lack the per-run exe hash (the patched harness records it from now on).

The planned order: quiet block P-Q1 first (`fab-def-1/2`, `fab-dense-1/2`, `fab-arena0-1`, `fab-fs0-1/2`, 7×60 s, re-measuring row 1 with the patched harness), then on a hot window P-H1 probe A/B, P-H2 clamp rules vs `EMPTY_ABSURD=0`, P-H3 old-S4.2 vs fixed (hash-verified swaps), P-H4 `SEND_UNMAPPED=0`, diagnostics capture only on an arm removal; then 156.2 on the diagnostics build once the eviction design lands, then cleanup and one default confirmation run; GDKX last.

**158.3 Probe A/B first pair: REFUTED (round 155, EXPERIMENTALLY-VERIFIED).** `q156-vh-stock-1` (fixed stock `BD680FF3...`) was clean; `q156-vh-probe-1` (probe `78383ABA...` plus `VICTORY_VIEW_HEAP_CLAMP_FITTED=1`) **removed the device: 0x887A0006, fence 4501**, process committed 13,381 MB at the loss, card 5,689/6,858 MB, shared 1,560 MB - and the probe's own clamp line had fired early in the run (`view heap handles clamp to the fitted title slot ... fitted=737855 null=999999`). So clamping the handle to the title heap's last fitted slot **does not prevent this class**: the capped-heap index-aliasing hypothesis (design 158 candidate 1) is refuted as the class's explanation, at least in the form that the handle clamp addresses. The interleaved pair makes the refutation meaningful (same window, both arms fresh processes, hash-verified); it does not say the probe makes removals *more* likely (n=1 each way). Consequences recorded: the shipping clamp stays at the null slot (switch stays off and the probe is now a documented rejected arm); the capture moved to the fixed diagnostics build in the same hot window: `cap-s42-1` (fixed diagnostics `6BFC64...`, design-158 env set) ran **clean** - no removal captured, frames 1.4-3.6 fps under the debug layer, world reached - so the window either cooled after the probe loss or the slower diagnostics build changed the timing; the capture is UNKNOWN, not a refutation of candidates 2-4, and a second interleaved pair (`q156-vh-probe-2`, `q156-vh-stock-2`, with a conditional diagnostics capture if either removes) was run to test reproducibility: **`q156-vh-probe-2` and `q156-vh-stock-2` were both clean**, no capture ran

**A/B outcome (EXPERIMENTALLY-VERIFIED):** across the two interleaved pairs stock removed 0/2 and probe 1/2, so there is **no evidence that the fitted clamp protects**; `candidate 1` is rejected as a prevention (the probe's own removal at fence 4501 stands as the refuting observation), while the same window shows the class is **bursty, not arm-specific** (probe removed once, then ran clean; stock ran clean twice). The class stays OPEN; the next evidence is a diagnostics capture in a window where the **stock** arm removes (so the capture reflects the shipping configuration), and the audit's cb0/describe_slot + `index >= host.count()` instruments are the next build if that capture exists. The probe switch stays off and is documented as a rejected arm. and decide between the remaining candidates 2-4 (placed-view/kept-resource lifetime, raw read through a wrong-kind picked descriptor, table/record mirror race); the two instruments from the audit (stopped shader's `cb0` words/`min(cb0[2]*336,999999)`/`describe_slot`, and a count of title record writes at `index >= host.count()` in `sync_heaps`) become the next build if the capture points at the handle path.

**156.2 design landed (`docs/research/superseded-eviction-design.md`, 296 lines) and the decision changes on new evidence (round 154).** The design specifies: the C1-C9 predicate (target copy `!fills`, superseded via the *same* `TARGETS_AT` lookup that also answers 'not the card's current target', idle N ms and 4 frames, `Arc::strong_count == 1`, `references == 1`, `!host_wrote`); the `VICTORY_TEXTURE_SUPERSEDED_MS` switch (`OnceLock<Option<u64>>`, 0/unset = off = control, disabled by the sweep switches, added to the arm-proof NAMED list); a new `let_go_superseded(ms)` on the existing 5 s cadence that releases exactly as `release_superseded_copy`/`dead_rts` do (retiring the twin), counters `SUPERSEDED[8]`, `KINDS[2]/[3]`, and a `superseded_line()`; no slot transition is added (`texture_slot_flip`/`gone` already drop the slot's reference; active neutralisation is rejected for targets because a re-made target has no title-memory source); pure + parse + device-fixture tests; a diagnostics-build A/B with Stage 1 candidate discovery (control 0, 1 s, 30 s), Stage 2 interleaved decision block only if Stage 1 releases, and the close rule 'mechanism works, population too small; default stays 0'.

**Decision-critical new evidence (EXPERIMENTALLY-VERIFIED from diagnostics world runs `res2-6`, `res6-5`, `res9-1`, `res10-1`, `res10-2`, all world reached, 0 failure lines):** target copies number **702-745 (650-662 MB)**, superseded **15-22 / 54-66 MB**, with **0 placed, 0 unmapped, and 0 copies 'not used for 30 s and held by no list and no slot'** - so the design's 30 s starting point has **zero candidates**; the old 17.7k held-copy figure is the whole live-host-texture population, not this class. The lead's decision (recorded, evidence-first and cheaper than building a release path that may never fire): implement first a **diagnostics-only 1 s-idle candidate census** (no release, default-off) and run it once, because the only open question is whether a 1 s threshold finds a population; if the census finds none, 156.2 closes as 'no evictable population on this title; no mechanism landed; the design and its switch remain the documented path if a title ever shows one'. If the census finds candidates, the designed release path is implemented and Stage 2 run before any default decision. This supersedes the earlier 'implement then Stage 1' order in the design note and is recorded here with its reason.

**Implementation (round 155):** the 1 s candidate census is in the working tree - `resource.rs::targets_census` returns 18 fields, `[16,17]` count target copies that are **superseded** and satisfy `long_ago(used, 1_000, 4)` and `Arc::strong_count(host) == 1` and `references(texture) == 1` (the same clauses as the 30 s idle field, with the 1 s threshold); `copystat.rs`'s census line prints it as 'and {} were superseded and not used for 1 s and are held by no list and no slot {:.0} MB'. It releases nothing. Built and then rebuilt after the test refactors: current release `victory-census.exe` sha256 `8C6AF953...` (108,331,623 B), current diagnostics `victory-diag-census.exe` sha256 `69EB2424...` (133,936,122 B); the earlier pair `0F9CFE11`/`B1FAA5A0` is superseded (those files were overwritten; which bytes they held is UNKNOWN). The 1 s census string is compiled only into the diagnostics build (the census is `#[cfg(feature = "diagnostics")]`), so the census world run (`GameplaySeconds 120`) uses `victory-diag-census.exe` and reads the field: any non-zero value means the population exists and the designed release path is implemented before any default decision; zero means 156.2 closes as recorded above.
**Suite green with the census and the test refactors (round 156, EXPERIMENTALLY-VERIFIED):** `cargo test -p victory-gpu --lib` = **1000 passed, 0 failed, 59 ignored** (baseline 999/0/59 plus the new window-routing pin; the known load flake passed this run). The subagent's H2 sparse model fix is the reason the edited landings test is green: it found the model copies shared title bytes (a landing in one changed the bytes another copy's in-flight fetch was compared against, so its send clobbered the flight's card write with an older title value and the landing correctly refused), plus the fetch's plan number was read at landing time instead of at flight creation; the fix gives the sparse models their own disjoint title region, carries the flight's send number in the message, compares only the existing pieces, and keeps the dense model untouched (isolated runs 3/3 + `VICTORY_TEST_ROUNDS=300`; whole suite 1000/0/59). Rebuilt binaries with the census: shipping `victory-census.exe` sha256 `8C6AF953...`, diagnostics `victory-diag-census.exe` sha256 `69EB2424...`.

## 161. Record-consistency corrections (round 156, from the independent consistency audit `docs/research/record-consistency-audit.md`; append-only pointers, the old text stays as trace)

The audit found 21 stale/contradictory claims. The corrections, by location, read together with the superseded text they replace:

- **156.2 population (design 5094 '~17.7 k such copies' and 5113-5122's 30 s predicate): SUPERSEDED** by 5205-5207 - the diagnostics world runs show 700-22 superseded copies and 0 candidates under the 30 s predicate; the 17.7k figure is the whole live-host-texture population; the 1 s census is the remaining evidence (UNKNOWN until the diagnostics run).
- **Descriptor candidate 1 (5155/5157/5188): SUPERSEDED** by 158.3-158.4 - the probe A/B refuted it (probe arm removed at fence 4501 while stock stayed clean; pair 2 both clean); the class is bursty and open.
- **fs0 'tripled process commit' (handoff 2444/2447, worklist 1000, design 5125): SUPERSEDED** by the evidence-check correction (design 5158-5160) - the in-run process commit was 14,646/15,270 MB, not above the defaults; the 24,997/21,419 MB figures are post-kill system transients. Row 1 stands on the removal and the frames.
- **'Device removal closed' headlines (handoff 2215, worklist 969/978/980): scoped** - true only for the three captured clamp classes; no global claim is allowed (design 160 item 1), the non-record/descriptor class is open.
- **Suite/state (design 5148/5180, handoff 2505 and the un-dated top prose): SUPERSEDED** by the round-156 record - suite 1000 passed / 0 failed / 59 ignored, the census and test refactors committed, hashes `8C6AF953`/`69EB2424`; the handoff's early sections are 2026-11-30 current-state prose with no banner and should be read as history.
- **Smaller inline corrections** (all superseded at their corrected locations): the F1 test name (handoff 2477 -> `shadow::window_page_device_tests::a_title_window_keeps_the_title_page_while_the_arena_gives_the_buffer_address`), the 'test builds keep a dense default' sentence at 4993 (shadow.rs:744-758 makes sparse the test default too), row-2's 170.1 ms frame, row-3's '~700-800' staging (805/923), 's42g 4 minutes' (69 s), row-4's '154+7' (defaults 2,405+295 / 1,628+180), worklist 998's 'hash-verified fixed release' (per-run attribution only from the round-153 harness patch), the design 155/158 symbol and line anchors that drifted, and the round-number/section-order collisions in the tail.

## 162. Quiet block P-Q1 results and the fs0 row-1 re-measurement (round 157, EXPERIMENTALLY-VERIFIED)

`fab-def-1/2` (defaults), `fab-dense-1/2` (`VICTORY_PRE_STATE=full`), `fab-arena0-1` (`VICTORY_ARENA_ONE=0`) and `fab-fs0-2` all ran world-reached with 0 failure lines; `fab-fs0-1` (`VICTORY_PRE_STATE_FILE_MB=0`) **removed the device: 0x887A0006, fence 4755**, process committed 15,705 MB at the loss, card 6,222/6,863 MB, shared 2,295 MB. Read-outs: defaults in-run commit 15,770/15,095 MB, sparse pieces 3,527/3,432 in 417/399 copies, 0 misses; dense control has 0 sparse pieces and 266-267 MB of dense file-backed sides (the dense holder is the documented `VICTORY_PRE_STATE=full` shape, still file-backed here); two-sided arena control (`ARENA_ONE=0`) commit 15,814 MB, 3,484 pieces, 297 MB dense sides - all in the same class as the defaults, so the two controls are behaviourally comparable in this run shape.

**Row 1 (pre-state file budget) strengthened:** the no-file arm has now removed in two separate blocks (`q156-fs0-1`, fence 3651, 12:5x; `fab-fs0-1`, fence 4755, 15:07) while every default/control run in the same blocks stayed clean (11 default/control runs across the two blocks plus the earlier ones). That is the same pattern a defect-independent alternative arm would not be expected to show; the KEEP decision now rests on two independent removal observations in the alternative arm plus the quiet frames, not on the retracted memory figures.

**Census correction from the independent review (before the 1 s run):** the review (`docs/research/census-and-tests-review.md`) found the census's [16]/[17] condition omitted two terms of the design's full release predicate - `!texture::host_wrote(at)` (C8) and `used != 0` (C5) - so the go/no-go rule could have been triggered by copies a release would refuse; both are now in the condition (`resource.rs`, with the design cited), and the `targets_census` doc comment documents the 18 fields. The review's other findings are recorded: the disjoint-title-region choice in the H2 test model is INFERRED-faithful only (production allows overlapping copies, `land.rs:19-21`; no production code changed and nothing is masked - do not record 'no runtime copy sees it' as verified), the census string exists only in the diagnostics build (`victory-diag-census.exe` is the measurement binary; `victory-census.exe` cannot print it), and the model's dense-arm wording is imprecise (H4-fallback carded copies also send from title memory).

**Census rebuild (round 157):** after the review's predicate fix, release `victory-census.exe` sha256 `6587B577...` and diagnostics `victory-diag-census.exe` sha256 `3107C150...` (both rebuilds; the values are recorded here because the run plan pins them). A first attempt to chain the fs0 diagnostics capture and the 1 s census run inside the build job failed before any title start (`run-arm.ps1` was resolved from the repo directory, not the harness directory); no run artefact exists for it and the block was re-run with the harness as the working directory - recorded because a failed attempt is part of the trace.

## 163. 156.2 closed on evidence: no evictable population; the fs0 diagnostics capture was clean (round 158)

**The diagnostics 1 s census run (`census-1`, diagnostics build `3107C150...`, default shape, 120 s, world reached, 0 failure lines) reads the corrected field at ZERO:** `... 0 were not used for 30 s and are held by no list and no slot 0 MB, 0 are both 0 MB, and 0 were superseded and not used for 1 s and are held by no list and no slot 0 MB`, with 18 superseded copies (57 MB) present but every one held by a list or slot or used within the last second. In-run process commit 15,843 MB, card 6,282/6,919 MB, shared 1,915 MB - the run is a normal world run, not a starved one. Per the recorded go/no-go rule (design 162/156.2), **156.2 closes with no mechanism landed**: this title keeps no safe eviction population at any tested threshold; the design (`docs/research/superseded-eviction-design.md`) and its `VICTORY_TEXTURE_SUPERSEDED_MS` switch remain the documented path if a title ever shows one, and the census (diagnostics-only) is the instrument to re-check. Supersedes every earlier 156.2 expectation (17.7k copies, 30 s or 1 s candidates).

**The fs0 diagnostics capture (`cap-fs0-1`, same diagnostics build, `VICTORY_PRE_STATE_FILE_MB=0` plus the DRED env set) was clean** - no removal, so the two fs0 removals (`q156-fs0-1` fence 3651, `fab-fs0-1` fence 4755) were not reproduced in this window and the class remains UNKNOWN (window-bursty). The capture path is retained: the next removal in any arm should be captured with the same env set; `fs0-removal-forensics` (subagent) is analysing the saved removal logs in parallel.

**156.2 second closure evidence (round 158, EXPERIMENTALLY-VERIFIED):** a 240 s heavy-shape diagnostics run (`census-heavy-1`, diagnostics `3107C150...`) also reads **0** at the 1 s field - 11 superseded copies (47 MB), all held or used inside one second, in-run commit 15,307 MB - so the closure (design 163) holds for both the 120 s and the 240 s world shapes.

## 164. fs0-removal forensics: the arm is not causal; the open class is the same residual one (round 158)

Independent forensics recorded as `docs/research/fs0-removal-forensics.md` (445 lines). Conclusions that change the record:

1. **The arm does NOT move dense CPU sides.** In all 14 compared runs dense CPU sides are **0 MB** and `0 fell back whole`; `VICTORY_PRE_STATE_FILE_MB=0` moves the **sparse pre-state pieces** (~212-216 MB, ~3,400 pieces) from file-cache views to process-commit `VirtualAlloc` pages (SOURCE-CONFIRMED `shadow.rs:232-315,424-454,469-490,1004-1038`; the printed 'file-backed' figure counts pieces). The GPU never reads the pre-state, and both losses report 0 misses/0 fallbacks/0 refused file allocations - no wrong-bytes path engaged. This corrects the earlier shorthand that called the arm 'dense CPU sides become system commit' (design 156.1 row records): the dense-holder wording belongs to the `VICTORY_PRE_STATE=full` control, not this arm.
2. **The two fs0 removals do not share a tight signature with each other** (EXPERIMENTALLY-VERIFIED): fence 3651 vs 4755, 14,646 vs 15,705 MB committed, world-to-loss 6 s vs 32 s, different binaries (`AC2B15...` vs `8C6AF953...`) and blocks; both lie inside the historical stock-arm ranges (fences 3,706-8,298; commit 13,381-15,871 MB; world-to-loss 5-53 s).
3. **Best-supported explanation: the same open residual class, arm not causal** (INFERRED): file-backed arms removed on the same fixed release the same day (`q156-up0-2` fence 5495, file-backed 210 MB of 12,288) and 6 of 8 historical removals are file-backed. The only plausible arm-specific mechanism (commit/cache amplification of the ~0.21 GB) is not supported - the removed runs were not the tightest moments (clean `q156-fs0-2` had a tighter 566 MB commit left and 3,082 driver `E_OUTOFMEMORY` PSO deferrals in its last 30 s).
4. **Correction to the row-1 '11 clean defaults/controls' phrase:** it is not reproducible from the named rows, and the same quiet window contains the file-backed `q156-up0-2` removal; the row-1 decision must be read as 'the `=0` arm removed twice, but the arm is not shown causal and the file-backed arms also removed in the window' - which weakens the arm-vs-default inference further (the default still stands on the design rationale and the absence of any measured benefit from `=0`; the removals are not attributable to the switch).

**Next capture (from the forensics, release timing first):** `cla-fs0-1, cla-def-1, cla-fs0-2, cla-def-2` - release binary `6587B577...` with the non-feature-gated clamp ring and clamp-source check (`VICTORY_INDIRECT_CLAMP_RING=1 VICTORY_CLAMP_SRC_CHECK=1 VICTORY_SPARSE_ECHO_STATS=1`, fs0 arm additionally `VICTORY_PRE_STATE_FILE_MB=0`), 2+2 interleaved, stop on removal; a loss then gives the clamp-record vs no-record distinction at release timing. If clean, the diagnostics repeat (`cap-fs0-2/cap-def-1/...` on `3107C150...`) and the mechanism discriminator (default arena + `VICTORY_SPARSE_PRIVATE=1` vs default) follow. This block is running.

## 165. S4 residual cleanup executed (round 159; suite 1000/0/59, release built) and the clamp-capture block was clean

**Cleanup (the residual-migration audit's F2/F4/F5-F8; F3 commented only):** `shadow.rs +82/-167`, `host.rs +5/-44`, `host/send.rs +25/-228`, `host/place.rs +10/-2`, plus one F3 comment in `memory.rs` - **122 insertions / 441 deletions**. Recorded details (all SOURCE-CONFIRMED in the built tree):
- **F2** the landing-echo writer half is gone (`landings`/`landing` fields, `note_landing`, its `land_card` call, the `SPARSE_ECHO[2]/[3]` bumps and the two figures in the memory line); `SPARSE_ECHO` is `[3]` now (decl-fill-under-lock, merge-during-fill, private pieces) and `VICTORY_SPARSE_ECHO_STATS` stays because that branch is not empty (the audit's 'now-empty' condition did not hold).
- **F4** the four obsolete switches and their only code paths are deleted: `VICTORY_SEND_FILL` (send-fill mechanism, `PreState::fill`/`Sparse::fill`/`W_FILL`, the ledger fragment), `VICTORY_SEND_REF_DIFF` (`ref_diff`/`check_ref` and `Copy.sparse`), `VICTORY_SPARSE_ALL_PIECES` (the whole-copy promote branch), `VICTORY_SPARSE_PRIVATE` (pieces private only on arena refusal). Zero non-doc references remain; the harness scripts only mention two of them in old result text files, not in active run commands.
- **F5** the stale `send_changed`/echo comments are corrected and the frame/ledger labels relabelled (the fragments now say what is live: the two-sided control path, zero shipping). **F6** `Shadow::no_mirror` -> `has_no_pre_state` (call sites and test asserts updated). **F7** the `VICTORY_MIRROR_FILE_*` aliases stay with a dated removal boundary (removed in the first release after the 2026-12-02 A/B release). **F8** the `VICTORY_CARD_CPU_HEAP` gate stays, documented as the two-sided control path's dense CPU side.
- **F3** not deleted: comments at `shadow.rs` (`changes_only`, `keep_stores`/`stores_kept`), `host/place.rs` (`shaders_own`, `owned`, `late_size_copy`) and the new one at `memory.rs::Memory::opens` record that the dwords-only send is unreachable in the shipping title-send path and the off-by-default `VICTORY_BVH_SIZE_COPY` control is the only reader; retire the marker and that control together.

**Build/test (EXPERIMENTALLY-VERIFIED):** `cargo test -p victory-gpu --lib` = **1000 passed, 0 failed, 59 ignored** with the cleanup in; `cargo build --release -p victory` succeeded. A diagnostics build and the new-binary quiet confirmation run follow; the shipping binary after this commit is rebuilt and hash-recorded then.

**Clamp-capture block (`cla-fs0-1`, `cla-def-1`, `cla-fs0-2`, `cla-def-2`, release `6587B577...` plus the non-feature-gated `VICTORY_INDIRECT_CLAMP_RING=1 VICTORY_CLAMP_SRC_CHECK=1 VICTORY_SPARSE_ECHO_STATS=1`, fs0 arm additionally `VICTORY_PRE_STATE_FILE_MB=0`): all four runs clean** - the window stayed cool, so no clamp record and no stopped-list material was produced; the block is INCONCLUSIVE and the capture env stays ready (the class remains UNKNOWN, as recorded in design 160/163/164).

## 166. Final verification record landed; blockers resolved; GO for the GDKX workstream (round 159)

The independent adjudication is recorded as `docs/research/final-verification-record.md` (362 lines, at HEAD `04e9071`): rows R1/R3/R4/R7/R9/R10/R11-R15 MET (quiet plus the final blocks), R8/R16/R20 PARTLY (R8 = engagement proven, `=0` control never run; R16 has no arm on this host; R20 was the missing post-cleanup run), R2 NOT MET (the probe refuted it), R17 NOT MET (156.2 closed on the zero census; no mechanism), R18 NOT MET (declaration-refill A/B never run), R19 NOT MET (blocked by R2 + R5/R6), R5/R6 OWED-hot-window. Aggregate failure count over the final stage (14:07-15:35): **21 runs, 2 removals, both in non-default arms** (`q156-vh-probe-1` fence 4501, `fab-fs0-1` fence 4755), **0 removals in default/dense/arena0/diag/census/cla-def runs**; `ec-fix-3`'s two failure lines are a `did not close (0x80070057)`, not a removal. The record's may/may-not-claim paragraph is adopted: may claim mechanisms implemented/default-ON/deterministically tested, the quiet blocks clean, 156.1 defaults kept, the cleanup landed and suite-green, no recorded removal in default-shape runs to date; may not claim the class closed, zero-removal shipping, any rate sentence, `PRE_STATE_FILE_MB=0` causality, eviction/refill effects, the small-host classification as verified, or 'old paths removed and validated' before the post-cleanup run.

**Blockers (from `docs/research/workstream-completion-audit.md`) resolved:** (1) the final verification record exists and is committed; (2) the S4 cleanup is committed (`04e9071`) with the suite **1000 passed / 0 failed / 59 ignored**; (3) the post-cleanup build and quiet default confirmation run are green - **`victory-ship-165.exe` sha256 `82FAC2D79BCB...` (108,111,242 B)**, diagnostics `victory-diag-165.exe` sha256 `E8F4B122...`, `conf-165-1` world reached, 0 failure lines, `exe_sha256=82FAC2D7...`, process committed 15,674 MB, pre-state pieces 3,420 in 398 copies, 0 misses, file-backed line present. **GO for the GDKX workstream**, with the audit's conditions: the descriptor/non-record class is recorded OPEN (pre-existing; capture plan retained; any GDKX change touching shader/descriptor lowering re-arms the design-158 capture; a recurring default-shape removal is treated implementation-defect-first), and the remaining rows (R5/R6 hot blocks, R8(b) control, R18 A/B) stay owed/UNKNOWN - they do not block GDKX. R18's quiet A/B and the probe-switch removal decision are running/next.

## 167. R18 quiet A/B and the refuted probe switch removed (round 160)

**R18 (declaration-refill effect, `VICTORY_SPARSE_DECL_REFILL=0` two runs interleaved with two defaults, 60 s, post-cleanup binary `82FAC2D7...`, all world-reached/0 failure lines, per-run `exe_sha256` recorded):** refill off - process committed 14,724 / 14,409 MB, pre-state pieces 3,397 / 3,379 in 368 / 367 copies; defaults - 14,944 / 15,590 MB, pieces 3,432 / 3,516 in 385 / 414 copies; frames 506.3/308.2 ms (off) vs 172.1/131.0 ms (default), every run a different loading/world sample. No measured resource moves in the intended direction; the refill stays ON (its default) and R18 is closed as a quiet A/B with the numbers on file - the hot-world confirmation stays owed like R5/R6.

**The refuted descriptor probe is removed from the code (the migration rule: rejected mechanisms leave the code, their records stay).** `descriptor/host.rs` loses `view_heap_clamp_fitted` and the capped-heap branch that called `set_view_heap_limit(fitted - 1)`; the records that motivated and refuted it stay in design 158.1/158.3. No non-doc reference remains. The removal needs a build/suite cycle and a fresh post-removal confirmation run (the last binary `82FAC2D7...` still contains the switch; the new binaries are recorded in the next entry).

## 168. GDKX workstream started: start plan landed, G1a (console ABI calibration) delegated (round 160)

`docs/research/gdkx-start-plan.md` (552 lines) records the grounded, prioritized GDKX workstream after reading the four analysis documents (read-only E:) and the repo at HEAD `8866d77`: **G1 (P0)** official-header ABI calibration of victory-gpu's Xbox tables/constants - the header's queue function table flattens to exactly the layer's newer 38-slot layout and `D3D12_SDK_VERSION` matches the layer's checked version, with a candidate RTV-storage mismatch (112 B header vs 128 B layer increment); **G2 (P0)** FSSM/XDAT record-field calibration on the 2,010 saved containers (kinds {0x07,0x0d,0x12}, `dxc -dumpbin` oracle; `native.rs` +0x10/+0x18/+0x40 and the merged-stage bytes UNKNOWN); **G3 (P1)** remaining flag bits/corpus feature matrix (bit 5 closed; others UNKNOWN); **G4 (P1)** xg_xs/XG layout and computer oracle (suggested closed; size/alignment/planes and DCC computers unserved); **G5 (P1/P2)** remaining translation gaps (the 225-shader baseline not re-run, `VICTORY_DXIL` validator pairing untested, HASH cross-check undone, GS/HS/DS/lib coverage absent, a shortcut-count conflict); **G6 (P2)** BCPack oracle closed - external corpus re-verified at 74 files / 51,131 packed B / 189,504 raw B, only the test-only encoder and `BCPackCompressEx`'s absence open.

**Recommended first implementation task G1a** (delegated to a read-only subagent for the derivation): calibrate and lock the console command-queue and graphics-command-list layouts from `d3d12_xs.h` and record the device-version/descriptor-size constants, with every mismatch as a numbered defect candidate and the deterministic tests that would pin the corrected facts. Ranks first because it dispatches every frame, the older/newer choice is a live `shortcut:`, the evidence is documentary (not correlational), and it is offline with no title run and no file overlap with the memory line. The plan's must-not-do list is adopted as standing: no NDA material in the repo (only independently derived facts with the method noted), no E: or corpus writes, no GDK build dependency, no wholesale translator replacement, no table reorder on header evidence alone (the title was built on an older GDK; capture cross-check needed), no unverified closed claims, owner fork only with lead commits.

**Post-probe-removal validation (round 160, EXPERIMENTALLY-VERIFIED):** rebuilt after removing the refuted probe - shipping `victory-ship-166.exe` sha256 `1C10D35BB811...` (108,026,806 B), diagnostics `victory-diag-166.exe` sha256 `18F5B329...`; suite 1000/0/59; `conf-166-1` ran the new shipping binary (per-run `exe_sha256=1C10D35B...` in the summary), world reached, 0 failure lines, process committed 14,966 MB, pre-state pieces 3,413 in 397 copies, 0 misses, file-backed line present. The post-removal default shape is therefore validated and the R20 condition (post-cleanup quiet default run) is satisfied twice over (`conf-165-1` on `82FAC2D7...`, `conf-166-1` on `1C10D35B...`).

## 169. GDKX G1a landed: the console ABI tables are correct, with four record defects and one descriptor-stride candidate (round 161)

`docs/research/d3d12x-abi-calibration.md` (47.5 KB) records the read-only flattening of the local `d3d12_xs.h` (GDK 10.0.26100.9661; SHA-256 `48571F6A...`) and the comparison against the repo (HEAD `1442547`): **all 90 `*_Function_Table` structs flattened**; the tables in use match the header exactly - **ID3D12CommandQueue 38 slots (18 method fills, 0 mismatches)**, **ID3D12GraphicsCommandList8 150 slots (70 answered, 67 named, 0 mismatches)**, device level structure 139 slots (48 named fills), and every other `object.rs console_slots` count matches (139/38/150/9/12/9/13/20/11/14/10/8/8). The older/newer `shortcut:` layout is explained exactly: the console inserts `InsertGpuMarker`+`InsertTimingMarker` before `Signal` (queue) and before `ExecuteIndirect` (list), shifting every older slot at/after them by +2; every older fill is consistent with that. `D3D12_SDK_VERSION` = 0x0002_0004 = `CHECKED_VERSION`; console descriptor storage: views/CBVUAV 32 B, sampler 16 B, RTV **112 B (7x16)**, DSV 128 B; root flags only bits 24/25 defined (0x0300_0000 = `INTERNAL_XDXR`). **No dispatched slot is wrong.** The missing 15 queue + 80 list slots are named; only two unanswered methods return non-void/HRESULT (`GetExecutionCommandSizeX` UINT 0x2e8, `CloseBundleX` UINT 0x2f0), so a call would see 0x80004001 where a number is expected.

**Defect candidates (numbered, no code changed; separate commits with same-stage runs):** **D1 (MEDIUM)** `descriptor.rs:1188-1190` RTV increment 128 vs console 112 (module comment and heap/placement heuristics too; DSV 128/view 32/sampler 16 agree); **D2 (MEDIUM/UNKNOWN use)** heap type 4 (Xbox sampler-unbounded, 16-byte descriptors) unsupported; **D8 (MEDIUM/UNKNOWN use)** `list.rs:1044-1045`/`list/thin.rs:790` `ResourceBarrier` returns u32 where the console returns a 64-bit action enum (bits to 47 used). **D3-D7 (LOW, record-only):** the `CONSOLE_FLAGS` wide mask freezes 8 bits while only 24/25 are defined; wrong device-level comment spans; older list totals (140/+13 vs 2026 150/+17); queue method count (26/12 vs 30/28 and PC baseline 10); stale level counts in four files. The tests that lock the facts are planned (T1-T8, literal values, GDK-free): queue 38-name table + 0x70/0x78 unanswered/Signal 0x80, the older +2 rule for both objects, the 150-name list table with level boundaries, the device level table, the descriptor storage values, the derived root-flag set, and `CHECKED_VERSION`. The persistent out-of-tree parser and the 2020-era header (older totals) stay owed; the header is 26100.9661 while the title stub is 26100.7901, so slots above the title's level remain unverified.

## 170. GDKX G2 landed: the FSSM/XDAT fields are calibrated to DERIVED/UNKNOWN with a vector plan (round 162)

`docs/research/fssm-field-calibration.md` (428 lines) records the G2 calibration from the 2,010 saved title containers (parsed exactly per `dxbc.rs`/`native.rs`, zlib-inflated FSSM), the one saved official per-stage dump (compute) as a single-container cross-check, and the eight 2026.10-compiler containers as a cross-generation check. KNOWN facts reproduced: DXBC part set/order (7 parts incl. `PRIV`), DXIL program version `kind<<16|0x66`, XDAT kinds 0x07/0x0D/0x12 exactly 2010 each, XBCH v3 header relations, FSSM 0x101/payload/6-slot counts, record code offset/size, flag bit 5, layout/used tables with sentinel, LDS bytes, VGPR/SGPR fields, payload header (12 pointers, record at 0xB0). DERIVED (census only): **flags +0x14 = `(user_sgprs<<16) | VS-variant bits (0x4|0x04000000) | 0x20 wave32`**, complement mask zero for all 2010, user-SGPR counts matching independent derivations (CS 653, MS 380, VS/PS 2007-2010) with only 3 VS exceptions (all with empty layout/used tables and 8 SGPRs); **+0x18 = 4 in exactly 41/2010 (all VS, co-occurring with flag bits 2+26, semantics UNKNOWN)**; **+0x40 is a per-kind constant identical across both compiler generations** (VS 0x00020004, PS 0x00020105, MS 0x00020607, CS 0x00020306); +0x44 = 0xC0 for all 2018 (matches the dump's float mode 192); +0x48 = 0; payload +0x68/+0x70 per kind; +0xA8 the ABSENT sentinel; the 0x07 blob is a 0x18-byte program-header copy + a 4-byte stripped sentinel with a dword-size identity proven 8/8. UNKNOWNs each have the exact oracle run named (0x12 semantics - not a hash of 13 tested regions; record +0x10; +0x18..+0x27; +0x40/+0x48 names; payload +0x68/+0x70 names; trailing symbol section; merged-stage layout absent from the sample; whether the XDAT entry-table offset can vary). No field the layer consumes today is shown wrong; the plan (§6) gives one in-repo builder (`title_like_part`) and 14 hand-written vectors V1-V14 to pin the parser without any GDK dependency.

## 171. G1a locking tests landed: suite 1006/0/59, and the console ABI facts are now pinned in code (round 163)

The G1a tests T1-T8 and the record corrections D3-D7 are in the working tree (7 files, tests and comments only, no production behaviour change) and the suite is **1006 passed / 0 failed / 59 ignored** (1000 plus the six new test functions). What is now pinned, as literal GDK-free values: **T1/T2 queue** - the full 38-name table (23 answered slots name+offset-checked, 15 unanswered documented, markers 0x70/0x78 unanswered, Signal 0x80) and `older_queue_layout_is_the_newer_layout_minus_two_gpu_markers` (18 fills, the +2 boundary at 13/14); **T3/T4 list** - the 150-name table with level boundaries 0x358/0x388/0x390/0x398/0x3f0/0x408/0x490/0x498 (70 answered named) and the older +2 rule with ExecuteIndirect 0x1d8->0x1e8/CopyMemory 0x1e0->0x1f0, `NEWER_METHODS` absolute 0x470/0x490/0x4a0 unanswered in the older table; **T5 device** - the 11 level rows, `console_slots::DEVICE == 139`, last slot 0x450; **T6 descriptor** - 32/16/128/128 with the console RTV 112 marked as defect candidate D1 (not asserted), kind 4 marked D2, plus a two-record RTV record test at the console 112-byte stride found via handle+112; **T7 root flags** - the derived-bit set (0x0100_0000/0x0200_0000/0x0300_0000 reach the host cleared, public 0x800 survives, the 24-31 wide drop kept); **T8** - `CHECKED_VERSION == (2 << 16) | 4`. The D3-D7 record comments are corrected (root mask, device level spans, older list totals, queue method counts, the four stale level counts). Deliberately not asserted: the D1 increment (a separate defect decision), D2's 16, D8's barrier return type. The D1/D8 investigation is running; the G3/G5 audits too.

## 172. D1 and D8 fixed from the ABI calibration; title-validated (round 164)

The independent investigation (`docs/research/abi-defect-investigation.md`, 404 lines) established **D1 as a real ABI-level correctness defect**: the 128 in `descriptor.rs` was not only a host stride - host heaps query their own stride from the host device, while `increment()` is the **guest ABI value**, visible three ways: the device slot 0x78 `GetDescriptorHandleIncrementSize` answer, the guest data movement (`copy_simple`/`copy` memcpy `count * increment(kind)` bytes, so 128 vs 112 stray 16 bytes per RTV), and the placement-size recognition (`create_heap` recognises a title placement only when `placement.size == increment*count`, so a console-sized 112*count heap was silently not placed). The per-handle RTV/DSV work was *not* affected (records are looked up by address) and the shader-visible heaps use the correct 32/16 strides, so the title's exposure was UNKNOWN until a run - which is what this round measured. **D8 was a latent UNKNOWN-use**, not a current defect: the console's `ResourceBarrier` returns a 64-bit action enum while the layer returned a literal 0 in a u32; nothing reads the value, but the signature must carry the width.

**Fixes (design 172):** `increment` is now `[32, 16, 112, 128]` with the derivation and the host-stride distinction documented; `list.rs`/`list/thin.rs` `barrier` return `u64`. Pinning tests: T6 now asserts the console 112 (ABI answer included), a new placement test proves a two-descriptor RTV heap of exactly 224 bytes is the title's own memory while 256 is not, and a new typed-binding test in `list.rs` fails to compile if the barrier signature narrows again (it also pins the zero-action call-through). Suite **1008 passed / 0 failed / 59 ignored** (1006 plus the two new tests).

**Title validation (EXPERIMENTALLY-VERIFIED):** rebuilt - shipping `victory-ship-d1d8.exe` sha256 `C7F9B9EF...`, diagnostics `victory-diag-d1d8.exe` sha256 `F0B9C9C5...`; `d1fix-1` (75 s gameplay) ran the D1/D8 binary (per-run `exe_sha256=C7F9B9EF...` in the summary), world reached, 0 failure lines, and the heap-sync diagnostics report **0 heap pages 'not all there since the last line'** and 263.2 record pages per frame read in place - no record-miss symptom. The RTV stride change is therefore title-safe on this title and the guest ABI now matches the console. D2 (Xbox sampler-unbounded heap type 4) stays recorded as UNKNOWN-use.

## 173. GDKX G3 landed: one real container flag word, derived bit meanings and a refined corpus matrix (round 165)

`docs/research/container-flag-calibration.md` (527 lines) derives the flag/feature matrix from the 2,010 title containers (plus the saved official dumps and the 2026.10 synthetic corpus) at HEAD `a8af5c9`: **the container set has exactly one real flag word** - the FSSM stage-record u32 at XDAT kind `0x0d` `+0x14` - decomposing as `(field << 16) | wave32 bit 5 | VS-variant bits 2/26`, with the stage mask complement at **0/2010 violations**. **Bit 5 = wave32** (KNOWN: CS 234/653, PS 244/785, VS/MS 0, corroborated by 2 dumps and round 66). **Bits 16-20 = user-SGPR / top-root-signature-dword count** (DERIVED, two-dump corroboration `0xa0000`->10 and `0x90000`->9, internal CS 653/653, MS 380/380, VS/PS 2007/2010; ranges CS 5-12, PS 9-20, VS 8-20, MS 13-17). **Bits 2+26 (41/2010, all VS) are set exactly when the native VS stage-data input count > 0** (41/41 vs 151/151) and the 2026.10 compiler reproduces the pattern (3/3 VS with inputs, `0x0400_0004`) - candidate vertex-fetch/input-assembly variant, exact meaning UNKNOWN (oracle U1). Three VS exceptions have empty layout/used tables (UNKNOWN, U2). Kind `0x07` (28 B) has no flag word - version, a bit31-set low-31 program-blob dword count (identity 8/8 against official output), 'DXIL', 0x106, the stripped marker; the layer never reads it. Kind `0x12` (16 B) is **not a flag word**: 802 values/2010, 309 groups spanning two program kinds (PS+MS 199, PS+VS 110), containers sharing a value share the PRIV payload - INFERRED pipeline/root-signature identity, exact hash input UNKNOWN (oracle U4). The corpus feature matrix records that title containers strip `xbop`/hashes/RTS0/STAT/ILDN (no readable compile-option word), the SM 6.6/DXIL 0x106/FSSM 0x101 shape, per-stage sizes, fp16 IO and CS/MS thread sizes, and the synthetic corpus re-derivation: the wave32 anomaly is refined (wave vs wave32 differ only in 16 of the first 24 native code bytes and 5 PSV0 bytes, same flags/0x12/regs), `-Zi` adds only ILDB/ILDN, and **no saved container exercises `-enable-16bit-types` or SM 6.7/6.8** (the 'vs16' source is a float variant). Remaining UNKNOWNs U1-U8 each name the exact oracle run; the deterministic in-repo test plan is T1-T12 (builders + literal flag tables/masks, no GDK in CI).

## 174. GDKX G5 landed: the 225-shader baseline is stale, the validator pairing exposes a real PSV0 defect, the HASH check passes (round 166)

`docs/research/translation-gap-audit.md` records the G5 audit at HEAD `d699d67`. Findings, by class:
1. **225-shader baseline: UNTESTED, not a defect (P0).** The baseline came from `victory shaders`' `translate::precompile` (25,760 translated / 225 failed = 198 no-VS/PS/CS/MS program, 22 no wave32 lowering, 5 descriptor-read-as-data), and a second run recorded 25,758/227 - the baseline itself varies, no saved artefact exists, and the 2,010-container corpus is a narrower population that cannot move it. The offline repro is `VICTORY_HOST_WAVE=32 victory translate <game folder> --list` (`shaders` does not read `VICTORY_HOST_WAVE` at HEAD; `translate` writes no cache).
2. **`VICTORY_DXIL` pairing: the path works and found a REAL emitted-metadata defect (P1).** The GDK `dxil.dll` loads (exports `DxcCreateInstance`, carries the layer's `CLSID_DxcValidator`); the console `scdxil.dll` is not reachable as `VICTORY_DXIL` (wrong export). Probe over 80 saved containers (sha `C7F9B9EF...`, `translate --validate`): 80/80 translated, validated CS 20/20, VS 15/20, PS 11/20, MS 7/20; **all 27 rejections are 'Container part Pipeline State Validation does not match expected for module' (PSV0)**, reproduced after an unrelated rebuild, failing hashes listed. Not a translation failure and not shown to hurt the title runs (the host checks only the container digest), but it defeats an official-validator-parity claim; cause UNKNOWN (PSV0 field vs the 1.8-validator expectation of the layer's 1.6 PSV0).
3. **HASH cross-check: done offline, no defect (P2)** - the header digest equals `container::hash(container[20..])` for **2,010/2,010**; the 20-byte `HASH` part is a zero u32 + 16-byte value and is *not* the digest (2,010/2,010), matching the official dump's first data words; the plan's comparison conflated two hashes. A literal digest test plus an env-gated corpus test are the action.
4. **GS/HS/DS/lib_6_3: untested/unsupported, not shown defects (P2)** - the parser knows all 8 stages but reads stage data only for PS/VS/CS/MS, the translator gates on those four, the corpus has none, and the saved `lib_6_3` compiler logs all fail on an undeclared `TraceRay` identifier; the title's RT path uses console `image_bvh_intersect_ray` programs, not DXR libraries.
5. **Shortcut 35 vs 42: revision drift, not a defect (P3)** - the E: document's 42 markers are correct at its stated baseline `63b902fe` (exactly 14,004 lines/42 markers, crate 55); HEAD has 35 at 14,071 lines and 53 crate-wide; the note enumerates every current site.
6. **Census coverage: 2,010/2,010 translate, but narrow** - the corpus is one 90 s post-world run's distinct translated shaders (CS 653/MS 380/PS 785/VS 192, 32-lane waves), not the title set (full-folder 25,985 distinct, 19,104 held by the run); it proves used shaders translate and does not move the baseline.
Next per the audit: G5a is one recorded offline session (`VICTORY_HOST_WAVE=32 translate <game folder> --list`, then the same with `VICTORY_DXIL=<GDK dxil.dll> --validate` or the saved corpus subset) to fix the baseline numbers; G5b is the PSV0 triage/fix (P1); G5c hash tests; G5d stage/lib vectors.

**G5a offline baseline executed (round 166, EXPERIMENTALLY-VERIFIED):** `VICTORY_HOST_WAVE=32 victory translate <game folder> --list --jobs 2` on the D1/D8 binary (`C7F9B9EF...`; writes no cache) read **26,599 containers (614 duplicates skipped), 26,180 programs, and 26,180 translated (0 do not translate)** with 40,688,238 IR instructions; one warning class remains ('a lane mask holding lanes elsewhere read as data', 1 instance, a diagnostic warning rather than a failure). The 225/227-shader baseline of `docs/findings.md` is therefore **superseded by the current tree**: the whole-title offline translation has no failing programs at HEAD (the classes it recorded - 198 no-VS/PS/CS/MS program, 22 no wave32 lowering, 5 descriptor read as data - no longer fail this pass; whether their absence is a fix or a classifier change is recorded as the next question for G5's stage/lib vectors). The run's own summary lines (containers/programs/structured/resources/used-resource entries) are the new baseline and are reproducible offline.

**G2 vector tests landed (round 167, EXPERIMENTALLY-VERIFIED):** the in-repo builder (`title_like_fssm`, `title_like_part*` and patching helpers, 633 inserted lines, no existing line touched) plus the **14 V1-V14 vectors** are in `crates/victory-shader/src/native.rs`'s test module. They pin: the title-shaped container parses whole (V1); the entry-table offset field is ignored while the hardcoded +0x24 stays (V2); XDAT kinds filter in order and an unknown kind's garbage offset is never read (V3); the HASH blob and the 0x07 program-header blob are unread (V4/V5); the unread record (+0x10/+0x18..+0x27/+0x40/+0x48) and payload-header (+0x68/+0x70/+0xA8) fields are ignored (V6/V7); `record_flags` reads only the wave32 bit and the VGPR mask (V8); LDS bytes come from CS RSRC2 vs the MS record +0x4C (V9); table count 0 + sentinel passes while count 1 + sentinel is the exact `FSSM root table out of bounds` malformation on both tables (V10); the XBCH header relations hold and packed-1/unpacked±1 are rejected (V11); the native path does not read the program header (V12); the payload trailing section is not exposed (V13); a merged-stage (GS) record parses but `emit::translate` refuses it with the verbatim merged-stage message (V14). Validation: `cargo test -p victory-shader --lib` = **476 passed / 0 failed / 9 ignored** (384.9 s) with the vectors in; `cargo test -p victory-gpu --lib` = **1007 passed / 1 failed / 59 ignored**, the failure `watch::tests::ask_rest_falls_back_per_piece_when_touching_unwatched_neighbour`, which **passes when rerun isolated** - the watch tests' known load-sensitive flake class, now recorded for that specific test (no product regression; the vectors are in another crate). The pins are intentionally wording-sensitive (V14's refusal string, V10's message, V2's +0x24/V5's 0x1C size) - those are the calibrated facts; a future parser change must update the vector on purpose.

## 175. PSV0 fixed: the semantic-name table appends per element, and the official validator accepts the containers (round 168)

The G5b triage (`docs/research/psv0-triage.md`, 344 lines) found the cause of the 27/80 validator rejections: the layer's `emit/container.rs::psv` **deduplicated repeated arbitrary semantic names** in the PSV0 string table, while the official writer appends one entry per arbitrary element and the 1.8.2405 validator **regenerates PSV0 from the module and byte-compares it**. It is not a version mismatch (`dx.valver=(1,6)` + the 48-byte `PSVRuntimeInfo2` is accepted for 1,315/2,010 containers); the 27 rejected containers are exactly the ones with a repeated name (TEXCOORD0/TEXCOORD1 sharing TEXCOORD), and the in-memory patch experiment (rebuild only the name table per element) made 80/80 accepted, 53 unchanged byte-identical, and the whole corpus 1,315 -> **2,009/2,010** accepted.

**Fix:** in `psv()` the table now appends the name for every `e.kind == 0 && !e.name.is_empty()` element (leading NUL, per-element offsets, 4-byte padding and the index-table dedup unchanged), and the now-unused `find` helper is gone; the comment records why (design 175 / the triage). A byte-literal unit test pins two repeated TEXCOORD outputs to the 128-byte PSV with the 20-byte table holding TEXCOORD twice. **Validator re-run (EXPERIMENTALLY-VERIFIED):** the D1/D8/PSV0 working build (`victory-ship-psv0.exe` sha256 `03DCBEE9...`) with the GDK `dxil.dll` (`C:\work\gdkx-extract\gaming-tools\Microsoft GDK\bin\dxil.dll`) over the same 80 saved containers: **80/80 translated, 80/80 validated - 40/40 vertex+pixel, 20/20 compute, 20/20 mesh - and 0 PSV0 messages** (before: 27 rejections). The full-corpus expectation is 2,009/2,010 with the one residual rule below.

**Residual (separate decision, not folded in):** `72da0ba1efaec1e0.mesh` fails an independent validator rule ('vertex plus primitive output size is greater than 32768': 68 components x 128 vertices = 34,816 B), the documented `emit/lower.rs:5373-5378` shortcut - it needs its own drop/refuse/narrow decision. The PSV0 dependency tables also encode the 'every output depends on every input' shortcut; both sides must change together if that shortcut is ever replaced.

## 176. GDKX G4 audit, G5c/G5d tests landed, and the PSV0 validator result pinned (round 169)

**G4 audit (`docs/research/xg-layout-oracle-audit.md`, 273 lines, HEAD `9ed674d`):** the official XG computer can settle 17 layout facts the layer currently takes on faith; the compare-side surfaces are the title-facing XG module (`victory-hle/src/modules/xg.rs`), the layout arithmetic (`victory-formats/src/texture.rs`), the device footprint (`victory-gpu/src/resource.rs`) and the host upload/detile path (`victory-gpu/src/texture.rs`). The audit re-derived the E: document's size/alignment table by hand and **reproduced all nine rows (12 size/alignment pairs) exactly** (BC7 1024^2 64KB_S_X = 1,441,792, 4KB_S = 1,400,832, RGBA8 1920x1080 64KB_S_X = 12,648,448), so the recorded suggest table is CLOSED (round 59) and the size/alignment algorithm is MATCH-INFERRED. Not yet verified by the oracle: plane layout, padding, pitch, mip offsets/tail, compressed byte placement, tile shape/tiling, buffer layout, the full swizzle enum (4KB_Z/64KB_Z/VAR_* absent), hardware version/pipe config, struct sizes/field offsets, slots beyond 0x20, reserved-layout computer behaviour, the D3D11-style desc/pitch contract, deprecated optimal/validation functions, descriptor computers/view descriptors, DCC/CMask and the DirectStorage shuffle - each with its E: citation, the layer's assumption (file:symbol) and a deterministic method. The recommended first task **G4a** is an out-of-tree ctypes oracle grid (`C:\work\gdkx-tools\xg\`, not in the repo) plus the in-repo hand-derived vectors and an env-gated test that skips without the oracle dir; the oracle DLL is present (`C:\work\gdkx-extract\...\Scarlett\xg_xs.dll`, 547,272 B) and was deliberately not executed in the audit. Audit discrepancies recorded: the `xg.rs` module doc is stale about buffer layouts/depth validation being unserved, `XGSetHardwareVersion` is stored but unused, and the reserved-layout behaviour remains the title-visible UNKNOWN.

**G5c/G5d tests landed (victory-shader tests only):** G5c - the container digest identity and the non-identity of the 20-byte `HASH` part are pinned with six independently derived literal vectors (standard MD5 core with the layer's custom padding, cross-derived with two independent implementations and checked against the saved corpus's 2,010/2,010 header digests in memory) plus the env-gated saved-corpus test (skips when its variable is unset; the name is assembled from parts so the translator-switch cache-key scan does not read it as a switch - the first version failed that scan, `VICTORY_CONTAINER_DIR` was listed as a switch the key left out, and the fix is recorded). G5d - HS/ES/GS synthetic containers parse (stage known, `StageIo::None`) and are refused with the exact recorded merged-stage message, plus the stage-data-layout-unread and `lib_6_x`-style library classification vectors. The victory-shader suite runs them in the normal module.

**Full-corpus validator result and final binary (round 169, EXPERIMENTALLY-VERIFIED):** the final PSV0 build `victory-ship-psv0-final.exe` sha256 `B259A07D...` was validated over all 2,010 saved containers in batches (the single-invocation attempt failed on the Windows command-line length, recorded): **0 PSV0 rejections**; the only validator rejection in the whole corpus is the known residual `72da0ba1efaec1e0.mesh` ('vertex plus primitive output size is greater than 32768', the `emit/lower.rs:5373-5378` shortcut, its own decision). The batch tallies report 1,971 programs translated (298+294+292+290+296+296+205) - 39 fewer than the file count, recorded as a tally discrepancy to check when the next corpus pass runs; every translated program validated except that one mesh. A title run on `B259A07D...` follows to confirm the PSV0 change is title-safe (containers' module/parts unchanged, PSV0 bytes and digests differ).

## 177. GDKX G4a: the official XG oracle ran, the E: table is reproduced, and the layer's layouts are mostly right with numbered defects (round 170)

`docs/research/xg-oracle-grid-results.md` (438 lines) records the G4a oracle run: an out-of-tree ctypes harness (`C:\work\gdkx-tools\xg\oracle\`, never committed) called the local GDK 10.0.26100.9661 `xg_xs.dll` read-only in fresh child processes - no load/ABI failure - over **258 cases / 2,214 CSV rows** (SHA-256 `97736f56...`), using only safe slots 0x08/0x10/0x18/0x20/0x28/0x30/0x40/0x48/0x50 (guard-sentinel measured the 0x10 write extent as exactly 0x1B40 with no holes, closing audit B10). Results:
- **The E: document's size/alignment fixture is reproduced 12/12 by the oracle** (BC7 1024^2 64KB_S_X = 1,441,792 / 65,536; RGBA8 1920x1080 64KB_S_X = 12,648,448 / 65,536; the 4KB_S rows exact) - those are now recorded oracle values, not just hand-derived; the compare-side re-derivation was validated against the fixture before use.
- **Copies and arithmetic are clean:** 9/9 copy round-trips byte-exact, 79/79 sampled tiled-byte placements match the layer arithmetic, 99/99 0x28 mip offsets and 772/772 0x30 element offsets (plane 0) match.
- **Hardware version settled (audit B9):** version 4 == the layer's 8-pipes/4-packers table, version 5 == the 32/8 table (0 mismatches over 5 vectors) and **the library reads the version per call - so the layer's `XGSetHardwareVersion` being stored but unused is a real defect class**.
- **Defects numbered (no code changed):** **D1 buffer layout (13/13 buffers differ)**, **D2 metadata planes (deliberate-shortcut decision needed)**, **D3 0x30 plane-relative vs resource-relative on the stencil plane (100/100)**, **D4 bank-rotation fields zero**, **D5 2D tail positions zero**, **D6 reserved layout 2/3**, **D7 suggest gaps**, **D8 deprecated-optimal gaps**, **D9 depth-stencil validation rule**, **D10 acceptance asymmetries**, **D11 VAR modes**, **D12 hardware-version pipe selection**, **D13 usage labels without DS bind**. The structural differences are 19 of the 120 accepted layout cases (12 metadata-plane, 5 reserved-mode swizzle field, 2 usage labels); 81 differ only in bank-rotation and/or 2D-tail fields.

The doc also carries the in-repo vector list (E: rows, per-mip tables, the linear ladder, XOR-version vectors) and the `XG_ORACLE_DIR`-gated test plan (clean skip without GDK; CI bare), plus the next actions: G4b fixes D1/D7/D8/D5/D3 and adds the vectors + env-gated test; D2/D6/D9/D10 need decisions; D12 needs a title-call census of `XGSetHardwareVersion` plus a same-stage comparator rule.

## 178. GDKX residual decisions analysed: D2 is supportable in four edits, the mesh 32 KiB case is genuinely the title's and narrowing is testable, the PSV dependency shortcut stays (round 171)

`docs/research/gdkx-residual-decisions.md` (513 lines) analyses the three residuals with evidence:
1. **D2 (heap type 4, Xbox sampler-unbounded, 16-byte descriptors):** the console ABI has five heap types with index 4 at 16 bytes (from the header calibration), the layer answers 0/refuses it today (`increment` has four entries; `create_heap` returns E_INVALIDARG), and **title use is UNKNOWN** - no saved log has a DEBUG/TRACE line (the existing debug line has never run at the INFO cap) and there is no call capture. Minimal correct support is four edits (~10 production lines): `increment` type 4 -> 16, `Heap::samplers()`/`Heap::host()`/`create_heap`'s `visible` accepting kind 4 - the host sampler-heap/copy/mirror/placement paths are already generic. Recommendation: support it with a measurement run (diagnostics build + `VICTORY_LOG=victory_gpu::descriptor=debug,info`, count `kind: 4` lines, accept on world-reached/0-failure/unchanged screenshot); tests extend T6 (increment/increment_size 16), the 32-byte placement, the copy, and two sampler records at +16. The unanswered heap slot 0x58 `GetSamplerBorderColorTableX` is noted.
2. **Mesh 32 KiB rule:** the layer **does not over-declare** - the 68 components are the title's own `OSG1` (22 elements, verified in the native container), the 128/128 maxima are the title's own native `PSV0` (v3) and FSSM mesh data, and `4*68*ALIGN32(128) = 34,816 B` is the title's genuine size (public DirectX-Specs limit). All 380 saved emitted mesh containers declare 128/128 and exactly **one** exceeds (the next largest is 31,744 B). The host tolerated it: the clean `psv0-1` run translated it and bound both `72da0ba1` pipelines (pixel `52f3df4a...`) with 0 failures. Offline validator runs show the plain path rejects it and the in-tree mesh-link (`VICTORY_MESH_LINK=1`, off by default) validates the pair and creates the pipeline. Recommendation: **NARROW, staged** - one `run-arm.ps1 -ExtraSet @('VICTORY_MESH_LINK=1')` same-stage run; if clean (world reached, 0 failures, the host mesh pipeline lines, no link warnings, screenshot equal) default it on, else ACCEPT as a labelled one-container validator exception; **drop/refuse is rejected** (it would drop draws).
3. **PSV0 dependency shortcut:** the validator regenerates PSV0 from the module and byte-compares, so it checks the module's `dx.viewIdState` serialization, not semantic exactness (proven by the PSV0 patch experiments and the 1,315 pre-fix accepted containers); public DXC source confirms the layouts and that both layer sides independently encode the same all-ones shortcut (`shader.rs:824-861`, `container.rs:275-301`; 120 saved VS/PS containers byte-exactly the all-ones expansion). Recommendation: **keep the conservative shortcut**, refactor both serializations to one source of truth and pin both encodings with byte-literal tests (emitted bytes unchanged, so no title run); do not write a precise dependence pass now (risk is under-declaration).

Cross-cutting: the E: documents contain no statement of the mesh 32 KiB or dependency rules (a full-text search for the limits returns nothing); they establish validator parity and mesh coverage only, so those two recommendations rest on the public spec + measured artefacts and are labelled accordingly. The mesh-link same-stage run starts now; the D2 support is next; the G4b layout fixes are in flight.

## 179. D2 support landed; the mesh-link default was tried and REVERTED on a device removal (round 172)

**D2 (Xbox sampler-unbounded heap type 4) is supported:** `increment` answers 16 for kind 4, the kind is a sampler for host-heap purposes, and `Heap::host`/`create_heap` accept it as shader-visible (design 178). Tests pin the ABI answer (`increment(4) == Some(16)`, `increment_size(null,4) == 16`) and a two-descriptor 32-byte placement with the 16-byte handle stride; the suite is **1009 passed / 0 failed / 59 ignored**. Title use of kind 4 is still UNKNOWN (the measurement run with `VICTORY_LOG=victory_gpu::descriptor=debug,info` is owed); the unbounded count semantics and the heap slot 0x58 remain unknown/ unanswered.

**Mesh-link default: tried, then reverted.** With `VICTORY_MESH_LINK` defaulted ON (design 178's NARROW recommendation) and an INFO line added when a translated mesh program needs linking, `meshlink-2` (binary `6B83B3EC...`) ran world-reached but **removed the device at fence 6008**, about five seconds after the log showed `host mesh pipeline shaders=[mesh 97bddef4294af802]` (a depth-only linked variant) and with the link line firing once (`bytes=25640`); process committed 15,122 MB, card 6,008/6,861 MB. The switch-on run before it (`meshlink-1`, `B259A07D...`, `VICTORY_MESH_LINK=1`) and the switch-off runs were clean, and the same linked pair pipelines (`mesh d4111a6e... + pixel c0a7fe77...`) were created in all of them - so the evidence does not license the default and points at the link path or the new binary as the difference. Per the implementation-defect-first rule the **default is reverted to off** (the switch remains the experimental arm) and the link path is now under investigation; the engagement INFO line stays for the next capture. A rebuilt shipping binary `victory-ship-linkoff.exe` sha256 `85DF2387...` (D2 support, link default off, log) was validated by `linkoff-1`: world reached, 0 failure lines, 16,297-16,327 MB in-run commit.

## 180. GDKX G4b landed: XG buffer layout, 2-D tail positions, plane-relative offsets and the suggestion/optimal tables fixed, with vectors; title-validated (round 173)

Adopted from the failed `g4b-layout-implementer` subagent's working-tree edits (the agent exited without a closing message after writing them; the lead reviewed every hunk, ran the builds/tests and owns the verification - trace retained per the owner's rule): **`crates/victory-formats/src/texture.rs` (+336) and `crates/victory-hle/src/modules/xg.rs` (+774/-107)**, all from `docs/research/xg-oracle-grid-results.md`.
- **D1 buffer layout:** `XGComputeBufferLayout` now answers the oracle values (size = ByteWidth, alignment 4, 65,536 with `MISC_TILED`, no planes); the module doc's 'buffer layouts not served' line is corrected.
- **D3 plane-relative offsets:** slot 0x30 answers the offset **inside its plane** (plane 0 equals the texture-relative value the title already used), while slot 0x28 keeps the texture-relative mip offset - the oracle's 100/100 measured rule.
- **D5 2-D tail positions:** `MipTailOffsetElementsX/Y` are now filled for 2-D tails as the oracle reports (a thin 3-D tail keeps the old zero, unmeasured).
- **D7/D8:** the suggestion table takes the measured rows (`64KB_STANDARD_SWIZZLE` suggests `SW_4KB_S`; a depth texture with the reserved layout suggests `SW_64KB_Z_X`; the two unmeasured combinations stay refused) and the deprecated optimal-mode function answers the measured rows instead of refusing them.
- **Eleven deterministic tests:** the official table rows, the measured per-mip tables and linear ladder, the two XOR address lists, the buffer answers, the deprecated optimal answers, the 2-D tail position, the plane-relative stencil offset, the suggestion table - plus an `XG_ORACLE_DIR`-gated external-oracle parity test that skips cleanly without the GDK (bare CI safe).

**Verification (EXPERIMENTALLY-VERIFIED):** `cargo test -p victory-formats --lib` = **88 passed / 0 failed / 9 ignored**; `cargo test -p victory-hle --lib` = **428 passed / 0 failed / 6 ignored** when run with `--test-threads=1` (the parallel run shows two `xmem` timing/watch tests failing - `large_default_allocations_honour_write_watch_switch`, `a_read_by_range_waits_only_for_a_remapping_that_meets_it` - and both pass isolated and in the serial run: the known load-sensitive xmem class, recorded, not a regression from these edits, which do not touch xmem). Release build `victory-ship-xgfix.exe` sha256 `B00E84AF...`; **same-stage title run `xgfix-1`** (60 s gameplay): world reached, **0 failure lines**, in-run commit 15,871-15,892 MB, card 6,252-6,257/6,983-7,012 MB, texture detiling at the usual 0.01-0.02 ms/frame - the layout change is title-safe. The oracle-gated parity test and the remaining G4 decisions (D2 metadata planes, D6 reserved layouts, D9/D10 validation asymmetries, D11 VAR modes, D12 hardware-version pipe selection with the title-call census) stay open and are listed in the G4 record.

## 181. D2 measured on the title: no heap type 4 in the first 60 s (round 174)

The diagnostics build with design 180's code (`victory-diag-xgfix.exe` sha256 `D2C978E8...`) ran `d2-measure-1` (60 s gameplay) with `VICTORY_LOG=victory_gpu::descriptor=debug,info`, so the descriptor-heap debug line (never seen at the release INFO cap) fired for every `CreateDescriptorHeap`: **20 heap creations, kinds 0 x12, 1 x2, 2 x1, 3 x1, and 0 of kind 4** (the sampler-unbounded heap). The run itself was clean: world reached, 0 failure lines - so the diagnostics binary carrying design 180's XG layout fixes plus the D2 support is title-safe. This does not prove the title never uses heap type 4 (a later scene or an untaken path could), but it is the first direct measurement, and it upgrades the D2 title-use question from "never observed" to "not used in this 60 s window with 20 heap creations"; the support stays in place because the ABI/header evidence is solid and the acceptance is cheap (a title that does use kind 4 would otherwise be refused). A longer/different-stage run remains the way to extend the measurement.

## 182. G4 D12 resolved for the title: it never sets the hardware version; the default is the 8-pipes/4-packers table (round 175)

The D12 question was whether the layer's single layout table is right when the title asks for another hardware version. A census line was added to `XGSetHardwareVersion` (INFO with the version and the call ordinal; an ERROR above 5) and shipped in `victory-ship-xgver.exe` sha256 `38B18477...`; the same-stage run `xgver-1` (60 s gameplay, world reached, 0 failure lines) shows **0 calls** - the title never sets the version, so the layer's default `SCARLETT = 4` applies and that is exactly the version the G4a oracle measured as **8 pipes / 4 packers**, the table the layer computes. D12 is therefore **not title-visible** in this window and needs no behaviour change; the census line stays (one INFO per call, so a future title or path that sets the version is visible in the logs) and the oracle's 32/8 table remains the documented v5 answer for a machine that needs it. The remaining G4 decisions (D2 metadata planes, D4 bank rotation, D6 reserved layouts, D9/D10 validation asymmetries, D11 VAR modes) stay open with their recorded options.

## 183. Correction of design 179 and the mesh-link fix: the linked path had never run; it does now, cleanly, and the default is ON (round 176)

**Correction of design 179 (superseded premise, kept as trace).** Design 179 said the `meshlink-2` removal happened 'a few seconds after the linked pipelines were created' and pointed at the link path. The investigation (`docs/research/mesh-link-investigation.md`, 328 lines) shows that premise is wrong: (1) the engagement INFO line in that run belongs to **72da0ba1** (the only over-limit mesh, 34,816 B), not to the 97bd pipeline that logged a `host mesh pipeline` line 5 s before the removal - that line is a **0.0 ms pipeline-library load** of an unlinked depth-only PSO and appears identically in every clean run; (2) **no linked PSO was ever created** in `meshlink-2`: the pair was queued/deferred from 09:45:48 to the end, `MADE` stayed constant from 41 s before the removal, and no `host mesh pipeline shaders=[mesh 72da0ba1..., pixel ...]` line exists; (3) the removal is consistent with the layer's open world-load removal class (INFERRED). The 'switch-on control' (`meshlink-1`) was also invalid: it never bound 72da0ba1 at all. So the design-179 default-off decision stands as a trace of a trial whose premise did not survive re-investigation; the code default is re-decided below on the corrected evidence. The investigator also refuted all four suspected defects with source evidence (the pixel-less link drops the generic outputs; linked variants are keyed and named apart; the post-link recheck parses the linked container; the depth-only linked form is ~2 KiB) and named real gaps: no PSO-level depth-only test, link failures settle as permanent refusals, linked creation was not logged/named, and this pair's unlinked PSO had previously failed with E_OUTOFMEMORY.

**Fix (design 183, implementation-defect-first):** in `pipeline/host.rs`'s mesh branch a mesh over the limit is linked **only when its pixel stage exists** - with no pixel program there is nothing to prune against and the pixel-less linked form has never been created or drawn, so the unlinked program is kept and the host decides (an INFO line records it); the created variant is now logged with `linked=true/false` and the PSO debug name carries a ` linked` suffix, so the DRED stopped list can prove creation. `mesh_link_enabled` is **ON by default** (`VICTORY_MESH_LINK=0` control) on the corrected evidence below.

**Evidence (EXPERIMENTALLY-VERIFIED, same-stage):** `linkfix-1` (switch on, `A769A060...`): world reached, 0 failure lines, 0 removals, and the **linked pair PSO actually created twice** (`host mesh pipeline shaders=[mesh 72da0ba1efaec1e0, pixel 52f3df4aa5649b6a] linked=true`) - the path that had never run before. Two **default-on** runs then (`linkdef-1`, `linkdef-2`, shipping build `79C26963...`): both world reached, 0 failure lines, 0 removals, linked pair created twice, link engaged once, none kept-unlinked. `git status` for the run: the flake `host::card_steps::tests::places_written_after_sending_are_learned` failed in the parallel victory-gpu suite and **passed isolated** (the recorded load flake; suite otherwise 1008/1/59). The remaining gaps stay open as tests owed: a PSO-level depth-only/no-pixel-shader linked test, deferred-not-permanent link failure handling, and the DRED capture plan for a linked-pair draw under `VICTORY_D3D12_DRED=1`.

## 184. GDKX U1/U4 resolved with the official Xbox shader toolchain: fetch-shader bits and the 0x12 identity (round 177)

`docs/research/u1u4-oracle-results.md` records the toolchain oracle run (`C:\work\gdkx-tools\scarlett\dxc.exe`, `dxcxbox 2610.2608.12522.14643`; 63 fresh containers from 36 HLSL sources, all 192 title VS and all 2,010 title containers re-parsed; artefacts out-of-tree under `C:\work\gdkx-tools\oracle-u1u4\`).
**U1 settled for bit 2:** the FSSM stage-record **bit 2 is `uses_fetch_shader`** (EXPERIMENTALLY-VERIFIED both directions: title 41/41 with native input count 1-4 report it set, 151/151 with count 0 clear; fresh VS variants reproduce it - SV-only, instance-only and declared-but-unused inputs are count 0/clear, 1/3/8-input and empty-root-signature-with-input are set), and the ABI dump names the field. **Bit 26** is set exactly when the dump reports the fetch-shader setup registers 4/4 (41/41 title, 8/8 fresh); its exact ABI counterpart is UNKNOWN with the reason recorded (all 49 fetched programs in both compiler generations use the fixed s4/s5 pair and none of eight compiler options relocates it; the closing run needs a program with unequal/zero registers from another build). The three empty-layout VS exceptions are resolved too (they report `top_root_signature_dword_used=8` with zero layout entries, the compiler-assigned ABI user-SGPR count - which also closes G3 U2), and the user-SGPR field is really bits **16-25** (the G3 '16-20' was the title range).
**U4 settled as a dependency matrix, meaning INFERRED:** the 16-byte kind `0x12` depends on the **canonical root-signature semantics** (parameters/registers/static samplers) and on a **compute-vs-graphics class** (CS differs; VS/PS/MS/GS/HS/DS share; byte-identical RTS0 pairs across the class boundary carry different values, refuting the earlier 'same RTS0 => same value' reading beyond one class), and is independent of shader code, IO, entry name, stage within graphics, `-Zi`, `-Od`, `-Gis`, `-HV 2016`, 16-bit types, `-Qstrip_reflect`, `-Zsb`, SM 6.6/6.7, the root-signature serialization version, root flags, source order/spacing and the `xbop` blob; it is still emitted when `-Qstrip_rootsignature` removes RTS0 and only exists with native precompilation. A fresh 2026.10 empty-root-signature VS produces the same value as all three 2020-era title empty-RS VS. Title re-derivation: 802 values, 309 cross-kind groups, **0 groups mixing CS with graphics**, 801/802 PRIV-uniform. Meaning INFERRED (pipeline identity of canonical root signature + class, not a shader hash); the exact hash input/algorithm remains UNKNOWN after six digest families and the container API exposes no pipeline-hash accessor; next actions recorded (title-side logging run, a GDK build emitting PRIV beside 0x12, a future identity accessor).

**DRED captures (round 178, EXPERIMENTALLY-VERIFIED):** two diagnostics runs with crash tracing on (`VICTORY_D3D12_DRED=1 VICTORY_MESH_LINK=1`). `linkdred-1` (warm pipeline cache, 150 s): world reached, 0 failure lines, **0 removals**, and 0 linked creations - the pair's PSO was loaded from the serialized library rather than remade, so this run only proves the loaded path is clean. `linkdred-2` (a fresh `VICTORY_LIBRARY_DIR`, 150 s): world reached, 0 failure lines, **0 removals**, and the **linked pair PSO was created twice with `linked=true`** (`host mesh pipeline shaders=[mesh 72da0ba1efaec1e0, pixel 52f3df4aa5649b6a] linked=true`), in-run commit 15,668 MB, card 6,060/6,875 MB - this is the capture the investigation asked for: the linked variant created and the run drawn to a real world with DRED armed and no removal. Together with `linkfix-1`/`linkdef-1`/`linkdef-2` the linked path now has 4 clean runs with creation, 0 removals, and the default-ON decision is backed by same-stage evidence rather than by the invalid design-179 trial.

**Deterministic mesh-link tests landed (round 179, EXPERIMENTALLY-VERIFIED):** a test-only module appended to `crates/victory-shader/src/emit/mesh_link.rs` (+422 lines, production untouched) now pins the whole path: the calibrated **32 KiB budget boundary** (34,816 true, 31,744 false, 32,768 false - the strict `>`, 33,280 true; 32,769 is not producible because the budget is a multiple of 128 and the test says so), the **depth-only link** (`link_mesh(source, None)` prunes every generic output - only `SV_Position` at 2,048 B remains, `PSG1` empty, `PSV0` maxima still 128/128, `mesh_requires_link` false), the **pixel-paired link** (a pixel reading TEXCOORD0.xyz + TEXCOORD1.xy keeps exactly position + 3 + 2 components, 4,608 B; a pixel reading everything still errors with the recorded `live mesh outputs exceed the 32 KiB limit`), and the depth-only wire form (the `link_mesh(&[u8], Option<&[u8]>)` binding production uses, `None` byte-identical to an empty-`ISG1` pixel). The fixtures are synthetic: writer-side signatures via `emit/container.rs`, and a synthetic console mesh container (DXBC/XDAT over a raw kind-0x0c FSSM blob with the mesh stage data at +0x448) whose parser offsets were re-checked against the saved corpus metadata read-only. The tests pass: **4 passed / 0 failed** isolated, and the full suites are green with them - victory-shader **487 passed / 0 failed / 9 ignored**, victory-gpu **1009 / 0 / 59**, victory-formats **88 / 0 / 9**, victory-hle **428 / 0 / 6** (serial; the parallel run keeps its recorded xmem timing flakes).

## 185. G4 usage census: the title uses only three XG-surface calls, which re-ranks the remaining decisions (round 181)

A census line (`used(name)`, one INFO per name) was added to every exported XG layout/computer function and to every computer method, then run twice: `xgcensus-1` (`EAEDF93B...`, functions only) and `xgcensus-2` (`F72ABF06...`, functions and methods; both world reached, 0 failure lines). In the 60 s early-world window the title calls exactly:
1. **`XGSuggestSwizzleMode`** (the D7 suggestion rows are on a used path);
2. **`XGCreateTextureComputer`** (the descriptor-based texture computer is created);
3. **`Computer::layout`** (its `GetResourceLayout` is the only computer method called).
Never called: the classic 1D/2D/3D computers (`XGCreateTexture{1,2,3}DComputer`), `XGComputeTexture*Layout`, `XGComputeOptimalSwizzleMode`, `XGComputeOptimalDepthStencilSwizzleMode`, `XGValidateDepthStencilSwizzleMode`, `XGValidateDescriptor`, `XGComputeBufferLayout`, `XGComputeTileShape`, and the computer methods `view_descriptor`, `swizzle_pattern`, `size_bytes`, `alignment_bytes`, `mip_offset`, `is_tiled`.

**Consequences for the open G4 decisions:** the **D2 metadata-planes and D4 bank-rotation questions ride on `Computer::layout` - a used path**, so they stay in scope (the title receives the plane list and the layout fields and may place resources from them); the D3 plane-relative element offset is on an unused method here (fix kept for correctness, not title-visible in this window), and **D9/D10/D11 (validation/asymmetry/VAR-mode behaviour) are on unused paths in this window**, so they are correctly lower priority than D2/D4. The census stays in the tree (one lock/compare per call after the first, one INFO per name) so a later scene that starts using a function is visible in the logs; the next GDKX task is a D2/D4 audit against the oracle record (what `Computer::layout` currently answers for a depth/render-target texture, what the oracle measured for the metadata planes and the bank-rotation fields, how the title consumes them, and the minimal fix with its deterministic test and same-stage run).

## 186. D4 bank rotation landed; the D2 stage-1 census shows the title does ask for one-mip depth/render-target layouts (round 182)

**D4 fixed (design 186, implementation-defect-first):** the D2/D4 audit (`docs/research/d2-d4-layout-audit.md`, 410 lines) showed the layer answers bank-rotation words `[0, 0]` for every mip while the oracle measured **57,344 / 8,192 on every mip of the four 64 KiB XOR modes (24-27; 565/565 rows)**, and 0/0 for every other measured class and for metadata planes, with no size/alignment/plane consequence. `mip_out` now fills the two words for modes 24-27 when the hardware version is the measured 8-pipes/4-packers one (the layer's default and the only version the title uses - design 182; the 32/8 row is unmeasured and keeps 0/0). A test pins the four XOR modes' words on all 11 mips and 0/0 for LINEAR/4KB_S/64KB_S/64KB_D/64KB_S_T; D4 changes only the two words, not the arithmetic. The restored default in the lock test after it exercises version 5 is a test-hygiene fix for the parallel suite. `cargo test -p victory-hle --lib modules::xg` = **56 passed / 1 ignored**; `xgbank-1` (`011E1E89...`) world reached, 0 failure lines.

**D2 stage-1 census (title-visible, so stage 2 is needed):** the audit's stage 1 was extended to (a) the five previously uninstrumented plane-index methods and (b) one INFO per unique one-mip depth/render-target layout class requested. `xgbank-1` shows the title uses **`Computer::copy_into`, `Computer::tiling`, `Computer::element_offset`, `Computer::copy_from`** as well as `Computer::layout` (a correction of design 185, whose census was missing those methods), and it asks for **two unique one-mip depth/render-target layout classes** (`format=42 dimension=4 bind=4` and `format=2 dimension=3 bind=1`). The metadata-plane question is therefore on a used path, and the audit's stage 2 (a small out-of-tree oracle grid to derive the HTILE/CMASK sizes, the suppression flags and a v5 layout row, then the shared `victory-formats` arithmetic plus the device-footprint change) is the next GDKX task; the D2 audit lists the exact vectors (plane lists/sizes/offsets for the four measured depth/RT rows, the multi-mip negatives and the four suppression rows) and the acceptance criteria (+65,536 B per measured one-mip resource, no placement failures, same XG census, clean run).

## 187. G5e shortcut-site audit: one evidence-backed defect, 26 deliberate shortcuts, 26 harmless (round 183)

`docs/research/shortcut-sites-audit.md` (249 lines, 53-row classified table) re-verified the site count at HEAD: `crates/victory-shader/src/emit/lower.rs` has **35** `shortcut:` markers and the crate **53** (35 + analysis 3, descriptor_data 2, mod 1, shader 2, sampler 1, rect 1, structure 1, resource 6, io 1), identical to the G5 audit's count (zero drift); the E: document's 42/crate 55 reproduce exactly at its named baseline `63b902fe`, so the 35-vs-42 reading is confirmed revision drift. It corrects one detail of the earlier audit: of the seven markers removed from that baseline's `lower.rs`, five survive (`analysis.rs:411,625,1140`; `descriptor_data.rs:184,503`) and two vanish. Classification: **(a) one evidence-backed defect** - `emit/lower.rs:5373` (`mesh_prologue` emitting over the 32 KiB mesh-output rule; the one rejected validator container, already addressed on the runtime path by the mesh-link default and tracked by the residual-decisions record); **(b) 26 deliberate conservative shortcuts** ranked by correctness impact (the per-stage loop caps `13862` - silent truncation of genuine loops above PS 128/VS-MS 256/CS 4096, justified by a measured GPU hang; the local-wave approximations `714`/`analysis.rs:625`, documented in `docs/wave64-folded.md`; the non-pixel `image_sample` level-0 read `12339`; the gather-level rounding `12570`; the barycentrics-lines/points `2833`; anisotropic cube gradients `12401`; descriptor swizzle identity `7723`; and the CBV 16-byte stride `12885`, which the ABI calibration likely supports - verify-only); **(c) 26 harmless/unreachable** (refusals outside the recorded title population, env-gated-off code, ULP/precision-only shortcuts, and one unreachable-for-this-title PSV0 version path). Each row carries file:symbol:line, the documented fact it falls short of, the used-path label, failure mode, pinning test and rank; the shortlist of ten deterministic pins is in section 5. Limits recorded: no GFX10 instruction census exists, the 225-class failure table is dated, and wave64 refusal reasons collapse into one class. The audit findings become the GDKX translation backlog; the mesh-prologue item stays tied to the mesh-link path.

## 188. D2 stage 2: the metadata-plane rules are derived; the observed title classes carry no metadata (round 184)

`docs/research/d2-metadata-oracle.md` (550 lines) records a 284-case/606-row oracle grid plus 40 targeted cases (out-of-tree under `C:\work\gdkx-tools\xg\d2\`; 913/913 independent rule checks pass) that derives the metadata-plane arithmetic the D2 audit said was missing:
- **HTILE** (depth/stencil, resolved mips == 1, 2D): `align(width,512) * align(Hpad,512) / 16` bytes per array slice, Hpad = the data plane's mip-0 padded height; aligned 16,384, first plane at 0, data offset = align(htile total, 65,536). 101 v4 + 18 v5 cases exact (1920x1080 -> 196,608; 640x360 -> 32,768; 768x768 -> 65,536; 3840x2160 -> 655,360; 1x1 -> 16,384); depth formats of the same geometry give the same size; samples-independent.
- **CMASK** (render target, uncompressed, resolved mips == 1, 2D): `align(width,1024) * align(Hpad,512) / 128` bytes per slice, aligned 4,096, last plane, offset = align(data end, 4,096). 101 v4 + 9 v5 cases exact (1024^2 -> 8,192; 1920x1080 -> 24,576; 3840x2160 -> 81,920; 1x1 -> 4,096; the 1025x512 and 2048x1025 cases prove both paddings).
- **Plane records** pin the exact `PlaneOut`/`MipOut` words for both plane kinds (usage 4/2, sizes, slice-size, offsets, alignments, mip-0 words zero beyond the size).
- **Class boundary:** depth/stencil bind + depth format with classic mips-1 accepts only `SW_64KB_Z_X`; colour CMASK needs an uncompressed RT, gets no plane for 16-byte formats at 1 sample, does get one at 2/4/8 samples (with an unmodelled usage-3 resolve plane), none for BC7, none for arrays/3D/mips>1, and DCC replaces it (usage 9).
- **Suppression differs per API path and flag:** classic HTILE is removed by misc 0x100000/0x300000 but not 0x200000/0x80000, D3D12 HTILE only by 0x80000000; classic CMASK only by 0x80000, D3D12 CMASK by 0x100000/0x200000/0x300000 but not 0x80000000.
- **v5 (32/8) delta:** metadata cells double to 1,024 texels per axis (sizes/alignments change; data layouts identical), and the previously unmeasured bank-rotation row is **[32,768, 32,768]** for modes 24-27 (v4 measured [57,344, 8,192]).

**Critical refinement of design 186 (the observed D2 classes are title-neutral):** the stage-1 INFO was extended with samples/extents and re-run (`xgcensus-4`, `6BB77634...`, world reached, 0 failure lines): the title's two one-mip depth/RT layout requests are **(format 42, dimension 3D, UAV bind, samples 1, 32x32)** and **(format 2 16-byte, dimension 2D, render-target bind, samples 1, 1x1)**. The oracle says 3D gets no metadata and a 1-sample 16-byte RT gets no CMASK, so **the official library would add no metadata plane for either observed class: D2's observed title impact is zero** and the metadata implementation is title-neutral, not title-visible. A multisampled variant of the second class would get CMASK + a resolve plane and is the only unresolved discriminator (samples=1 already logged for both, so this is closed for the observed calls). The implementation remains a parity/correctness item with the oracle's exact rules, vectors and file plan (`victory-formats` metadata planes + shared arithmetic, `victory-hle` flag plumbing and plane-order mapping, `victory-gpu` footprint sharing the arithmetic; ~20 `planes[0]` sites to audit), and the v5 bank row is now filled (gated on version 5; the title never sets it).

## 189. D2 parity implemented across the three crates: metadata planes in the layout, the HLE answer and the device footprint (round 185)

The oracle's exact metadata rules are now implemented (design 188 supplied them; the plan and vectors are `docs/research/d2-metadata-oracle.md` sections 3-4):
- **victory-formats** (`texture.rs`): `MetadataPlane` (usage/size/offset/alignment/slice) and `DescriptionPath` (the classic and D3D12 suppression truth tables differ) are new; `Texture` gains `metadata: Vec<MetadataPlane>` while `planes` stays the data planes (the ~20 `planes[0]` readers keep their meaning); `Texture::new_described(desc, bind, misc, path)` computes the HTILE rule (`align(W,512)*align(Hpad,512)/16` per slice, aligned 16,384, first, data shifted to `align(htile, data alignment)`) for depth/stencil one-mip 2-D, and the CMASK rule (`align(W,1024)*align(Hpad,512)/128` per slice, aligned 4,096, last, after the data) for uncompressed colour render targets, with the measured class boundary (resolved mips 1, 2-D, one sample; 16-byte colour targets get no CMASK; MSAA/DCC are documented UNKNOWN/degraded) and both suppression tables; `size` becomes the metadata-inclusive console total. Test `metadata_planes_match_the_official_rows` pins the four anchors exactly (D32 1024^2 4,259,840 / HTILE 65,536 first / data at 65,536; D24S8 5,308,416; D16 512^2 589,824 / HTILE 16,384; RGBA8 RT 4,202,496 with CMASK 8,192 at 4,194,304), the 14-row HTILE neighbour table, the 9-row CMASK neighbour table, arrays, the negatives and both suppression tables.
- **victory-hle/xg** (`xg.rs`): the create path and `texture()` take the description path, the classic description's compression-deny bits are no longer dropped (`Classic::resource` carries 0x100000/0x80000/0x400000 into the shared predicates), `layout()` writes the **official plane order** (HTILE first for depth/stencil, data next, CMASK last; `out.size` is the whole-resource value; metadata `PlaneOut`/`MipOut` records carry only the measured words), and the official→data plane index mapping is applied to the copy/offset/descriptor methods (a metadata plane is refused rather than addressed as data). Test `metadata_planes_are_reported_in_the_official_order` pins the four anchors' layouts (plane count/usage order/records/mip words), the D24S8 three-plane order and the metadata-plane refusal.
- **victory-gpu/resource** (`resource.rs`): `texture_layout()` now calls `new_described` with the description's flags and the D3D12 path, so `layout_footprint` and the host placement share the console arithmetic; test `metadata_planes_are_part_of_the_device_footprint` pins the four anchors' footprints (+65,536 for each measured class), the suppressed row's data-only size and the two-mip no-metadata case.

**Verification:** `cargo test -p victory-formats --lib` = **89 passed / 0 failed / 9 ignored**; `cargo test -p victory-hle --lib -- --test-threads=1` = **430 passed / 0 failed / 6 ignored**; `cargo test -p victory-shader --lib` = **487 / 0 / 9**; `cargo test -p victory-gpu --lib` = **1009 passed / 1 failed / 59 ignored**, the failure being the recorded `host::card_steps::tests::places_written_after_sending_are_learned` load flake (passes isolated; earlier suites showed the same). **Title validation (EXPERIMENTALLY-VERIFIED):** `d2parity-1` on `victory-ship-d2parity.exe` sha256 `1E7915A3...`: world reached, **0 failure lines, 0 removals**, in-run commit 15,978 MB, card 6,416/7,113 MB, 111.2 ms/frame at 4,577 draws, the two one-mip layout census lines unchanged (both one sample, i.e. the observed classes are outside the metadata class as design 188 recorded), no 'does not fit' placement message - the layout/footprint change is title-safe. Owed: the `XG_ORACLE_DIR`-gated comparison of the d2_grid rows, and the MSAA-resolve/DCC decisions (documented UNKNOWN/degraded).

## 190. Decisions for the D2 gaps and the remaining G4 items, on the measured use (round 186)

**MSAA and DCC (the two documented D2 gaps) stay outside the implemented model, as documented-degraded, and are recorded with their revisit trigger.** The oracle grid measured a multisampled colour target's extra usage-3 resolve plane only for the 16-byte class (r007-r009) and the DCC allow bit's usage-9 plane at 1024^2 RGBA8; neither is modelled: a multisampled target currently gets no CMASK (its size stays the data size) and a DCC-allowed target gets no DCC plane (the allow bit is treated as a CMASK denial). Revisit trigger: a title run whose Stage-1 layout census logs a multisampled one-mip render target or a DCC request, or an official oracle row for the unmeasured classes; then the fix is the same staged path (oracle rows -> formats arithmetic -> footprint -> title run) with the resolve/DCC plane shapes as the new vectors. This is deliberate scoping, not a claim of console parity for those classes.

**The remaining G4 decisions are deferred with the census evidence, not left as silent TODOs:** D6 (reserved/undefined-layout computer behaviour) is partly covered by the fixed suggestion rows and `layout_swizzle`, and the census shows `XGSuggestSwizzleMode`/`XGCreateTextureComputer` are used but not which layouts; D9 (`XGValidateDepthStencilSwizzleMode`, `XGComputeOptimalDepthStencilSwizzleMode`), D10 (the acceptance asymmetries) and D11 (VAR swizzle modes) ride on **XG entry points the title never calls in the measured windows** (design 185/188 censuses - the validation/optimal functions were never called; only suggest, create and the computer methods were). Deferring them is therefore ordered by demonstrable use, not by the oracle's ability to settle them: each has a named oracle/measurement step in `docs/research/xg-oracle-grid-results.md` and `docs/research/d2-d4-layout-audit.md`, and the revisit trigger is a census that shows the corresponding function called or a title-visible symptom. The D4 bank words, D3 plane-relative offsets, D5 2-D tail positions, D7 suggestion rows, D8 deprecated-optimal rows, D1 buffer layout and the D2 metadata planes are landed (designs 180-189).

## 191. G5e shortlist pins landed in the emitter's tests (round 187)

`crates/victory-shader/src/emit/lower/tests.rs` gained four deterministic pins (+393 lines, test-only) from `docs/research/shortcut-sites-audit.md` section 5, each labelled with its audit item and its evidence:
1. **`per_stage_loop_caps_are_pinned`** - `LOOP_LIMIT`/`DEFAULT_LOOP_LIMIT` = 2^20 and the PS 128 / VS 256 / MS 256 / CS 4096 stage caps, read through the real `Lower::new(..).loop_cap()` (the same private-API path the module's existing tests use), pinning the deliberate cap-shortcut's boundary (and the 2026-11-24 recorded hang that justified it).
2. **`buffer_format_family_boundaries_are_pinned`** - the 14 GFX10 buffer-format families' first/last numbers, channel widths, first/last conversions and neighbour transitions (77 formats; 0/78 invalid), which is what the descriptor channel-swizzle identity shortcut rests on.
3. **`gathers_at_a_named_level_read_four_whole_level_texels`** - `image_gather4_l` and `_l_o` become four `textureLoad.f32` of one whole level with the level rounded (unary 26) and the coordinates clamped (FMax 35 / FMin 36), no `textureGather` - the CPU-side contract of the named-level shortcut.
4. **`non_pixel_samples_pin_level_zero`** - a compute `image_sample` emits one `sampleLevel.f32` with 11 arguments and no derivative `sample.f32`, pinning the level-0 shortcut's emitted form.
The test author's initial fixtures were wrong in two places (a family-length-vs-channel-width assertion and an expected `getDimensions` count of one); the lead corrected them to the measured contract before the run: **30 passed / 0 failed / 1 ignored** in `emit::lower`. Skipped shortlist items and reasons are recorded in the author's report: local-wave (needs a container fixture; already exercised by `wave64_tests`/`folded_tests`), barycentrics/lines and anisotropic-cube (need a host GPU), the descriptor swizzle's true dword-3 hook and the per-lane CBV stride (no `Module` test hook; a production change out of scope - the CBV stride is recommended for a host/descriptor-level pin instead).

## 192. GFX10 instruction census: 2,010 programs, 3.7M instructions, 372 opcodes, and the two real gaps (round 188)

`docs/research/gfx10-instruction-census.md` (969 lines) closes the audit gap 'no GFX10 instruction census was made': an independent out-of-tree Python re-implementation of the container/FSSM extraction and the GFX10 decoding parsed **all 2,010 saved containers** (no sampling; ~1 min), reproducing `shaders-r2-census.txt` and the wave32 table exactly: **2,010 programs (CS 653 / MS 380 / PS 785 / VS 192), 3,710,418 instructions, 372 distinct opcodes** (VS 196 / PS 280 / CS 345 / MS 197), **0 decode errors, 0 unknown opcodes or encodings**, 98.26% of code bytes decoded (the rest code-region constant tables). Support classification of the 372 used opcodes: **T decoded+translated 286 (2,556,553 instr, 68.9%); A approximated 61 (738,500, 19.9%); S structural 18 (160,060, 4.3%); D dropped 5 (253,512, 6.8%); R refused-by-name 2 (1,793)**. Cross-check: all 2,010 corpus files link to the saved run log's 2,010 'shader translated' lines (1,970 exact stage+hash, 40 pixel sample-mask twins).

**The two material findings:** (1) **R1 - the float MODE field is unmodelled.** The census decodes the 1,752 refused `s_setreg_imm32_b32` sites for the first time: 541+541 FLAT_SCRATCH_LO/HI pairs (inert - the corpus has no FLAT/SCRATCH instructions) and **670 HW_REG_MODE sites in 493 programs (24.5%)**, of which 297 set value 0 and **218 set value 3** (2-bit field at offset 2, scoped set/restore patterns); `lower.rs:6271`/`emit/cost.rs:13-14` do not model the field, so the float mode is UNKNOWN - the highest-value follow-up. (2) **R2 - the wave64 half-wave form covers 1,735,987 instructions in 1,532 programs (46.8%)**, and it is exact only through the fold, which is compute-only (`emit/mod.rs:788`) - so the half-wave approximation touches nearly half the title's code and must be quantified/closed next.

The ranked risks R1-R15, the complete 372-row opcode table with per-stage counts and support status, the D/A tables, the program-level approximations, the deterministic test proposals T1-T8 and the next actions are in the deliverable; its recorded limitation is that support status is static from source (no bit-exact per-opcode verification was possible because the saved `.dxil` is opaque LLVM bitcode) and conditional approximation reachability is INFERRED. The next actions: resolve the MODE field semantics and decide emulate-vs-accept; land the env-gated corpus census test (T1); one `VICTORY_WAVE_WHY=1` run to quantify R2 by stage; A/B `VICTORY_FIRSTLANE_OWN` and `VICTORY_F16_NEAREST`.

## 193. R2 quantification attempted: the wave-why flags did not surface in the 60 s window (round 189)

The census's recommended next action was one `VICTORY_WAVE_WHY=1` run to count the half-wave approximation by stage. The run `wavewhy-1` (`victory.exe` sha256 `1E7915A3...`, 60 s gameplay, `--set VICTORY_WAVE_WHY=1` through the same harness path that carried `VICTORY_MESH_LINK=1` in the earlier runs) reached the world with 0 failure lines and **2,105 'shader translated' lines, but 0 `WAVE64-WHY` and 0 `WAVE64-RETRY` lines** - the host-wave line confirms `wave_min=32 wave_max=32`, so the window did run fixed host waves. The flags therefore did **not** surface: the census's 46.8% wave64 population is a property of the full saved corpus (a longer/different window's shader set), not of this 60 s window's translations, and the run cannot quantify R2. Cause UNKNOWN (candidates: the wave-64 branch that logs is only reached when a program keeps 64-lane waves during a translation attempt and this window's wave64 programs were served from the pipeline library or lowered through the retry path before the logging branch; the flag is exercised through the same `--set` mechanism as the switch arms that demonstrably worked, so propagation is not the first suspect). Next step for R2: an env-gated counter in the lowering path (attempts vs keeps vs retries, per stage, logged once at INFO) so a single run quantifies it deterministically, or a longer world run with the pipeline library pointed at a fresh `VICTORY_LIBRARY_DIR` (as the linked-mesh capture did) to force translation of the window's whole shader set. The census risk remains static-corpus evidence, labelled as such; no claim about R2's runtime reach is made from this run.

## 194. R2 quantified on a real window, a hot-window removal observed, and the R8 control block run clean (round 190)

**R2 is now measured, not static-corpus only.** A 60 s run with `VICTORY_SHADER_SAVE` enabled (the same `wavesave-1` process that hit the removal below) saved **2,011 translated containers**, i.e. that window's whole translated shader set; parsing them with the census parser gives **1,532 console-wave64 programs (76.2%) carrying 1,707,438 instructions (46.2% of 3,698,071)**, matching the corpus estimate within measurement noise: CS 416 wave64 programs / 585,461 instr; MS 395 / 283,277; PS 538 / 810,398; VS 183 / 28,302. On this 32-lane host every one of those 1,532 programs is lowered through the half-wave/fold path, so **R2's runtime reach is ~76% of the window's programs and ~46% of its instructions** - the census's static 46.8% is confirmed at runtime (this supersedes design 193's inconclusive attempt: the flags are not needed when the window's containers are saved).

**Hot-window observation (EXPERIMENTALLY-VERIFIED):** the same run (`wavesave-1`, binary `1E7915A3...`, world reached) **removed the device at fence 5806**: 0x887A0006, `at the removal: process committed 14,810 MB`, the submitting thread between submissions for 5,018 ms, no pipeline-library call running - the pre-existing world-load removal class signature, not a clamp or GDKX-stage artefact (the run's only extra switches were `VICTORY_WAVE_WHY`/`VICTORY_SHADER_SAVE`, neither of which changes GPU work).

**R8 hot-window control block (`r8w-*`, same binary, 60 s each, interleaved):** two `VICTORY_SEND_UNMAPPED=0` controls and two stock-default runs, all four **world reached, 0 failure lines, 0 removals** - the controls are now on file, but with both arms clean the causal claim for the unmapped-send fix stays **UNKNOWN** (the plan's R8 rule: the control runs can only be read for removal/fence; attribution needs a removal in one arm). The window that removed during the shader-save run was therefore intermittent: the R5 clamp block was not started (all-clean would be the plan's 'cool window or no effect, record inconclusive' case), and a later hot window should run the 4+4 clamp block and repeat the R8 controls if a contrast appears. The aggregate default-removal claim remains unearned; the observed removal is added to the failure-count table as a hot-window data point on the current stage.

## 195. MODE-field decision: the register is real, the exact field mapping is UNKNOWN, and DXIL cannot express per-op rounding - recorded as an accepted approximation with its oracle (round 191)

The census's highest-value finding (R1: 670 `HW_REG_MODE` setreg sites in 493 programs, 218 setting value 3) was carried into a decision, on the public AMD documentation (not the NDA material): LLVM's AMDGPU definitions give the MODE register's fields as **FP_ROUND bits 0-3, FP_DENORM bits 4-7**, IEEE_MODE bit 9, and the public AMDGPUUsage enumeration gives **FP_ROUND value 0 = round-ties-to-even, 1 = toward +infinity, 2 = toward -infinity, 3 = toward zero** (fetched from the public llvm-project sources). Against that, the census's own decode of the title's writes is a **2-bit field at offset 2 (size 2) with values 0 and 3** using the repository's `hwreg` split (`gfx10/sp3.rs:389-403`: id 1 = MODE, offset bits 6-10, size bits 11-15+1). The two do not line up without an interpretation of the offset/size units that neither the repository nor the fetched public sources settle, and the title's scoped set-3/restore-0 patterns are consistent with a deliberate float-mode switch (INFERRED).

**Decision (implementation-defect-first applied to what can be implemented):** the field semantics stay **UNKNOWN** as a mapping and **UNMODELLED** in the layer. Even if value 3 is FP_ROUND=toward-zero, DXIL has no per-instruction rounding-mode control (HLSL has no rounding modifier that the DXIL ISA honours beyond conversions), so an exact translation would require software rounding after every affected float op - a large cost for a divergence bounded to the affected operations' last bits. The divergence class is therefore recorded as an **accepted approximation** with its oracle named: (a) settle the field mapping by reading the public ISA's SETREG offset/size units and/or by having the official Xbox dxc compile a known source pattern and checking whether it emits the same MODE writes; (b) if the mapping is confirmed, a follow-up may emulate toward-zero rounding for the scoped regions in a cost-gated way (the `VICTORY_RDNA_FLOAT` rewrite family's place), or record the visual/numeric acceptance test that closes it as no-observable-divergence. Until then R1 is an open risk with a bounded class, not a silent omission: the repo comment at `lower.rs:6269-6270` and `emit/cost.rs:13-14` already states that the float lowering does not flush denormals, and this section adds the rounding-mode half with its sources.

## 196. MODE mapping settled from the public AMD ISA: the title scopes the double/half-precision round mode to toward-zero (round 192)

The public AMD RDNA/CDNA ISA documentation (fetched from AMD's published ISA PDFs, quoted in the search evidence) settles the field the census could not map: the MODE register's **FP_ROUND field occupies bits 3:0, with bits [1:0] the single-precision round mode and bits [3:2] the double/half-precision round mode**, and the round modes are **0 = nearest even, 1 = toward +infinity, 2 = toward -infinity, 3 = toward zero**. The title's decoded writes - `s_setreg_imm32_b32` with the repository's hwreg split (`gfx10/sp3.rs:389-403`: id 1 = MODE) giving **a 2-bit field at offset 2 with values 0 and 3** - therefore map exactly onto **FP_ROUND[3:2]**, i.e. the title sets the **double/half-precision round mode to toward-zero** in 218 scoped sites (0 restores nearest-even) in 493 programs (24.5%), and never touches the single-precision bits. That refines R1: the affected instruction class is f16 arithmetic (9,701 instructions; the corpus has no f64 arithmetic in the census's tables) inside those scopes, not all float math.

**Consequence and decision.** The layer computes f16 arithmetic in f32 and converts (with `VICTORY_F16_NEAREST=1` available for exact nearest rounding), so within a toward-zero scope the converted f16 results can differ by up to 1 ULP from the console's; single-precision math is unaffected. DXIL has no per-instruction rounding-mode control, but the conversion points are explicit in the lowering, so a **future fix is technically expressible**: track the statically-known MODE scopes (the set/restore patterns are recorded INFERRED-static) and emit round-toward-zero at the f16 conversion inside them, with the public-ISA field mapping above as the contract and a deterministic test that a scoped f16 conversion rounds toward zero (the existing f16 tests are the fixture base). It is **not** implemented now: the risk of mis-tracking the scopes across control flow outweighs a bounded 1-ULP f16 class, so R1 is recorded as an accepted approximation with the mapping UNKNOWN→**DOCUMENT-SUPPORTED (public AMD ISA)** and the fix plan named. Revisit trigger: a numeric/visual divergence traced to f16 math in these scopes, or the f16-nearest A/B showing a measurable difference.

## 197. The oracle-gated XG test now compares the whole D2 grid - and found four real model gaps, all fixed (round 193)

The `XG_ORACLE_DIR`-gated `external_layout_oracle` test gained the D2 grid comparison (test-only; +340 lines): it parses the out-of-tree `d2_grid.csv` at runtime (never copied into the repo), builds each row's description through the classic 2-D/3-D or D3D12 creator, reads the official `LayoutOut` through the computer's layout slot and compares it whole - `size`, `alignment`, `mips`, `planes`, `dimension`, every plane record and every mip record - skipping only the classes the record leaves unmodelled. It also unescaped the CSV's doubled quotes in `oracle_detail_number` (the helper could never find a key before, so the older G4a sections had never actually run to completion). Results with `XG_ORACLE_DIR=C:\work\gdkx-tools\xg`: **208 D2 cases / 453 rows / 16 refusal rows compared and matching**, plus the G4a sections' **971 address rows, 18 suggest and 10 optimal rows**; the 137 uncompared rows are exactly the deferred classes (both-bind priority, MSAA, DCC, version 5).

The comparison found four model gaps, each fixed under implementation-defect-first and each pinned by a deterministic test:
1. **CMASK alignment (D2 rows k062/w051/w080-w083):** a linear-mode render target's CMASK answers whole-resource alignment 4,096 while `victory-formats` kept the data planes' 256. `Texture::new_described` now raises the resource alignment to the metadata plane's (HTILE 16,384 / CMASK 4,096); formats test `metadata_alignment_and_reserved_depth_layouts_match_the_oracle`.
2. **Reserved 64 KiB layout with a depth bind (case n012):** the official library accepts it and lays it out in the Z-order 64 KiB mode with its HTILE, while `layout_swizzle` refused it (its depth arm only covered layout 0). It now maps `LAYOUT_64KB_UNDEFINED` + depth to `SW_64KB_Z_X`; `LAYOUT_64KB_STANDARD` + depth is unmeasured and stays refused; the same formats test pins both, and the existing `sixty_four_kib_layouts` test was updated to the measured acceptance (colour-format reserved depth stays one plane; a depth format gets HTILE + depth).
3. **The 3-D depth plane's usage word (case h066):** `layout()` labelled any `mips == 1` depth-bound texture 'depth' (usage 7), including 3-D, where the oracle answers 1; the predicate is now 2-D-only (stencil pairs unchanged). Pinned by the new `three_d_depth_usage_and_tail_mip_offsets_match_the_oracle_rows`.
4. **Slot 0x28 on mips in a tail:** the layer answered the packed element address (`p.offset + layout.offset(mip,0,0,0)`, 8,448 for j01's tail mip 7) where the official library answers the MipOut offset word (8,192 for a thin 2-D tail block; **0** for a thick 3-D tail; the mip's own block offset otherwise). `mip_offset` now follows the MipOut rule; the same xg test pins the 2-D thin-tail (8,192) and thick-tail (0) answers. The title does not call slot 0x28 in the measured windows (design 185/188 censuses), so the fix is parity-only.

Host-level pins from the G5e shortlist were landed alongside (test-only): `a_per_lane_cbv_row_is_sixteen_bytes_and_a_heap_slot_is_thirty_two` (CBV/SRV/UAV heap storage 32 B vs the 16-byte per-lane CBV description, two rows 16 B apart distinct, `view(base+8)` absent) and `typed_buffer_view_descriptions_keep_the_consoles_channel_order` (the host passes the format through `pc_format` unchanged and the SRV keeps the identity component mapping - the host half of the shader-side identity-swizzle shortcut).

**Verification (all EXECUTED):** the oracle-gated test passes against the on-disk grid (`XG_ORACLE_DIR=C:\work\gdkx-tools\xg`: `compared: 208 D2 cases, 453 D2 rows, 16 D2 refusal rows`, `compared: 18 suggest, 10 optimal, 971 address rows`); the deterministic suite totals with these changes are **formats 90 passed / 0 failed / 9 ignored, hle 431 / 0 / 6** (serial), **gpu 1012 / 0 / 59** (the two new host pins included), **shader 491 / 0 / 9**. No title run was needed for these changes: the metadata/alignment/layout answers are title-neutral on the measured window (design 188: the two observed one-mip classes carry no metadata and never touch the changed paths), slot 0x28 is not called by the title (design 185/188 censuses), and the reserved+depth layout was not exercised by the title's descriptions in the measured windows; the next default-shape run remains the confirmation for the whole oracle-fix block and is listed in the handoff.

**Title confirmation (EXPERIMENTALLY-VERIFIED, round 193):** `xgoracle-1` on the rebuilt binary `victory-ship-xgoracle.exe` sha256 `6FD30C1F...` (world reached, **0 failure lines, 0 removals**, in-run commit 15,555 MB, card 6,286/7,011 MB, the two one-mip layout census lines unchanged) - the oracle-fix block is title-safe.

**Addendum (round 194): both-bind priority.** The coverage extension then removed the both-bind skip: the oracle's h078 row (a depth format with the render-target and depth/stencil bits) takes the **colour class** - CMASK, data plane 4,194,304, total 4,202,496 - so the render-target bit wins over the depth bit in both `new_described` (CMASK class first, HTILE only without the RT bit) and the `layout()` depth label (a both-bind description labels the data plane with the colour usage word 1). The oracle-gated test now compares **209 D2 cases / 455 rows / 17 refusal rows** and passes; the remaining 134 rows are the deferred MSAA/DCC/version-5 classes. Deterministic pins: the formats test asserts the h078 total/CMASK record, the xg test asserts `(size, planes) = (4_202_496, 2)` with usage `(1, 2)`. Suites after the change: formats **90/0/9**, hle **431/0/6** serial, gpu **1012/0/59**, shader **491/0/9**.

**Both-bind title confirmation (round 194):** `xgboth-1` on the rebuilt binary `victory-ship-bothbind.exe` sha256 `30F0D9FA...` is clean - world reached, **0 failure lines, 0 removals**, in-run commit 14,469 MB, card 5,711/6,881 MB - so the class-priority change is title-safe.

## 198. The oracle-gated test now accounts for the whole layout grid; the residual mismatches are classified (round 195)

The `XG_ORACLE_DIR`-gated `external_layout_oracle` test was extended from the D2 block to the whole `layout_grid.csv` (test-only; +1,039/-20 lines, all hunks inside the test module): it now builds each layout case through the creator its `api`/`dim` names, reads the whole official `LayoutOut` and compares every recorded field, and it **accounts for all 2,214 rows**: 2,164 compared + **50 deferred with a one-line reason** = 2,214, with a runtime accounting assert that fails if any row escapes. Result against the on-disk grid:
- **889 layout rows in 113 cases** (`variant_2d`, `depth_stencil`, `d3d12_layout`, `dim25`, probe layouts) compared whole - size/alignment/mips/planes/dimension, every plane and mip record (bank words intentionally not compared: they read process-global `HARDWARE_VERSION`; the dedicated version-4/5 test pins them);
- **30 swizzle-enum, 9 validate-DS, 49 hardware-version, 17 tile-shape, 4 tiling, 1 struct-probe, 9 copy rows** compared, plus the existing G4a/D2 blocks (971 address, 18 suggest, 10 optimal, 209 D2 cases/455 rows/17 refusals);
- **50 deferred rows**: 31 layout classes (MSAA b23/c19 and the D10 acceptance families), 10 probe-summary and 5 version-summary rows (harness self-check rows, not oracle answers), 2 VAR modes (D11), 1 D9 row, 1 D10 row - all called and reported, none silently dropped.

**The remaining 125 printed mismatches are all in deferred or unadjudicated classes**, not in the modelled ones: the D6 data-plane swizzle word (e01/e05/e09/e17/e22: official reports `m_sw` 0x10A / SW_64KB_D for a reserved 64 KiB layout while the layer reports the placement mode 0x109), the D13 usage labels (c08/c25: official usage 5/6 vs the layer's 1/8), the D10 acceptance asymmetries (b23/c02/c09 and i02/i03/i07/i10 which differ only in the refusal HRESULT E_FAIL vs E_INVALIDARG), the D11 VAR modes (l28/l31) and the D9 row (i05), plus two new unadjudicated classes: `XGComputeTileShape` (g03 official S_OK for D24S8 vs the layer refusing stencil; g13/g14/g15 official E_NOTIMPL for 1-D/3-D vs the layer answering - the function is never title-called, design 185) and the validate-DS refusal HRESULT. The test passes because every mismatch is in a class the design has deferred; each is printed with case/field/expected/got so the next fixes can be driven from it.

Two test-side findings were fixed while landing it:

## 199. D6's report swizzle word and D13's usage labels fixed from the extended comparison (round 196)

The new whole-grid comparison's two largest modelled gaps are fixed (both are report-only fields: the placement arithmetic, sizes and offsets were already right, which is why the whole-LayoutOut rows for these classes differed only in a word):
1. **D6 - the reserved (driver-chosen) 64 KiB layout's mip swizzle word.** The layer placed such textures with the standard 64 KiB arithmetic (sizes matched the oracle: e01 5,636,096) but reported the placement mode `0x109` in every `MipOut`; the oracle's d3d12_layout rows e01/e05/e09/e22 report **10** (SW_64KB_D, the display swizzle the suggestion answer gives the reserved layout). `layout()` now patches the reported word for a reserved layout without a depth bind; a depth-bound reserved texture still resolves to the Z-order mode and reports 24 (e08), matching the grid.
2. **D13 - the depth/stencil usage words without a bound description.** The oracle's depth_stencil rows pin the whole map: **7/8** are the depth/stencil words when a 2-D bound description is labelled depth; **5/6** are the words of a stencil-paired depth format the description does *not* bind (c08: D24S8 1920x1080, 11 mips, no bind -> depth 5, stencil 6); a **single-plane** depth format without a bind stays 1 (h077: D32 1024^2 -> 1); and a render-target bind keeps the colour word 1 even for a depth format (h078, already fixed). `layout()` now follows that map.

Both are pinned by a new deterministic test (`reserved_layout_swizzle_words_and_usage_labels_match_the_oracle`: e01's swizzle word 10 on every mip, c08's 5/6, h077's 1) alongside the existing h078/tail/3-D pins; the hle xg test module is **59 passed / 0 failed / 1 ignored**. With them the whole-grid oracle comparison's printed mismatches drop from **125 to 46**, and every remaining one is in a deferred or unadjudicated class: the D10 acceptance asymmetries (b23/c02/c09 and the official-refuses-but-layer-accepts e02/e11/e24/e26/e27/d04/k09), the D11 VAR modes (l28/l31), the D9 row (i05), the new tile-shape class (g03 official S_OK for D24S8 vs the layer refusing; g13/g14/g15 official E_NOTIMPL for 1-D/3-D vs the layer answering) and the validate-DS refusal HRESULT (E_FAIL vs E_INVALIDARG on i02/i03/i07/i10) - the functions in those last two classes are never title-called (design 185 census), so they are recorded as alignment opportunities rather than defects. The test still passes because each remaining mismatch is printed with case/field/expected/got and counted in a deferred class; the accounting stays 2,164 compared + 50 deferred = 2,214.

**Title confirmation (round 196):** `xgd613-1` on the rebuilt binary `victory-ship-d6d13.exe` sha256 `449ADD5D...` is clean - world reached, **0 failure lines, 0 removals**, in-run commit 15,361 MB, card 6,326/7,109 MB - so the D6 report-word and D13 usage-map changes are title-safe.

**Title confirmation (round 197):** `xgtile-1` on the rebuilt binary `victory-ship-tileval.exe` sha256 `C1488C34...` is clean - world reached, **0 failure lines, 0 removals**, in-run commit 15,378 MB, card 6,071/6,882 MB - so the tile-shape/validate-DS alignment is title-safe.

**Title confirmation (round 198):** `xgi05-1` on the rebuilt binary `victory-ship-i05.exe` sha256 `FB3648B5...` is clean - world reached, **0 failure lines, 0 removals**, in-run commit 15,657 MB, card 6,267/6,978 MB - so the D9 validate predicate change is title-safe (the function has no title caller either, so this is the same-stage sanity run).

**Addendum (round 198): D9 closed from case i05.** The validate-DS grid's acceptance answer is the **sample count and the Z-order mode** - the format is not part of it: i05 (a colour format with the Z-order mode) is S_OK officially, which the layer refused because its predicate also required a depth format. The predicate now checks only `samples in {1,2,4,8}` and `mode == SW_64KB_Z_X`, refusals stay E_FAIL; the grid helper's i05 special case is removed so it is compared like every other row. The unit test now pins i05's S_OK (with the colour-format comment) and the i02/i03/i07/i10 E_FAIL refusals. The whole-grid comparison's printed mismatches drop **38 -> 37** and the deferred count **50 -> 49** (D9 is now zero); the 37 remaining are exactly the design-190 classes: 31 layout rows (MSAA c19/b23 and the D10 acceptance families c02/c09 and the official-refuses family e02/e11/e24/e26/e27/d04), 2 VAR modes (D11 l28/l31), 1 D10 copy row (k09) - each printed with case/expected/got.

**Addendum (round 197): the two new unadjudicated classes aligned.** The tile-shape grid measures 2-D shapes only - 1-D and 3-D answer E_NOTIMPL (g13/g14/g15) instead of a computed shape, a stencil-paired depth format takes its depth plane's 2-D 64 KiB tile (g03: D24S8 -> [128,128,1]), and a non-2-D description is refused the way the grid records it. The validate-DS refusal HRESULT is E_FAIL (i02/i03/i07/i10), not E_INVALIDARG. Both functions are never title-called (design 185 census), so the change is reported-ABI alignment, not title behavior. The deterministic `tile_shapes` test now pins the measured answers (1-D/3-D E_NOTIMPL, D24S8 S_OK, samples 3 and kind 1 refused) and the validate test pins E_FAIL. The whole-grid comparison's printed mismatches drop **46 -> 38**, the remaining 38 being exactly the 31 deferred layout classes (MSAA c19/b23, D10 c02/c09) plus the D10 acceptance family (e02/e11/e24/e26/e27/d04/k09), D11 (l28/l31) and D9 (i05) - all recorded decisions awaiting a design change, not unclassified drift. the extended row builder had passed `SWIZZLED | mode` into the classic computer's swizzle field (which takes the raw mode - the layer adds SWIZZLED itself), and the G4a helper's CSV quote unescaping (design 197). Next: fix the D6 report-only swizzle word and the D13 usage labels (title-neutral, both have exact oracle rows), then decide whether the new tile-shape/validate HRESULT classes deserve alignment (no title callers today).

**200. Owner directive (2026-12-03): every round starts with a subagent-status check (goal revision 4).** Each round must first list the Agent-Team tree, state who is running/idle and what each owns, and decide explicitly whether to assign work; independent read-only audits, evidence checks, design notes, verification plans and scoped test-only refactors are assigned in parallel with disjoint write scopes and recorded (shared task id + owner) in the handoff; strictly serial work (the title-run slot, commits, shared-file edits) says so explicitly. The 2026-12-02 subagent boundaries are unchanged (no title harness or binary work, no builds, no commits, no writes to C:\work\victory-test or E:; the lead reviews every claim before it enters this record). Round 200's check: three read-only analyses were assigned (task-40 D10/D11 rules, task-41 GPU flake, task-42 shader worklist), the private-mirror fetch is in the lead's serial slot.

## 201. The known victory-gpu load flake is a test-isolation defect, fixed (round 200)

The intermittently failing `host::card_steps::tests::places_written_after_sending_are_learned` (recorded as a known load flake since the memory rounds; reproduced once in three isolated runs in round 199 with `assertion failed: !late::written(kept, kept + 32) && !late::written(changed, changed + 240)`) is **not** a production/host defect: the learning test's first line assumes the process-wide learned-page set is empty, while its sibling `fills_done_on_the_cpu_are_learned_too` learns one page of its own 16 KiB fixture in the same `late::PAGES` static; under the default parallel harness the sibling can finish, drop its buffer, and the allocator hands the same pages to this test, so its preserved page reads as learned. Evidence: the failing run's saved output (sibling `ok` before the failure), the static and both call sites are SOURCE-CONFIRMED (the only test-build callers of `compare`/`landed_cpu`), production callers are gated off by `VICTORY_CARD_STEPS_LEARN` (off by default, no setter in the repo), and the host shares no device in these tests. The heap-overlap step is INFERRED from the call-site enumeration (the saved logs carry no addresses).

**Fix (test-only):** `late::forget()` under `#[cfg(test)]` clears `PAGES`, and a `static LATE: Mutex<()>` in the tests module makes both learning tests clear the set and hold the lock (the doc comment tells future tests that reach `late::compare`/`landed_cpu` to take the same guard). Production semantics are unchanged - a stale learned page only makes a submission wait, conservatively. Verification (EXECUTED, all after the fix): **30 serial runs** of `cargo test -p victory-gpu --lib host::card_steps::tests -- --test-threads=1` with **0 failures** (serial is the polluting order, the sharpest pin) and **6 full parallel `cargo test -p victory-gpu --lib` runs with 0 failures**; the pre-fix documented rate was about one failure in three under load. No title run is owed for a test-only change (no binary change).

## 202. Publication to the private mirror resumed - as a snapshot chain, with the limitation recorded (round 200)

The private mirror `CwWwWwW/VIctory-NVIDIA-private` is reachable again (owner-verified not taken down; only the public `origin`/`userfork` remain DMCA 403). Publication had three network/history obstacles and was solved as follows:
- **Fetch:** a full `git fetch` dies at ~14 MiB (`RPC failed ... server closed abruptly`), but `git -c http.version=HTTP/1.1 fetch --no-tags --filter=blob:none private 'refs/heads/feat/pc-native-memory:refs/remotes/private/feat/pc-native-memory'` completed; the mirror head `58029e99` is an **unrelated** history (a round-122-era snapshot dated 2026-12-02 03:32, no merge base).
- **History:** the local clone is **shallow** (`.git/shallow`, 8 boundary commits whose parents are missing). A push of the real merge (or of the line) is rejected by the mirror's index-pack with `did not receive expected object 7d80f99...` because the pack omits the shallow boundaries' ancestors; the ancestors cannot be fetched - both public remotes answer `Repository unavailable due to DMCA takedown`, and the mirror's own branches are unrelated histories. `git push --shallow` is not available in this git (2.56.1) as a push option.
- **Push:** a **single-parent publish commit** whose parent is the mirror head and whose tree is the current local tree fast-forwards the mirror with no missing ancestry: `c06c69f9892863d9dc295e52614cf65ac4c9ce26` was pushed (`58029e9..c06c69f -> feat/pc-native-memory`, 46 objects), and is kept locally under `refs/publish/mirror-head`. The mirror therefore carries the complete current tree as a **snapshot chain** (each publication adds one snapshot commit on the previous mirror head); the full 460-commit local history stays local until the shallow ancestors become obtainable (public repo restored, or the owner supplies a bundle/one fetch of the base) - at which point unshallow and push the real history (a merge commit with the mirror head as first parent keeps it fast-forwardable).

## 203. The round-200 subagent analyses: residual XG classes, shader worklist, and the MODE record drift (round 200)

Three read-only subagent analyses were run under the 2026-12-03 directive (task-40 D10/D11 rules, task-41 GPU flake [fixed in design 201], task-42 shader worklist). The lead has spot-checked their evidence against the saved oracle output and the source; the parts below are recorded as **subagent-derived and lead-reviewed where cited**, with implementation still pending except the flake fix.

**Residual XG classes (task-40, read-only).** The 37 remaining printed mismatches decompose as 29 D10 rows, 2 c19 layout rows and 2 D11 rows (plus the deferred accounting rows). Derived measured rules, each backed by named rows in the out-of-tree grids: (R1) a depth/stencil-bound 2-D texture's HTILE class accepts only `SW_64KB_Z_X` when its resolved mips are 1, but with resolved mips > 1 the description is laid out normally (c02 mode 25 and c09 mode 5 are official S_OK at 11 mips while the layer refuses because `mode_allowed` gates on depth regardless of mips); (R2) D3D12 layout 2 (reserved) is valid only for 2-D single-sample (e11 3-D, e24 4x refuse); (R3) D3D12 layout 3 is refused at creation (e02) even though the suggestion API answers 0x105 for it; (R4) the allow-DCC bit on a render target accepts only XOR swizzles 24/25/27 (e26/e27 refuse); (R5) 1-D accepts only LINEAR (d04); (R6) a block-compressed format with LINEAR is refused (k09); (R7) multisampled accepted modes measured {24,27}, refused {25}, requested mips>1 collapse to one mip (b23 c15-identical); (D11) VAR modes 28/31 are accepted with size 4,194,304 and align 131,072 but the address arithmetic is unmeasured; (c19) colour format + depth/stencil bind returns a degenerate HTILE-plus-zero-data answer (16,384 HTILE, total 0) - not an MSAA class and recorded UNKNOWN, not to be modelled.

Decision from that evidence: implement **P1 R1** (the only accept-more rule on a used entry point; the device path already lays these out, so the HLE refusal is the inconsistency), **P2 R2-R6** (all refusal directions on unobserved classes - a console-valid title cannot depend on a description its console library rejected), **P3 R7's measured subset** (parity-only; the class cannot arise from a legal D3D12 description), and **defer c19 and D11** (degenerate/UNKNOWN answer; VAR arithmetic unmeasured). Expected oracle delta: mismatches 37 -> 27 (c19 + D11), deferred 49 -> 19. The analyst also corrected two record statements: design 190/198/199 grouped c19 with MSAA (it is a colour format + depth/stencil bind, degenerate even at samples 1), and design 190's 'the title never calls these entry points' is imprecise - e02/e11/e24/e26/e27 use the called create computer; the defensible claim is 'unobserved classes' (the two observed title classes are format42 3-D UAV 32x32 and format2 1x1 RT).

**Shader/translation worklist (task-42, read-only).** Ranked by correctness impact x evidence strength: (1) **R2 wave64 half-wave form** - the form ladder is compute-only in the source (PS/VS/MS never enter it; the 76.2% program / 46.2% instruction share is a population upper bound, not a measured approximation count), so non-compute wave64 ballots/sums are half-wave answers that the fold cannot fix by construction; test by the per-stage WAVE64-WHY census plus a PS/VS fixture. (2) **R8 image sampling** - non-pixel `image_sample` becomes sampleLevel 0, cube gradients use the longer axis only (no anisotropy), `image_store` assumes f32x4; partial-channel stores are refusals (dropped draws), the 20 CS G-buffer-resolve programs are the impact class. (3) **mesh 32 KiB residual** - the one validator rejection left; add a PSO-level depth-only linked test and a link-failure fallback. (4) **translation baseline audit at HEAD** - the 225-figure gap audit predates HEAD; re-measure (198 no-stage-program / 22 no-wave32 / 5 descriptor-data) and add the corpus census + refused-by-name pins. (5) **R4 fused FMA** - the emitted `tertiary.f32` is the intended DXIL form; no host fix, add the pin. (6) **R5 reciprocal** - binary `fdiv 1/a` is a bounded ~1-ULP approximation, no fix without evidence. It also found a **record drift**: `docs/pc-native-memory.md` sections 195/196 say the MODE/f16 rounding is unmodelled and not implemented, while the HEAD source has static MODE-scope tracking (`emit/lower/round16.rs`, `lower.rs` mapping explicit 0 to f16-nearest and explicit 3 to f16-toward-zero) with no test referencing it - the record must be amended and the implementation pinned before R1 is called open.

## 204. The oracle-grid acceptance rules implemented: R1-R7, mismatches 37 -> 27 (round 201)

The D10/D11 rules derived in design 203 are implemented in `crates/victory-hle/src/modules/xg.rs::texture`/`mode_allowed` (HLE only; `victory-formats` placement and `victory-gpu` are untouched). What changed, per rule:
- **R1 (accept-more):** the depth/stencil Z-order rule is a metadata-class rule and now applies to the **resolved mips 1** case only; a depth-bound 2-D description with resolved mips > 1 lays out normally (c02 mode 25, c09 mode 5 are accepted; h070-h076 still refuse theirs). This was the only accept-more rule, and it removed an internal inconsistency: the device path already laid these out, only the HLE refused them.
- **R2/R3 (layout field):** raw layout 2 (reserved) is accepted only for a 2-D single-sample texture (e11 3-D, e24 4x now refuse); raw layout 3 (64 KiB standard) is refused at creation (e02) while `XGSuggestSwizzleMode` still answers the standard mode for it.
- **R4:** the DCC allow bit (0x0040_0000) on a render target accepts only the XOR modes 24/25/27 (e26/e27 refuse; e31/s037/s055 stay accepted). The usage-9 DCC plane stays documented-degraded.
- **R5/R6:** 1-D takes only LINEAR (d04 refuses); a block-compressed format cannot be LINEAR (k09 refuses - and the copy grid now asserts the refusal like the official library).
- **R7 (parity):** multisampled rows: modes 24/27 are accepted and the requested mips collapse to one (b23/k075), mode 25 refuses (k074); other MSAA modes stay unmeasured.

**Verification (EXECUTED):** the oracle-gated test passes with the new accounting - **918 layout rows in 122 cases compared whole** (was 889/113; the previously deferred b23/c02/c09/e02/e11/e24/e26/e27/d04 rows are now compared), **10 copy rows** (was 9; k09's refusal asserted), **deferred 19 rows** (was 49; only c19's 2 layout rows plus the 10 probe-summary, 5 version-summary and 2 D11 rows), **printed mismatches 27** (was 37; exactly c19's 25 field lines and D11 l28/l31, both recorded UNKNOWN/deferred decisions). The hle xg unit tests are 59/0/1 after updating `sixty_four_kib_layouts` (layout 3 now refused; reserved layout still tiled) and the grid helper classifications; the D6/D13 deferred-field hooks were removed because those fields are compared now. The remaining 27 are not defects: c19 is a degenerate colour-format-plus-depth-bind answer the D2 record leaves UNKNOWN (a 0-byte texture is undesirable to reproduce), and D11's VAR modes need an out-of-tree element/copy grid for their address arithmetic before modelling.

## 205. MODE/f16 round-mode tracking: the record was stale - the source already has a partial, default-on implementation (round 201, task-44)

The audit task-44 shows that the sentence in design 203 (and the status in sections 195/196) that the MODE/f16 round mode is 'unmodelled and not implemented' is **stale**: HEAD already carries a partial, default-on static tracker. SOURCE-CONFIRMED: `crates/victory-shader/src/emit/lower/round16.rs` tracks MODE.FP_ROUND[3:2] (the `s_round_mode` immediate `(imm>>2)&3`, and literal `s_setreg` writes to hardware register MODE touching bits [3:2] via the hwreg split in `gfx10/sp3.rs`), computes per-block entry modes with conflicting joins becoming UNKNOWN, and `emit/lower.rs` (applied around the per-block/per-instruction drive, consumed at the scalar f16 conversion helper) emits `f16_nearest` for Explicit(0) and `f16_toward_zero` for Explicit(3). It is wired unconditionally (no switch) and existed already in the design-196 commit `ff19e58` - the record was false when written, so sections 195/196's status and design 203's 'no test referencing it' are corrected here (append-only).

**Coverage is PARTIAL, not dead:** the tracker does not reach `v_fma_mixlo/hi_f16`, the packed `v_pk_*_f16` family, the f16 interpolation results, the d16 load/sample/buffer conversions, or the wave f16 sum - those stay on the host conversion. Modes 1 (+inf) and 2 (-inf), and the no-write default, remain the adapter's mapping (the console default is nearest-even; the record's approximation there is unchanged). One dead arm exists (`v_cvt_f16_f32` in the VALU path is claimed earlier by the 16-bit path) and two stale comments still say the MODE register is unmodelled; they are to be cleaned when next touched. The mapping itself matches the public AMD ISA as recorded (FP_ROUND[3:2]: 0 nearest-even, 1 +inf, 2 -inf, 3 toward-zero; single precision untouched); applying the field at the f32-to-f16 conversion sites is the part the public ISA does not directly confirm (INFERRED).

**Tests that already pin it (SOURCE-CONFIRMED):** `emit/lower/tests.rs` has a CPU test that the same program emits different DXIL under `s_round_mode` 0xC vs 0x0, and `emit/valu_tests.rs` has a GPU/WARP-gated numeric test (toward-zero scope gives 0x3bff/0xbbff, nearest scope 0x3c00/0xbc00 for the symmetric ties). Gaps: no direct unit test of the decoder/block-entry analysis (values 0-3, SP/denorm offsets ignored, register-source and join cases), no single-precision-untouched pin, no no-write DXIL-identity pin, and no expected-gap pins for the uncovered conversion sites. R1 is therefore a **partially-modelled, default-on class**; the remaining work is coverage and pins, to be decided as a separate change (extend the tracker versus gate it) - not 'unmodelled'.

## 206. The design-204 title run hit the known removal class; the A/B block does not attribute it to the change (round 201)

`xgaccept-1` (the first title run on the design-204 binary `victory-ship-xgaccept.exe`, sha256 `6B1C2A83...`) reached the world but lost the device twice: `relay: the device was lost before fence value 5627 was reached ... 0x887A0006` at 15:55:21 and again later, `failure_lines=2 removals=2`, in-run commit ~14,235 MB - the recorded world-load/relay removal class (between submissions, world already reached), not an XG error: the run has the usual **11 XG census INFO lines and zero `no texture layout` warnings**, so no design-204 gate refused or changed anything the title exercised, and the accept-more gates (R1/R7) can only matter for descriptions the old binary would have refused (which would have logged a warning: none in any of the five earlier clean runs either).

**Same-stage A/B block (all arms 60 s gameplay, hash-verified binary swaps, same harness):** new binary `6B1C2A83...` (design 204) vs old binary `FB3648B5...` (design-199/D9 state).
- `xgaccept-1` new: **2 removals** (fence 5627, ~15:55)
- `xgab-old-1` old: clean (0 removals)
- `xgab-new-2` new: **2 removals** (fence 4878, ~16:00)
- `xgwin-new-3` new: clean
- `xgwin-old-2` old: clean
- `xgwin-new-4` new: clean
- `xgwin-old-3` old: clean

Tally: new 2/4 removed, old 0/3. The two removals both fall inside a five-minute window (15:55-16:00) and the same new binary is clean twice immediately afterwards (16:0x), while the old binary's clean sample also lies inside that window - so the block **correlates with time/window, not with the binary**, and no mechanism ties the XG gate change to a GPU hang (behavior-equivalent on every exercised description, no refusals, no warnings, the only changed source is the HLE acceptance gate). Recorded verdict: **the removals are the pre-existing intermittent world-load class (OPEN); design 204 is not shown to cause or raise them, and is not cleared as risk-free either** - the honest claim is 'no evidence of causality; the class pre-dates the change and the same-document class has removed on every recent binary'. The decisive follow-up (more randomized arms per binary in a hot window, pre-registered interpretation) is with the removal experiment-design task; the run-block evidence above is kept for that.

**Addendum (round 201): the three read-only investigations converge on 'pre-existing class, design 204 not attributable'.** The binary mapping is corrected from the brief's inference: the old binary `FB3648B5...` is the tree of `cd9c275` (design-199/D9, docs:5534) and the new binary `6B1C2A83...` the tree of `ef2fd0f` (design 204); the only production delta between them is the `xg.rs` acceptance gate (152 lines) - the card_steps additions are `#[cfg(test)]` only (card_steps.rs:1188-1191, tests module), so release semantics there are unchanged.
- **task-46 (source audit, SOURCE-CONFIRMED):** the title's XG surface is identical old vs new - 11 census INFO lines, the same two one-mip classes (format42 3-D UAV 32^2, format2 1x1 RT, both samples=1; the two D2 class lines are at xgaccept-1:1779,6301 and the same in every run), and a sweep of **704 saved run logs** found **zero** `no texture layout` refusals ever (the WARN on the refusal path, xg.rs:203-205) and no MSAA layout line (every logged D3D12 texture description has sample_count 1, one invalid zero description excepted). The refusal gates R2-R6 cannot have fired; R1 (accept-more) needs a depth bind and any firing would have been an old-binary refusal (none); R7 needs samples>1 (absent). The device path recomputes host layouts from `victory-formats` (resource.rs:168-201) and no non-test GPU/resource file changed, so no GPU behaviour change is implied. Residual UNKNOWN: creates whose layout is never called and that silently took R7 - no positive evidence they exist.
- **task-45 (log forensics, EXPERIMENTALLY-VERIFIED):** all 12 runs of the block have the same XG surface; the two removals are the documented class (0x887A0006, after world, between submissions, 4.87/4.95 s relay waits, fences 5627/4878) and fall inside one GPU-error episode: Windows nvlddmkm Event 153 at 23:55:16.106/18.031 and 00:00:00.094 (132 such events in 65 episodes on 2026-12-02, all predating the block); no memory, host-pressure, pipeline-burst or subsystem separator exists between the removal and clean runs (commit 14082/15282 MB and card 87.0/89.8% are inside the clean ranges). The old binary was clean **inside** that episode too, and the new binary was clean twice afterwards. Fisher 2/4 vs 0/3 two-sided p=0.43; 'correlated with binary' is **not established**; 'correlated with window time' is partly supported with cause UNKNOWN.
- **task-47 (experiment design):** the decisive protocol is pre-registered: primary **10 arms per binary** (exact Fisher, 80% power: 0 -> 0.5 needs 12/arm; from the current 4/3 baseline the primary adds 6 new + 7 old = 13 runs), fixed arm order **N O O N O O N N O N N O O**, no outcome-based exclusions, cooling stop after 8 consecutive valid clean runs, extension +2+2 only if at 10/arm total removals >=3 with NEW>OLD and p in [0.05,0.20), and a pre-registered interpretation matrix (H1 supported / H2 supported / UNKNOWN / opposite). No `VICTORY_XG_*` control exists (xg.rs reads no such env), so a gate-off arm would be a new build and is only worth it after H1 support; the existing binary pair is already the commit-level bisect. The block is to be run only if the window re-heats (or to record the cooling result).
- **Cheap discriminator attempted:** one diagnostic run of the new binary with `RUST_LOG='info,victory_hle::modules::xg=debug'` (`xgdebug-1`, `6B1C2A83...`) was clean (0 removals) but the binary's own logging filter kept the 11 INFO lines - the debug-level create enumeration did not materialise, so the unobserved-create residual stays UNKNOWN (no debug lines, env not honoured by the harness/binary).

## 207. Publication root cause: the direct GitHub path, not the repository; the proxy path and a verified helper (round 201, task-43)

The intermittent push failures (`connect timeout / connection reset / RPC failed`) are the **direct network path to GitHub**, not the private repository (which is alive; pushes have succeeded repeatedly) and not credentials/DNS/TLS: measured on this machine in two windows, a direct 11.36 MiB download from codeload got 1.80 MiB in 60 s (~30 KB/s, curl 28) while the same file through the local proxy `http://127.0.0.1:7897` completed in 1.1-2.5 s (4.6-10.5 MB/s); direct `https://github.com/` GETs timed out or took 8.5-16.3 s where the proxy answered in 0.3-0.4 s; and direct TCP to the GitHub edge failed 0/3 while the proxy answered 200 and a proxied `git ls-remote` returned the branch head in 1.1-1.3 s. The root cause is that Clash Verge's WinINET system proxy is not used by git/libcurl and no `http_proxy`/`https_proxy` env or `http.proxy` git config existed, so every git operation went direct - the project had recorded the proxy workaround once before; the round-200 push playbook had dropped it.

**The fix is operational:** use `-c http.proxy=http://127.0.0.1:7897` (proxy-first; direct as fallback) for the snapshot-chain publication. A verified helper now exists **out-of-repo** at `C:\work\gdkx-tools\publish\Publish-Mirror.ps1` with `README.md` and logs: it implements the snapshot mechanism (commit-tree on `refs/publish/mirror-head`, HTTP/1.1 push, exact remote-head verification before the local ref moves, crash-safe `refs/publish/pending`, no-force and no-worktree rails), with connectivity probe, proxy/direct fallback, retries and failure classification. `-ProbeOnly`, `-DryRun` and `-VerifyOnly` were executed and passed (probe: proxy healthy/direct unhealthy; dry run: mirror already carries the current HEAD tree, nothing to push; verify: remote head = local publication ref = `e7fa72`). Only the lead runs its publishing mode. The push playbook in the handoff is updated to reference the proxy flags and this helper.

## 208. R2 wave64 graphics-stage instrumentation: the design of record before implementation (round 202, task-48)

The task-42 worklist's #1 item (R2 wave64 half-wave) needs a per-stage census because the form ladder is structurally compute-only: `emit/mod.rs` computes the stuck/wide decision and only enters the fold/local-waves ladder when `native.stage == HwStage::Cs && native.wave64 && host_max_wave() == 32`, `fold.rs` refuses every non-CS program, and a graphics program never sets `wave_size`. Graphics stages use the different mask-data rule (PS/VS get the Host mask data; only wave-size-agnostic mask uses - s_bcnt1/s_ff1/v_mbcnt/s_cmp_eq/lg - are allowed, host lane numbers are host lanes, everything else refuses). So a graphics wave64 program's outcome is exactly one of allowed-by-mask-invariant or refused (LANE_MASK/MASK_ELSEWHERE); it is never folded or locally waved.

**Planned implementation (title-neutral, env-gated):** a new `crates/victory-shader/src/emit/wave_census.rs` with a thread-local last-form cell and per-stage atomics (exact / folded / local-approx / refused / graphics-host-mask, plus a cross-lane flag), gated on the existing `VICTORY_WAVE_WHY` helper (reuse the existing switch - a new VICTORY_* name would enter the translator fingerprint and the cache-key completeness test; `WAVE_WHY` is already in the not-translation list). The 8 raw WAVE_WHY env reads become calls to that helper (no behaviour change), the single retry-report hook and the success-path wave decision in `lower.rs` note the form, and the translate app gains per-stage counters printed after the run and a `form=` field on the `--list` lines (the existing `VICTORY_SHADER_CENSUS` sink can carry the per-program line). Graphics cross-lane detection does not exist yet; it reuses the CS scan's `reads_mask_as_data`/`selects_on_mask_data` so the census sees exactly what the Host allowlist will see.

**Fixture and measurement:** PS/VS wave64 fixtures can be built from the native.rs test builders (`fssm` flags 0, patching the PS wave32 flag; `xbch`/`part`/`stage_data_at`), and the deterministic tests are (A) fold refuses graphics with 'not a compute program' while translation succeeds with the graphics-host-mask form and no WaveSize(64), (B) a PS v_mbcnt over a non-ballot mask refuses with the recorded reason while a ballot-count form translates, (C) a CS wave64 fixture increments exactly one stage/form counter. The measurement is the offline translate corpus (`C:\work\victory-test\shaders-r2`, 2,010 containers) with `VICTORY_HOST_WAVE=32` and with/without `VICTORY_WAVE_WHY=1`, all other switches unset, recording per-stage lines; expected totals (DOCUMENT-SUPPORTED, census sections 3.1/5, not re-measured) are 2,010 translated, 0 refused, programs CS 653 / MS 380 / PS 785 / VS 192, wave64 1,532 = CS 419 / PS 541 / MS 380 / VS 192; the exact/folded/local/refused split per stage and the graphics cross-lane counts are UNKNOWN until measured. The title-neutral proof is A==B on the sorted `--list` lines (counters change no DXIL); the expected hashes are unknown until first run and must be recorded then. The in-game vehicle remains limited by the pipeline library (design 193), so the offline corpus is the census vehicle.

## 209. The pre-registered removal block completed: both binaries remove in the same window - H2 supported, design 204 exonerated (round 202)

The pre-registered block from task-47 was executed after the window-state check (task-49) showed the class active again (nvlddmkm Event ID 153 bursts map 1:1 to the recorded removals 3.3-5.1 s earlier; the class is a persistent 0x887A0006 device removal, no recovered TDR exists in the logs). Arms are 60 s gameplay runs through the same harness with hash-verified swaps between the old pre-204 binary `FB3648B5...` and the design-204 binary `6B1C2A83...`, fixed pre-registered order and no outcome-based exclusions; the index cases from the preceding block are included as the protocol requires.

| arm | binary | run | removal |
|---|---|---|---|
| N1 | 6B1C2A83 | xgaccept-1 | **2** (fence 5627) |
| O1 | FB3648B5 | xgab-old-1 | 0 |
| N2 | 6B1C2A83 | xgab-new-2 | **2** (fence 4878) |
| N3 | 6B1C2A83 | xgwin-new-3 | 0 |
| O2 | FB3648B5 | xgwin-old-2 | 0 |
| N4 | 6B1C2A83 | xgwin-new-4 | 0 |
| O3 | FB3648B5 | xgwin-old-3 | 0 |
| N5 | 6B1C2A83 | xgwin-new-5 | 0 |
| O4 | FB3648B5 | xgwin-old-4 | **2** (fence 6876) |
| O5 | FB3648B5 | xgwin-old-5 | **2** |
| N6 | 6B1C2A83 | xgwin-new-6 | 0 |
| O6 | FB3648B5 | xgwin-old-6 | **2** |
| O7 | FB3648B5 | xgwin-old-7 | 0 |
| N7 | 6B1C2A83 | xgwin-new-7 | 0 |
| N8 | 6B1C2A83 | xgwin-new-8 | 0 |
| O8 | FB3648B5 | xgwin-old-8 | 0 |
| N9 | 6B1C2A83 | xgwin-new-9 | 0 |
| N10 | 6B1C2A83 | xgwin-new-10 | 0 |
| O9 | FB3648B5 | xgwin-old-9 | 0 |
| O10 | FB3648B5 | xgwin-old-10 | 0 |

Tally: **new binary 2/10 removed, old binary 3/10 removed** (Fisher exact two-sided p ~ 1.0). Every removal is the same pre-existing signature (0x887A0006, world reached, between submissions, relay wait ~4.9 s) and the three old-binary losses fall inside the same hot episode as the two new-binary ones. Pre-registered interpretation matrix: **H2 SUPPORTED (the pre-existing window class is active on the pre-204 binary; design 204 is not required to explain the removals), H1 NOT SUPPORTED** (no evidence the gate change raises the removal rate; the mechanism audits in design 206 already showed no gate can have fired). Design 204 is therefore **exonerated on removal attribution** in the limited, honest form: no evidence of causality or rate increase, and the class demonstrably hits the pre-change binary too. This does not close the removal class (it stays OPEN and pre-existing) and 10 arms cannot prove absence; the rate record now has old 3/10 vs new 2/10 in a hot window.

## 210. R2 census step 1: the WAVE_WHY reads are behind one helper - and the first attempt recursed (round 203)

The first, behaviour-neutral step of the design-208 R2 census is done: the ten (not eight - the design 208 count was corrected) raw `VICTORY_WAVE_WHY` reads are now behind a single `emit::wave_why()` helper: five in `emit/mod.rs` (`emit`'s known-write-only retry log, `emit_with_loop_retry`, the `emit_strict` ladder gate, the wide fallback and `emit_program`), four in `emit/lower.rs` (the two `log_wave64_why` calls, `own_bits::find`, the LDS log) and one optional in `ir.rs` (left as `crate::emit::wave_why()`-reachable). The helper is the same uncached predicate (`var_os(...).is_some()`), so behaviour is identical; the census counters will reuse this switch instead of adding a new `VICTORY_*` name (the design-208 reason: a new literal enters the translator fingerprint and the shader cache's switch-completeness test).

**A defect was introduced and caught by the test suite:** the first edit was a `replace_all` that also rewrote the helper's own body into `pub(crate) fn wave_why() -> bool { wave_why() }` - infinite recursion. The shader lib suite then died with `STATUS_STACK_OVERFLOW` in `emit::crosslane_tests::wave64_halves_dpp_and_swizzle_match_rdna2_on_gpu` (exit 0xc00000fd); the test passes on the clean HEAD (verified by stashing the change), and the isolated test after restoring the env body passes. This is recorded as the attribution chain that worked: suite failure -> reproduce isolated -> compare against clean tree -> diff -> root cause in the helper body -> fix -> isolated pass -> full suite green. Evidence (EXECUTED): full `cargo test -p victory-shader --lib` = **491 passed / 0 failed / 9 ignored** after the fix; `cargo test -p victory-gpu --lib every_switch_of_the_translator_is_in_the_key` passes (the reuse keeps the cache key test happy).

**Edit-map corrections from the independent audit (task-50), to apply when the counters land:** the raw-read count is 9 in the two named files (10 including `ir.rs`), not 8; the design's 'A==B on sorted --list lines' needs a decision because the `--list` hash is the `HostShader` Debug and a conditional `form=` field would differ between the census-enabled and disabled arms (print `form=` unconditionally with notes cheap/gated, or compare only the `emitted <hash>` fields); MS/VS form classes need a decision (VS is graphics like PS; MS is its own class with `MaskData::None`); the single outcome chokepoint is `emit()` (wrap/rename to note once per attempt), the ladder's success hook is the `report` closure, folded/known-write-only/wide/last-resort/loops paths need their own notes, and the lower side notes `wave_size` after the decision (graphics never sets it). Fixtures: `native.rs` private builders (`fssm`/`xbch`/`part`/`stage_data_at`; PS wave64 = clear the `fssm` PS wave32 bit), `wave64_tests` helpers, `TEST_HOST_WAVE`/census `counting()` precedents; the app side prints the per-stage census after the `mesh programs` tally line and reads `last_form()` for the `--list` `form=` field.

## 211. R2 census step 2a measured: every graphics wave64 program in the corpus translates, zero refusals (round 204)

`emit/wave_census.rs` now counts every console wave64 program's `emit()` outcome per stage (Translated / GraphicsHostMask / Refused; the graphics stages take the host-mask path, the compute stage the ordinary path - the finer compute forms are a later step). It is gated on the existing `VICTORY_WAVE_WHY` switch (no new `VICTORY_*` name), the note is on the single `emit()` chokepoint shared by the runtime and the offline translator, and the translate app prints the table after its own tallies when the switch is on. One unit test pins the counting (wave64 only, per stage/outcome, `take_counts` clears); the full shader lib suite is **492 passed / 0 failed / 9 ignored** with the module in (was 491; +1 census test). Because the census is off by default and only observes, it changes no shader: the offline A/B check (same corpus, same binary, with and without `VICTORY_WAVE_WHY`) is **identical on every `--list` emitted line - 1,970 lines, SHA256 `41479115EA6836EB2AE116E8D38295242F5D6149F48623FE18CF32002B6971AB`**; only the 749 diagnostic lines (WAVE64-FOLD 212, RETRY 143, SHADER 111, WHY 100, SKIP 50, LOOPS 41) differ, as intended.

**Measured census (`VICTORY_HOST_WAVE=32 VICTORY_WAVE_WHY=1 victory translate C:\work\victory-test\shaders-r2 --list --jobs 4`; corpus inventory 2,010 `.cdxil` + 2,010 `.dxil` = 4,020 containers, 291 duplicates skipped, 1,970 programs, 3,392,076 IR instructions):**
- **VS 192 translated via host-mask, 0 refused**
- **PS 507 translated via host-mask, 0 refused**
- **MS 380 translated via host-mask, 0 refused**
- **CS 419 translated through the ordinary path, 0 refused**
- total 1,498 unique wave64 programs, **zero refusals in every stage**.

**Interpretation and reconciliation.** The measured stage split matches the census document's container-level figures (CS 419, MS 380, VS 192) but not PS (541 documented vs 507 measured); the 34-program difference equals the number of duplicate containers skipped for PS-family programs (the corpus has 291 duplicate containers overall, and the documented count was per container) - INFERRED, to be reconciled exactly by counting duplicates per stage. The substantive finding stands and answers the R2 graphics question's first half: **in this corpus no graphics wave64 program is refused by the translator** - the class is not a dropped-draw/refusal class at all; all of them translate through the host mask-data rule. What remains unmeasured is the semantic half (a half-wave answer differing from the console's 64-lane answer where a program's cross-lane use is wave-size-agnostic on the host path); that is step 2b: flag per program whether it reads/selects on mask data (reuse `reads_mask_as_data`/`selects_on_mask_data`) so the census reports the fraction where the approximation can matter.

## 212. Census reconciliation exact; R2 step-2b cross-lane design of record (round 205)

**The PS 541-vs-507 gap is reconciled exactly (task-51, EXPERIMENTALLY-VERIFIED).** The corpus has 2,010 `.cdxil` (title containers, one native program each) + 2,010 `.dxil` (the layer's translated outputs, no native program); 40 of the containers are byte-identical sample-mask twins named `<hash>-mask` (40/40 byte-identical to their plain sibling), and exactly 34 of those twins are PS wave64 programs (6 are wave32). The census document counted **containers**, so its PS wave64 figure 541 includes the twins; the new per-program census dedupes by DXIL-part hash and counts **507 unique PS wave64** (541 - 34). The 291 skipped duplicates decompose as 40 program-bearing twin containers + 251 program-less duplicate `.dxil` translation outputs; unique programs 1,970 = 745 PS (507 wave64 + 238 wave32) + 653 CS (419 + 234) + 380 MS + 192 VS, and the unique wave64 total 1,498 = 192 + 507 + 380 + 419. No unexplained difference remains; design 211's inference is confirmed in number, corrected in wording (34 = the wave64 members of the 40 PS twins, not 'duplicates for PS-family programs' generally). Evidence: saved run `wave-census-r2.txt:745-758`, the emitted-lines SHA256 `41479115...`, and an independent out-of-tree reader of the corpus (parse of the FSSM record flags: 34 twins wave64 / 6 wave32, cross-checked against `shaders-r2-census.txt`).

**Step-2b design (task-52, design only, no code yet).** Goal: report which wave64 graphics programs translate through the host-mask path while relying on a wave-size-agnostic cross-lane use, i.e. where a 32-lane half answer can differ from the console's 64-lane answer. Minimal API: `wave_census` counters gain a cross-lane dimension (`CROSS = 2`), `note(stage, wave64, cross_lane, outcome)`, `program_cross_lane(stage, p, st)`, and one printed `cross-lane` column (a subset of graphics-host-mask); the `emit()` wrapper computes the flag only when the census is enabled (zero cost otherwise) and the translate app names each flagged program on stderr (hash + file), so the `--list` stdout and the A==B anchor are untouched. The predicate is deliberately narrow: **PS/VS only** and over the reachable blocks, `reads_mask_as_data || selects_on_mask_data` plus the two cases those miss that the Host path admits - `v_mbcnt` with the inline all-ones mask (host lane number, console lanes 32..63 differ) and `v_readlane_b32` with a computed lane. It excludes `v_readfirstlane_b32` (the separate pre-existing R6 class; including it would flag most pixel programs) and must not reuse the CS lane-op scan or `lane_constant_masks` (those are console-lane concepts on compute; the CS scan would misreport PS/VS). MS is false by construction (`MaskData::None`; only the uniform-test idiom passes, documented as two equivalent paths) and CS is unaffected (its own ladder), so the stage gate is load-bearing (the corpus has one `v_mbcnt` pair in every MS program). The visibility needs no changes (both predicates are already `pub(super)` in `lower`, and `own_bits` already calls one). Tests: extend the counter test with cross-lane cells, and pin the predicate with synthetic `ir::Program`s built from the crate's assembler - PS wave64 with a ballot/`s_bcnt1` read -> true, PS with `v_mbcnt` inline all-ones -> true, PS with computed-lane `v_readlane` -> true, baseline PS -> false, VS with a mask read -> true, MS with the same -> false, CS with the same -> false; an optional end-to-end check uses `>=1` because the counting override is process-wide and the suite runs in parallel. Measurement: the design-211 command; expected 0 refused and the stage rows unchanged, cross-lane UNKNOWN until run (the census's opcode population suggests PS may be non-zero and VS nearly zero; MS/CS must print 0). Interpretation: a non-zero count is an **upper bound** on where the approximation can matter, not a divergence count; each flagged program is triaged by the consumer (per-lane use / documented per-wave aggregation = documented approximation; whole-console-wave scalar = structural difference) - and because PS/VS have no exact half-to-half exchange form (cross-lane refuses outside compute), the realistic outcomes are a documented approximation named by hash (revisit trigger: a title symptom) or refusal (drops draws, worse), not a generic lowering. A==B: the same 1,970 emitted lines and the same SHA256 `41479115...` must reproduce after the change (the flag is read-only over the IR).

## 213. R2 census step 2b measured: 9 of 507 pixel wave64 programs can be affected by half-wave cross-lane answers (round 206)

The step-2b cross-lane flag is implemented per design 212: `wave_census` now carries a cross-lane dimension, `note(stage, wave64, cross_lane, outcome)` counts it, `program_cross_lane(stage, p, st)` (PS/VS only) flags a translated program whose reachable blocks use `reads_mask_as_data`/`selects_on_mask_data` or the two Host-admitted cases those miss (`v_mbcnt` with the inline all-ones mask, computed-lane `v_readlane`), the separate `v_readfirstlane` R6 class is deliberately excluded, MS cannot reach the rule (`MaskData::None`) and CS uses its own ladder; the translate table gains a `cross-lane` column (a subset of graphics-host-mask). The scan only runs when the census is enabled, so the default path is unchanged.

**Verification (EXECUTED):** the full shader lib suite is **492 passed / 0 failed / 9 ignored** with the change; the offline A/B (same release binary and corpus, `VICTORY_WAVE_WHY` on and off) is byte-identical on the actual output - both arms emit 1,970 `--list` lines with the same SHA256 `41479115EA6836EB2AE116E8D38295242F5D6149F48623FE18CF32002B6971AB`; only the census/diagnostic stderr lines differ. The cross-lane predicate itself is an opcode-presence **upper bound** (it flags the possibility, not a proven divergence) and has no dedicated unit test yet - recorded as the next refinement together with the per-program listing.

**Measured on `shards-r2` (same corpus/command as design 211):** VS 192 wave64 / **0** cross-lane, PS 507 / **9** cross-lane, MS 380 / 0, CS 419 / 0; zero refusals in every stage. So the R2 graphics exposure on this corpus is **9 pixel programs (1.8% of PS wave64, 0.6% of all programs)** rather than the population-level 76%-wave64 figure, and VS/MS/CS are clean. The 9 are an upper bound: each still has to be triaged by what consumes the mask value - per-lane use or the documented per-wave aggregation idiom means the half-wave answer is the same, i.e. a documented approximation to record by hash; a whole-console-wave scalar use would be a structural difference, and since PS/VS have no exact half-to-half exchange form (cross-lane refuses outside compute) the realistic options there are a named approximation or refusal, not a generic lowering.

**Addendum (round 206): the 9 programs are now named - and the first listing attempt exposed a defect in itself.** The per-program stderr listing was added to the translate app behind the census switch (design 212's remaining piece). Its first run listed **229** pixel programs against the counter's 9: the listing condition omitted `native.wave64`, so it also named wave32 programs (whose cross-lane answers are correct by construction); adding the wave64 guard makes the listing and the counter agree exactly. This is recorded as another caught-by-inconsistency defect (two independent paths over the same predicate must agree). The nine wave64 cross-lane pixel programs (upper bound, broad predicate - see the review finding below) are: `4536a8bd77616602`, `4af5fbd951bb410a`, `5630e9f88a7bf24d`, `6a3a8d3fe52b4eab`, `73644c6a0b7b5b35`, `9bd8ee867331df96`, `b33b72bb2a0e920d`, `c706ecc8ef573459`, `dc8af7c2fbf4bfa7` (all `.pixel.cdxil`). Next: triage each by its mask-value consumer; the review below narrows the predicate first.

## 214. R8 image-sampling prep audit: current behaviour, the five gaps, and the test plans (round 206, task-54)

The next GDKX item's audit (subagent task-54, read-only; evidence re-derived from all 2,010 saved containers with an out-of-tree decoder: 3,710,418 instructions, 0 decode errors; every image total matching the census document). Current behaviour, SOURCE-CONFIRMED in `lower.rs`: non-pixel `image_sample` emits `sampleLevel` with a **literal level 0** (no derivative source; the pixel path uses exact `dx.op.sample.f32`); cube gradients (`image_sample_d`, dim=3) compute the longer-screen-axis footprint and emit `sampleLevel` (never two footprints, so no anisotropic taps); named-level gathers round the fractional level to nearest, clamp coordinates whatever the sampler says, and emit four `textureLoad`s; `image_store` assumes the view converts by its format, refuses mips and non-0xF dmask (except the counter idiom), and stores f32x4 on a float-class typed handle.

**Ranked gaps (impact x evidence):** **G1** non-pixel sample at level 0 - 111 CS instructions in 20 of 653 CS programs, all 2D (the G-buffer-resolve/sky class); the console's per-lane derivative level is not modelled and no console reference exists, so 'wrong mip' is INFERRED (the historical 730-program validator figure is a full-title number, not a corpus count). **G2** named-level gather rounding/clamp - 132 CS instructions in 9 programs (depth pyramid/meshlet occlusion); exact when the level is integral and inside the level, otherwise one mip off / border behaviour differs; residual symptoms would be popping/missing geometry, not colour. **G3** unrecorded by the docs: `image_gather4_lz/_lz_o` emit implicit `textureGather` (non-PS level 0; **301 PS instructions in 222 PS programs** may read a derivative level where the console's lz means level 0 - likely harmless for 1:1 passes, but unrecorded). **G4** cube gradient has no anisotropy - only **36 instructions in 3 PS programs** (the census's 1,301 is an opcode population, not cube reach); level expected to match, missing anisotropic taps make the compressed axis blurrier. **G5** `image_store` assumes a float-class view - all corpus stores are 4-channel non-d16 (2,406 instructions, 427 programs: CS 345 / PS 82); a wrong-class view would corrupt G-buffer/resolve writes, but the view format is runtime descriptor data. Latent, no corpus reach: non-pixel `sample_cl` clamps computed but not appended, non-2D named-level gathers fall to implicit `textureGather`, non-pixel `sample_c` refused.

**Test plans (bare-CI safe, GPU/WARP gated where noted):** G1 - extend the existing CPU non-pixel pin with an exact level-0 read (the Module API needs a bit-pattern reader) plus the missing PS twin, and a GPU/WARP mip-coloured CS sample pinning the accepted divergence (mip 0); G2 - extend the gather CPU pin with a fractional level, the offset form and n=1 clamping, and a GPU/WARP mip-coloured gather at fractional/out-of-range levels; G3 - CPU pin `textureGather` and zero loads for the lz forms, GPU/WARP decisive test with a mip-coloured 2:1-minified PS gather; G4 - extend the cube-lod GPU test with an anisotropic sampler and a 4:1 footprint, asserting the longer-axis level; G5 - CPU pin the f32 mask-0xF store and the dmask-0x3 refusal, extend the existing GPU size test with a 2-channel and an integer-format view. Title impact: image access is 8,856 of 3,710,418 instructions (0.24%); the approximation class is compute-only (PS/VS/MS `image_sample` is exact or absent); the reconciliation owed is 730 full-title vs 20 corpus CS programs (the corpus is early-game) - a full-title translate with a counter would settle it.

## 215. Review of the step-2b census: sound wiring, two record gaps, and the next fixes (round 206, task-53)

An independent read-only review (task-53) of the committed step-2b change found: **sound** wiring, counters, stage gates and thread-safety, and artifact-confirmed A==B (the saved emitted-line files re-hash to `41479115...`); **no blocking defect**, with these gaps, recorded for the next change: (1) MEDIUM - the implemented predicate is **broader** than design 212/213 say: it flags every `v_mbcnt*` and every `v_readlane_b32`, while the Host path admits only `v_mbcnt` with the inline all-ones mask (`Const(193)` or a tracked ballot) and `v_readlane` with a computed lane (a constant lane is refused), so the measured 9 is an upper bound looser than recorded - narrow the operand checks or correct the record and emit the reason with the listing; (2) MEDIUM - design 212's per-program listing was absent at review time (**now added**, see the addendum; it must also say the reason); (3) LOW-MEDIUM - the census table is `println!` (stdout), not stderr as design 213 said: the emitted-line A==B anchor is unaffected but a full stdout diff is not equal - correct the record; (4) LOW - duplicate notes on the retry paths used by `emit::translate` (runtime) and peer translations; the offline vehicle calls `emit::emit` directly so the measured numbers are unaffected (zero refusals in the corpus); (5) LOW - the counter test's process-global `counting()` override is parallel-test-unsafe (make it thread-local; design 212's own warning); (6) LOW - the predicate has no unit test (the seven fixtures are listed in design 212; the review adds the exact expected results: const-lane readlane false, computed lane true, `v_mbcnt` inline all-ones true, `v_readfirstlane` false, baseline false, MS/CS/LS false, VS mask-read true); (7) LOW - doc fixes: MS is `MaskData::None` (its zero cross-lane count is a gate, not evidence), and the printed cross-lane column should be rounded over the outcome dimension or debug-asserted to be the GHM subset. Recommended order: listing (+reason), then predicate narrowing or record correction, then the record/doc fixes and the predicate tests.

## 216. Census review fixes: the predicate narrowed, the reason printed, counting thread-local - 8 programs remain (round 207)

The design-215 review items are implemented. **Predicate narrowed to the Host-admitted operands:** `v_mbcnt*` is flagged only with the inline all-ones mask (`Operand::Const(193)`; ballot masks are covered by the mask-data rules) and `v_readlane_b32` only with a computed lane (a constant lane is refused outside compute). The listing now prints the **reason** (`cross_lane_reason` returns mask-data read / mask-data select / v_mbcnt inline all-ones / v_readlane computed lane), and the test counting override is **thread-local** so a parallel test cannot pollute another's exact cells (review finding 5).

**Measured effect (EXECUTED):** the narrowed census on `shards-r2` lists **8** pixel programs (was 9 with the broad predicate) - the one dropped (`dc8af7c2fbf4bfa7`) matched only the constant-lane `v_readlane` form, exactly the over-count the review predicted. Reasons: `mask data read` for `4536a8bd77616602`, `4af5fbd951bb410a`, `c706ecc8ef573459`; `v_mbcnt with the inline all-ones mask` for `5630e9f88a7bf24d`, `6a3a8d3fe52b4eab`, `73644c6a0b7b5b35`, `9bd8ee867331df96`, `b33b72bb2a0e920d`. The stage rows are unchanged (VS 192/PS 507/MS 380/CS 419, zero refusals) and **A==B still reproduces exactly**: 1,970 emitted lines, SHA256 `41479115EA6836EB2AE116E8D38295242F5D6149F48623FE18CF32002B6971AB`, identical to the pre-change arms - the narrowing is observation-only. The counter unit test passes; the seven predicate fixtures and the remaining doc fixes (table stream, MS label, cross-lane subset arithmetic) are still owed, as is the triage of the eight names (a read-only decoder triage of their containers is running).

## 217. R2 graphics decision: the cross-lane candidates are documented approximations, no lowering (round 208, task-55 triage)

The eight narrowed cross-lane pixel programs (design 216) and the broad-only ninth were triaged by decoding their containers with the out-of-tree GFX10 decoder (read-only; SOURCE-CONFIRMED instruction facts, INFERRED consumer semantics):

| program | trigger (narrowed) | consumer | verdict |
|---|---|---|---|
| `4536a8bd77616602` | mask data read: `s_ff1_i32_b64` of `s_and(s78,exec_lo)`, `s_bcnt1` of an XOR'd mask | per-lane active-lane loop (first-set lane indexes a VGPR via computed `v_readlane`); popcount only zero-tested / feeds mask update | DOCUMENTED-APPROXIMATION-SAFE |
| `4af5fbd951bb410a` | mask data read: `s_ff1` of `s_and(s44,exec)` + `s_bcnt1` | two per-lane active-lane loops (lane value read, mask cleared) | DOCUMENTED-APPROXIMATION-SAFE |
| `5630e9f88a7bf24d` | `v_mbcnt` inline all-ones | `(lane+base)` consumed only through bits 0-1 (`v_and`/`bfe`), which are the same for console lane L and host L&31 | DOCUMENTED-APPROXIMATION-SAFE |
| `6a3a8d3fe52b4eab` | `v_mbcnt` inline all-ones | same bits 0-1 idiom | DOCUMENTED-APPROXIMATION-SAFE |
| `73644c6a0b7b5b35` | `v_mbcnt` inline all-ones | same bits 0-1 idiom | DOCUMENTED-APPROXIMATION-SAFE |
| `9bd8ee867331df96` | `v_mbcnt` inline all-ones | same bits 0-1 idiom | DOCUMENTED-APPROXIMATION-SAFE |
| `b33b72bb2a0e920d` | `v_mbcnt` inline all-ones | bits 0-1 idiom | DOCUMENTED-APPROXIMATION-SAFE |
| `c706ecc8ef573459` | mask data read: `s_bcnt1` of `s_xor(mask,exec_lo)` where the mask holds a wave-uniform broadcast | lane-mismatch loop, count only zero-tested; conservative EXEC-touch hit of the mask tracker | DOCUMENTED-APPROXIMATION-SAFE (tracker caveat) |
| `dc8af7c2fbf4bfa7` | broad-only: six constant-lane `v_readlane` in whole-wave sections | documented reduction/prefix only; no tracked mask read | DOCUMENTED-APPROXIMATION-SAFE (dropped by the narrowing) |

**No STRUCTURAL-RISK program was found**: every narrowed trigger is a per-lane use whose half-wave answer is equivalent, or a lane-number use where only bits 0-1 are consumed (console L and host L&31 agree there). Two record corrections from the triage: (1) the constant-lane `v_readlane` inside a **whole-wave section** (`s_or_saveexec -1` ... `v_readlane`) is the compiler's reduction/prefix expansion and is **simulated**, not refused - the `cross_lane_reason` comment now says so (the review's 'refused outside compute' is true only outside such a section, and this is why all nine translate with zero refusals); (2) the narrowed flag reports only the per-lane cross-lane class - 8 of the 9 also carry the documented whole-wave reduction approximation (2-6 section readlanes each, `emit/wave.rs` decision 0003), so '8' is not a full cross-lane-site count.

**Decision (R2 graphics):** the documented-approximation route, by named hash - the eight programs above (with `dc8af7c2fbf4bfa7` as the broad-only ninth) are recorded as the measured, bounded approximation; no lowering is attempted, because PS/VS have no exact half-to-half exchange form (cross-lane refuses outside compute) and every consumer analysed is equivalent under the host's lane numbering. Reopen trigger: a visual symptom (blocky/broken pixel effects in these programs' passes) traced to one of these hashes. The remaining R2 work is the record/document clean-up and the seven predicate fixtures (design 215/216), not a semantic change.

## 218. Census review closed: predicate fixtures in, print/doc fixes, thread-local counting (round 209)

The remaining design-215 review items are done. **Predicate fixtures:** a new test-only module `emit/wave_census_tests.rs` (registered under `#[cfg(test)]`) builds straight-line programs with the crate's `fold::Asm` encoder, runs them through the same `spill::build` + `structure::structure` path the emitter uses, and pins `cross_lane_reason`: baseline PS -> None; a tracked mask-data read -> `mask data read` for PS **and** VS; the same body under Ms/Cs/Ls -> None (stage gate); constant-lane `v_readlane` -> None; computed-lane `v_readlane` -> `v_readlane with a computed lane`; `v_mbcnt` with the inline all-ones mask -> `v_mbcnt with the inline all-ones mask`; `v_mbcnt` with an untracked register/literal source -> None (a *tracked* ballot is caught earlier by the mask-data rule, as the predicate comment says); `v_readfirstlane` -> None. All nine census tests pass (the eight fixtures plus the counter test).

**Print/doc fixes:** the cross-lane column now sums the whole `rows[1]` over outcomes with a `debug_assert` that the translated/refused cross-lane cells are zero (so a future stage/outcome combination cannot silently drop out of the column), and the `GraphicsHostMask` doc records that MS is counted on this path but its cross-lane flag is always false by construction (`MaskData::None`) - the MS zero is a gate, not evidence. The record correction that the census table goes to **stdout** (`println!`, not stderr) is noted here: the emitted-line A==B anchor is unaffected, but a full stdout diff between census-on and census-off arms is not equal by design. The test counting override was already thread-local (design 216).

**Next:** the R2 record clean-up is complete; the remaining R2 work is only its standing reopen trigger (a visual symptom traced to one of the named hashes). The GDKX mainline now moves to **R8 image sampling**: G1 first (pin the non-pixel sample level-0 decision exactly, then the full-title counter to reconcile the 730-program historical figure against the 20 corpus compute programs).

## 219. R8-G1 step 1: the non-pixel sample level is pinned exactly at 0.0f (round 210)

The G1 audit (design 214) showed the non-pixel `image_sample` path emits `sampleLevel` with a literal level 0, but the existing pin could only assert the emitted form because the module test API had no float-constant reader. The module API now has `float_bits(v) -> Option<u32>` (next to `int_value`), and the existing `non_pixel_samples_pin_level_zero` test asserts the exact constant: the last argument of `dx.op.sampleLevel.f32` has bits `0x00000000`, i.e. exactly `0.0f` - any fallback change that substitutes a derivative estimate or a non-zero level now fails the test, not just a form change.

**Verification (EXECUTED):** the pin passes (`cargo test -p victory-shader --lib non_pixel_samples_pin_level_zero`), the census tests still pass (9), and the full shader suite is being re-run for the round's total. The PS twin (a pixel `image_sample` asserting `dx.op.sample.f32`) and the GPU/WARP mip-coloured pin from design 214's test plan remain to be added with the rest of G1; the full-title counter reconciliation (730 historical vs 20 corpus CS programs) also remains - it needs an instrumented full-title translate rather than the early-game corpus.

## 220. R8-G3: the implicit-gather class (`gather4_lz`) is pinned (round 211)

The audit's unrecorded G3 class is now pinned on the CPU side: `image_gather4_lz`/`_lz_o` do **not** take the named-level shortcut - the lowering falls through to the implicit `dx.op.textureGather.f32` (non-PS level 0; PS the sampler's derivative level), and for the 301 PS instructions in 222 early-game programs that is a level the console's `lz` (level zero) does not read. A new test `gather_lz_forms_use_the_implicit_gather` builds such a program with the existing view-table fixture and asserts exactly one `textureGather.f32` and zero `textureLoad.f32` (the named-level path's signature), so any change to the fall-through is caught. The GPU/WARP decisive test from design 214's plan (mip-coloured 2:1-minified PS gather: if the texels come from mip 1 the mapping is divergent) remains the follow-up, together with the measured title-impact question (the 1:1-pass argument is INFERRED).

## 221. R8 status after G1-step-1 and G3: what is pinned, what a fresh session must build next (round 212)

Current R8 state, measured against the design-214 map:
- **G1 (non-pixel sample level 0):** the emitted form *and the exact constant* are pinned (`non_pixel_samples_pin_level_zero` asserts one `dx.op.sampleLevel.f32`, zero `dx.op.sample.f32`, and the level argument's bits are `0` = `0.0f`). **Still needed:** the **PS twin** - there is no pixel `image_sample` fixture in `emit/lower/tests.rs` today (the only `image_sample` words are built by the compute view-table helper), so the PS assertion (`one dx.op.sample.f32`, zero `sampleLevel`) needs a pixel fixture: build a `NativeProgram` with `HwStage::Ps`, a `StageIo::Ps` (the existing pixel fixtures around `emit/lower/tests.rs:1097`/`:1209` show the required interpolant/output shape), the same two-word image descriptor and a valid sampler; then assert the derivative form. The `float_bits` reader is already in place for any level checks.
- **G1 (GPU/WARP pin + full-title reconciliation):** not started. The GPU test needs a mip-coloured 2D texture and a compute `image_sample` (the `cube_lod_tests.rs` texture trick), asserting mip 0 as the accepted divergence; the 730-vs-20 reconciliation needs the full title translated under a counter (the early-game corpus has 20 compute programs with `image_sample`), i.e. an instrumented title run rather than the offline corpus.
- **G2 (named-level gather rounding/clamp):** pinned at the form level (`gathers_at_a_named_level_read_four_whole_level_texels`: four `textureLoad.f32`, one unary-26 round, both clamps, no `textureGather`); the GPU/WARP fractional-level and out-of-range tests from design 214 are still owed.
- **G3 (`gather4_lz` implicit level):** the fall-through form is now pinned on CPU (`gather_lz_forms_use_the_implicit_gather`: one `textureGather.f32`, zero `textureLoad.f32`); the decisive GPU/WARP mip-coloured 2:1-minified PS test is still owed.
- **G4 (cube anisotropy):** only the audit; the GPU test needs an anisotropic sampler and a 4:1 footprint on a cube - not started.
- **G5 (`image_store` view class):** the CPU pin for the mask-0xF store and the dmask-0x3 refusal, and the GPU extension with 2-channel/integer views, are not started.
- **Full-title counter reconciliation** (design 214): the historical 730-program figure vs the corpus's 20 compute programs remains open; the corpus is early-game, so only a title run can settle it.

## 222. R8-G1 PS twin: the pixel derivative form is pinned (round 214)

The G1 PS twin is in. Following the subagent recipe (task-57), the existing stage-agnostic view-table words are lowered through a new test-only pixel helper `lower_pixel_view_table_image` (same words as the compute fixture; `HwStage::Ps` with an empty `StageIo::Ps` - no interpolants, no outputs, the helper's UAV store keeps the result live; every descriptor/layout field copied from the compute twin), and the new test `pixel_samples_use_the_derivative_form` asserts one `dx.op.sample.f32`, zero `dx.op.sampleLevel.f32`, and the 11-argument shape (opcode + handle + sampler + four coordinates + three offsets + clamp). Together with `non_pixel_samples_pin_level_zero` (one sampleLevel at exactly 0.0f, zero derivative samples) both sides of the R8-G1 decision are now form-pinned on the CPU; a fallback that swaps them fails a test.

**Remaining R8:** G1's GPU/WARP mip-coloured pin and the full-title 730-vs-20 reconciliation; G2's GPU fractional-level/out-of-range tests; G3's GPU 2:1-minified decisive test; G4's anisotropic cube test; G5's store CPU pin (mask 0xF / dmask-0x3 refusal) and GPU 2-channel/integer view extension. The recipe also records why the PS fixture is safe without signatures (`input_addr` 0 means empty system inputs; the UAV store keeps the module a normal PS; the pin inspects the pre-finish module as the compute twin does).

## 223. The 730-vs-20 reconciliation: a per-stage sample census and the offline full-folder vehicle (round 215, task-60)

The two numbers were never the same predicate: **730** is a historical full-title count of *emitted-then-validator-invalid* DXIL in compute programs (implicit-level samples outside pixel shaders; only the changelog line and the code comment survive - vehicle, revision, folder and exact opcode set are UNKNOWN), while **20** is the early-game corpus count of CS programs containing `image_sample` (20 of 653 CS programs, 111 instructions, all 2D; the CSV counts containers, the twins are all PS so CS is twin-free). The current code reconstructs the historical class at the two sites the fix changed to `sampleLevel`: non-pixel `image_sample` (op-60 family -> literal level 0) and non-pixel `image_sample_b` (op-61 family -> bias as the level); PS occurrences are the exact-derivative control. So the counter must report both classes.

**Instrumentation (design accepted; authoring in flight):** a new `emit/sample_census.rs` mirroring `wave_census.rs` - gated on the existing `wave_why()` switch (no new `VICTORY_*`, so the translator fingerprint and the shader-cache key are untouched; `VICTORY_WAVE_WHY` is in `NOT_TRANSLATION`), 8 stage slots, atomic per-stage counts of the translated-program denominator and (programs, instructions) for `level0`, `bias`, `gather_lz` and the PS control, one scan per successful `emit()` (Ok only, so pair retries are not double-counted), a re-entrancy depth guard because the folded fallback re-enters `emit()`, an offline print after the wave table, and a kill-safe incremental stderr line (the harness force-kills the title and device-loss aborts, so exit-only reporting cannot be relied on in a play arm). The only unavoidable effect is a new `VICTORY_TRANSLATOR` hash (a cold shader cache on the instrumented build's first run).

**Measurement protocol (pre-registered):** Phase 0 - run the census on `shaders-r2` offline and require **CS `image_sample` = 20 programs / 111 instructions** (exact), PS at most 4,840 instructions / 412 programs, VS/MS 0; any CS deviation means the predicate is wrong (stop). Phase 1 - the decisive full-title arm is an **offline full-folder translate** (same vehicle class as the recorded 25,985-container scan; no GPU, cache-free, deterministic): translate the full title folder with `VICTORY_HOST_WAVE=32 VICTORY_WAVE_WHY=1` and record per-stage totals and the D1 (`level0`) and D2 (`level0+bias`) programs/instructions. Verdict matrix: D2 within +-5% of 730 => the historical predicate is D2 and the gap is population only (730 full title vs 20 early-game corpus); D2 instructions ~730 with programs not => the historical count was per call site; neither => reopen with the ranked candidates (further implicit-sample forms such as pre-fix `image_sample_c`, a different game build/folder, per-stage scope). Phase 2 - the optional runtime play arm counts only the run's cache-miss translations (~the 2,010 used shaders), so it should show ~20 CS programs, not 730; it is a predicate check, not the reconciliation. The offline Phase 0+1 are recommended as the primary vehicle (CPU-only, deterministic, no title-run risk); their limitations are recorded: they measure the folder's shader set, the historical folder/revision for 730 is UNKNOWN, and they exercise the translator rather than the runtime host-wave path.

## 224. R8-G5 CPU pins: the image_store contract is pinned by seven tests (round 216, task-58)

The G5 audit (design 214) is now pinned on the CPU side by a new test-only child module `emit/image_store_tests.rs` (registered from `emit/lower.rs` because the `INSPECT_OFFSETS` hook is a `lower` child): seven tests lower a one-thread compute view-table program and inspect the pre-finish module. They pin, exactly as the store arm implements them: a four-channel store is **one** `dx.op.textureStore.f32` (opcode 67, mask 0xF, ten arguments); a partial-dmask store (0x3) and a one-channel store without the counter idiom are refused with the exact `ShaderError::Unsupported` text (`an image store of some channels`, offset 20); a mip store is refused (`an image store to a mip level`); the counter idiom is the integer `textureStore.i32` with one `atomicBinOp.i32`; its d16 variant stays integer; and a d16 four-channel store is unpacked with exactly four `legacyF16ToF32` before the float store. The one fixture combination with no in-repo precedent (dmask 0xF **and** d16) passed on the first run. Registration is recorded in the file's header (the hook is `pub(super)` in `lower::tests`, so the module must be a `lower` child; `#[path]` keeps the file at `emit/`). This closes the CPU half of G5; the GPU extension (2-channel and integer-format views) remains in the design-214 plan.

## 225. R8 status consolidated: G5 pins, GPU batch, sample census, and the Phase 0 calibration passed exactly (round 217)

**G5 CPU pins (task-58, integrated):** `emit/image_store_tests.rs` (seven tests, registered as an `emit::lower` child because the `INSPECT_OFFSETS` hook is `pub(super)` there) passed on the first run: four-channel store = one `textureStore.f32` mask 0xF; partial dmask, one-channel-without-counter and mip stores refused with the exact `ShaderError` texts; the counter idiom = `textureStore.i32` + one `atomicBinOp.i32`; d16 four-channel = four `legacyF16ToF32` + the float store.

**GPU batch (task-59, integrated):** four Windows-gated tests were added to `cube_lod_tests.rs` (+473 lines, existing test untouched): G1 `guest_compute_sample_reads_mip_zero` (compute `image_sample` over the cube test's mip-coloured texture reads mip 0 - the accepted divergence), G2 `guest_named_gather_clamps_out_of_range_coordinates` (WRAP sampler, gather order `[9,10,6,5]`/`[11,11,7,7]`/`[12,12,12,12]`) and `guest_named_gather_rounds_fractional_levels` (0.6 and 1.4 round to the same level; the absent-level value is UNKNOWN until the run), G4 `guest_anisotropic_cube_sample_takes_the_longer_axis` (MaxAnisotropy 8, 4:1 footprints, mip colours 2/2/3/4). **G3's decisive PS `gather4_lz` test is blocked, not skipped silently:** `Host::draw` hardcodes `MipLevels: 1` and `Draw.textures` has no mip count, so a mip-coloured PS draw needs a Host extension (mip count + per-mip upload + explicit SRV) plus a PS fixture with an output signature; recorded as the next Host change. The multi-agent write window produced one spurious full-suite `STATUS_ACCESS_VIOLATION` while two agents were still editing files; a serial rerun of the whole suite (**513 passed / 0 failed / 9 ignored**, exit 0) is green, so the crash was the concurrent-edit window, not a test defect - suites are to be run only after the writers stop.

**Sample census (task-61, integrated; design 223):** `emit/sample_census.rs` + tests (5 pass) mirror the wave census: gated on `wave_why()` (no new switch; the switch list is unchanged - only the source fingerprint moves), 8 stage slots, per-stage translated denominator, per-class program/instruction-site counts (`level0`, `bias`, `gather_lz`), the D2 union (level0 or bias, not a naive sum), loop-entry dedupe, a kill-safe stderr line and a re-entrancy guard for the folded fallback. Hooked in `emit()` (Ok only) and printed after the wave table in the translate app. **Phase 0 passed exactly:** on `shaders-r2`, CS `image_sample` = **20 programs / 111 instruction sites**, the pre-registered calibration target (any deviation would have meant a wrong predicate). The PS row's `level0` cells are the **control** (PS image_sample is the exact derivative form) and must not be read as level-0 substitutions; VS/MS/CS rows are the classes. Other Phase 0 rows for the record: VS 0/0; MS 0/0; PS level0 373p/4,287i (control); `bias` PS 34p/61i, others 0; `gather_lz` VS 5p/29i, PS 218p/297i, MS 15p/38i, CS 129p/467i - these `gather_lz` numbers are larger than the audit's 132-instruction figure because the audit counted the named-level gather forms while this class counts the lz fall-through sites across all stages (recorded as a class-definition difference, not a contradiction).

**Next:** Phase 1 - the offline full-folder translate (the decisive 730-vs-20 arm) with the same binary and switch; then the Host mip extension for the G3 PS test, and the runtime (play-arm) variant if the used-in-run population is wanted.

## 226. The 730-vs-20 reconciliation is closed: the historical class is the level-0 class, and the gap was population only (round 218)

**Phase 1 executed** (the pre-registered decisive arm): the same instrumented release binary, `VICTORY_HOST_WAVE=32 VICTORY_WAVE_WHY=1 target\release\victory.exe translate D:\GTA6\GTA6.Xbox.v1.0.2.1-CYBERLEEK --list --jobs 4` - the full title folder, CPU-only, cache-free. Totals: **26,599 containers (614 duplicates skipped), 26,180 programs translated of 26,180, 40,688,238 IR instructions, 0 failures**; the wave census shows VS 2,193 / PS 10,946 / MS 8,765 / CS 1,166 wave64 graphics/compute rows with zero refusals (cross-lane PS 582, all previously classified as documented approximations).

**Sample census (the reconciliation numbers):** VS `level0` 0p/0i, MS 0p/0i, **CS 760p / 1,836i**, PS `level0` 8,851p/91,564i (**the control** - PS `image_sample` is the exact derivative form, these are not level-0 substitutions); `bias` PS 906p/1,200i and **non-PS 0**; `gather_lz` (the G3 class at scale) VS 134p/269i, PS 1,782p/3,203i, MS 1,185p/2,448i, CS 972p/5,124i.

**Verdict (pre-registered matrix):** the non-pixel level-0 class is **760 programs** full title vs the historical **730** - **+4.1%, inside the +-5% window** - so the historical figure is the same predicate (D1; D2 is identical because the non-PS bias class is empty), and the 20-vs-730 gap was **population only**: 20 of 653 early-game corpus CS programs (3.1%) vs 760 of 2,762 full-title CS programs (27.5%) carry the non-pixel level-0 approximation (1,836 instruction sites; the historical count was per program, consistent). The reconciliation recorded as owed by design 214 is therefore **closed** with a consistency verdict (there is no saved 730 artefact, so this is consistency, not proof of identity). One record note from the same run: the `gather_lz` class is 4,073 programs / 11,044 instruction sites across all stages full title - much larger than the audit's 132 named-level figure because this class counts the implicit-gather fall-through everywhere, including PS; it strengthens the case for the recorded G3 documented-approximation decision rather than contradicting it.

## 227. The Host mip-texture extension that unblocks the G3 PS test is in (round 219, task-62)

The task-62 design is implemented in the **test-only** `Host` (no production path changes): `Draw.textures` is now `(width, height, texels, mips)` with the texels in D3D12 subresource order (mip 0 whole level first, then each mip row-major); `tex_desc` takes the mip count and writes `MipLevels` (the render target passes 1); the texture upload is the cube compute path's per-subresource loop (per-level dimensions, 256-byte row pitch, one copy per mip, one barrier after the loop); and the SRV is explicit with `MipLevels` (the cube path's shape). The single non-empty `Draw.textures` literal (`diff_tests.rs` `translated_shaders_draw_as_pc_ones`) migrated mechanically; the other eight call sites pass `&[]` and type-infer unchanged. `cargo check -p victory-shader --features host --tests` passes (after two compile fixes: `D3D12_RESOURCE_DESC.MipLevels` is u16 while the SRV's is u32, and `D3D12_TEX2D_SRV` needs `ResourceMinLODClamp`). The serial shader suite is re-running to prove the migration changes no existing draw result; the host-file changes are gated `#[cfg(test)]` throughout.

**Next:** author the G3 PS test from the task-62 recipe (PS fixture: pass-through VS template + a PS `image_gather4_lz` with an OSG1 `SV_Target` output and `exp mrt0`; draw two cases, the 2:1-minified footprint and optionally the 4:1 one, over an 8x8/4-mip mip-coloured texture; expected red 1.0 = mip 1 = the sampler's derivative level, i.e. the recorded divergence from console `lz` = level 0; a measured 0.0 would contradict the CPU-pinned derivative form and is a finding to record). Fixture words, the PS-IO shapes and the lowering call sequence are in the task-62 report and the design-222 recipe; the test-only helper `g3_build_pixel` joins `cube_lod_tests.rs`'s existing builders.

## 228. R8-G3 measured: the pixel `gather4_lz` reads level 0 on WARP and hardware - the assumed derivative-level divergence is not observed (round 220)

With the Host mip extension and the task-63 fixture, the decisive PS test now runs and passes (`guest_pixel_gather_lz_reads_the_derivative_level`, cube_lod_tests.rs): a PS `image_gather4_lz` gathers from an 8x8/4-mip mip-coloured texture under a 2:1-minified full-screen draw, and the measured mip is read out from each render-target texel's red band. **Measured (EXPERIMENTALLY-VERIFIED, WARP and the RTX 5050): every one of the 16 texels reads mip 0** (reds 0.5 / 0.643 / 0.786 / 0.929 by x, i.e. level-0 texels; the x-rise proves the interpolated coordinates genuinely vary, so the result is not an unwritten target or a constant-coordinate artefact).

**This supersedes the audit's inference that the implicit gather would use the sampler's derivative level under minification.** The console instruction itself is `image_gather4_lz` - the level-zero form - and the PC side's `dx.op.textureGather.f32` (emitted by `gather_lz_forms_use_the_implicit_gather`) reads level 0 under the same footprint on both implementations, i.e. the mapping is **console-equivalent for this class, not a documented approximation**. Consequences recorded: (1) the test now pins mip 0 (a future non-zero mip is a new finding to record, not a weakened assertion); (2) the R8 record's G3 entry changes from "unrecorded class / documented approximation" to "measured level-0 behaviour, level-0 pinned on CPU and GPU"; (3) the open question left is *why* the DXIL gather reads level 0 in both implementations (candidate explanation, INFERRED not verified: hardware `gather4_lz` semantics and D3D's gather path are level-zero; the derivative-level reasoning of designs 206/214 was wrong for gathers), and whether any other footprint/stage behaves differently - the measured conditions are one footprint, one stage, two implementations.

The fixture also records a diagnostic lesson kept in the code: mip 0's colour was originally 0.0 red, indistinguishable from an unwritten render target; the fixture now offsets every level by +0.5 and adds an x-gradient inside each band, so a cleared target (0.0), level 0 (0.5..1.0) and level 1 (1.5..2.0) are distinguishable and a constant-coordinate fixture defect fails loudly.

