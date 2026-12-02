# 156.2 superseded-target-copy eviction: implementation-ready design

Read-only analysis, 2026-12-02. Working tree C:\work\victory, branch feat/pc-native-memory, HEAD 5b63119 (clean), code read at that HEAD. No build, no title run, no commit, no write outside this file; C:\work\victory-test and E:\ untouched. Evidence labels: **DOCUMENT-SUPPORTED** (design/handoff record), **SOURCE-CONFIRMED** (code read at 5b63119), **EXPERIMENTALLY-VERIFIED** (run artefacts read under C:\work\victory-test), **INFERRED** (conclusion from those, not itself measured), **UNKNOWN**.

Design reference: docs/pc-native-memory.md section 156.2 (5092-5122: audit 5113-5117, second pass 5120, predicate proposal 5122). Related: docs/research/resource-retention.md (the resource_retention example's release/reuse/hold arms and requested-live-bytes checkpoints - the repo's retention-probe pattern, not a title-run instrument and with no title numbers; cited only for the A/B arm naming in 6.3).

---

## 0. TL;DR for the lead

- **What is evicted.** A host **target copy** - a host texture of a title texture the host renders to or writes (`!fills`, resource.rs::fills 1774-1782; hosted sets host.filled = fills(&r.desc) at 1977) - whose title address has a **newer live target** (`superseded`, resource.rs:3861-3869 over `TARGETS_AT` 1601-1607/4545-4549/4575-4581), that **nothing holds** (no list Arc, no descriptor-slot COM reference; host.rs::references 1272-1287; descriptor/host.rs::kept 206-214), that has been **idle for N ms and 4 frames**, and that is **not the newest target at its address**. The resource stays; only its host copy goes, exactly as `release_superseded_copy` (resource.rs:4819-4863) already does for a new placed description.
- **The measured population is small and currently in active use.** In the diagnostics build's world runs the census shows **702-745 target copies / 650-662 MB**, of which **15-22 copies / 54-66 MB are superseded**, **0 placed, 0 unmapped, and 0 "not used for 30 s and held by no list and no slot"** (EXPERIMENTALLY-VERIFIED, 1.4). So the proposed predicate's idle clause, at its natural 30 s starting point, has **no measured candidate today**: the superseded copies are all used or held within 30 s. A 1 s probe arm is therefore the first A/B step, not an afterthought.
- **What to implement (all switch-off by default).** One parse helper `superseded_idle_ms()`, one pure predicate `superseded_copy_candidate`, one self-contained pass `let_go_superseded(ms)` called from `let_go_idle` after the texture-table lock is dropped (resource.rs:3279), one release helper modelled on `release_superseded_copy` plus the twin, one report line, one switch-list entry, and three deterministic tests. No slot machinery is added: the existing flip/gone seam is what drops a slot's reference, and the predicate's `references == 1` guard is the proof it dropped (4.7). Active slot neutralisation for target copies is **rejected** (4.8).
- **Predicted outcome (INFERRED).** Released bytes per run are bounded by the measured superseded field: 1-66 MB, below the heavy pair's 440 MB commit spread and the 512 MB decision band. If Stage 1 finds candidates the mechanism can be validated but a memory claim cannot be made on this title; if it finds none the switch stays 0 and the section closes with "no evictable population on this title", as VICTORY_SLOT_EVICT did (design 2546/2556-2558).

---

## 1. The class being evicted, and the evidence that it exists

### 1.1 The object (SOURCE-CONFIRMED)

- A title texture is a **target** when it is not filled from title memory: `fills` false = the host renders to or writes it (target/depth/UAV flag bits, resource.rs:1774-1782). The doc there says: *"Its host copy can be made again from that memory; any other texture's contents exist on the host alone."* The distinction is set per copy in `hosted` (`r.host.filled = fills(&r.desc)`, 1977).
- The per-address map of targets: `TARGETS_AT: BTreeMap<u64 address, usize resource>` (1601-1607), inserted when a non-buffer `!fills` texture is created (4545-4549) and removed in `Resource::drop` only if this resource is the newest there (4575-4582). `TARGET_TEXTURES` counts made/released targets (1561-1567, 4545/4576).
- The census: `targets_census` (3790-3859) counts, over every live texture with a host copy, target copies (`!host.filled`, fields 0/1), title memory not mapped now (2/3), idle 30 s and 60 frames with `Arc::strong_count(host)==1 && references(&host.texture)==1` (4/5), both (6/7), copies of filled textures the host copied into (8/9), placed (10/11), **superseded** (12/13), never-mapped (14/15). Printed by `copystat::log_memory` (copystat.rs:1137-1157), called from `Host::frame`'s report block (host.rs:16357-16368) - i.e. only in `--features diagnostics` builds.
- `superseded(newest, at, address)` (3861-3869): `newest.get(&address).is_some_and(|&n| n != at)` - "the title made another target at the same memory after it; its host copy then holds what the title no longer draws to there." The address is title memory, shared by both resources by construction.

### 1.2 What releases them today (SOURCE-CONFIRMED)

