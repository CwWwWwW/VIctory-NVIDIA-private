# The 156.1 cap rows and the heavy-world pass: audit and run plan

Read-only analysis, 2026-12-02. Working tree `C:\work\victory`, branch `feat/pc-native-memory`: code read
at HEAD `3c2ebdf`, file finished at HEAD `36f6b44` (clean; 36f6b44 adds one docs line,
`docs/pc-native-memory.md:5135`, and touches no code). No build, no title run, no commit, no `E:\` or
`C:\work\victory-test` write was made for this file. Evidence labels: **DOCUMENT-SUPPORTED** (design/handoff/worklist record),
**SOURCE-CONFIRMED** (code read at `3c2ebdf`), **EXPERIMENTALLY-VERIFIED** (run artefacts read from
`C:\work\victory-test`, the lead's own quiet-pass runs), **INFERRED** (conclusion from the two above,
not itself measured), **UNKNOWN**.

Design context: `docs/pc-native-memory.md` section 156.1 (plan at 5080-5112; measurement substrate at
5098; review rows 1-4 at 5124-5129; cap rows 5-7 at 5130-5134; heavy baseline at 5135). Quiet pass is
complete: every row kept its default. The **heavy baseline `q156-hv-base-1/2` is also done and recorded**
(round 152, design 5135): both world reached with 0 failure lines, and it closes the cap rows (see
4.1a). Remaining heavy arms: **rows 2 (allocator trim) and 3 (upload pool) only**.

## 0. TL;DR for the lead

- All three caps bind through **one cap function each**. The two mapped classes also share an
  **80 %-of-local-budget gate that fires first in a loaded world**: `mapped_readonly_for` and
  `window_mapped_for` return early at `used + size > budget / 10 * 8` (shadow.rs:686-690, 2381-2385), so
  the cap counter is often not the first refusal; the arena cap gates on its own cap plus
  `card_copy_fits` (shadow.rs:10855-10857, 10915-10920). Read the **fallback reasons** on the placement
  line to see which gate refused.
- Quiet numbers re-read for this audit (EXPERIMENTALLY-VERIFIED): read-only mapped class live
  **191-208 MB** of 4,096 offered, 0 refused; arena **80 MB** on the card of 4,096, 0 MB shared;
  mapped-window class (no dedicated line; estimated from the pair) about **0.6-0.7 GB** live of a
  **4,096 MB** default. None is near its cap; the recorded keep decisions are sound.
- **Correction:** on this host the unset mapped-window default is **4,096 MB, not 3,072 MB** (the
  `shared_is_small()` branch at shadow.rs:2359-2360 fires: DXGI *shared* budget 7,183 MB < 10 GiB and
  `mapped_card_memory` true, both logged). The 3,072 branch (small RAM, shared budget >= 10 GiB) is not
  reached here. `docs/engineering-worklist.md:1001` ends with "(3,072 on this small host)" - wrong for
  this host, needs that fix; design 5126 and handoff 2453 state the three-branch rule correctly.
- Heavy pass, remaining: the baseline pair `q156-hv-base-1/2` is done (4.1a) and closes rows 1, 4, 5,
  6, 7 and 8 (caps show no heavy binding: read-only 191 MB of 4,096, arena 80 MB of 4,096, mapped-window
  live span no higher than quiet at 1,029-1,309 MB). **Only rows 2 (allocator trim) and 3 (upload pool) still need arms:**
  `q156-hv-trim0-1` and `q156-hv-up0-1`, one at a time, plus at most one repeat if an arm shows a candidate
  change -> 2-3 runs, ~10-20 min. The conditional thresholds in 4.2 stay as the reopen rules.
- Two code-level cautions found while auditing (do not change defaults on their account, but watch for
  them in the heavy logs): (a) the read-only mapped class has no dedicated *live* line and the
  "refused" counter excludes the budget-gate refusals; (b) `Shadow::drop` subtracts `CARD_BYTES[0]` for
  any non-window mapped copy (shadow.rs:6335-6341) while the read-only mapped creation path never added
  it (shadow.rs:10368-10376): an INFERRED accounting defect that would only show when a mapped read-only
  copy is freed (see 3, note 4).

## 1. Host state as the caps see it (read from the quiet logs, EXPERIMENTALLY-VERIFIED)

| figure | value | source / meaning |
|---|---|---|
| RAM | `physical_total_mb=15662` | `perfinfo-before-q156-base-3.txt`; < 24 GiB -> `small_host_ram()` true (residency.rs:294-297) |
| DXGI local budget / use | `6961-7142 / 5226-6446 MB` | placement line `DXGI local U/B MB` (residency.rs:804-809) |
| DXGI shared budget / use | `7183 / 1573-3255 MB` | placement line `shared U/B MB`; shared budget < 10 GiB |
| `mapped_card_memory()` | **true** | log line `card memory the CPU maps supported=true` (host.rs:17713-17741) |
| `shared_is_small()` | **true** | log line `small shared GPU memory budget: windows and sends go to card memory ...` (residency.rs:229-239); predicate = shared budget < 10 GiB && mapped_card_memory |
| `window_card_most()` (device-local window sides) | **0 MB** | log line `card room for windows window_card_mb=0 asked=false` (shadow.rs:2194); local budget < 8 GiB -> `default_window_card_mb` 0 (shadow.rs:2212-2219) |
| `window_mapped_most()` (CPU-mapped windows) | **4096 MB** | shadow.rs:2359-2366, first branch taken (see section 2.2) |
| release in use | fixed release `AC2B15...` (docs) | design 5124; record size+SHA256 before the first run (4.1) |

Consequence (INFERRED, mechanics SOURCE-CONFIRMED): on this host a window can only reach the card
through the **mapped-window** class; `window_card_most` is 0, so when `window_mapped_for` refuses, the
window's GPU-visible side is system memory and `window_admission` records `SwitchOff` (shadow.rs:2265-2270).

## 2. What binds each cap, and what a run would have to show

Status after the heavy baseline (4.1a): **none of the three binds** - read-only mapped 191 MB of 4,096,
arena 80 MB of 4,096, mapped-window live span 1,029-1,309 MB (quiet 1,365-1,485). The criteria below are
therefore the conditions under which a later pass would reopen a row, not open questions for this pass.

### 2.1 `VICTORY_MAPPED_READONLY_MB` - the read-only mapped class

**Binding chain (SOURCE-CONFIRMED).**
- Switch/read: `VICTORY_MAPPED_READONLY_MB` -> `shadow.rs::mapped_readonly_most` (673-678; unset 4,096 MB,
  `0` = class off, read once into a `OnceLock`). The class itself is on unless `VICTORY_MAPPED_READONLY=0`:
  `shadow.rs::mapped_readonly_on` (664-671).
- Decision: `shadow.rs::mapped_readonly_for(size)` (680-702). Order of refusals: (1) `most == 0`;
  (2) host budget gate `used + size > budget/10*8` (**no counter is incremented**); (3)
  `MAPPED_READONLY_BYTES.fetch_add(size) + size > most` -> `MAPPED_READONLY_REFUSED += 1` (cap refusal);
  (4) `host.mapped_card_buffer` failure -> also `REFUSED += 1`. A refusal falls through to the stock copy
  path (`buffer_sides`/`card_admission`), i.e. a CPU side plus send, no copy-back.
- Call site: only for title buffers the title made without ALLOW_UNORDERED_ACCESS, after the
  port/inplace/write-combined paths: `shadow.rs:10365-10377` (`!writable && mapped_readonly_on() && mapped_readonly_for(size)`).
- Accounting: live bytes `MAPPED_READONLY_BYTES` (660), refusals `MAPPED_READONLY_REFUSED` (661),
  declared-written `MAPPED_READONLY_WRITTEN` (662); decrements in `Shadow::drop` (6335-6344,
  `mapped_own`). Ledger text: `shadow.rs::mapped_readonly_line` (704-713), embedded in the placement line
  (residency.rs:820, format 830-836):
  `read-only buffers mapped in card memory: L MB of CAP MB offered (R refused the card), W MB the layer itself declared written`.
  The denominator CAP is the definitive per-run proof that the arm applied; the size of the class alone
  cannot prove which cap it ran under.

**Quiet evidence (EXPERIMENTALLY-VERIFIED).** Default arms: 191 MB (base-1), 193 MB (base-3) of 4,096
offered, 0 refused. Arm `q156-mro2-1` (`VICTORY_MAPPED_READONLY_MB=2048`): **191 MB of 2,048 offered,
0 refused** -> the class is a tenth of the arm's cap, the cap is not the binder (recorded at design 5131).
The binder, if anything binds, is the 80 % local-budget gate: at the end of that arm local used was
6,311 of a 6,958 MB budget (90.7 %), i.e. above the 80 % line, so new mapped read-only buffers would be
refused by the gate - silently, without the refused counter.

**What a run would have to show to change the default (4096 -> 2048 or lower).**
1. Binding: in a **heavy default-arm** run, the read-only line live figure must reach at least **1,024 MB**
   (half the 2,048 arm) - or the 2,048 arm must run and show `refused the card > 0` with the class pinned
   at ~2,048 MB.
2. Cost: with the lower cap, the refused read-only title buffers must show a *measured* cost, i.e.
   `CPU-visible`/`staging` cumulative MB and/or `copies whose GPU-visible side is system memory, alive`
   rising by about the bytes taken off the card, and `preparing: copies ... ms/MB` rising.
3. Relief: the card must show the corresponding relief - lower DXGI local used peak, fewer
   `no card copy for a title buffer` lines (shadow.rs:2136-2148), `the texture queue's room: ... no room,
   new textures wait` (host.rs:15850-15857) fewer, or removals not higher.
4. Change only if all three in the same window: relief >= **512 MB** or clearly fewer room refusals,
   no rise in removals, preparing/total frame not grossly worse (4.6 guard), and two same-shape runs
   of the alternative (design rule: one alternative per pass, two runs per arm). Predicted (INFERRED): the class
   is one buffer per read-only title buffer, ~200 MB in the quiet world and saves a CPU side plus a send
   per copy; a populated world would have to multiply it ~5x before 2,048 binds, so the default should
   survive the heavy pass. Record "does not bind in the populated world" with the live/offered/refused
   figures if it stays < 1,024 MB.

### 2.2 `VICTORY_WINDOWS_BAR_MB` - the mapped-window class

**Binding chain (SOURCE-CONFIRMED).**
- Switch/read: `VICTORY_WINDOWS_BAR_MB` -> `shadow.rs::window_mapped_most` (2348-2368). Unset default is
  host-measured and read once: `shared_is_small()` -> **4,096 MB**; else `small_host_ram()` -> 3,072 MB;
  else 0 (2359-2366). Explicit `0` (and any explicit value) decides as before. On this host
  `shared_is_small()` is true (section 1), so the default is **4,096 MB**.
- Decision: `shadow.rs::window_mapped_for(size)` (2375-2395), same order as 2.1: `most == 0`; the 80 %
  local-budget gate (2381-2385); `WINDOW_MAPPED_BYTES + size > most` (2386-2389); `mapped_card_buffer`
  failure. **There is no refusal counter for this class.**
- Call site: first in `shadow.rs::made_window` (11076-11093), i.e. before `window_admission` and the
  device-local `window_card_for` (11096-11106). On this host the next step is a system-memory side
  (`window_card_most == 0`), so the mapped class is the only card placement windows have.
- Accounting/reporting: `WINDOW_MAPPED_BYTES` (2371) has **no dedicated line**. It is part of
  `shadow.rs::live_span_bytes` (2023-2028) = `CARD_BYTES[0] + WINDOW_CARD_BYTES + ARENA_CARD_BYTES +
  WINDOW_MAPPED_BYTES`, printed as `host copies in the card's memory: N copies X MB` (host.rs:16069-16085);
  the window population is `shadow.rs::window_stats` (10666-10704) printed by `copies in the PC's memory
  ... alive: X MB, of them windows outside buffers: N windows Y MB for Z MB ever asked`
  (host.rs:16101-16132). DXGI local/shared used, `memory now:`, and the texture-room lines are the live
  card-pressure measures. Proof the arm applied: the line
  `memory separation: placement switches set: ..., VICTORY_WINDOWS_BAR_MB=0, ...` (host.rs:1926-1957).

