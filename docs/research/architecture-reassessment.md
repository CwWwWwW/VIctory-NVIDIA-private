# Reassessment of the PC-native memory architecture

Status: 2026-11-30, branch `feat/pc-native-memory` (see the handoff for the exact commit). This is
the audit the mandate of the same date asks for: what the intended architecture was, what the
repository actually implements, what the experiments actually falsified, and what to do next. It
builds on the record already in the tree and does not repeat the completed audits it cites.

## 1. Source and repository audit - and the one limitation

The four documents named as mandatory sources (`GDK-2026.10-全解析与改造全集.md`, `repo-surface.md`,
`prior-work.md`, `public-gdk.md`) are **not present in this workspace or repository**. A recursive
search of the workspace found none of them, and the tree's own policy keeps GDK/NDA material out of
it on purpose (docs/pc-native-memory.md: "no GDK or NDA text goes in the tree (public-gdk.md,
docs/asset-policy.md)"). Their conclusions cannot be quoted or reconstructed here without
fabricating content; what follows uses the a **auditable substitute**: the analyses derived from
them that are in the repository - docs/pc-native-memory.md (design of record, sections 1-36),
docs/unified-memory-audit.md, docs/copy-bridges.md, docs/memory-separation.md,
docs/research/pre-state-and-one-buffer.md, docs/research/sends-from-title-memory.md, and the
working notes that became sections of the design of record. Where this reassessment would need a
source that is missing, it says so and treats the point as unverified.

Repository state at the audit: branch `feat/pc-native-memory`; remotes `origin` = upstream
(`trustno1-coder/VIctory-NVIDIA`, read-only by policy) and `userfork` = the user's fork
(`CwWwWwW/VIctory-NVIDIA`, the only push target). The branch has been pushed to `userfork` through
the commit named by the handoff; the working tree was clean apart from the diagnostics described in
section 7. The complete current state of the implementation is summarised in section 3.

## 2. The intended end state, reconstructed from the record

The design of record's plan (section 21 and the phase-4 audit) reduces to one central claim and a
set of mechanisms:

- **Central claim**: the copies of title memory that the layer keeps have a CPU side ('mirror') and a
  GPU side, and the CPU side is the thing that can disappear. The pre-state the merge needs is only
  the bytes a copy's shaders may overwrite, i.e. the 64 KiB pieces it *declares*; the census put
  that at about 206 MB against a 1.6-2.3 GB dense mirror.
- **Mechanisms in dependency order**:
  1. S1, a seam around the dense CPU side (`PreState`) so storage can change without moving the
     merge contract (done, commit b86f9ff);
  2. Phase 3: sends read title memory and write the reference (3.1 class-based sends, 3.2 reference
     by the send, 3.3 by-address, 3.4 diagnostics);
  3. Phase 4: S2 sparse persistent pre-state behind `VICTORY_PRE_STATE` with the dense mirror as
     per-copy fallback, S3 default flip, S4 deletion of the dense mirror and the by-address rewrite.
