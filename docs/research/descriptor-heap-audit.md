# Descriptor-heap / data-driven-index device-removal audit (the res8-1 class)

> **Status.** Read-only audit for the one open removal class that is NOT in the clamp-record
> path (0x887A0006, no TDR, nvlddmkm Event 153). Owner: descriptor-auditor. Date: 2026-12-02.
> Scope: the descriptor-heap path (view-heap emulation, dynamic per-draw tables, raw twins,
> picked-by-index reads), the placed/kept-resource lifetime, and the send path as it bears on
> data-derived indices. No builds, no title runs, no commits were made.
>
> **Labels.** EXPERIMENTALLY-VERIFIED = measured in a saved run; SOURCE-CONFIRMED = read in the
> tree; DOCUMENT-SUPPORTED = stated in a committed doc; INFERRED = argued here, not measured;
> UNKNOWN = not determinable from what exists.

## 0. Verdict

The stopped command is a small compute dispatch whose shader picks resource descriptors from the
view heap by an index computed from data (dx.op.createHandleFromHeap, index
UMin(mul(cb0[2],336), 999999)). The host view heap on this NVIDIA host is capped: of the title's
1,245,184 slots only 737,855 are mirrored, 262,144 are the layer's dynamic per-draw table slots, and
the null slot is 999,999. The translated shader clamps only to the null slot (999,999), not to the
last mirrored title slot (737,855), so a data-derived index in [737,855, 999,999) reads a
layer-owned dynamic table slot - a descriptor made for some other list - instead of the title's view
or a null. The raw-twin safety mechanism that would have made picked raw reads bounded is off on
this host (2^22 slots cannot be created), so a raw read through whatever descriptor is there is
unguarded. That is the leading candidate and the only candidate whose mechanism is provable from the
tree alone; the causal link to this particular removal still needs one measurement (the shader's
actual index and the slot's descriptor kind), because the capture's DRED output does NOT contain a
page-fault address or the picked slot.

Ranked: 1 capped-heap index aliasing (dynamic-slot band); 2 placed-view / kept-resource lifetime;
3 raw read through a wrong-kind picked descriptor (same trigger, separate path); 4 table/record-
mirror race and placed address translation; 5 zeroed send bytes (weakened by the round-137 fix;
see section 3.5).

## 1. The capture as the artefacts state it (with three corrections to the brief)

What the saved run says (C:/work/victory-test/run-res8-1.err.log, summary-res8-1.txt;
world_reached=False, failure_lines=2):

| fact | evidence | label |
|---|---|---|
| device removed 0x887A0006 at relay fence 3585 | err.log:10833-10834, summary:7 | EXPERIMENTALLY-VERIFIED |
| oldest un-run flight #3585: 1 list, 695@0x14189e71ec0 | err.log:10683 | EXPERIMENTALLY-VERIFIED |
| DRED stop: list 695, command 77 of 187, op 6, window 76..102 | err.log:10781, 10817 | EXPERIMENTALLY-VERIFIED |
| the stopped command is dispatch 31x1x1 [compute d3e44e754b3eb6aa] | err.log:10811-10817 | EXPERIMENTALLY-VERIFIED |
| no page-fault VA printed (no 'page fault at', 'inside freed') | err.log has none; host.rs:10662-10697 prints it | EXPERIMENTALLY-VERIFIED (absence) |
| 0.6-4.6 fps, 218-1562 ms/frame, preparing 69-1512 ms, 250-941 draws/dispatches dropped per frame | summary:3, err.log:10676 | EXPERIMENTALLY-VERIFIED |
| heap capped at 1,000,000 (737,855 title + 262,144 dynamic), title count 1,245,184 | err.log:509, 349 | EXPERIMENTALLY-VERIFIED |
| raw twins off: raw_twins=false, VICTORY_RAW_VIEWS=0 | err.log:349, 1140 | EXPERIMENTALLY-VERIFIED |

**Correction 1 - the stop is a DISPATCH, not an EXECUTEINDIRECT.** op 6 is
D3D12_AUTO_BREADCRUMB_OP_DISPATCH in the windows-rs enum (the layer formats the same number at
crates/victory-gpu/src/host.rs:17996-18049): command 77 is decoded by the layer itself as
dispatch 31x1x1 [compute d3e44e754b3eb6aa] (err.log:10811, 10817). The phrase 'stopped
EXECUTEINDIRECT' in the brief is the clamp ring's generic heading (indirect/clamp_ring.rs:854:
'match a stopped EXECUTEINDIRECT's kind and args VA'), not this capture's stop. The conclusion the
brief draws still holds: NOT a clamp-record class - no indirect execution is at the stop, and the
ring's records for that list are old (frames 1028/1039; err.log:10827-10832), while the executions
noted but not whole at the loss belong to frame-1063 lists of another address (err.log:10818).

**Correction 2 - res8-1 is NOT from the fixed diagnostics build.** The run's log is
2026-12-02T03:19:54Z-03:21:06Z (= 11:19:54-11:21:06 local; files written 11:19:55-11:21:10) and its
layer exe is C:/work/victory/target/release/victory.exe (err.log:260). In C:/work/victory-test:
victory-diag-s42.exe is 133,742,468 B at 11:19:47 and victory-diag-fixed.exe is 133,868,248 B at
12:36:15. So the saved capture ran the pre-fix S4.2 diagnostics build, i.e. BEFORE the round-137
send fix; docs/pc-native-memory.md:5035 records it as the S4.2 diagnostics build. This matters for
hypothesis (c): the zero-fill send defect was live in this binary, so res8-1 cannot be used to
exclude it. The next capture on victory-diag-fixed.exe is where (c) is tested by construction.

**Correction 3 - the run did not reach the world.** summary-res8-1.txt:1 says world_reached=False;
the auto-enter log shows start-screen Enter churn and then load stalls. Round 132's note ('device
removed, world reached', docs/pc-native-memory.md:5035) conflicts with the harness summary. The loss
therefore happened during a heavy prepare/load stall under descriptor churn, not in steady gameplay
- read every 'in the world' claim in the earlier docs for this run with that caveat.

**The stopped dispatch's recorded root arguments** (EXPERIMENTALLY-VERIFIED, err.log:10811-10817):
the shader gets user data u4=0xa67600 (a table byte offset, index 0xa67600/32 = 340,912, a Placed
buffer view of title memory 0x2a27a360+0xf3c00), u5=0x5bb0 -> heap slot 23,472 (null at report time),
u6=0x4 -> slot 4 (Shader), u8=0x2 -> slot 2 (Shader); tables = placed SRVs 42991392x1 at
0x273e0010, buffer (40357880384, 1404980), 6720x1 at 0x25bfa760, 182452224x1 at 0x1fe60000, UAV
buffer (40303329280, 47185920 B), CBV s1 Constants. None of the recorded u-words is in the capped
band; the data-derived createHandleFromHeap index is NOT among the recorded words - that is the
missing measurement.

## 2. The descriptor path as implemented (SOURCE-CONFIRMED)

**View-heap emulation.** crates/victory-gpu/src/descriptor/host.rs (module doc 1-6): translated
shaders 'index the heaps directly at the title's descriptor positions'. Constants:
PORTABLE_VIEWS = 1_000_000 (2766-2768), UNCAPPED_VIEWS = 1<<21 (2770-2774); on a host that caps,
probe_view_limit sets the shader limit to views - 1 = 999_999 (2825-2877; log line 'view indices
are clamped to the null slot at the end' 2871-2876; res8-1 err.log:349). The null slot is the last
slot of the heap, not the last mirrored title slot.

**Heap layout when capped** (HostHeap::new_with, descriptor/host.rs:2963-3140): title slots
0..fitted, then the dynamic per-draw table slots, then null:
fitted = null - extra = 999_999 - 262_144 = 737_855, heap size null + 1 = 1_000_000 (3022-3035; the
warning prints 'views past {fitted} read a null slot' 3029-3034); dynamic() returns self.count +
first (3302) so the dynamic band is exactly [737_855, 999_999); the null slot is 999_999.

**Where the shader's picked handle is clamped** (victory-shader): Shader::heap_handle_at,
crates/victory-shader/src/emit/shader.rs:545-596: an unbounded index is clamped with
dx.op.binary.i32 UMin (op 40) against VIEW_LIMIT (the null slot) at 556-565, then passed to
dx.op.createHandleFromHeap (587-594). res8-1's audited IR UMin(mul(cb0[2],336), 999999) is this
clamp (docs/pc-native-memory.md:5057). The clamp's limit is larger than the mirrored range, so the
band is reachable (SOURCE-CONFIRMED).

**The band holds layer descriptors, not title views.** Dynamic slots are taken by tables() for
per-draw table snapshots and other layer descriptors (crates/victory-gpu/src/draw.rs:5643-5879);
HostHeap::dynamic at 3280-3303. A dynamic slot keeps the resources its descriptor names (kept field
doc descriptor/host.rs:206-214; keep 4993-5034) and gives them back when the owning list's slot
range is released (release 4794-4833: take_kept then slots.release). release does NOT null the GPU
descriptor - it stays pointing at the retired resource until the slot is re-allocated. Only the
owning list is assumed to read its slots.

**Title writes beyond fitted are dropped, not remapped.** crates/victory-gpu/src/descriptor.rs:650-652
(sync_heaps): 'Capped host heaps have no counterparts for the title slots reserved for per-draw
tables; raw writes there must not be mirrored', let mirrored_count = heap.desc.count.min(host.count());
per-slot paths also early-return at index >= self.count (descriptor/host.rs:3693, 4752). There is NO
counter or warning for a title write past the cap (diagnosability gap, see section 5).

**Raw twins - the mechanism that would have made picked raw reads safe - are off.**
crates/victory-shader/src/emit/shader.rs:211-223: a buffer the shader picks from the heap by an
index it computes is read as raw bytes 'whatever view the title has there, and the index comes from
data ... On AMD a raw load through a view that is not raw ... has no end: it reads whatever lies
there, up to 4 GiB on, and loses the device where nothing does; and a texture's descriptor read as a
buffer's is a wild address.' The host then keeps a raw twin of every title buffer slot past the null
slot and shaders read picked buffers there (raw_twin,
crates/victory-shader/src/emit/lower.rs:8299-8325: index = UMin(index, first-1) | first, and
bounded=true so the null clamp is skipped). Twins are enabled only if the host can make
2*RAW_TWINS = 2^22 descriptors (descriptor/host.rs:2859-2870); on this NVIDIA host that failed, so
res8-1 ran with no twins (err.log:349, 1140) and picked raw reads went at the title's slot,
unguarded by kind/size. The stopped shader is exactly that shape: 73 rawBufferLoad, 2 bufferStore,
createHandleFromHeap (docs/pc-native-memory.md:5053-5057).

**The safety nets that DO exist for lifetime are real but slot-shaped.** Slot resources are kept
while the slot shows them and retired after in-flight submissions (kept doc 206-214; keep 4993-5034;
host.rs:82-90 RETIRED doc: 'freeing there is a GPU page fault on the freed texture'); a picked
texture whose title memory is gone is neutralised after VICTORY_TEXTURE_AWAY_MS (3000 ms default;
texture_slot_gone 3823-3868; the picked-texture pass calls it at draw.rs:4272-4286); 'show after
upload'/'show new later' hold back fresh textures (374-407, engaged in res8-1: err.log:527, 1953).
The heap-sync doc also states the deliberate stale-slot rule: 'A slot given back to the pool, or
overwritten by the frame allocator's lists, is left showing what it showed'
(crates/victory-gpu/src/heap_hooks.rs:53-55).

**Two different caps in the same shader (address-translation asymmetry).** The guest-view-address
table is bounded to the mirrored count, not the null slot: heap_view_address
(crates/victory-shader/src/emit/descriptor_data.rs:161-174) reads the table's header count (written
as the fitted count, descriptor/host.rs:3061-3075) and clamps the slot with UMin(slot, count),
reading a null entry for out-of-range; the strides table clamps to SLOT_STRIDES_COUNT-1 = 2^21-1
(lower.rs:8546) and the words past the mirrored slots are zero (a zero stride = 'not a buffer' in
the translation). So the layer already implements 'fitted' bounds for two data paths but not for the
handle itself - supporting the reading that the 999,999 clamp is an oversight, not an intended alias.

## 3. Ranked candidate root causes

### 3.1 Candidate 1 - data-derived heap index aliases the capped heap's dynamic-slot band (rank 1)

**Mechanism (SOURCE-CONFIRMED structure, INFERRED causality).** The stopped shader's descriptor is
chosen by data: index = min(cb0[2]*336, 999_999). On this host descriptors at [737_855, 999_999) are
the layer's per-draw table slots, not the title's views (the title's slots in that range are dropped
by the mirror, descriptor.rs:650-652). Three consequences, any of which can stop the GPU:
1. the picked descriptor is a different resource than the title's semantics (wrong data, not a fault);
2. it is a released dynamic-table descriptor whose resource was retired by take_kept while the
   picking list is still in flight (the layer only accounts for the owning list); or
3. it is a live table entry of a completely different pipeline (CBV/typed/texture SRVs are not raw
   views), and the shader then rawBufferLoads through it with no end / a wild address
   (shader.rs:211-223).

**Evidence.** cap + fitted + dynamic + null (err.log:349, 509; descriptor/host.rs:2963-3140, 3302);
shader clamp to 999,999 (shader.rs:545-596; res8-1 IR UMin(...,999999), docs:5057); twins off
(err.log:349, 1140; descriptor/host.rs:2859-2870, lower.rs:8299-8325); the stopped shader's
raw-load shape and data-derived index (docs:5053-5057; err.log:10811-10817); dynamic slots
keep/retire (descriptor/host.rs:4794-4833, 4993-5034); mirror drops >fitted (descriptor.rs:650-652).

**What falsifies it.** (a) the stopped shader's index at the stop is provably < 737_855 for every
in-flight lane (then the band was never read); (b) a capture with the shader's effective index dump
shows all picked slots < fitted AND of the expected kind; (c) the same-window A/B with the
candidate clamp fix (section 5.1) removes the class; (d) a run where the title's heap fits under
the host cap (another host/GPU) is clean.

### 3.2 Candidate 2 - placed-view / kept-resource lifetime (title memory unmapped, resource retired) (rank 2)

**Mechanism.** A descriptor in the stopped dispatch's own tables or a picked slot names a Placed view
of title memory, or a host copy, whose backing was freed, unmapped or relocated while a flight that
reads it is in the air. The layer knows the hazard (RETIRED doc host.rs:82-90; kept doc
descriptor/host.rs:206-214) and sweeps title-memory windows only when 'held by no list and no slot'
(err.log:10763-10780), so a residual window is a defect, not a design hole.

**Evidence.** the stopped command's tables contain three placed SRVs (err.log:10817); title-memory
remapping churn right before the loss: VICTORY_SOFT_VIEWS '1304 noted with no view of the host's ...
1304 by page-mapping copies' in the last 10 s (err.log:10665); sweeps let go 313 host copies /
109 MB at 7.3 s before the loss and 156/50 MB, 95/35 MB, ... at 6.5-2.3 s (err.log:10763-10780);
picked-by-index textures '41,126 passed over unmapped' (summary:3); the layer's own documents list
this class for textures (SHOW_AFTER/SHOW_NEW_LATER docs descriptor/host.rs:374-407) and the docs'
round-132 note. res8-1's DRED report has NO page-fault VA, so this remains INFERRED: the executable
form of it is absent from the capture.

**What falsifies it.** a DRED page-fault VA (from GetPageFaultAllocationOutput1, host.rs:10662-10697)
whose 'inside/inside freed' allocations name one of the stopped dispatch's resources; book::at_loss
naming an owner that is gone (book.rs:1-18, 591); or an A/B with VICTORY_SLOT_CHECK=1 reporting slots
naming gone memory before a loss. Conversely: if the next capture's page-fault block is empty again
and the book finds no gone resource, this candidate drops below Candidate 1.

### 3.3 Candidate 3 - raw read through a wrong-kind picked descriptor, with twins off (rank 3)

This is the same trigger as Candidate 1 but a distinct failure path: even an index below fitted can
name a title slot that holds a non-raw view (typed/structured SRV, texture, CBV), and the twin
mechanism that would have redirected the read to a bounded raw twin is off. The layer's own doc says
that is 'a wild address' (shader.rs:211-223, lower.rs:8287-8325). The two are separated only by the
descriptor kind at the picked slot, which the capture does not record, so rank them together in the
next measurement.

**Falsification.** the picked descriptor dumps as a raw/structured SRV with the expected element
stride (the shader's 9 cbufferLoadLegacy sites read cb0 and SLOT_STRIDES; the audit's 24
createHandleFromBinding / 23 annotateHandle sites are table entries, documented above); or a
same-window run with twins enabled on a host that can fit them is clean (this host cannot).

### 3.4 Candidate 4 - table/record mirror race or placed address translation defect (rank 4)

**Mechanism.** The in-place binding path assumes the host descriptor made from the title's record is
current and its placed address/layout are correct. The record mirror is asynchronous with respect to
the title's own writes (sync_heaps pass; heap_hooks journal; Copied::changes), and a record can be
read one round stale (heap_hooks.rs:1-55; copied_view_address re-reads under the slot lock at
descriptor/host.rs:4768-4787 but only for the address). A stale placed record would bind a descriptor
whose address/layout no longer matches the title's record.

**Evidence.** the stopped dispatch's table is bound in place at title slot 340,912 (u4=0xa67600; the
fresh-snapshot path is for CBV-containing or >fitted tables, draw.rs:5643-5677, 5842, 5873), so it
relies on the mirror; the tables show placed views with a guest/title address pair
(title 0x2a27a360+0xf3c00 host Some(0x2fa81a360), err.log:10817). No direct evidence of a wrong
address in the capture (the report reads the records after the loss, so it cannot prove what was
bound).

**Falsification.** dump the bound table's host descriptor words + kept resource liveness at
submission time for the stopped list and compare with the title record; or replay the dispatch with
the table forcibly re-made fresh (needs_snapshot forced) and see the class vanish.

### 3.5 Candidate 5 - zeroed bytes from a title send (rank 5)

**The hypothesis** (docs/pc-native-memory.md:5064-5068, round 136; SOURCE-CONFIRMED at the time):
under S4.2 every carded title copy sends from title memory, and copy_mapped reads an unmapped source
page as zeros, so a just-unmapped dirty range zeroes the card where the old dense staging held the
last valid bytes. A zeroed cbuffer/descriptor-index buffer is a data-derived-index shape.

**What the fixed sends do to it (SOURCE-CONFIRMED).** The round-137 fix is in this tree:
crates/victory-gpu/src/host/send.rs:730-805 reads each dirty run in 64 KiB chunks through
copy_mapped_checked, and a chunk whose source pages are not mapped is LEFT OUT of the plan - the
card keeps its own bytes (SEND_UNMAPPED_BYTES / SEND_UNMAPPED_CHUNKS, host.rs:14500-14541;
VICTORY_SEND_UNMAPPED on by default, =0 is the old zero-fill control arm). So on
victory-diag-fixed.exe the zero-fill class is removed by construction; the residual failure mode is
STALE card bytes (the card keeps the previous content), which changes values but does not create a
wild descriptor.

**Why it is still not excluded for res8-1.** res8-1 ran the pre-fix binary (section 1 correction 2),
so the zero-fill path was live during the capture. Two things nevertheless keep this candidate last:
(i) zeroed data makes the computed index min(0*336, 999999) = 0 (a valid title slot / null) and
zeroed records mirror to null slots (descriptor/host.rs:3130-3133 'Every slot starts null'), so the
failure mode of zeros is wrong draws, not a wild address; (ii) the capture's own stopped dispatch's
recorded u-words and table views are coherent non-zero descriptors (err.log:10817), i.e. the bytes
this dispatch read were not zero at record time.

**Falsification.** on the fixed binary run the two-arm discrimination in the same hot window:
VICTORY_SEND_UNMAPPED=1 (default) vs =0 (old zero-fill). If =0 removes and =1 does not, this
candidate becomes the cause; if =1 (fixed) removes, it is refuted. Also grep each capture for the
'title sends left out ... bytes ... chunks' warning (host.rs:14538-14540) near the loss.

Two adjacent classes are NOT this class and should not be re-opened by this audit: the clamp-record
classes (the stop is a dispatch; clamp_ring.rs:791-864 shows the ring's own numbers) and the
scratch/send reuse window for ExecuteIndirect (host.rs:112-124); the run's own in-flight check
reported '24563 checks, none found ... while its submission may still be in the air' (summary:2), and
the stop is not an ExecuteIndirect.

## 4. Exact next capture plan

**A. Binary and hash procedure (lead executes; no writes by this audit).**
1. victory-diag-fixed.exe = 133,868,248 B, 2026-12-02 12:36:15 (section 1 correction 2). Record its hash.
2. Copy it to C:/work/victory/target/release/victory.exe, verifying the hash BEFORE the run (the
   round-132 operational note: a failed Copy-Item leaves the previous image; retry+verify after the
   run as well).
3. One title run at a time; stop at the first removal; save run-<name>.log, .err.log,
   summary-<name>.txt, perfinfo-*, mirror-alloc-* as usual.

**B. Environment (exact).**
VICTORY_D3D12_DEBUG=1   (add; res8-1 did NOT set it - the 'VICTORY_D3D12_DEBUG=1 names the command'
                        text in err.log:10833 is the layer's static hint, not evidence:
                        host.rs:2002-2027 enables the debug layer only with this switch)
VICTORY_D3D12_DRED=1    (as res8-1; auto-breadcrumbs + page-fault output, host.rs:2028-2040)
VICTORY_D3D12_GBV=1     (add; GPU-based validation: 'out-of-range descriptor heap indices and the
                        like become messages naming the command instead of page faults',
                        host.rs:2010-2026. NOTE: it bounds-checks the 1,000,000-slot heap, so it
                        catches an out-of-bounds index but NOT the in-band [737855,999999)
                        aliasing - see section 5.1 for that)
VICTORY_PRE_STATE=sparse
VICTORY_INDIRECT_CLAMP_RING=1
VICTORY_CLAMP_SRC_CHECK=1
VICTORY_MEMORY_REPORT=1
VICTORY_SLOT_CHECK=1    (add; book.rs:83-87, walks the view heap and reports slots naming gone
                        memory; periodic line 'slot check: ... name what is gone')
leave VICTORY_RAW_VIEWS unset (probe reports raw_twins=false on this host; do not set =1)
leave VICTORY_SHOW_AFTER / SHOW_NEW_LATER as the fixed build defaults (res8-1 had both ON)
leave VICTORY_BOOK default (book is on when DRED is on: book.rs:70-81)
control arm, only if the fixed build removes: VICTORY_SEND_UNMAPPED=0 (old zero-fill) vs default.

**C. What to extract from the stopped list (in this order).**
1. 'device-removed data;' block (host.rs:10660-10720): any 'page fault at <va>; inside ...; inside
   freed ...' (decisive for Candidate 2/5), and the breadcrumb list.
2. 'when the host device went:' last-96-things block (host.rs:10684-10780): sweeps, pipeline makes,
   'objects let go at once / after a running submission', the 571 ms prepare.
3. The stopped list's decode: 'a list stopped at command N of M (op K) of "victory host list X"',
   'its commands A..=B around the stop', and the full marker text of the stop command and the two
   after it - the recorded u4=...[heap ...] words, tables [...] and the per-slot descriptions
   (draw.rs:5190-5251 formats these; for res8-1 they are err.log:10811-10817).
4. The clamp ring's 'the faulting list ...' + 'its whole records' section (clamp_ring.rs:809-864)
   and 'noted after it and not in the ring'.
5. 'the flights the card had not run' (err.log:10683) for the oldest-flight list mapping.
6. 'slot check:' lines (if VICTORY_SLOT_CHECK=1 printed any) - slots naming gone memory.
7. Any 'title sends left out ... bytes ... chunks' warning (host.rs:14538-14540) in the 10 s
   before the loss.
8. VICTORY_SOFT_VIEWS line (err.log:10665 shape) and the last three frame lines before the loss
   (preparing/dropped/slots written/picked-by-index counters).
9. If a page-fault VA is printed, the automated side: near_heaps(va) (descriptor/host.rs:2743-2764)
   is already appended by the report, and book::at_loss(va) (book.rs:591) prints the owner/freed
   allocations when VICTORY_BOOK is on.

**D. Decision rules (map the extraction to the candidate).**
- No index dump exists yet: the stopped command's recorded u-words are root arguments, NOT the
  shader's createHandleFromHeap index. To answer Candidate 1 the capture must include the instrument
  in section 5.2; without it, run the clamp probe (5.1) as the decisive experiment.
- If the dump's page-fault VA lies in a placed-view address or a freed allocation -> Candidate 2/5.
- If the stopped list's bound table slots / picked slots are all < 737_855 and the kept resources are
  live -> Candidate 1 and 3 drop; look at Candidate 4 (record staleness) and 5 (send arm).
- If the fixed build with the clamp-probe drains the class in a hot window while the stock arm
  removes -> Candidate 1 confirmed and fixed.
- If the fixed build is clean over the same number of runs in the same window where the pre-fix arm
  removed -> Candidate 5 is the best-supported one (the only documented site whose fix changed
  between the two binaries).

**E. Falsification table.**

| candidate | falsified by |
|---|---|
| 1 capped-band aliasing | index always < fitted; clamp-probe A/B clean in a hot window; host whose heap fits is clean |
| 2 placed/lifetime | empty DRED page-fault block + book finds no gone resource over repeated clean captures; slot check never names gone memory |
| 3 raw through wrong kind (twins off) | picked descriptors dump as raw/structured with the expected stride; twins-on host clean |
| 4 mirror race | fresh-table-forced replay clean; bound-table dump == title record |
| 5 zeroed sends | fixed-build (SEND_UNMAPPED on) removes while =0 arm also removes; or no SEND_UNMAPPED warning and no zeroed record in the dump |

## 5. Instrumentation asks (small; lead to authorize a build - none built here)

**5.1 The clamp probe (cheapest decisive test for Candidate 1; proposed code change).**
In HostHeap::new_with, when the heap is capped, the layer knows fitted before later shaders are
translated. Set the shader heap limit to fitted - 1 (a title slot: null or a valid title view, never
a layer table) instead of the null slot null - 1 - i.e. victory_shader::emit::set_view_heap_limit(
fitted - 1) in the capped branch (descriptor/host.rs:3026-3036). Caveats to record: (a) shaders
translated before the first view heap is created (startup: translated 03:19:55.826 vs cap log
03:19:56.406) keep the old 999,999 limit - the shader cache key includes the limit
(emit/mod.rs:455-473), so both variants coexist in one run; record which one each pipeline used (the
translation line does not say; the cache key does). (b) the probe is only about Candidate 1; it does
not fix Candidates 2/4/5. (c) the proposed limit must be kept in the shader cache key and documented
in the view-heap section.

**5.2 Dump the picked index at the stop (the measurement the capture lacks).**
In diagnostics builds, extend the stopped-dispatch description (op_text, draw.rs:5190-5251) to print,
per stage: the shader's cb0 bytes (the root CBV s1+0's first words, from its host copy) and the value
min(cb0[2]*336, 999_999), plus HostHeap::describe_slot of that index (the same formatter already
produces '[heap N: ...]'). That single line separates Candidates 1/3 from 2/4.

**5.3 Count/record title heap writes past the mirrored cap** (diagnosability gap, section 2):
in sync_heaps (descriptor.rs:641-666) count records whose index >= host.count() and warn once with
the highest attempted slot; today they vanish silently. Also print per frame the dynamic band's
allocated extents (first/count) once, so a later capture can see whether the band was near-full.

**5.4 Optional, if GBV is on:** record the debug-layer messages into the log (host.rs:10886 pumps
them) - a GPU-based-validation message naming 'descriptor heap index out of bounds' or an invalid
descriptor would directly falsify or confirm an out-of-bounds variant.

## 6. Open / UNKNOWN

- UNKNOWN - the actual picked index value. The capture records root user-data words only; the
  cb0[2]-derived index was never printed. Everything about Candidate 1's causality rests on it.
- UNKNOWN - whether this removal is a page fault. The res8-1 DRED report has no page-fault VA. The
  brief says 'nvlddmkm Event 153, no TDR'; the capture cannot confirm a fault address. The next
  capture must print it or the class must be treated as 'invalid command/descriptor' not 'page fault'.
- UNKNOWN - whether title data can produce band indices at all. Title slot usage was documented as
  peaking near ~720,000 (descriptor/host.rs:2884-2890 comment), i.e. below 737,855, so a valid title
  index rarely lands in the band; but the shader's index is derived from cb0[2] with no visible
  producer bound, and the stopped dispatch's data is load-phase data.
- UNKNOWN - the exact slot the stopped dispatch read. Report-time describe_slot shows post-loss
  contents (u5 slot 23,472 is null at report time), so the report cannot tell what was bound at
  submission.
- Rate/window. The class removed once in this capture; the docs' tally for the pre-fix arm is 3/7 in
  hot windows (docs/pc-native-memory.md:5062-5063), so a clean fixed-binary run is not evidence by
  itself; the discrimination needs paired arms as the project's rule requires.

## 7. Evidence index

**Code (tree, SOURCE-CONFIRMED):** crates/victory-gpu/src/descriptor/host.rs - module doc 1-6, heap
fields 160-281, probe_view_limit 2825-2877, PORTABLE_VIEWS/UNCAPPED_VIEWS/RAW_TWINS 2766-2778,
HostHeap::new_with 2963-3140 (layout 3022-3036, strides buffer 3061-3075, null fill 3130-3139),
dynamic 3280-3303, texture_slot_gone 3823-3868, release/take_kept 4794-4833, keep 4993-5034, raw_at
5041-5069, near_heaps 2743-2764; descriptor.rs sync_heaps 615-666 (mirrored_count 650-652),
lent_heap 1047-1066; heap_hooks.rs 1-55 (stale-slot rule 53-55); draw.rs op_text 5190-5251 (u4/table
index 5234-5236), picked-texture away path 4265-4300, tables 5643-5879 (fresh/in-place decision
5664-5677, count filters 5842/5873); host.rs RETIRED 82-90, reuse-check/in-flight 99-128 (112-124),
debug/DRED/GBV 1999-2046, page-fault output 10662-10697, stopped-list decode 10710-10874, op_name
17996-18049, send_unmapped/chunks/counters 14500-14541, frame-line counters 16237-16344;
host/send.rs 730-805 (checked chunks); indirect/clamp_ring.rs 700-866 (faulting-list report 791-864);
book.rs 1-21, 70-87, 591; victory-shader/src/emit/shader.rs 16-45, 194-209 (VIEW_LIMIT), 211-223
(RAW_VIEWS), 545-596 (heap_handle_at); emit/lower.rs 8287-8325 (raw_twin), 8493-8568 (slot_word);
emit/descriptor_data.rs 161-174 (heap_view_address clamp to mirrored count); emit/mod.rs 455-473
(cache key includes the limit).

**Run artefacts (EXPERIMENTALLY-VERIFIED):** C:/work/victory-test/run-res8-1.err.log lines 260,
308-349, 509, 527, 1057, 1065, 1140, 10665, 10676, 10680-10684, 10763-10781, 10817, 10818,
10827-10834; summary-res8-1.txt lines 1-7; auto-enter-res8-1.log (ARGS); binary sizes/dates from the
victory-test listing.

**Docs (DOCUMENT-SUPPORTED):** docs/pc-native-memory.md:5033-5041 (res8-1 capture), 5053-5058
(shader audit), 5062-5068 (S4.2 zero-send hypothesis + fix), 5096 (order: descriptor-heap class
before any 'device-removal closed' claim); docs/pc-native-memory-handoff.md:2385-2413
(round-132/134 notes); docs/research/sends-from-title-memory.md (send architecture);
docs/engineering-worklist.md:993-1005 (S4.2 acceptance/remaining rows).