**Quiet evidence (EXPERIMENTALLY-VERIFIED).** Default arms vs `q156-win0-1`
(`VICTORY_WINDOWS_BAR_MB=0`), last samples:

| figure | base-1 | base-3 | mro2 arm | **win0 arm** | arena arm |
|---|---|---|---|---|---|
| `host copies in the card's memory` (live span) | 1365 MB | 1485 MB | 1115 MB | **777 MB** | 1218 MB |
| PC-memory alive (system-memory GPU sides) | 801 MB | 656 MB | 864 MB | **1227 MB** | 874 MB |
| windows alive / their bytes | 3304 / 1400 MB | 3347 / 1376 MB | 3422 / 1205 MB | 3146 / 1302 MB | 3104 / 1326 MB |
| DXGI shared used | 2059 MB | 2443 MB | 2054 MB | **3069-3255 MB** | 2100 MB |
| process commit (last `memory now:`) | 15,656 MB (docs) | 15,699 MB (docs) | 15,438 MB | **14,601 MB** | 15,302 MB |

Reading (INFERRED from the pair): the mapped-window class carries roughly **0.6-0.7 GB** live on the card
in the quiet world (live span -600..-700 MB, system side +500..+570 MB, shared +~800 MB when it is turned
off); it saves shared/system memory at the cost of local VRAM. That matches the recorded row (design
5132). The class is far below both 4,096 and 2,048; no cap binds.