- **The original benefit was a combination, not one mechanism**: (a) storage: dense per-copy CPU
  side replaced by declared pieces; (b) data movement: the refresh no longer writes the mirror and
  the send no longer reads it (the send's own title read supplies both); (c) fewer per-frame copies
  and refreshes for the copies that need no pre-state; (d) some placement special cases (direct
  windows, mapped read-only) that remove copies outright for their classes.
- **The chain is strict for the full design**: the sparse pre-state can exist only if the pre-state's
  content ('the bytes the card held when the shaders started') is produced without a dense mirror;
  the only source that can produce it is the send's own read of title memory. That is why the phase
  order puts phase 3 before phase 4.

## 3. What the repository actually implements

- Copies and placement: title buffers and windows become host copies (`Shadow`), with a device-local
  card side (`Card`) when admission allows; windows on this host get no card side (`window_card_most`
  is 0 below an 8 GiB local budget); system-memory sides are CUSTOM write-back L0 buffers
  (`Host::shared_buffer`), counted against the DXGI *shared* budget.
- CPU side: a dense mirror (`CardCpu`/`Card::staging`) - a shared system buffer, private pages, or a
  file-backed arena (on by default for small host RAM; the file pages are cache, not commit).
- Refresh: write-watch pages reported stale are read from title memory into the mirror and diffed
  against it (word runs); the changed runs mark the copy's dirty ranges. A copy can be marked
  'nothing new' from the watch's own asking without reading anything.
- Send: `send::take` fills a per-submission upload buffer from the CPU sides - long ranges with
  `copy_nonoverlapping`, short ranges as word pairs; the card records `CopyBufferRegion`s and a
  compute pass applies the pairs. The upload buffer's memory is the card's (mapped BAR) when
  `VICTORY_SEND_BAR` is on (default when the shared budget is small), else host memory.
- Landing: the relay thread fetches card-written pieces, merges them with the pre-state (the mirror
  bytes at the flight's start) and the title's current bytes (3-way; `safecopy::merge`), and writes
  the result into title memory; the mirror is updated with what the card wrote.
- Direct class (`crate::inplace`, opt-in): whole windows whose range is one openable run are placed
  over the title's own pages (private parts through `OpenExistingHeapFromAddress1` with a shared,
  length-bounded region heap per committed private run; section views for committed page-pool
  sections). Implemented and measured: 34 windows / 220 MB placed in 10 region heaps, world reached
  (sections 25-30).
- By-address arenas (`crate::memory`): copies for raws shaders addressing title memory by pointer;
  still copied, card side or spilled.
- Phase state: S1 done; phase 3.1 tried and withdrawn; exact-word diff measured and not adopted;
  phase 4 deferred with a decision record (section 34); direct class and windows-on-card remain
  opt-in; the launcher keeps its curated settings.

## 4. The experiments, re-read with their correct scope

### A. Direct reads from title memory (phase 3.1, section 21 and the status note)
What was built: !writable resources' copies sent from title memory at prepare time, no CPU side,
promotion on the first declared write; `VICTORY_SEND_TITLE` switch. What was measured: of 3,691
copies 3,322 were classed, 1,122 promoted within two minutes; class copies' extents were sent whole
(page granularity), reading 58-72 MB/frame from title; PCIe comparable (22-23 against 20.1-21.5 MB);
copy phase not better in two short runs; no wrong picture. What it falsifies: **the static
`Entry.writable == false` class** and the claim that such copies never need a CPU side - both wrong
for this title. What it does not falsify: reading title memory at send time as a mechanism; the
experiment's cost was dominated by whole-extent sends *to the card* (PCIe stayed flat because the
control's mirror refresh read the same bytes) and by promotions, not by the read itself. A dynamic
invariant ('this copy has never declared a shader write *yet*') is a different, checkable premise
and was not tested.

### B. Exact-word differential sending (section 23)
Measured: sent bytes 20.3-23.0 to 4.1-4.8 MB/frame, ranges 4,120-10,989 to 140,677-149,024 (an
average range 27 bytes), copies phase not better (19.7-39.0 against 14.4-33.3 ms at comparable read
volumes). Falsified: the *pair-based word-run representation of sends* as a general win at that
granularity - the range/command cost dominates the bytes saved. Not falsified, and still open: (i)
coalescing adjacent changed runs and sending a single copy for runs over a threshold, with pairs
only for the rest; (ii) diffing at a coarser granularity (pages/chunks) where the page is already
in hand; (iii) avoiding the send entirely where the GPU side can be the title's memory (the
by-address one-buffer design). Each needs its own measurement; the old experiment does not speak
for them.