| path | what it releases | why it does not cover 156.2 |
|---|---|---|
| `resource::release_superseded_copy` (4819-4863), called only from `texture_at`'s new-description event (5100-5136) | host copy of an older description at a **placed** address when the title places a **new description** there; guards: placed, !host_wrote, try_lock, Arc::strong_count==1, references==1, unstage/wanted/gone/used, KINDS[2]/[3], host::retire | fires only on a **placed description** event, not when a newer **target** is created at the address; the measured superseded targets are **0 placed** (1.4) |
| `let_go_idle`'s "dead RT" block (3225-3274) | placed target copies whose title memory is **unmapped**, idle 30 s/60 frames | requires placed and `!committed(data,1)`, i.e. unmapped; the measured targets are **0 unmapped** |
| `let_go_idle` main loop (3127-3224) and `slot_evict` (3513-3670) | **fills** copies only (!fills skipped at 3140 / 3576) | by construction not targets (target bytes are not in title memory) |
| `Resource::drop` (4566-4620, made retired 4607-4614) | the copy when the title releases the resource | the title makes about 1,198 targets and releases 8-12 (1.4): it keeps holding them - exactly the `TARGET_TEXTURES` comment's case (1561-1564) |

Today **no path releases a mapped, idle, superseded target copy while its resource is still alive**. That is the 156.2 gap.

### 1.3 Why the class is safe in principle (DOCUMENT-SUPPORTED + SOURCE-CONFIRMED)

The superseding event means title memory at that address is the **newer** target's memory; the console reads the old resource's address as that same memory. The old host copy's rendered bytes are therefore **stale by construction** - not what a console-correct consumer would read there. The proposal at design 5122 records the acceptance: *"the existing sweep re-creates a host copy and re-uploads on the next use, and the released bytes are exactly the card-room cache the census's superseded field measures."* Note the re-make path for a target does **not** upload title bytes (`hosted` only fills when `fills`, and `filled=false`; 1977): a remade target starts empty unless `alias_rt` re-aliases the title pages (4273-4295). That is the one real cost and the main risk (R2 in 7).

The strongest precedent is in-tree and on by default: `release_superseded_copy` performs the same release for placed addresses with the same holder guards and has shipped since design section 60 (`VICTORY_TEXTURE_SUPERSEDE` defaults on, 4812-4817; decision table design 2533: "6-8 thousand fewer live host textures, 0.7-1.2 GB less host private"). EXPERIMENTALLY-VERIFIED in a heavy world run: `run-q156-hv-base-1.err.log` logs "placed host copies released when a new texture took their address 1442 of 1791 found (136 MB ...)" (earlier samples 1,440/1,788 and 131 MB). It has not been exercised for the target-copy case in this title because the measured superseded targets are not placed (1.4).

### 1.4 Measured population (EXPERIMENTALLY-VERIFIED, diagnostics-build world runs)

Artefacts: C:\work\victory-test\run-res{2-6,6-5,9-1,10-1,10-2}.err.log, summary-res*.txt (world_reached=True, failure_lines=0). Last `copystat` census line of each run (the line described at 1137-1157):

| run | target copies all | superseded | unmapped | idle 30 s & unheld | placed | title targets made/released |
|---|---|---|---|---|---|---|
| res9-1 | 745 / 661 MB | **17 / 60 MB** | 0 / 0 | **0 / 0** | 0 / 0 | 1198 / 10 |
| res10-1 | 734 / 650 MB | **17 / 56 MB** | 0 / 0 | **0 / 0** | 0 / 0 | 1200 / 11 |
| res2-6 | 744 / 662 MB | **15 / 54 MB** | 0 / 0 | **0 / 0** | 0 / 0 | 1200 / 10 |
| res6-5 | 702 / 651 MB | **22 / 66 MB** | 0 / 0 | **0 / 0** | 0 / 0 | 1198 / 9 |
| res10-2 (39 snapshots) | 656 / 558 MB | 6 / 6 MB | 0 / 0 | 0 / 0 | 0 / 0 | 1198 / 12 |

Reading (INFERRED from the table): (a) the class exists but is 1-2 % of the target bytes and under 0.1 % of the run's 15-16 GB commit; (b) **no** target copy - superseded or not - was both unused 30 s and unheld in any sample, so today's superseded copies are all being used or listed/slotted within 30 s; the superseded-idle-unheld intersection at 30 s is therefore likely empty and is **UNKNOWN** at 1 s (this is what Stage 1 measures); (c) the old "17.7 thousand held copies" figure (design 2490-2494, 2556) measures every live host texture (`texture_copy_census`, 4049-4082), not this target subpopulation - 156.2 will not move that figure by more than the released target bytes.

---

## 2. The predicate (exact)

For each `at` in the live texture table (resource.rs:1569-1578) with `r = &*(at as *const Resource)` under the table lock, and a **snapshot** `newest` of `TARGETS_AT` taken **before** the table lock (the census lock-order rule, 3808-3810):