**What a run would have to show to change the default (4096 -> 2048 or 0).**
1. Binding estimate in the **heavy default arm**: this class has no "refused" counter and no dedicated
   live line, so the default arm alone gives only an estimate: the class is a subset of the
   `host copies in the card's memory` live span and grows with the window population
   (`windows outside buffers: N windows Y MB`). If the live span grows past **2,512 MB** (quiet default
   1,365-1,485 MB) with a window population of the same order, run the =0 arm once to bound the class;
   if local used is at/above the 80 % gate (local used >= 0.8 * budget) when windows are being asked for,
   the binder is the budget gate, not this cap, and lowering the cap changes nothing.
2. Arm test: once the class is bounded at >= **2,048 MB**, run `VICTORY_WINDOWS_BAR_MB=2048` once; the arm
   must show the class capped (live span not growing past the cap, extra windows in PC memory) and the
   spill cost measured on the shared/commit side. If the class is below 2,048 MB, the 2048 arm cannot
   bind and the row is "does not bind in the populated world".
3. Cost/relief: change only if the lower cap removes a measured card-pressure effect (fewer
   `no card copy for a title buffer` / `no room, new textures wait` lines, lower local used peak,
   no removal rise) **and** the added system memory stays inside the commit/physical edge (stop rules,
   4.4) with preparing/total frame not grossly worse (4.6 guard). Predicted (INFERRED): the added system
   memory is the wrong direction on a 16 GB host; the default should survive unless the heavy world
   shows a real card-budget refusal caused by this class.
4. Keep evidence: record the live span, PC-memory alive, window stats, DXGI local/shared, commit and the
   room-refusal counts for the default heavy arm; that is the row's heavy-world number.

### 2.3 `VICTORY_MEMORY_CARD_MB` - the by-address arena card cap

**Binding chain (SOURCE-CONFIRMED).** The cap lives in `shadow.rs`, not in `memory.rs`: `memory.rs` only
reports the counters.
- Switch/read: `VICTORY_MEMORY_CARD_MB` -> `shadow.rs::arena_card_most` (2307-2314; unset 4,096 MB, no
  host branch, read once). Counters: `ARENA_CARD_BYTES` / `ARENA_SPILLED_BYTES` (2299-2305).
- Decision: `take_under(&ARENA_CARD_BYTES, len, arena_card_most())` in the two-sided path
  `shadow.rs::by_address` (10834-10896; check at 10857) and in the one-buffer path
  `shadow.rs::by_address_one` (10898-10941; check at 10919-10920). `take_under` (2321-2328) adds only if
  the sum stays within the cap. Over the cap (or without room, `resource::card_copy_fits`, or without the
  mapped class) the arena goes to a **shared system buffer** and `ARENA_SPILLED_BYTES` grows (10866-10872,
  10923-10932). The one-buffer path is the default (`VICTORY_ARENA_ONE` on unless `0`, shadow.rs:786-815).
- Report: `shadow.rs::arena_bytes` (2317-2319) -> `memory.rs` report (1118-1185, call 1127, format
  1137-1149):
  `title memory by address: P pages (X MB) in A arenas (Y MB on the card of at most Z, W MB in shared memory), C copies in all; ...`.
  The `at most Z` field is the per-run arm proof; the `W MB in shared memory` field is the spill cost.

**Quiet evidence (EXPERIMENTALLY-VERIFIED).** Default arms and the 1,024 arm:
`80 MB on the card of at most 4096, 0 MB in shared memory` (base-1/base-3, `q156-arena1g-1` with
`memory_separation: ... VICTORY_MEMORY_CARD_MB=1024 ...` and the line showing `of at most 1024`). The cap
is 1/12 of 1,024 and 1/51 of 4,096; nothing binds (design 5133).