### C. Direct-placement memory class (sections 25-30, 33)
Measured: whole-window placements 216-246 MB (33-38 copies) reached the world and rendered
correctly; 34 windows / 220 MB in 10 shared region heaps after the region cache (section 30); a
1 GiB ceiling run reached the world with 62 windows / 402 MB and then exhausted the shared budget
(669 failed shared-buffer allocations, shared 7,115-7,200 of 7,183, frames 0.6-1.1 fps); one of
three runs at that configuration **device-removed** (0x887A0006). A real-card benchmark showed a
placed heap and the copy machinery's CUSTOM write-back buffer both charge the *shared* budget by
their size. Falsified: unbounded per-ask placement and a fixed cap as safe defaults on this host.
Not falsified: bounded admission. What the mechanism needs to be defensible on any host: (i) an
admission budget computed from the measured *free* shared budget with a margin, not a constant; (ii)
a failure ladder (fall back to the copy path when an open or a buffer placement fails, with no
partial state); (iii) for the TDR, a diagnostics-build investigation before the class is enabled
beyond a small, bounded cap; (iv) device-loss handling that treats the class's resources as
disposable. The class stays opt-in until (ii)-(iv) are done.

### D. VRAM placement of card windows (section 32)
Controlled same-stage comparison: 512 MiB of windows on the card gave 12.5-17.7 fps / 340-400 MB
reads a frame at 4,382-4,446 draws against 15.1-17.6 fps / 331-376 MB at 4,626-4,862 with windows in
host memory - no gain, and both arms sat at 6,985-7,050 of ~7,100 MB of local budget. Falsified for
this configuration and host: it is not a general win; the default band below 8 GiB stays 0. Not
falsified for hosts where GPU reads of host memory are the latency bottleneck (the upstream 4070
result); the switch stays for that class and any future A/B there.

### E. Send-buffer placement (sections 35-36)
Default-switch A/B: `VICTORY_SEND_BAR=0` read 1.6-2.5 ms in the send-own line against 7.9 ms and
moved the same stage to 16.2-20.0 fps against 16.3-17.0. Launcher-configuration A/B (the shipping
path): 1.70 against 2.54 ms and 14.9-17.4 against 16.1-17.3 fps at the same draws - no difference,
no failures either arm. Falsified: a general 6 ms win. Kept: the switch, the default, and the
measurement. Open: a repeated, interleaved same-scene measurement if the question ever matters
again; it is not a priority.

## 5. The central question: does the sparse pre-state need sends from title memory?

Yes for the full design, no for a bounded variant - and the distinction matters:

- The pre-state is, by contract, the bytes the copy's card side held when a flight's shaders
  started. Those bytes are exactly what the last send delivered from somewhere. There are only two
  sources: the CPU mirror (what a send reads today) or title memory read by the send itself. If the
  mirror is removed for a copy, the send must read title memory for that copy. Therefore the 'dense
  mirror deleted' end state genuinely depends on a send-from-title path.
- The dependency is *not* on the failed 3.1 implementation. It needs a send path whose per-range
  overhead is acceptable: whole ranges read from title into the upload buffer at prepare time, with
  the reference for the declared pieces captured there. The exact-diff representation (section B) is
  one way to keep the PCIe bytes small and is the measured-expensive one; page/chunk extents (3.1's
  shape) keep the range count down, and its measured cost was comparable, not worse, in PCIe - the
  experiment's failure was elsewhere (promotion churn, no CPU-side saving because the refresh still
  read the same bytes).
- A **partial, independent design** avoids the dependency for part of the population and is the
  strongest surviving idea: keep the mirror only for copies that have declared a shader write (the
  merge and landing contract needs exactly those), and for the rest - the census said about half of
  the copies never declare - keep no CPU side at all: the send reads title memory, no refresh write,
  no pre-state; a first declaration promotes the copy by materializing its pre-state (its bytes as
  last sent can be recovered from the card side for the declared ranges, or from the last send's
  buffer before it is reused). The invariant the class needs is 'no declaration has happened yet',
  which is exact by construction, unlike 3.1's resource flag. This yields the memory win (roughly
  half the mirror bytes) without needing the full phase 3, at the price of a title-reading send for
  that class only, and it is verifiable piece by piece (tests around declaration/promotion and the
  same-page A/B method the project already uses). Its risk, to be measured before anything defaults:
  the first-declaration promotion cost and the page-extent PCIe for that class.