| # | clause | code | why it is safe |
|---|---|---|---|
| C1 | **not a fills copy** | `!fills(&r.desc)` (1774-1782); equivalently `!host.filled` (1977) | target contents live on the host alone; the fills sweep's policy (VICTORY_TEXTURE_OLD_MS, untouched) must not be mixed in |
| C2 | **has a host copy** | `r.host.made` is `Some` (read under its lock) | nothing to release otherwise |
| C3 | **superseded at its title address** | `superseded(&newest, at, r.data() as u64)` (3861-3869) | a newer target exists at that title memory; the old copy's bytes are not what the address holds (1.3) |
| C4 | **not the card's current target** | the same lookup **requires an entry**: `newest.get(&address) == Some(&other)` with other != at; if there is **no** entry, do not evict | encodable as one check = C3; stated separately in the proposal (5122) because it also means "the newer target is still in the table". If the newest target has been dropped (entry removed, 4575-4582) the address has no current target and this copy is not superseded - skip |
| C5 | **idle for N ms and 4 frames** | `used != 0 && crate::host::long_ago(used, ms, IDLE_FRAMES)` (host.rs:696-704; IDLE_FRAMES = 4, resource.rs:2978) | the sweep's own idle notion (3140; census 3836-3838); protects a thread that took a view this instant and has not recorded its use (2969-2972) |
| C6 | **no list holds it** | `Arc::strong_count(host) == 1` (as 3167-3170, 3589-3590) | lists hold the copy's Arc while they name it (host_copy 4158-4165; comment 2959-2960) |
| C7 | **no descriptor slot keeps it** | `crate::host::references(&host.texture) == 1` (host.rs:1272-1287; fields/comments descriptor/host.rs:206-214; keep 4993-5012) | a slot that views it holds a COM reference; the census uses exactly this test (3837-3838); the slot-side machinery that drops such a reference is texture_slot_flip/texture_slot_gone (4.7) |
| C8 | **the host did not write it** | `!crate::texture::host_wrote(at)` (texture.rs:991-1000) | a copy the host filled by copy/resolve has host-only bytes that title memory cannot re-make; same guard as release_superseded_copy (4838) and let_go_idle (3140) |
| C9 | **still has the only owner** | the resource must still be in the table when the release runs (the table lock is held for the scan; Drop removes it first, 4569-4574) | no dangling r; same SAFETY as every sweep loop |

Pure, testable form (place near `streamed_out_candidate`, 3714-3722, for the same reason - it is unit-tested without a device at 6891-6901):

~~~rust
/// One candidate of `let_go_superseded`: a superseded target copy, nothing holding it,
/// idle, and not written by the host. Every clause has its row in the design.
#[cfg(any(windows, test))]
fn superseded_copy_candidate(
    superseded: bool,   // C3+C4: TARGETS_AT holds another (live) target at this address
    fills: bool,        // C1 false means a target copy
    used: u64,          // r.host.used
    idle: bool,         // C5: long_ago(used, ms, IDLE_FRAMES)
    host_wrote: bool,   // C8
    listed: bool,       // C6: Arc::strong_count(host) != 1
    viewed: bool,       // C7: host::references(&host.texture) != 1
) -> bool {
    superseded && !fills && used != 0 && idle && !host_wrote && !listed && !viewed
}
~~~

**Why C3+C4 are one lookup.** `superseded()` already returns false when the address has no entry or the newest is this resource (3861-3869); the design text states "not the card's current target" separately because it is the clause that also proves the *successor* is still registered. Do not weaken it to `!newest_is_self`: that would evict a copy at an address whose newer target has already been dropped and whose table entry is gone (4575-4582).

**Accepted risk (bounded, measured, pre-registered).** If the title later draws to the old superseded target again, the re-made copy starts without the old rendered bytes (targets are not uploaded; alias_rt may restore title-page aliasing, 4273-4295). That is the cost the 5122 proposal names ("a title that still draws to an old superseded object pays one re-create/re-upload"). The predicate cannot prove the future; Stage 2 measures it (frame line, screenshot, removals/faults, 6.4-6.6). If that risk is unacceptable the switch simply stays 0.

---

## 3. The switch: VICTORY_TEXTURE_SUPERSEDED_MS

- **Name**: VICTORY_TEXTURE_SUPERSEDED_MS (not VICTORY_TEXTURE_SUPERSEDE, which is the placed-address description release, 4812-4817; not VICTORY_TEXTURE_OLD_MS, which is the fills-copy age under host pressure, 2919-2932).
- **Values**: 0 = off, the control; unset/unparsable = off; N > 0 = release a superseded target copy idle for N ms (and 4 frames). This is a new toggle and the landing default is **off** (the 5122 plan: "off first, then the light default after a heavy-world A/B"). Do not add a host-measured default in the implementation commit; a later default decision is a separate record.
- **Read and cache**: one accessor in resource.rs, cached in a `OnceLock` like every other switch (e.g. sweep_unmapped_on 3705-3712, release_placed_resources 4804-4810), read at first `let_go_idle` and never re-read (a mid-run env change does nothing - document it):