**What a run would have to show to change the default (4096 -> 1024/2048).**
1. Binding: in the heavy default arm, on-card arena bytes must reach **1,024 MB** (half of the 2,048 arm /
   the whole 1,024 arm) or `W MB in shared memory > 0` must appear while the cap is not the cause (a
   shared buffer appears also when `card_copy_fits`/room refuses, so read the arena line and the local
   budget together).
2. Cost: the lower cap's spilled arenas are ray-tracing structures read by every step of every ray; the
   measured cost is the arena line's per-frame look/bring-up ms and the frame line's GPU ms (memory.rs:1137-
   1149), plus DXGI shared used up and local used down by the spilled bytes.
3. Change only if: the on-card arena threatens the card (room refusals/removals rise) and the 1,024 arm
   reduces that pressure by >= 512 MB with no gross frame regression (4.6 guard) and no removals; two
   runs of the arm.
   Predicted (INFERRED): the arena will grow from 80 MB but stay well under 1,024 MB in the populated
   world; the default should survive. If on-card arena > 512 MB, run the 1,024 arm once anyway: the
   populated world is the one place the ray-tracing arenas can grow, and no run has yet shown them above
   80 MB. Record "does not bind" with Y/Z/W if it stays below.

## 3. Cross-cutting audit notes (read before the heavy pass)

1. **Cumulative vs live figures (SOURCE-CONFIRMED).** The placement line's heap classes (`device-local`,
   `CPU-visible`, `staging`, `readback`, `CPU-mapped VRAM`, `other`) are **made-since-start** totals, not
   live: `residency::MADE_BY_CLASS` is only incremented (residency.rs:465-466, 522-527) and the line says
   "made since the start". Do not use them as live class sizes; the live measures are `host copies in the
   card's memory`, `copies in the PC's memory ... alive`, DXGI local/shared used, `memory now:`, the
   read-only line's live MB, and the arena line.
2. **The 80 % gate is the usual first refusal.** Both mapped classes refuse at `used + size >
   budget/10*8` **before** their caps (shadow.rs:686-690, 2381-2385). A cap row can therefore read "no
   binding" while the class is in fact being starved by the budget gate - the evidence is the placement
   line's fallback reasons (`copies whose GPU-visible side is system memory, alive ... : budget X MB,
   cap X MB, ...`, residency.rs:754-766) and the local used figure, not the class's own refused counter.
3. **The read-only "refused" counter excludes the budget-gate refusals** (the gate returns before the
   increment). "0 refused the card" therefore does not mean the class was never denied; it means it was
   never denied *by its cap or by allocation*.
4. **INFERRED accounting defect to watch (SOURCE-CONFIRMED asymmetry):** the write-combined mapped path
   reserves `CARD_BYTES[0]` at creation (shadow.rs:5694-5713), but the read-only mapped creation
   (10368-10376) never adds to `CARD_BYTES[0]`; `Shadow::drop` subtracts `CARD_BYTES[0]` for **any**
   non-window mapped copy (6335-6341). So the first time a mapped read-only copy is freed it would
   underflow the u64 counter, making the printed live span absurd and
   `card_room_for`/`wc_mapped_for` refuse all card copies (1788, 2098, 2152). Not observed in the quiet
   runs: the read-only class stayed at its live figure (191-208 MB) and the live span printed sane values
   (777-1485 MB), i.e. no such copy was freed. **Watch in the heavy world:** if
   `host copies in the card's memory: ... MB` shows an absurd figure or card-side refusals suddenly
   appear with the read-only line still small, stop the pass, keep the log, and report it; a WARP/unit
   check would confirm but needs a build (out of scope for this pass).
5. **Stale text vs code (SOURCE-CONFIRMED).** `shadow.rs:2337-2344`'s doc comment still says
   "(VICTORY_WINDOWS_BAR_MB; 0, the default, none)" and
   `docs/memory-separation-window-budget.md:50` still lists the switch's default as "off"; both predate
   the adaptive default at shadow.rs:2359-2366. Not a behaviour issue, but the heavy-pass record should
   quote the code default (4,096 on this host), not the stale text.
6. **The review environment is not stock defaults.** Every quiet run's `memory separation: placement
   switches set:` line lists `VICTORY_CARD_BUFFERS_MIN_KB=64, VICTORY_WC_NO_BACK=1,
   VICTORY_MEMORY_REPORT=1, VICTORY_RELAY_COPY=1, VICTORY_CARD_STEPS=2` and its warnings show
   `VICTORY_INPLACE=3`. These come from the launching environment, not from `run-arm.ps1` (which only
   sets `VICTORY_HOME` and `VICTORY_MEMORY_REPORT=1`). Keep them **exactly constant** across all heavy
   arms or the pair is not same-shaped; record the line per run. The heavy-world record should say
   "review environment" rather than "stock defaults" (`VICTORY_INPLACE=3` is a placement exception,
   host.rs:1960-1970), and a stock-shape confirmation is a separate, later item.

## 4. The heavy-world pass

### 4.1 Run shape (fixed for every run)

- Harness: `C:\work\victory-test\run-arm.ps1` (read-only here; only the lead runs it). Its defaults are
  `-GameplaySeconds 75 -MaxSeconds 900` (run-arm.ps1:2-7), so pass **both** explicitly:
  `-GameplaySeconds 120 -MaxSeconds 600`.
- Exe: `C:\work\victory\target\release\victory.exe` (run-arm.ps1:10) - the fixed release, built by the
  lead, not by this pass. Before the first run record `(Get-Item ...).Length` and
  `Get-FileHash -Algorithm SHA256`; the quiet runs used `AC2B15...` (design 5124).
- Save/world: the harness's usual populated world/save, 120 s of gameplay after "world reached" (runner
  loop at run-arm.ps1:31-39); `--fps 30 --dlss off --series-s` and `VICTORY_MEMORY_REPORT=1` are already
  in run-arm.ps1:19. Artifacts land in `C:\work\victory-test` as
  `summary-<name>.txt`, `run-<name>.log`, `run-<name>.err.log`, `auto-enter-<name>.log`,
  `perfinfo-before/after-<name>.txt`, `mirror-alloc-<name>.csv`, `shot-<name>.png`.
- **One run at a time.** Before each launch: `Get-Process victory,game_scarlett_master -ErrorAction
  SilentlyContinue` must print nothing, and the previous run's summary must be present and read. Same
  shell/environment as the quiet pass (do not set/unset the six switches above). No builds, no other
  memory-changing work during a run (the lead's rule).
- Wall time: world load ~40-90 s + 120 s gameplay + teardown, well inside `MaxSeconds 600`; expect
  ~3-5 min per run, 2-3 remaining runs -> ~10-20 min of one-at-a-time runtime (the 2-run default pair is
  already done).
- Naming (continuing the lead's started name): `q156-hv-base-1/2` (default pair, done),
  `q156-hv-trim0-1`, `q156-hv-up0-1`; the reopen arms are `q156-hv-fs6144-1`, `q156-hv-win0-1` /
  `q156-hv-win2g-1`, `q156-hv-mro2-1`, `q156-hv-arena1g-1`.
- After each run: read the summary and the err log against 4.3, then decide the next launch. A
  removal or a failure line is a **stop** condition, not a data point (4.4).

Commands (template; run one at a time, as the lead does, in the same shell that produced the quiet runs):

```powershell
# pre-flight (one run at a time)
Get-Process victory,game_scarlett_master -ErrorAction SilentlyContinue