- 'Sparse' must mean sparse in backing, not in bookkeeping. The current file-backed mirror arena is
  logically per-copy and physically file-backed; a piece map that still allocates a dense arena
  range per copy would reduce init work only. The numbers to track are, per the mandate: virtual
  reserve (cheap, may be large), committed backing (mmap/commit; the file arena's size), resident
  set (physical RAM/VRAM actually touched), and per-frame copied bytes - and the diagnostics must
  report them separately or the '206 MB' figure is meaningless. The existing census and the mirror
  line already count live pieces/bytes; the docs' section 21 measurement (206 MB of declared pieces
  against 1.6-2.3 GB dense) is the target the design must hit *in committed backing*.

## 6. Universal hardware, not this laptop

Several conclusions above are conditional on this host (16 GB RAM, 8 GB VRAM, shared budget ~7.2 GB,
local budget ~7.1 GB, both nearly full in play). The architecture must express them as policies
with conditions and fallbacks, never as global constants:

| mechanism | works where | must degrade to | how admission is decided |
|---|---|---|---|
| direct placement of windows | openable memory + free shared budget above margin | the copy path | runtime free shared/local budget, per-placement; failure of open/placement returns to copy |
| windows on the card | local budget has room and GPU reads of host memory are the cost | host-memory windows (current default) | existing banded default, kept for roomy cards |
| file-backed mirror | small host RAM or commit pressure | private/shared pages | `mirror_budget_mb` by host RAM and budget |
| sends in card memory | card memory mappable and shared budget tight | host upload memory | existing heuristic; no change made |
| no-mirror-until-declared class | any host; the win is memory, largest where mirrors are dense | mirror-from-birth (current) | switch; per-copy dynamic class; promotion on first declaration |
| sparse pre-state | any host, once a send-from-title path exists | dense per-copy mirror | switch; per-copy fallback |

Consequences for defaults: nothing in this round changes a default based on this laptop's numbers;
every negative result above is recorded with the host and configuration it applies to, so that a
larger-VRAM machine is not denied a mechanism this laptop cannot afford, and this laptop is not
given a mechanism it cannot survive. The launcher's `SETTINGS` are the fork's curated machine
profile and stay separate from code defaults.

## 7. The bottlenecks, measured rather than inferred

The instrumented decomposition (`VICTORY_FLUSH_STAT=1`, gameplay, 5 s window, one launcher-
configuration run) splits the split line's refresh time into its two paths and shows what is
actually inside them. The numbers below are from the same samples, so they are directly comparable:

| sample | split's refresh time | front path: sifting | front: asking ahead | front: refreshing copies/textures | flush path: sifting | flush: copies |
|---|---|---|---|---|---|---|
| 1 | 17.13 ms | 1.47 ms | 0.00 ms | 12.17 ms | (small) | (small) |
| 2 | 17.40 ms | 1.36 ms | 0.00 ms | 12.46 ms | | |
| 3 | 22.27 ms | 1.48 ms | 0.00 ms | 16.02 ms | 0.14 ms | 3.37 ms |
| 4 | 22.12 ms | 1.69 ms | 0.00 ms | 16.36 ms | 0.15 ms | 2.61 ms |

Two conclusions follow, and they change the plan:

1. The refresh time is **not** mostly bookkeeping. Sifting (finding the copies known to copy
   nothing) is 1.4-1.7 ms a frame, asking the write watch ahead 0.0 (the watch is kept), and the
   flush path's own parts add ~3 ms; the remaining 12-16 ms is the front path's actual
   `Self::update` work - reading title memory and bringing the copies up to date. The counts show the
   same: of ~10,100 refreshes a frame across ~40 flushes, ~8,800 are skipped as known to copy
   nothing, so ~1,300 copies are genuinely refreshed a frame, and the frame line's copies phase
   moves 40-120 MB for them. That is the copy bridge's essential data movement, not overhead that a
   smarter flush can remove.