~~~rust
/// `VICTORY_TEXTURE_SUPERSEDED_MS`: a superseded target copy (design 156.2) may go when
/// nothing has used it for this many ms and IDLE_FRAMES frames. 0/unset: off (the control).
#[cfg(any(windows, test))]
fn superseded_idle_ms_of(value: Option<&str>) -> Option<u64> {
    value.and_then(|v| v.trim().parse::<u64>().ok()).filter(|&ms| ms > 0)
}
#[cfg(windows)]
fn superseded_idle_ms() -> Option<u64> {
    static MS: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *MS.get_or_init(|| superseded_idle_ms_of(std::env::var("VICTORY_TEXTURE_SUPERSEDED_MS").ok().as_deref()))
}
~~~

- **Precedence / relations** (SOURCE-CONFIRMED): `VICTORY_TEXTURE_SWEEP=0` returns from let_go_idle before anything (2980-2983) and therefore disables this too; `VICTORY_SWEEP=0` (host.rs:1297) stops the caller `sweep()` altogether (1293-1327); flush (FLUSH_ASKED, 2979/3006-3009) does **not** force this class in v1 (keep the two behaviours separable).
- **Arm proof**: add "VICTORY_TEXTURE_SUPERSEDED_MS" to `say_separation_switches`'s NAMED list (host.rs:1926-1957, list 1930-1948) so every run's log says `memory separation: placement switches set: VICTORY_TEXTURE_SUPERSEDED_MS=...` - the heavy-pass attribution rule (heavy-world-pass.md 4.5). The new report line (4.4) also names the value.

---

## 4. Seams to change (file:symbol:line)

### 4.1 The switch and predicate (new code in crates/victory-gpu/src/resource.rs)

| seam | where | what |
|---|---|---|
| S1 `superseded_idle_ms_of` / `superseded_idle_ms` | new, next to `sweep_unmapped_on` (3705-3712) | section 3 |
| S2 `superseded_copy_candidate` | new, next to `streamed_out_candidate` (3714-3722) | section 2 |
| S3 counters | new, next to `STREAMED_OUT` (3690-3693) / `KINDS` (1553-1559) | `SUPERSEDED: [AtomicU64; 8]` = scans, scan_us, superseded-seen, released, released_bytes, held, not_idle, excluded |

### 4.2 The pass: `let_go_superseded(ms) -> (u64, u64)` (new, after let_go_idle, before idle_sweep_policy at 3328)

Self-contained so the existing sweep is untouched; it takes its own locks in the documented order and is a no-op unless the switch is on:

1. cadence: at most once per 5 s, the dead-RT pattern (static NEXT, compare-exchange, resource.rs:3227-3232); a candidate is released up to 5 s late, irrelevant for N >= 1000;
2. `let newest = TARGETS_AT.lock()...clone();` **before** the texture lock - the census rule ("the two are never held together", 3808-3810);
3. `let all = textures();` - hold it for the whole scan (SAFETY as in let_go_idle, 3135-3137);
4. for each `at`: `r`; `if !superseded(...) continue; if fills(&r.desc) continue; if host_wrote(at) continue;`; `let used = r.host.used.load(Relaxed); if used == 0 { continue }`; `let Ok(mut made) = r.host.made.try_lock() else { continue }` (never block: we hold the texture table, and a thread making a slot takes that table under the slot's lock - the documented deadlock, descriptor/host.rs:4257-4263); `let Some((host, _)) = made.as_ref() else { continue }`; then C5/C6/C7/C8 with the pure predicate; re-check `used`/`long_ago` under the lock (the sweep's own pattern, 3167-3171);
5. release (order copied from release_superseded_copy 4848-4862 and dead_rts 3254-3268): `crate::texture::unstage(at as This); r.host.wanted.store(u32::MAX); r.host.gone.store(true); r.host.used.store(0); let taken = made.take(); drop(made);` then `KINDS[2].fetch_add(1); KINDS[3].fetch_add(host.bytes);` own counters (bytes **including the twin**, matching the census: host.bytes + twin.colour.bytes, 3823), `crate::host::retire(host);` and `retire(twin)` if present (release_superseded_copy ignores the twin; do not copy that omission - dead_rts retires both);
6. return (released, bytes) for the trail line (`host::trail`, 1484-1496), as the sweep does for its own releases (3317-3325).

### 4.3 Call site: `resource::let_go_idle` (2976-3326)

After the texture-table lock is dropped (line 3279, `drop(all);`) and before the limited-sweep stats (3280-3288):

~~~rust
drop(all);
if let Some(ms) = superseded_idle_ms() {
    let _ = let_go_superseded(ms);
}
~~~