# remaining arms - rows 2 and 3, one switch each, one at a time
C:\work\victory-test\run-arm.ps1 -Name q156-hv-trim0-1 -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_ALLOCATOR_TRIM=0')
C:\work\victory-test\run-arm.ps1 -Name q156-hv-up0-1   -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_UPLOAD_POOL_MB=0')
# a candidate change gets a second same-shape run of the same arm before the decision (4.5)

# already done: q156-hv-base-1/2 (default pair, recorded at docs/pc-native-memory.md:5135 / 36f6b44).
# Reopen arms - only if a row's threshold in 4.2 is crossed (none is expected; the default arm read
# behind each was already taken by the base pair):
C:\work\victory-test\run-arm.ps1 -Name q156-hv-fs6144-1  -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_PRE_STATE_FILE_MB=6144')
C:\work\victory-test\run-arm.ps1 -Name q156-hv-win0-1    -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_WINDOWS_BAR_MB=0')
C:\work\victory-test\run-arm.ps1 -Name q156-hv-win2g-1   -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_WINDOWS_BAR_MB=2048')
C:\work\victory-test\run-arm.ps1 -Name q156-hv-mro2-1    -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_MAPPED_READONLY_MB=2048')
C:\work\victory-test\run-arm.ps1 -Name q156-hv-arena1g-1 -GameplaySeconds 120 -MaxSeconds 600 -ExtraSet @('VICTORY_MEMORY_CARD_MB=1024')
```

Do **not** rerun `VICTORY_PRE_STATE_FILE_MB=0` in the heavy world: the quiet arm tripled commit (+8.6/+11.9 GB)
and removed once (design 5125); there is no new information and the heavy world raises the risk of a
second, unattributable removal. `VICTORY_BUFFER_POOL=1` is likewise not rerun unless the default arm shows
shared-memory pressure (4.2, row 4): it already cost ~1.1 GB commit and ~1 GB shared (design 5129).

### 4.1a The heavy baseline already recorded (q156-hv-base-1/2, 36f6b44)

The default pair is done (round 152, `docs/pc-native-memory.md:5135`; both runs world reached, 0 failure
lines). Read for this audit from `summary-q156-hv-base-1/2.txt` and `run-q156-hv-base-1/2.err.log`
(EXPERIMENTALLY-VERIFIED); the same readings close every cap row.

| figure (last sample unless said) | base-1 | base-2 | quiet default | meaning for the rows |
|---|---|---|---|---|
| process commit (`memory now:`) | 16,104 MB | 15,664 MB | 15,656-15,699 MB | +0.4-0.5 GB over quiet; host not at the edge (physical after 4,055 / 9,843 MB) |
| card live span (`host copies in the card's memory`) | 1,309 MB (860 copies) | 1,029 MB (854) | 1,365-1,485 MB | live mapped/carded classes did **not** fill; the mapped-window class stays ~0.4-0.7 GB live |
| PC-memory alive / windows | 794 MB / 3,508 windows 1,335 MB | 931 MB / 3,408 windows 1,194 MB | 656-801 MB / ~3.3k windows 1.38-1.40 GB | same population as quiet |
| read-only mapped class | 191 MB of 4,096, 0 refused | 191 MB of 4,096, 0 refused | 191-193 MB | row 5 closed: a tenth of even the 2,048 arm |
| arena | 80 MB of 4,096, 0 MB shared | 80 MB of 4,096, 0 MB shared | 80 MB | row 7 closed |
| mapped-window class | live span 1,309 MB total | 1,029 MB total | 1,365-1,485 MB | row 6 closed: below the 2,512 MB reopen threshold |
| pre-state file-backed / pieces | 218 MB of 12,288, 218 MB in 377 copies, 0 misses, 0 refused | 212 MB of 12,288, 212 MB in 386 copies, 0 misses | 218-220 MB | row 1 closed: the file budget is not stressed (no `fs6144`) |
| DXGI local used / budget | 6,396 / 7,123 MB (89.8 %) | 6,169 / 6,867 MB (89.8 %) | ~90 % | above the mapped classes' 80 % gate (5,698 / 5,494 MB): mapped-class allocations are opportunistic (they succeed only when use dips below the gate), so the caps are not the binder while local use sits here |
| DXGI shared used / budget | 2,131 / 7,183 MB | 2,207 / 7,183 MB | 1,979-2,443 MB | row 4 closed: far under the shared cap (no `buf1`) |
| frames (last of 3 samples) | 173.4 ms (GPU 143.7) at ~4,550 draws; earlier samples 79.1-84.3 ms | 85.4 ms (GPU 114.1); earlier 99.5-116.4 ms | 80.9-170.1 ms | 2x both within a single run and between runs: frames cannot decide a row at n=1 (4.6) |
| system commit after / physical after | 25,575 MB (limit grew to 32,097) / 4,055 MB | 13,610 MB / 9,843 MB | - | record before/after perfinfo; base-1 left the host fuller than base-2 started |

