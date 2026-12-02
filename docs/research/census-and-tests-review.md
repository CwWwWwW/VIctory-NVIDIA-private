# 156.2 1 s candidate census and test refactor: independent review

**Scope.** Read-only code review of commit `d9c4442` ("156.2 census + test refactors ..."), whose parent is `00571e4`. Branch `feat/pc-native-memory`, owner fork only. No builds, no test runs, no title runs, no writes outside this file; `C:\work\victory-test` read-only, `E:\` untouched. **Note on HEAD:** while this review ran, HEAD moved from `d9c4442` to `1a5d030` (records-only commit: `docs/` 4 files, `git diff d9c4442..HEAD -- crates` is empty - SOURCE-CONFIRMED). All code line numbers below are the working tree at `1a5d030`, identical to the reviewed commit. Evidence labels: **DOCUMENT-SUPPORTED**, **SOURCE-CONFIRMED** (code/git read here), **EXPERIMENTALLY-VERIFIED** (read-only artefact inspection), **INFERRED**, **UNKNOWN**.

## 0. Verdict

- **Census arithmetic and print: correct as written** (SOURCE-CONFIRMED + compiled-string check, section 2). One substantive gap: the counted condition is **looser than the designed release predicate by two clauses** (C8 `!host_wrote` and C5's `used != 0`), so a non-zero field does not yet prove a *release-path* population exists (finding F1).
- **Production behaviour: unchanged by the reviewed commit except the diagnostics-only census** (SOURCE-CONFIRMED, section 3); the release build compiles the whole census out (binary-verified).
- **Edited tests: no pre-existing invariant weakened**; the land-merge differential and the dense half of the landings test still pin the same assertions, the sparse additions are new coverage (section 4). One assertion is newly added but weak (length only).
- **H2 model fix: two parts.** The *flight send number* part is faithful to the shipping flow (SOURCE-CONFIRMED, section 5.3). The *disjoint title region* part is **not source-confirmed faithful**: production explicitly allows two copies to hold the same title memory (`land.rs:19-21`) and no invariant found here forbids an overlap with both copies active; the fix narrows the model and removes that coverage. It does **not** prove a production defect, but the residual is **UNKNOWN**, not "no runtime copy sees it" (finding F2).
- The lead-reported suite result (1000/0/59) and the two exe hashes are consistent with the tree and the artefacts, but the test run itself was not independently repeated (constraints) - DOCUMENT-SUPPORTED, hashes/binary contents EXPERIMENTALLY-VERIFIED read-only.

## 1. Findings, ranked by risk

### F1 (MEDIUM-LOW, decision quality): the 1 s candidate field omits two clauses of the designed release predicate
- SOURCE-CONFIRMED: `resource.rs::targets_census` counts field 16 when `superseded_now && long_ago(used, 1_000, 4) && Arc::strong_count(host) == 1 && references(&host.texture) == 1` (`resource.rs:3851-3865`). The population is already "target copies" (C1 `!host.filled`, `resource.rs:3819-3832`) and has a host copy (C2, `3816-3817`); C3/C4 via `superseded` (`3851-3854`, `3873-3881`); C6/C7 as above.
- DOCUMENT-SUPPORTED: the designed predicate is C1-C9 (`docs/research/superseded-eviction-design.md` section 2, rows C5/C8, pure form at line 91), and its C8 is `!crate::texture::host_wrote(at)` with the same meaning as the shipped release guard `resource.rs:4850` ("host GPU wrote it by a copy or resolve: its host copy cannot be made again from title memory", `texture.rs:991-1000`). C5 is `used != 0 && long_ago(used, ms, IDLE_FRAMES)`; the proof uses 4 frames (`resource.rs:2978`).
- Consequence: the recorded decision rule is "any non-zero value means the population exists and the designed release path is implemented" (`docs/pc-native-memory.md:5207,5209`). A copy with `host_wrote == true` (a `!fills` target the host copied into/resolved, `external.rs:43` / `texture.rs:869`) or a copy created at process `moment()==0` with `used==0` would be counted by field 16 but **refused by the designed predicate** - possible false go-ahead for building the release path, or an unexplained 0-release Stage 1.
- Minimal correction (two terms, one already harmless): add `&& r.host.used.load(Relaxed) != 0 && !crate::texture::host_wrote(at)` to the field-16 condition (or extract the pure `superseded_copy_candidate(fills, used, idle, host_wrote, listed, viewed)` from the design and call it from both the census and the future release pass). The printed text stays accurate; no other field changes.

### F2 (MEDIUM, test coverage / unproven model assumption): the disjoint-title-region half of the H2 fix
See section 5.6. SUMMARY: `Carded::new_sparse` gives each sparse copy its own half of a second region (`host.rs:19096-19108`), so the pre-fix cross-copy failure cannot recur because the two sparse models no longer share title bytes. The justification in the code ("as one title buffer's copy is in the runtime", `host.rs:18960-18961`) is contradicted as a general statement by `land.rs:19-21` ("two copies may hold the same title memory") and no code invariant found in this review forbids two overlapping carded copies from having in-flight declared writes/sends at the same time. The per-copy guard `Shadow::update_ranges` (`shadow.rs:8123-8159`, excludes the copy's own `pending` ranges from refresh/send) protects a copy from *its own* in-flight range, not from an overlapping copy's. So the failing scenario is **not excluded in production**; the fix removes the only test that exercised it. It does not mask a known defect (nothing regressed in production code), but the claim "which no runtime copy sees" is INFERRED/UNKNOWN and should not be recorded as established.
- Minimal correction: keep the disjoint halves, but (a) rewrite the comment to say disjointness is an assumption and cite `land.rs:19-21` as the counter-evidence; (b) add a cheap diagnostics counter (next to `targets_census`, same texture-table pass) for "carded copies whose title spans overlap and whose `pending` is non-empty", to falsify the assumption on the next diagnostics run; or (c) keep one controlled overlapping pair in a separate test with the two copies' flights serialised, pinning the guard rather than relying on disjointness.

### F3 (LOW, measurement path): only the diagnostics build can print the 1 s field
- SOURCE-CONFIRMED: `copystat` is `#[cfg(all(windows, feature = "diagnostics"))]` (`lib.rs:36-37`) and `targets_census` likewise (`resource.rs:3804`); the `diagnostics` feature is opt-in (`crates/victory-gpu/Cargo.toml:23-25`).
- EXPERIMENTALLY-VERIFIED (read-only): `C:\work\victory-test\victory-census.exe` (108,331,623 B, sha256 `8C6AF953...`) contains **none** of the census phrases; `victory-diag-census.exe` (133,936,122 B, sha256 `69EB2424...`) contains the old line **and** the new phrase "were superseded and not used for 1 s"; the previous `victory-diag-probe.exe` contains the old line only. So the "shipping census" binary is a provenance build without the census line; the 1 s measurement must use `victory-diag-census.exe`.
- Minimal correction: in the records, name the measurement binary explicitly (handoff line 2507 already plans `victory-diag-census.exe`; the commit message's "shipping census" wording can mislead).

### F4 (LOW, docs): stale function doc comment and a misleading frame-count comment
- SOURCE-CONFIRMED: the doc comment over `targets_census` (`resource.rs:3790-3803`) still enumerates only the 16 old fields; the new `[16,17]` are undocumented there (the only semantics live in the inline comment `3855-3863` and in `docs/pc-native-memory.md:5209`).
- SOURCE-CONFIRMED: the inline comment says "4 frames as the frame part, like the 30 s census's 60"; the sweep's real frame count is `IDLE_FRAMES = 4` (`resource.rs:2978`, exactly what design C5 uses), not a 30:1 scaling of 60 (which would be 2). The 4-frame choice is defensible (it matches the designed predicate); the wording is not.
- Minimal correction: one sentence in the doc comment naming fields 16/17 ("of the first, those superseded, unused for 1 s and 4 frames, held by no list or slot"); change "like the 30 s census's 60" to "the sweep's IDLE_FRAMES (resource.rs:2978)".

### F5 (LOW, test assertion strength): one newly added assertion is vacuous relative to the invariant
- `shadow::land_tests::landings_and_title_bytes_going_in` ends with `assert_eq!(holder_bytes(&shadow, LEN).len(), LEN)` (`shadow.rs:10030-10032`) - it checks only that pieces exist and are contiguous, not their bytes. It is new, not a replacement (nothing removed); the invariant is carried by the dword assertions above it. No action needed unless coverage is desired: then compare `holder_bytes` with title memory for the bytes the writers did not touch.

### F6 (INFO, no defect): duplicate helper, harmless
- `host.rs::refresh_tests::first_difference` (`host.rs:18965-18968`) duplicates the private `shadow::first_difference` (`shadow.rs:3602`); different modules, no conflict.

## 2. Census: what is counted, and the printed line (verified)

SOURCE-CONFIRMED, `resource.rs`:
- `targets_census() -> [u64; 18]` (`3805-3807`); `add(i)` bumps `c[i], c[i+1]`; `add(16)` writes the new pair.
- Field 16 condition (`3859-3865`): `superseded_now && long_ago(r.host.used.load(Relaxed), 1_000, 4) && Arc::strong_count(host) == 1 && references(&host.texture) == 1`. `superseded_now` is the same `superseded(&newest, at, r.data() as u64)` as field 12 (`3851-3854`), computed once and reused. No release, no mutation: the probe is read-only (SOURCE-CONFIRMED).
- It is counted only for the "host copies the sweep never lets go" population: `filled && !copied_into` is skipped and `copied_into` goes to fields 8/9 before `add(0)` (`3819-3832`), i.e. only `!host.filled` target copies - design C1.
- `copystat.rs::log_memory` (`1137-1159`): 18 positional placeholders + `{targets_made}`/`{targets_released}`; positional args in order `[0],1,10,11,2,3,4,5,6,7,16,17,8,9,12,13,14,15` (`1141-1158`). Placeholders in text order map exactly: all/![0,1]; placed [10,11]; unmapped [2,3]; 30 s idle [4,5]; both [6,7]; **1 s candidate [16,17]**; copied-into [8,9]; superseded [12,13]; never-mapped [14,15]. SOURCE-CONFIRMED and compile-time arity-checked by `format!`.
- EXPERIMENTALLY-VERIFIED (read-only): the compiled literal in `victory-diag-census.exe` contains the phrase sequence "... are both {:.0} MB, and {} were superseded and not used for 1 s ... {:.0} MB; and {} copies of textures ...", i.e. the built binary matches the source order.
- Only caller is `copystat.rs:1137` (grep: one definition, one call); both are diagnostics-only, no other code depends on the length 16 → 18.
- Fields 0-15 semantics are untouched by this commit (the only change in the function is the `superseded_now` refactor - identical truth value - and the new block).

Deviations from the design predicate: see F1 (`host_wrote`, `used != 0`) and F4 (frames wording). Everything else matches design C1/C2/C3/C4/C6/C7.

## 3. Production-change containment (SOURCE-CONFIRMED)

- Reviewed commit changes 5 files: `copystat.rs`, `host.rs`, `resource.rs`, `shadow.rs`, `docs/pc-native-memory.md` (one appended round-156 paragraph). Non-test production changes are exactly the census fields + the census line.
- `host.rs` hunks all lie inside `mod refresh_tests` (module opens `host.rs:18660`, next module `host.rs:19526`; last hunk line 19483). `shadow.rs` hunks lie in the `#[cfg(test)] impl Shadow` block (opens `shadow.rs:9499-9501`; helpers `unbacked`/`unbacked_dense_fallback`/`unbacked_lazy` there) and in `mod land_tests` (`9741/9742`). No production line changed there.
- The helper split is behaviour-identical: old `unbacked(..., card=false)` == new `unbacked`; old `unbacked(..., card=true)` == new `unbacked_dense_fallback` field for field (compare `shadow.rs:9505-9537` with `git show 00571e4:crates/victory-gpu/src/shadow.rs`); all 4-arg call sites migrated (grep: no 4-arg call remains).
- Because both census changes are `feature = "diagnostics"`, the shipping/release code is byte-for-byte the same as the pre-commit tree modulo the embedded build name (`build.rs:44-75` embeds `VICTORY_BUILD`), which explains the new release hash without behavioural change (EXPERIMENTALLY-VERIFIED binary strings, F3).

## 4. Edited assertions vs their pre-edit versions (parent `00571e4`)

Pre-edit sources: `git show 00571e4:crates/victory-gpu/src/host.rs` and `.../shadow.rs` (the commit's `HEAD^`; later `HEAD^^` after the records commit).

| # | test / assertion | pre-edit (`00571e4`) | post-edit (working tree) | verdict |
|---|---|---|---|---|
| 1 | `host::refresh_tests::landings_title_writes_and_light_refreshes_at_once` - each carded copy's reference holds title memory | `assert_eq!(first(bytes(c.data), bytes(c.start)), None)` for 2 dense copies (old `host.rs:19159-19162`) | dense branch `host.rs:19054-19060` (same); sparse branch `19040-19052` asserts every existing sparse piece == title piece | **unchanged** for the old model; **extended** (new model, new assertion) |
| 2 | same test - each carded copy's card side holds title memory | `assert_eq!(first(&side, there), None)` (old `19163-19165`) | `host.rs:19279-19289`, all 4 copies, message names class/sparse | **unchanged** (context added) |
| 3 | same test - landing assertion | `assert!(dword(...) >= value, "not landed")` (old `19154-19158`) | `host.rs:19178-19193` same predicate, message names copy/class/sparse/value | **unchanged** |
| 4 | same test - fetch "behind" number | `let (after, now) = (card.0, card.2.clone())` at landing time | `after` captured when the flight is made (`host.rs:19262`) and sent with it; lander clones only `now` (`19157-19160`) | **model corrected** (tighter; pre-edit had no production analogue, 5.3) |
| 5 | same test - model copies' title memory | 2 dense copies share `region`; sparse copies absent | dense pair shares `region` as before (`19101-19103`); 2 sparse copies over disjoint halves of a second region (`19104-19108`) | pre-existing model unchanged; new model narrowed (F2) |
| 6 | `shadow::land_tests::pieces_land_as_the_merge_one_by_one_lands_them` - title memory of relay-merged vs landed copies | `bytes(a) == bytes(b)` (old `shadow.rs:9849`) | `shadow.rs:9943` same | **unchanged** |
| 7 | same test - the merge's reference | `one.pre_state.bytes(0,LEN) == many.pre_state.bytes(0,LEN)` (old `9851-9854`) | `holder_bytes(one) == holder_bytes(many)` (`9944-9947`): dense = same bytes; sparse = concatenation over declared pieces (whole copy declared, so same coverage) | **unchanged/equivalent**; **extended** to sparse |
| 8 | `landings_and_title_bytes_going_in_keep_each_others_bytes` | dense copy; dword assertions + writer final values (old `9925-9960`) | same body per holder (`9968-10029`), plus new `holder_bytes(..).len()==LEN` (`10030-10032`) | **unchanged**; one weak new check (F5) |
| 9 | `only_what_the_title_wrote_goes_up` - dirty ranges | `take_dirty()` == `[(0,4*PAGE)]`, `[(PAGE,2*PAGE)]`, `[(2*PAGE,3*PAGE)]` (old `19258-19280`) | identical (`19392`, `19410-19411`) | **unchanged** |
| 10 | same test - the reference takes the refresh's title bytes | dense side `data[2*PAGE+129]==9` (old `19282`) | sparse pieces `pre_state_bytes(2*PAGE+129)==9` **and** `(2*PAGE+132)==0` (`19414-19415`) | **tightened** (same invariant, one more byte) |
| 11 | `Shadow::unbacked` split | one helper with `card: bool` | `unbacked` (N copy) + `unbacked_dense_fallback` (H4 shape), behaviour identical | **unchanged** (test-only, compile-checked call sites) |

No pre-existing assertion was deleted or weakened. The test count cannot change from these edits (no `#[test]` added in `d9c4442`; the "window-routing pin" in the doc is `bb10173`'s, not this commit - SOURCE-CONFIRMED), consistent with "999 baseline + 1 = 1000" DOCUMENT-SUPPORTED.

## 5. H2 model against the shipping flow

### 5.1 Declaring before the send - faithful
- SOURCE-CONFIRMED: `Host::card_take` declares first - `shadow.declare_pre_state(ranges)` for each declared copy, with the comment "The send, the merge and the landings then find the copy with its reference" (`host.rs:8114-8122`) - and calls `send::take` only later (`host.rs:8160-8161`).
- Model: `Carded::declare` (`host.rs:19007-19017`) is called for each flight range before the flight's card bytes are written and before the flight is sent (`19248-19263`); the send of the *previous* submission (`Carded::send`, `19019-19032`) has already happened, which matches the production order relative to the flight (the declared pieces are made before the flight that uses them, and the refresh/send that precede it are already in). No divergence that affects `land_card`.

### 5.2 Sends read title memory - faithful
- SOURCE-CONFIRMED: every carded copy but the two-sided arena is `title_sends` (`shadow.rs:9077-9085`); `host/send.rs::take` sends from title memory for those (`send.rs:611-634`, `718-729` - "a title-address copy in the card's memory always sends from title memory").
- Model: `Carded::send` copies from `self.start + a` for sparse (`host.rs:19029-19030`), and `sparse_pieces`/pre-state is filled by the refresh through `submission` -> `Shadow::copy` the same way the runtime fills it (`shadow.rs:8645-8672`). Faithful. (The *dense* model's send from `self.data` is not a shipping shape - a carded copy with the dense H4 fallback also sends from title memory - but that model deliberately pins the pre-S4.2 dense seam; see 5.7.)

### 5.3 The flight's send number travels with the flight - faithful (SOURCE-CONFIRMED)
- Production: `fetched_after` is fixed **at fetch time**, never re-read at landing time: on the copy queue it is `behind = max plan.sent_as` of the flights being landed (`host.rs:8984-8986`, returned `9060`); on the draw queue it is `QUEUE_ORDER` read while the fetch list is put on the queue (`host.rs:9062-9067`); both are passed to `land_card` (`host.rs:9115`, `9132`) and then to `sent.near` (`shadow.rs:9629-9635`), where `near(number, ..)` adds exactly the sends numbered `> number` (`shadow.rs:2478-2484`). `relay_copy`'s doc states the rule: only sends the flights are known to have run behind are skipped ("Bytes sent later are left out of the merge", `host.rs:5040-5045`).
- Model: `after = c.card.lock().unwrap().0` is read when the flight is created, i.e. the number of the last send (`host.rs:19262`), travels in the message (`19128`, `19157`) and is passed to `land_card` (`19175`); `send()` increments the same counter and `send_up(number, merged)` notes ranges under it (`19021-19025`). One copy per flight means `after` equals that plan's `sent_as` (the single-plan case of `behind`). **Pre-edit read `card.0` at landing time, which production never does** - a landing could then skip too few later sends; the fix removes an unfaithful model and is correct.
- Limitation: the model cannot represent a landing batch whose `after` is the *maximum* over several flights' plans; with one flight at a time it is equivalent to the single-plan case, which is what it tests.

### 5.4 `land_card`'s skip rules - faithful
- SOURCE-CONFIRMED: skip = still-dirty ranges + `sent.near(fetched_after)` (`shadow.rs:9629-9636`); the model supplies `card.dirty` through `send_up`/refresh and `card.sent` through `SentRuns::of` (`9928-9931` in land_tests, `19196-19198` for `card.1 = after`); `merged` discards sends up to the last fetch exactly as `relay_fetched` does (`host.rs:9149`, `shadow.rs:2507-2530`).
- The lander's final `copy_back_done(start+from, start+to)` (`host.rs:19195-19196`) matches production's title-address ranges (`host.rs:9229-9233`, `shadow.rs:7671-7710`), so `pending` is cleared at the same point. Faithful.

### 5.5 `assert_holds` - correct for the shipping holder
- SOURCE-CONFIRMED: a sparse piece exists only where a shader write was declared (`shadow.rs:1412-1430`, `8942-9072`); the refresh fills existing pieces from title memory (`Shadow::copy` -> `PreState::fill_from_title`, `shadow.rs:8656-8672`, `1454-1469`), and a landing writes the merge's bytes into the piece (`land_card` -> `land::piece` -> `pre_state.ptr`, `shadow.rs:9657-9677`). Comparing every existing piece to title memory at the quiet checkpoint (no flight in the air, full refresh just done, title threads stopped, `host.rs:19268-19278`) is the right invariant for that holder; a missing piece is caught by the "not landed" assertion because `land_card` then writes nothing to title. Correct, and it does not assert a whole-copy side the shipping copy does not have.

### 5.6 Own disjoint title region - NOT source-confirmed; narrows coverage (F2)
- Production: `land.rs:19-21` - "What stays in order: pieces in the same 64 KiB of title memory are in one job, in the order they were given (**two copies may hold the same title memory**)". So overlapping copies are an acknowledged runtime configuration, not a test artefact.
- What guards it: a copy's own `pending` declarations are cut out of its refresh/send (`shadow.rs:8123-8159`), and the landing orders pieces of one 64 KiB title block, but the review found **no** guard that keeps two *different* copies over one title range from having in-flight declared writes at once (the guard is per copy, `shadow.rs:7304-7329`, `7671-7710`). The eviction design's premise (a superseded target is not drawn to) makes the pair rare, and the idle window makes it rarer; that is **INFERRED**, not enforced by code.
- Therefore the pre-fix failure (cross-copy stale title bytes reaching a card write) is a scenario the code does not exclude; giving the sparse models disjoint halves makes the test green but removes the only model of the acknowledged case. This is a *coverage/test-fidelity* issue, not an introduced production defect: no production behaviour changed in this commit, and the pre-existing per-copy guards are untouched. Do not record "no runtime copy sees it" as verified (F2 correction: counter or controlled-overlap test).

### 5.7 The dense arm's description is imprecise (LOW)
- COMMENTARY: `Carded::new`'s doc calls the dense model "the lazy H4 fallback's shape" (`host.rs:18971-18972`). The H4 fallback's *holder* is dense, but a carded copy with that holder still sends from title memory (`title_sends` is true for every carded copy with `arena == No`, `shadow.rs:9083-9085`; `send.rs:629-634`), while `Carded::send` for dense copies copies its own CPU side. So the dense arm is the pre-S4.2 dense-mirror seam (a legitimate, deliberately kept seam for the land/merge reference), not a faithful H4-fallback send model. Suggested wording: "the dense reference seam (pre-S4.2 shape; the H4 fallback's holder with the old CPU-side send)". No behavioural action.

## 6. Evidence ledger for the commit's claims

| claim | status |
|---|---|
| census has 18 fields, [16,17] = superseded + long_ago(1000,4) + no list + no slot; prints as written; releases nothing | SOURCE-CONFIRMED (`resource.rs:3805-3871`, `copystat.rs:1137-1159`); compiled literal matches - EXPERIMENTALLY-VERIFIED |
| only non-test production change | SOURCE-CONFIRMED (section 3) |
| test refactors edits 1-4 as described | SOURCE-CONFIRMED (section 4) |
| edited tests pin the same invariants | SOURCE-CONFIRMED (section 4; no weakening; F5 note) |
| H2 model fix faithful | partially: send-number/declare/send/skip parts SOURCE-CONFIRMED faithful; disjoint-region part INFERRED/UNKNOWN, coverage narrowed (5.6) |
| suite 1000 passed / 0 failed / 59 ignored | DOCUMENT-SUPPORTED (lead-reported; not re-run here); test count delta consistent with bb10173's pin, not with this commit |
| shipping census sha256 `8C6AF953...` 108,331,623 B; diagnostics `69EB2424...` 133,936,122 B | EXPERIMENTALLY-VERIFIED (read-only `Get-FileHash` of `C:\work\victory-test\victory-census.exe`, `victory-diag-census.exe`); note F3: only the diagnostics one can print the field |

## 7. Minimal corrections, in order

1. (F1) Add `used != 0` and `!crate::texture::host_wrote(at)` to the field-16 condition (or share the design's pure predicate), so the probe measures the release predicate exactly.
2. (F2) Document the disjoint-region assumption as INFERRED, citing `land.rs:19-21`; add the diagnostics overlap/pending counter (or a controlled-overlap test) so the assumption can be falsified; do not record the "no runtime copy sees it" claim as verified.
3. (F4) Update `targets_census`'s doc comment for fields 16/17 and correct the frame-count comment to `IDLE_FRAMES` (`resource.rs:2978`).
4. (F3) In the run/record plan, name `victory-diag-census.exe` as the measurement binary; label the release build "provenance only, no census line".
5. (F5) Optional: strengthen the land_tests end assertion from length to bytes, or drop it.
6. (5.7) Optional doc wording for the dense arm.