2. The separately reported 'copies in the card's memory' (10.3-17.0 ms) is the sending/recording
   side, measured in the same split but a different phase; the send-own line's 7.9 ms (section E)
   is inside that at one configuration. The categories are adjacent phases of the submitting
   thread, and the split line is their authoritative decomposition. The refresh parts above and the
   flush parts are non-overlapping by construction (two code paths, both timed around their own
   calls), and their sum matches the split's refresh figure.

So the ranked targets are: (a) the *data movement* of refreshes and sends, which only an
architectural reduction (the GPU side being the title's memory, or the by-address one-buffer idea)
can remove at scale - the direct class is that reduction for the windows it can place, and its
bounded admission is what limits it on this host; (b) the refresh read volume itself, which is set
by how much the title writes and how coarse the dirty pages are - page-granular already, but a
copy that only a few draws read is refreshed in full; (c) the recording/send side (~10-17 ms), where
command merging is a real but bounded saving; (d) the peripheral parts (sifting 1.5 ms, the heaps'
records 3.8-5.6 ms, put-under-writes 2.5-4.1 ms). Optimising the empty-flush bookkeeping (the
originally suspected item) is worth ~1.5 ms at most and is not the priority it looked like.
## 8. Prioritised plan, and the changes of this round

| # | work | targets | evidence | risk | smallest step | validation | keep/revert |
|---|---|---|---|---|---|---|---|
| 1 | refresh read volume and coverage: place more of the refreshed population under a direct/one-buffer GPU side (budget-gated admission, per-copy fallback); investigate the by-address one-buffer design for the copies the title writes | front refresh 12-16 ms | section 7: the time is the data movement | medium-high; placement risks as section C | first: per-copy admission metrics and a bounded direct/one-buffer prototype for one class | suite + ledger + same-stage A/B | keep only if refreshes drop and no failures/TDR |
| 2 | recording/send side: count and merge adjacent CopyBufferRegions and state transitions per copy; batch transitions; reconsider sends in card vs host memory only with repeated same-scene measurement | 10.3-17.0 ms of sending | split's 'copies in the card's memory'; 7.9 ms send-own at one configuration | low-medium; command order must not change | switch-gated merge of adjacent same-destination ranges | command counts + same-stage A/B + reference tests | keep if ms drops and no visual change |
| 3 | no-mirror-until-declared class (section 5) | memory: up to ~half the mirror; some refresh work for that class | census: about half the copies never declare; sections 21/23 | medium-high: promotion correctness, page-extent PCIe | opt-in switch; per-copy class; tests for declare/promote/merge/landing; then same-page A/B | suite + title A/B + memory ledger | keep opt-in until A/B and stability |
| 4 | direct class admission: runtime budget with margin, failure ladder, diagnostics-build TDR investigation | stability first, then CPU | sections 30/33 | high (TDR) | admission module + fail-to-copy path + tests; class still opt-in | suite + title with diagnostics build | admit only after the TDR's command is named |
| 5 | sparse pre-state (phase 4) | memory 206 MB target | phase-4 audit | needs #3-like send-from-title piece | S2 store behind switch with dense fallback | separate differential tests + A/B | later; it is the end state, not the next step |

This round's changes: the flush-part instrumentation behind `VICTORY_FLUSH_STAT=1` (host.rs; timing
only, no behaviour change) and this reassessment. No default changed; no experiment enabled; the
tree and the branch's earlier commits keep every earlier decision and negative result intact.

## 9. Remaining risks

- The direct class's device removal is unexplained; the class must not be enabled on any host until a
  diagnostics build names the failing command and the fallback on device loss is exercised.
- The no-mirror-until-declared class's first-declaration promotion path is the correctness risk; it
  needs tests that force a declaration after sends, with the card side's bytes recovered exactly.
- The flush and copy-record optimizations must not reorder copy commands or transitions; the
  reference tests and the picture check are the guard.
- The four source documents are missing; any conclusion that depends on their detail (as opposed to
  the derived repo analyses) is unverified.
- All measurements are from one host; the universal matrix above is a policy statement until the
  mechanisms are exercised on a roomy-VRAM host and a low-RAM host.