**One correction to the design 5135 reading (SOURCE-CONFIRMED).** CPU-mapped VRAM `9,332 / 8,110 MB`
against the quiet `~5,200 MB` is a **made-since-start cumulative** figure (`residency::MADE_BY_CLASS`,
residency.rs:465-466 and 522-527; the line itself says "made since the start"). It grows through the run -
the three placement samples are 4,788 / 6,852 / 9,332 MB (base-1) and 4,318 / 5,846 / 8,110 MB (base-2) -
so more mapped window buffers were **created** over the longer stay, not that 9.3 GB are live: the live
span at the end of the same runs is 1,309 / 1,029 MB and the window population is the quiet one. So the
recorded conclusion ("caps need no heavy arm") holds and is if anything strengthened; quote the live span
line when the mapped-window class is discussed, not the cumulative class line.

### 4.2 Which kept defaults to re-check in the heavy world

**Status after the baseline (4.1a): only rows 2 and 3 are open.** Rows 1, 4, 5, 6, 7 and 8 are
closed by `q156-hv-base-1/2` (numbers in the "what closed it" column); the "reopen rule" column is kept
for a later pass, and the default-arm reading it needs is already in hand. All comparisons are against the
**q156-hv-base-1/2 default pair**, not the quiet numbers.

| design row (156.1) | status | default | remaining heavy arm | what closed it / reopen rule |
|---|---|---|---|---|
| 1 pre-state file budget | **closed** | 12,288 MB file-backed | none (no `fs6144`) | file-backed 218/212 MB of 12,288, 0 refused, 0 misses. Reopen if a later run shows file-backed >= 6,144 MB or `allocations refused the file > 0`, then run `fs6144` once (never `=0`) |
| 2 allocator trim | **open** | 5 s (small host) | `VICTORY_ALLOCATOR_TRIM=0` (`q156-hv-trim0-1`) | list retirement needs the long session; quiet pair showed no separation (15,179/15,150 vs 15,656/15,699 MB, inside spread). Run one arm; if it is clean and process commit is >= 880 MB lower (twice the 440 MB default-pair spread) with no gross frame regression, record the separation and run a second arm - and still record a change as owed to a longer-session check (120 s cannot speak for hours). Expected default justified if the arm is not lower |
| 3 upload pool | **open** | 128 MB (small host) | `VICTORY_UPLOAD_POOL_MB=0` (`q156-hv-up0-1`) | staging/upload churn fills in a populated world. Run one arm; keep unless clean and staging/commit are >= 880 MB lower with no gross frame regression (then a second arm before deciding); a removal in the arm ends the row ("window, not switch") |
| 4 buffer pool | **closed** | off (small host) | none (no `buf1`) | shared used 2,131/2,207 of 7,183 MB, physical after 4,055/9,843 MB, `allocators taken anew` 1,407+131 (heavy) - no shared-cap pressure. Reopen only if shared used >= 5,000 MB or physical after <= 2,000 MB |
| 5 read-only mapped cap | **closed** | 4,096 MB | none | 191 MB of 4,096, 0 refused, in both heavy runs. Reopen if live >= 1,024 MB or refusals appear, then run `mro2`; see 2.1 |
| 6 mapped-window cap | **closed** | 4,096 MB (this host) | none | live span 1,309/1,029 MB (quiet 1,365-1,485) and the same window population: the class is flat under load. Reopen if live span >= 2,512 MB with a matching window population: run `win0` once to bound the class, `win2g` only if the class is >= 2,048 MB; see 2.2 |
| 7 arena card cap | **closed** | 4,096 MB | none | 80 MB of 4,096, 0 MB shared, in both heavy runs. Reopen if on-card arena >= 512 MB or `in shared memory > 0`, then run `arena1g`; see 2.3 |
| 8 small-host classification | **closed** | taken as given | none | classification lines unchanged, shared budget 7,183 MB, RAM 15,662 MB, no shared-cap hit; record the branch in force. Reopen only if the heavy world contradicts the predicates (shared budget >= 10 GiB, RAM >= 24 GiB) or the shared cap is hit |

### 4.3 Read-out sheet: the exact figures to read (per run)

Take the **last** sampled line of each periodic line plus the **peak** of the 1 s commit line.
Layer lines are in `run-<name>.err.log` (the summary reads the err log: run-arm.ps1:60-75); the harness's
own summary holds the last 3 placement/frame samples, `world_reached`, `failure_lines`, `last_err_line`,
`mirror_alloc_tail` (run-arm.ps1:61-76).