No other change to let_go_idle: its policy inputs (2995-3033), fills loops, dead-RT sweep, slot_evict and flush path are untouched, so with the switch unset the function is byte-behaviour-identical (the 999-test suite's default shape).

### 4.4 Report line (every build, including the shipping release)

- New `pub(crate) fn superseded_line()` in resource.rs, modelled on slot_evict_line (3379-3389): swap the counters per interval; print only when the switch is on (`superseded_idle_ms()`), with the value, so the treatment arm and the candidate/release counts are in the normal-build log:
  `superseded target copies (VICTORY_TEXTURE_SUPERSEDED_MS={ms}): {released} of {seen} let go ({mb} MB; {held} held by a slot or a list, {not_idle} not idle for {ms} ms, {excluded} not this class); {scans} scans {us} ms`
- Call it from `Host::frame`'s report block next to `crate::resource::slot_evict_line();` (host.rs:15700). Do **not** extend targets_census: the 16-field census stays the independent before/after measure (that is also how the A/B reads it in diagnostics builds; 6.4).

### 4.5 Arm proof and tests

- host.rs::say_separation_switches NAMED list (1930-1948): add "VICTORY_TEXTURE_SUPERSEDED_MS".
- Tests: resource.rs `mod tests` (5365), section 5. No other files; in particular no change to descriptor/host.rs (4.7/4.8), host::sweep (1293-1327) or host::retire (1354-1370), which already give the pass its at-rest timing and deferred drop.

### 4.6 What gives the pass its "nothing is flying" guarantee (SOURCE-CONFIRMED)

`resource::let_go_idle` is called from `host::sweep` (host.rs:1326), itself called before a submission only when nothing is behind (host.rs:10153-10185: *"what the sweep lets go of is named by no list, and nothing runs now"*). A list that still names a copy holds an Arc (C6), and host::retire keeps the object alive past any submission still running (1354-1370). The pass therefore inherits both guarantees; it must not be called from a recording thread or a draw path.

### 4.7 The slot question: retarget/neutralise via the existing seam - and why v1 adds none

- The copy cannot go while a slot shows it: `HostHeap::kept` holds a COM reference per slot (descriptor/host.rs:206-214, keep 4993-5012); C7 is the check.
- The existing transitions already retarget/neutralise a slot and drop that reference:
  - **flip** (the normal supersede path): when the title's record at the slot changes, `texture_slot_flip` (3884-3890) / `flip` (3972-4008) queues the slot and `texture_slots_flip` (4140-4227) remakes it from the new view after the upload has run (make+keep 4193-4201); keep retires the old resource, dropping the old copy's COM reference (5005-5011). After that the next sweep sees `references == 1` and can release.
  - **gone**: `texture_slot_gone` (3823-3868) unmakes a slot whose memory is unmapped for AWAY_MS (3,000 ms; unmake 4285-4307 / unmake_neutral 4309-4332), and `texture_slots_remapped` (3501-3519) re-queues it when memory returns. **This seam never fires for this class**: it requires unmapped memory, and the measured target copies are all mapped (1.4).
- Therefore **v1 adds no slot transition**: the pass waits for the flip/gone seam to drop the reference (C7) and releases only then. The idle N window is the evidence that the reference drop is not a transient (a slot re-queued by texture_slots_remapped re-makes the copy and stamps it a use).
- If a candidate is found in Stage 1 that is pinned by a slot, count it (`held`) and leave it. Do not force it: see 4.8.

### 4.8 Rejected variant: active slot neutralisation for target copies

The `texture_slot_evicted` (descriptor/host.rs:4250-4274) + `descriptor::evictable_slots`/`evict_slots` (descriptor.rs:1985-2080) + `make_waiting` (descriptor.rs:1920-1963) machinery exists exactly to let slot_evict take a copy a slot shows (resource.rs:3487-3670, fills-only at 3576). Reusing it for targets would unmake a slot that the title's record still binds; when a later draw reads it through a table the copy is re-made with **no title-memory source** (targets are not uploaded; filled=false), so the shader reads a fresh/empty copy where the console would read the newer target's memory. slot_evict's own safety analysis (table stamps, sampled marks; 3487-3511) has no target-copy analogue. **Do not implement it.** If Stage 1 shows the whole superseded class is slot-pinned, the correct outcome is "not evictable on this title; switch stays off".

---

## 5. Deterministic tests

Module: crates/victory-gpu/src/resource.rs `mod tests` (5365). Precedents: `streamed_out_candidates_are_idle_placed_filled_copies` (6891-6901) and `a_target_with_a_newer_one_at_its_memory_is_superseded` (7399-7433).

| test | fixture | fails before / passes after |
|---|---|---|
| **T1** `superseded_candidates_are_old_idle_unheld_target_copies` | pure `superseded_copy_candidate` calls only, modelled on 6891-6901 | before: predicate absent (compile); with any one clause removed (mutation check: delete one `&&` term) it fails; after: passes. Cases: all-true candidate; each of superseded=false, fills=true, used=0, idle=false, host_wrote=true, listed=true, viewed=true false |
| **T2** `the_superseded_switch_reads_zero_as_off` | pure `superseded_idle_ms_of` | before: helper absent; after: None->None, "0"->None, ""->None, "abc"->None, " 30000 "->Some(30000), "1000"->Some(1000) |
| **T3** `a_superseded_target_copy_is_released_only_when_old_idle_and_unheld` (device test; skip when `crate::host::host()` is None, like 7406) | `ResourceDesc { flags: 4, ..texture(4,4,28,1) }` (UAV -> !fills), `create_committed` -> older, `create_at_address` at `resource(older).data()` -> newer (the 7403 fixture); `host_copy(older)` makes the copy (4160); age it by storing an old `crate::host::moment()` into `resource(older).host.used` (module-private field, reachable from the test); call the release helper directly | before: helper absent (compile); after: (a) old+idle+unheld+superseded -> released once, host.made None, gone true, used 0; (b) fresh used -> not released; (c) the **newest** target (newer, even aged) -> not released; (d) hold an extra Arc (host_copy(older) kept in a local) -> not released; (e) hold an extra COM reference (made_copy(older).unwrap().texture.clone()) -> not released; release both resources at the end. Assert per-resource state only - never the global counters (tests run in parallel) |
| **T4** regression pin `a_target_with_a_newer_one_at_its_memory_is_superseded` (7399-7433) | existing | must keep passing: superseded() semantics unchanged |
| **T5** suite | `cargo test -p victory-gpu --lib` | switch unset -> the pass returns at once, no behavioural change; expect the documented baseline 999/0/59 (+3 new) and the known load flake host::card_steps::tests::places_written_after_sending_are_learned (design 5178) |

The lead's build/test cycle owns running these (no cargo in this session).

---

## 6. Heavy-world A/B plan

### 6.1 Binaries and arm proof

- The census line exists only in diagnostics builds (host.rs:16357; copystat.rs:1137-1157). Build **one** diagnostics release and use it for **both** arms so the environment is identical: `cargo build --release -p victory --features diagnostics` -> record Length + sha256 (the heavy-pass rule), copy to C:\work\victory-test\victory-diag-superseded.exe, then place/swap it into target\release\victory.exe and hash-verify before every run (run-arm.ps1 records `exe_sha256=` itself now, run-arm.ps1:22-25/69).
- Arm proof is automatic in the log: `memory separation: placement switches set: ... VICTORY_TEXTURE_SUPERSEDED_MS=...` (4.5) and the new line (4.4). Runs without the proof line are invalid for attribution.
- A normal (non-diagnostics) release containing the same code is built as the shipping artefact; it is only needed for the Stage 3 confirmation (6.3).

### 6.2 Run shape (fixed for every run; copied from heavy-world-pass.md 4.1)

`C:\work\victory-test\run-arm.ps1 -Name <run> -GameplaySeconds 120 -MaxSeconds 600`; same shell/environment as the quiet/heavy passes, one run at a time, pre-flight `Get-Process victory,game_scarlett_master` empty; no builds or other heavy work during a run; never VICTORY_PRE_STATE_FILE_MB=0 in the heavy world (heavy-world-pass.md S6).

### 6.3 Arms and stages

`-ExtraSet @('VICTORY_TEXTURE_SUPERSEDED_MS=<ms>')`; control is an explicit =0 (the documented control, 5122).

- **Stage 1 - candidate discovery (3 runs, about 15 min).** The step the proposal's 30 s start does not settle, and the measured idle=0 figure says it is decision-critical.
  1. `q156-sup-ctl-1` = 0 (same-window baseline; proves shape and census environment);
  2. `q156-sup-p1-1` = 1000 (probe: is anything superseded ever idle 1 s?);
  3. `q156-sup-p30-1` = 30000 (the proposal's starting point; its census counterpart is field 4/5).
  Read: new line (seen, released, held, not_idle), census fields, frame/memory/removal lines (6.4).
  - If released = 0 in both treatment runs: **close 156.2** - either no superseded candidates at 1 s (seen=0) or all held (held>0, i.e. the slot-held class of 4.8). Record the figures, keep the switch 0 as the documented control; no Stage 2. (This is the likely outcome: INFERRED from 1.4.)
- **Stage 2 - decision block (4 runs, about 20 min), only if Stage 1 releases something.** Interleaved in one window, control/treatment/treatment/control: `q156-sup-ctl-2`, `q156-sup-n-1` (N chosen from Stage 1: the largest N that released, >= 1000), `q156-sup-n-2`, `q156-sup-ctl-3`. This gives three control and three treatment runs (ctl-1 counts) and lets a window step be seen.
- **Stage 3 - shipping-build confirmation (2 runs), only if Stage 2's released bytes are >= 512 MB or any measured resource moved beyond the noise band (6.6):** rebuild the normal release with the switch, `q156-sup-conf-ctl-1` / `q156-sup-conf-n-1`. Given the measured 1-66 MB bound this stage is expected **not** to trigger.

Naming is free (`q156-sup-*`); keep the scheme.

### 6.4 What to read per run (exact lines/patterns)

| metric | line / artefact |
|---|---|
| **targets_census** | diagnostics build: run-<n>.err.log line `host copies the sweep never lets go:` (copystat.rs:1137-1157). Fields: all target copies + MB (targets[0]/[1]), **superseded + MB** ([12]/[13], the before/after figure of 5122), unmapped ([2]/[3]), idle 30 s + unheld ([4]/[5], the census counterpart of the 30 s arm), both ([6]/[7]), placed ([10]/[11]), never-mapped ([14]/[15]), and `title textures the host renders to ... made/released` at the end of the line |
| **the new switch line** | `superseded target copies (VICTORY_TEXTURE_SUPERSEDED_MS=...): ...` (4.4) - seen/released/held/not_idle per 5 s report; the primary mechanism evidence in every build |
| host ledger now | host.rs:16169-16208: `host textures alive N (X MB ...)` (should fall by the released count), `of the live ones the sweep could take {} ({} MB) and something holds {}` (texture_copy_census 4049-4082), `placed host copies released when a new texture took their address ...` (existing supersede counters) |
| card live span / PC side | `host copies in the card's memory: N copies X MB ...`; `copies in the PC's memory ... alive: X MB ...` (heavy-pass 4.3) |
| placement | `memory placement: ...` (residency.rs:830-836 per heavy-pass 4.3): DXGI local used/budget, shared used/budget, mapped classes (should not move), `copies whose GPU-visible side is system memory, alive`, room refusals |
| frame line | summary `frame_lines=` last 3 + `fps, ... ms/frame (Y preparing: copies A ms B MB, textures T ms U MB; Z on the GPU; W copying back ...)`: **copies ms/MB, textures ms/MB, preparing total, GPU ms, copying back** - the cost of a re-made target copy appears here |
| process memory | `memory now: committed C MB, the card's own U MB in use of a budget of B MB, the PC's shared with card S MB` (host.rs:1332-1346): last and max **in-run**; perfinfo-before/end/postkill are system-wide (design 5158/5178) - do not use after/postkill for arm memory |
| removal / validity | summary `world_reached=`, `failure_lines=`, `exe_sha256=`; grep `device removed`, `0x887A0006`, `at the removal`, `E_OUTOFMEMORY`, `did not close` |
| visual | `shot-<run>.png` (harness saves automatically) - compare control vs treatment for missing/black geometry (the re-made-empty-copy risk, R2 in 7) |

### 6.5 Stop rules (inherit heavy-world-pass.md 4.4 S1-S6, plus)

- **S1 removal**, **S2 invalid/failure**, **S3 host edge**, **S4 dead frame sample**, **S5 one-at-a-time**, **S6 no dangerous arms** unchanged (heavy-world-pass.md 4.4). Any removal stops the block; no attribution to the switch at n=1-3; wait for a clean default heavy run before resuming.
- **S7 no candidate twice.** If both Stage-1 treatment runs report released=0 (or both Stage-2 treatment runs do), stop; record "no evictable population / held by slots" and keep the switch 0. Do not spend more runs on a candidate the predicate cannot take.
- **S8 cost.** If a treatment run is clean but its last three frame lines are stalled or its copies+textures ms exceeds 1.5x its paired control, repeat that arm once; two in a row -> stop, record UNKNOWN for the frame row.
- **S9 window balance.** Interleave control/treatment in the same window; a removal in either arm ends the window (no "keep" decision from it).

### 6.6 Decision rules

Keep VICTORY_TEXTURE_SUPERSEDED_MS **off** unless **all** of:
1. Stage 1/2 treatment runs release > 0 copies in at least two runs (mechanism fires);
2. the treatment runs' census superseded field is lower than the same-window control's (the class was the target of the release); the field is a live snapshot, so require a consistent direction across each arm's samples, not a single number;
3. no new removal line, failure line, or screenshot difference (R2 in 7);
4. no frame regression beyond the gross guard (heavy-pass 4.5: total ms > 1.5x the default pair, or a stalled sample; n=1-2 cannot decide a 10 % band);
5. the moved resource is at least the heavy noise band - `max(2 x default-pair spread, 512 MB)` (heavy-pass 4.5: commit spread 440 MB) - **or** the record explicitly says the mechanism works but the population is too small on this title, in which case the default stays 0 and the switch stays the documented control (the honest outcome expected from 1.4).

If kept, the default is a separate recorded decision (a light age, or a card-pressure-conditioned age like card_pressured_old_ms 2934-2950); the implementation commit must land the switch **off**.

### 6.7 Rollback

- Runtime: `VICTORY_TEXTURE_SUPERSEDED_MS=0` (or unset) - no code revert needed; the switch is the control and the counters are the documentation.
- Code: one commit; revert it if a removal or visual regression is traced to the release. Restore the shipping release binary to target\release\victory.exe and hash-verify (the saved-binary rule); no saved exe was modified by this design.
- Records: append the block's numbers to design 156.2 and the handoff; keep the historical figures even if later refuted (the section's own rule).

---

## 7. Risks and what would refute the design

| # | risk | why the design is safe as written / what refutes it |
|---|---|---|
| R1 | **Wrong-by-construction data a consumer reads.** A superseded copy's bytes are stale (1.3), but a consumer could read them through a view not yet rewritten. | C6/C7 ensure no current consumer; C5's idle window protects a thread between "took a view" and "recorded use" (2969-2972). **Refuted** if any treatment run shows a device removal, a page fault at a re-made texture, same_bytes/upcheck mismatches (optional `VICTORY_UPCOPY_CHECK=1` run, not in timed arms: host/upcheck.rs:1-22), or a screenshot difference |
| R2 | **A later draw to the old superseded target reads an empty re-made copy** (targets are not uploaded; alias_rt may not apply). | the same accepted risk as 5122; bounded by the measured population and visible in Stage 2's frame line/screenshot. **Refuted** by black/missing geometry or a frame-line copies/textures spike in the treatment runs |
| R3 | **Class is slot-pinned / always used** -> zero releases. | measured: 0 unmapped, 0 idle-30 s-unheld today; Stage 1 answers it. **Refuted (as a memory change)** if released=0 in all treatment runs; the design then closes as "no evictable population" (S7) |
| R4 | **Stale TARGETS_AT snapshot race**: the clone can name a newer target that is concurrently in Drop (the test at 7386-7393 documents the window between refcount 0 and the entry's removal 4575-4582), so a release could happen just as the successor disappears. | bounded and accepted: the old copy's bytes are stale regardless; a later use re-makes it. The alternative (re-taking TARGETS_AT under the texture lock) violates the documented lock order (census 3808-3810) and risks deadlock. **Refuted** only by a capture showing a release concurrent with the successor's drop; add the candidate address to the trail line (host::trail, 1484-1496) so a removal context names it |
| R5 | **Lock-order deadlock / sweep stall** (we hold the texture table and take made; mirror-side threads take them the other way - documented at descriptor/host.rs:4257-4263). | the pass uses try_lock only (never blocks), takes TARGETS_AT before the table (census rule) and runs in the at-rest sweep (host.rs:10153-10185). **Refuted** by a hang/stall in the treatment arm (the sweep is on the submitting thread) |
| R6 | **Idle stamp is not a use**: a slot re-check or table read may use a copy without hosted()'s used stamp, evicting too soon. | host_resource/host_copy (4135-4165) stamp on every ask; the sweep relies on the same stamp (3140) and the census uses it (3836). The 4-frame + N-ms joint test (700-704) is the existing guard. **Refuted** by a fast-back signal: a copy released and re-made within FAST_BACK_MS (2 s, 3370) would show as released plus immediate re-make in the new line's counters; if strong, raise N and repeat |
| R7 | **Release storm / churn** (many small re-creates) -> frame cost. | the class is small and each release needs a full idle window; Stage 2's frame line is the guard. **Refuted** by a frame regression beyond 4.5's gross guard |
| R8 | **Accounting/slot side effects**: KINDS, HOST_TEXTURES, targets_room_kept, residency class, staging state. | the release follows the existing path exactly (unstage/wanted/gone/used/KINDS/retire: release_superseded_copy 4848-4862, dead_rts 3254-3268); HostTexture::drop (4036-4047) and targets_room_kept (2380-2427, reads HOST_TEXTURES[1]-KINDS[1]) adjust automatically. **Refuted** by the ledger lines disagreeing with the released count |
| R9 | **Cannot decide on this title** (population 1-66 MB << noise). | pre-registered: 6.6 rule 5 makes this an explicit outcome, not a failure. **Refuted** by a Stage 2 showing >= 512 MB released or a resource moving beyond the band (would reopen the default question) |
| R10 | **Docs/authority mismatch**: 156.2 says "off first, then the light default after A/B" - implementation must not pre-empt it. | the landing commit is switch-off (3); the A/B record decides |

---

## 8. Sources read for this design

- docs/pc-native-memory.md section 156.2: 5092-5096 (plan), 5113-5117 (first audit: census/let_go_idle/HostHeap::kept design question), 5120 (second pass: the slot lifecycle seams to extend), 5122 (the predicate proposal and switch), plus 2490-2517 (section 61 held-copy census, the 17.7k figure), 2533/2545-2548 (the shipped supersede default and the opt-ins), 5156-5178 (the evidence-check corrections and the usable memory figures), 5184 (subagent rules).
- docs/research/resource-retention.md (the resource_retention example: release/reuse/hold arms, requested-live-bytes checkpoints, per-phase DXGI/cgroup reads; the repo's retention-control pattern; not a title-run instrument and no title figures - the A/B here uses the layer's own census instead of that probe).
- docs/research/heavy-world-pass.md sections 4.1 (run shape), 4.3 (read-out sheet), 4.4 (stop rules), 4.5 (noise band/decision rules), 4.6 (recording).
- Code at HEAD 5b63119: crates/victory-gpu/src/resource.rs (lines cited inline), .../host.rs, .../host/upcheck.rs, .../descriptor.rs, .../descriptor/host.rs, .../copystat.rs.
- Run artefacts (read-only): C:\work\victory-test\run-res2-6|res6-5|res9-1|res10-1|res10-2.err.log, summary-res*.txt, run-q156-hv-base-1.err.log, summary-q156-hv-base-1/2.txt, run-arm.ps1.