| figure | line / where | what it means |
|---|---|---|
| world reached / failures | `summary-<name>.txt`: `world_reached=`, `failure_lines=` (run-arm.ps1:67 counts E_OUTOFMEMORY, out of memory, device removed, did not close) | validity gate |
| process commit (end + peak) | `memory now: committed C MB, the card's own U MB in use of a budget of B MB, the PC's shared with the card S MB in use` (host.rs:1329-1346) - `C` is `K32GetProcessMemoryInfo` PagefileUsage; take the last and the max | the row's process-commit figure |
| system commit / physical | `perfinfo-before/after-<name>.txt`: `commit_total_mb`, `commit_limit_mb`, `commit_peak_mb`, `physical_total_mb`, `physical_available_mb`, `system_cache_mb`, `kernel_paged_mb`, `kernel_nonpaged_mb` (perfinfo.ps1) | host pressure, before/after |
| placement ledger | `memory placement: ...` (residency.rs:830-836): class made-since-start totals; `copies whose GPU-visible side is system memory, alive N (X MB): <reason> MB`; `directly backed copies ...`; `DXGI local U/B MB, shared U/B MB`; `dense CPU sides ... file-backed F MB of 12288 MB offered (... file allocation ...; R allocations refused the file)`; `copies with no pre-state yet ...`; `pre-state pieces ... N pieces X MB in M copies, Z misses`; `read-only buffers mapped in card memory: L MB of CAP MB offered (R refused the card), W MB ... written`; `allocators taken anew L (lists) + P (preludes)` | class/shift evidence; **fallback reasons name the gate** |
| card live span | `host copies in the card's memory: N copies X MB, their bytes from before Y MB; per frame ...` (host.rs:16069-16085; = live_span_bytes, includes mapped windows + arena + title-buffer card sides, **not** mapped read-only) | live card side; mapped-window estimate |
| PC-side live / windows | `copies in the PC's memory ... alive: X MB, of them windows outside buffers: N windows Y MB for Z MB ever asked (P % of the asks; ...)` (host.rs:16101-16132) | live system side; window population |
| arena | `title memory by address: P pages (X MB) in A arenas (Y MB on the card of at most Z, W MB in shared memory), C copies in all; ...` (memory.rs:1137-1149) | on-card vs spilled; arm proof (`at most Z`); per-frame look/bring-up ms |
| card-pressure | `the texture queue's room: ... : room / no room, new textures wait` (host.rs:15850-15857); `first host textures admitted just over the room line ...` (15859-15866); `no card copy for a title buffer of K KiB: ...` (shadow.rs:2136-2148) | whether a cap's bytes are hurting the texture/copy room |
| frame | `summary`: `frame_lines=` last 3; format `N fps, X ms/frame (Y preparing: copies A ms B MB, textures ...; Z on the GPU; W copying back ...), D draws/frame, dropped ...` | frame cost; use the split, not fps alone |
| arm proof / environment | `memory separation: placement switches set: ...` (or `no placement switches set...`) (host.rs:1926-1957); classification lines `small shared GPU memory budget ...`, `card memory the CPU maps supported=...`, `card room for windows window_card_mb=...` | arm applied; environment unchanged |
| pre-state file | `mirror-alloc-<name>.csv` (`time,eof_mb,alloc_mb,path`, 3 s samples; run-arm.ps1:26-28) | file allocation growth for row 1 |
| removal | `at the removal: process committed ...` (host.rs:1542-1566), `relay: the device was lost before fence value N ... (0x887A0006)` | stop condition |

Quick extraction (read-only) once a run is finished:

```powershell
$n='q156-hv-base-2'; $e="C:\work\victory-test\run-$n.err.log"
Select-String -Path $e -Pattern 'memory now: committed' | Select-Object -Last 1
(Select-String -Path $e -Pattern 'memory now: committed (\d+) MB' -AllMatches | ForEach-Object { [int]$_.Matches[0].Groups[1].Value } | Measure-Object -Maximum).Maximum
Select-String -Path $e -Pattern 'host copies in the card.s memory:' | Select-Object -Last 1
Select-String -Path $e -Pattern "copies in the PC's memory .* alive:" | Select-Object -Last 1
Select-String -Path $e -Pattern 'title memory by address:' | Select-Object -Last 1
Select-String -Path $e -Pattern 'read-only buffers mapped in card memory:' | Select-Object -Last 1
Select-String -Path $e -Pattern 'the texture queue.s room:|no card copy for a title buffer' | Select-Object -Last 5
Select-String -Path $e -Pattern 'device removed|0x887A0006|at the removal|E_OUTOFMEMORY|did not close'
Get-Content "C:\work\victory-test\summary-$n.txt"
```

### 4.4 Stop rules (apply at every step)

- **S1 removal.** Any run that shows a device-removal line (`0x887A0006`, `device removed`, `at the
  removal:`) stops the pass: record the log, do not attribute the removal to a 156.1 switch (the class
  is pre-existing and this pass has n=1-2). Wait for the window to cool (the earlier blocks treated two
  removals within 15 min as a warm window; resume only after a clean default heavy run). Do not launch
  the next arm in the same window.
- **S2 failure / invalid run.** `failure_lines > 0` or `world_reached=False`: stop that arm and inspect.
  A loader stall with no failure line (the `q156-base-2` precedent) is repeated once; a second one stops
  the pass and records the heavy world as not reachable in this window.
- **S3 host edge.** If a run's last process commit >= 17,000 MB, or `physical_available_mb <= 1,500` after,
  or system `commit_total_mb >= 27,000` after, the run ended at the host's edge: record it, do not use it
  to keep a default (it is not a clean condition), let the host recover before the next launch. Reference:
  base-1 reached 16,104 MB process commit and 25,575 MB system commit after (its limit grew to 32,097 MB;
  base-2's limit was 29,486 MB and it ended at 13,610 MB). `commit_peak_mb` is a boot-wide high-water
  mark (41,167 MB before the quiet runs), not a per-run figure - do not use it as a threshold.
- **S4 dead frame sample.** If the last 3 frame lines are stalled (`< 5 fps`, near-0 draws/frame) the run's
  frame figures are not world figures: repeat once; two in a row -> record UNKNOWN for the row.
- **S5 one at a time.** No run starts while any `victory`/`game_scarlett_master` process is alive; no
  builds, no other agents' title runs, no heavy work during a run.
- **S6 no dangerous arms.** Never `VICTORY_PRE_STATE_FILE_MB=0` in the heavy world; `VICTORY_BUFFER_POOL=1`
  only under 4.2 row 4.

### 4.5 Decision rules

- **Noise band (heavy pair measured, 4.1a).** Run-to-run spread of the default pair: process commit
  440 MB, card live span 280 MB, PC alive 137 MB, DXGI local used 227 MB; frames 173.4 vs 85.4 ms (a 2x
  spread). Use `max(2 x default-pair spread, 512 MB)` for MB figures. **Frames cannot decide a row at
  n=1:** the default pair's last samples were 173.4 and 85.4 ms while earlier samples in the same runs were
  79.1-84.3 and 99.5-116.4 ms, so use them only as a gross-regression guard (total ms > 1.5x the default
  pair or a stalled sample), not a 10 % band; a row that turns on frames needs a same-window repeat of the
  alternative before the decision. Draws/frame within +/-20 % as the comparability check.
- **Keep by default.** A 156.1 row keeps its default unless the alternative arm moves a measured
  resource in the intended direction in the heavy world (and is not contradicted by its quiet pair), with
  no rise in removals/failure lines and no frame regression beyond the gross guard above. For the cap rows the
  additional precondition is that the cap **binds** (section 2 thresholds) - a cap that binds only
  geometrically has no measured justification to change.
- **Change needs two runs.** Any candidate change gets a second same-shape run of that alternative before
  the decision (the design rule is two runs per arm; the heavy pass otherwise runs one per arm). Record
  the numbers and keep the alternative's switch as the documented control (rollback).
- **Removals are not a metric here.** With 1-2 runs per arm the pass cannot compare removal rates; a
  removal is S1. The final A/B and failure counting are a separate later step (design 5096, 5134).
- **Attribution.** A delta counts only if the run's `memory separation: placement switches set:` line
  proves the arm and the environment lines match the default pair; otherwise mark the run invalid.

### 4.6 Recording, and what this pass does not do

- Record, per row, the run name(s), the arm proof line, the figures from 4.3, the decision
  (keep/change), and the reason; append to `docs/pc-native-memory.md` section 156.1 (one paragraph after
  5134), the worklist ledger (`docs/engineering-worklist.md`, after line 1005), and the handoff round
  addendum. The lead commits; this audit makes no repository write except this file.
- Say "review environment" (the six switches of note 6) rather than "stock defaults"; a stock-shape
  confirmation is a later item.
- Not in this pass: 156.2 (superseded-idle target-copy eviction), the final A/B and failure counting, the
  descriptor-heap/non-record capture, the old-S4.2-vs-fixed hot-window retry (owed/opportunistic), GDKX.
- If a cap row has no heavy binding evidence, its record is "does not bind in the populated world" with
  the figures - that is a complete result, not a gap.

## 5. File:line index used in this audit (code read at `3c2ebdf`; file finished at `36f6b44`)

- `crates/victory-gpu/src/shadow.rs`: 660-662 read-only counters; 664-671 `mapped_readonly_on`;
  673-678 `mapped_readonly_most`; 680-702 `mapped_readonly_for`; 704-713 `mapped_readonly_line`;
  10365-10377 read-only call site; 2337-2368 `window_mapped_most`; 2371-2395 `WINDOW_MAPPED_BYTES`/
  `window_mapped_for`; 11076-11106 `made_window` order; 2164-2219 `window_card_most`/
  `default_window_card_mb`; 2263-2294 `window_admission`; 2296-2319 arena counters/`arena_card_most`/
  `arena_bytes`; 10834-10896 `by_address`; 10898-10941 `by_address_one`; 2023-2044 `live_span_bytes`/
  `card_stats`; 10666-10704 `window_stats`; 1620-1623 `cards`; 1788/2098/2152 card-room tests;
  5694-5713 `wc_mapped_for`; 6335-6344 `Shadow::drop`; 2136-2148 "no card copy" line; 786-815
  `arena_one`.
- `crates/victory-gpu/src/residency.rs`: 226-243 `shared_is_small`/`small_budget`; 285-297
  `small_host_ram`; 465-466/522-527 `MADE_BY_CLASS` (cumulative); 529-547 `Fallback`; 727-837
  `placement_text` (`mapped_readonly` at 820, format at 830-836).
- `crates/victory-gpu/src/host.rs`: 1329-1346 `memory_now`; 1542-1566 removal context; 15850-15866
  texture-room and first-upload lines; 16069-16085 card live-span line; 16086-16132 PC-memory/window line;
  17522-17558 `video_memory`; 17713-17741 `mapped_card_memory`; 17746+ `mapped_card_buffer`;
  1926-1997 `say_separation_switches`.
- `crates/victory-gpu/src/memory.rs`: 1118-1185 arena report (arena bytes at 1127, format 1137-1149).
- Harness (`C:\work\victory-test`, read-only): `run-arm.ps1` 2-7 params, 10-12 exe/dump/home, 19 args,
  25-28 watcher/sampler, 31-39 world loop, 54-76 summary; `perfinfo.ps1` output fields;
  `mirror-alloc.ps1` csv header.
- Docs: `docs/pc-native-memory.md` 5080-5112 (156.1 plan/table/method), 5124-5134 (rows 1-7 and the
  heavy-world hand-off), 5135 (heavy baseline, round 152); `docs/engineering-worklist.md` 996-1005;
  `docs/pc-native-memory-handoff.md` 2453, 2466-2473; `docs/memory-separation-window-budget.md` 12-14,
  38-42, 50 (stale default).
- Run artefacts re-read (EXPERIMENTALLY-VERIFIED): `summary-q156-base-1/3.txt`, `-mro2-1`, `-win0-1`,
  `-arena1g-1`; `run-q156-base-1/3.err.log`, `-mro2-1`, `-win0-1`, `-arena1g-1`,
  `run-q156-up0-2.err.log` (removal-line format); `perfinfo-before-q156-base-3.txt`;
  `auto-enter-q156-base-3.log`; heavy baseline `summary-q156-hv-base-1/2.txt`,
  `run-q156-hv-base-1/2.err.log`, `perfinfo-before/after-q156-hv-base-1/2.txt` (figures in 4.1a).
