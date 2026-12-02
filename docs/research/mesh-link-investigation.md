# Mesh-link investigation: the design-179 device removal (fence 6008, run `meshlink-2`)

Status: read-only investigation of the working tree at `c0e0ff2` (design 180) against the saved
run artefacts in `C:\work\victory-test` (read-only). During the work HEAD advanced to `a2309f7`
(designs 181-182); the only files those commits touch are `crates/victory-hle/src/modules/xg.rs` and
`docs/pc-native-memory.md`, so every file:line cited here is unchanged. No build, no run, no binary
copy, no code change. The deliverable is this file only.

Evidence labels: **EXPERIMENTALLY-VERIFIED** = read from a saved run log / artefact named here;
**SOURCE-CONFIRMED** = repo file:symbol:line read in this tree; **INFERRED** = reasoning from the
two; **UNKNOWN** = not decided by the evidence. The E: documents do not bear on this path (the
GDKX audit found them silent on the mesh limits: `docs/research/gdkx-residual-decisions.md:284-289`),
so no DOCUMENT-SUPPORTED claim is made here.

Bottom line: **the link path never executed on the GPU in `meshlink-2`.** No linked PSO was
created, so no linked shader can be the cause of the removal. The "switch-on control" run
(`meshlink-1`) never bound the one over-limit mesh either, so the trial had no valid control. The
removal is consistent with the layer's previously recorded world-load removal class (INFERRED); the
decisive next step is a diagnostics DRED run in which the linked pair PSO is created **and** drawn, with the
name fix in §6 so the stopped list can prove it.

## 1. What the saved run actually did (EXPERIMENTALLY-VERIFIED)

All lines are `C:\work\victory-test\run-meshlink-2.err.log` (run log times UTC; binary
`victory-ship-meshlink.exe` sha256 `6B83B3EC...`, built from the tree with the link default on).

| time | event | line |
|---|---|---|
| 09:44:29 | run starts | — |
| 09:45:01.032 | first bind, depth-only pipeline `[mesh 97bddef4294af802]` | L3142 |
| 09:45:01.039 | `shader translated ... hash=97bddef4294af802 ...` - **no** "mesh program needs linking" line precedes it | L3148 |
| 09:45:44.10 | last pipeline ever **made** in the run (removal ring: `42886.5 ms before ... pipeline library: made [mesh 4adfa13bea1c556a] in 2.7 ms`); `made=1025` from 09:45:44.697 to the end, `loaded` grows 122 -> 133 | L14462, L11404, L11856..L14400 |
| 09:45:48.223 | first bind, pair `[mesh 72da0ba1efaec1e0, pixel 52f3df4aa5649b6a]` (two title pipelines) | L11849-11852 |
| 09:45:48.240 | the run's only `mesh program needs linking ... bytes=25640`, immediately followed by `shader translated ... hash=72da0ba1efaec1e0` - so the line is about **72da0ba1**, not 97bd | L11853-11854 |
| 09:46:21.861 | `host mesh pipeline shaders=[mesh 97bddef4294af802]` - the last host mesh pipeline line, 5.1 s before the removal | L14363 |
| 09:46:21.861 | the same PSO is **loaded from the pipeline library**, 0.0 ms, no compile: ring line `5121.3 ms before, thread 9508: pipeline library: loaded [mesh 97bddef4294af802] in 0.0 ms` | L14550 |
| 09:46:26.982 | removal report starts (`process committed 15122 MB, the card's own 6008 MB in use of a budget of 6861 MB`) | L14453 |
| 09:46:26.982 | oldest unfinished flight `#6008 ... 1 list: 586@...`; 19 flights, 256 lists outstanding | L14455 |
| 09:46:26.989 | `relay: device lost before fence 6008 ... 0x887A0006`; submitting thread "between submissions ... for 4148.6 ms"; **no pipeline library call running** | L14456, L14553 |

Three facts decide the incident:

1. **The 5-second pipeline is not a linked variant and is not new.** `97bddef4294af802` is a
   depth-only (mesh-only) PSO; `mesh_requires_link` was false for it when it was translated at
   09:45:01 (the engagement INFO would have fired there: `pipeline.rs:292-302`). The identical line
   appears in every clean run examined - `run-psv0-1.err.log:11369` (09:11:01),
   `run-meshlink-1.err.log:7432` (09:38:24), `run-linkoff-1.err.log:13086` (09:50:05) - and in
   `meshlink-2` it is a 0.0 ms library load (`crates/victory-gpu/src/pipeline/library.rs`,
   `LoadPipeline` path), i.e. the already serialized PSO from an earlier run. (EXPERIMENTALLY-VERIFIED,
   and SOURCE-CONFIRMED for the name/load code.)
2. **No linked PSO was ever created in `meshlink-2`.** The linked pair's creation would log
   `host mesh pipeline shaders=[mesh 72da0ba1efaec1e0, ...]` (`pipeline/host.rs:792`) and would bump
   `MADE` (`pipeline/make.rs:443-453`). Neither happened: no such line exists anywhere in the log,
   and `made=1025` is constant from 09:45:44.697 (before the pair's first bind) to the removal; the
   removal ring's last "made" entry is 41 s old and shows a different pipeline
   (`[mesh 4adfa13bea1c556a]`). The pair was first bound at 09:45:48, was queued, and stayed
   `being made`/`put off for the PC's memory` (the log's 157/32/26/11/5/74... deferred counts) to
   the end. (EXPERIMENTALLY-VERIFIED.)
3. **The removal is not a command the link code produced.** The GPU was executing a submission
   whose last submit was 4.1 s before the detection; nothing of ours was running, no pipeline
   library call was in progress, and no linked PSO existed. The only GPU-visible state in that
   submission is byte-identical to configurations the layer has run for days (the PSOs are the
   same serialized/cached set; the linked pair was absent). (INFERRED from 1-2 plus the removal
   report.)

For comparison, `run-linkoff-1.err.log` - the same build with the switch off - created the
**unlinked** pair PSOs at 09:50:07 (`L13332`, `L13353`), 16 s after the pair's first bind, and the
run stayed clean. So the link arm's PSO creation path is exactly what did **not** get to run in
`meshlink-2`; what did get to run (translation, queuing) is identical in both runs.

## 2. The trial's controls were invalid (EXPERIMENTALLY-VERIFIED)

- Only **one** over-limit mesh exists in the saved corpus: `72da0ba1efaec1e0` at 34,816 B (one of
  380; next largest 31,744 B) - `docs/research/gdkx-residual-decisions.md:256-262`. Link can only
  ever engage on that program.
- `run-meshlink-1.err.log` (the "switch-on, clean" control) contains **no** occurrence of
  `72da0ba1` at all: it never translated, never bound and never linked the one program that can
  engage the path. Its cleanliness carries no information about link safety.
- Across the 273 saved `*.err.log` runs that ever bound it, the program appears only as the pair
  `[mesh 72da0ba1efaec1e0, pixel 52f3df4aa5649b6a]` (542 `host mesh pipeline` lines) and **never**
  in a depth-only pipeline (0 single-stage lines). The pixel-less link form has *never* been
  exercised by any saved title run.

## 3. Code audit: the suggested defects and what the tree says

Each of the four hypotheses in the task was traced. All four are refuted by the tree; the evidence
column says how.

**D1 "the pixel-less link passes no inputs, so the linked mesh declares its original outputs while
the PSO is depth-only" - REFUTED.** `link_mesh(source, None)` does pass an empty input list
(`emit/mesh_link.rs:53-64`), but `link_outputs` then drives every generic output to zero columns
(`used = 0` -> `cols = 0` -> `keep = false`, `mesh_link.rs:119-141`) and
`Module::link_signature_ops` deletes the vertex/primitive stores to the dropped elements
(`emit/bitcode.rs:238-271`). The depth-only linked form is therefore a mesh with **no generic
outputs** (system values such as SV_Position are kept, `kind != 0`), not one that declares them.
The app's offline check validates exactly that form: `apps/victory/src/translate.rs:878-888`
calls `emit::link_mesh(source, None)` for an over-limit template before validating it.

**D2 "the linked shader is cached under the unlinked key and later bound to a pixel pipeline" -
REFUTED (and already pinned by a test).** `shader_cache::variant_key` gives the linked pixel
(`"linked pixel"`), the masked linked pixel (plus `"pixel-mask"`), the depth-only linked mesh
(`"linked mesh"`) and each pixel-paired mesh (`"linked mesh" + the pixel's dxil bytes`) keys that all
differ from the plain translation (`crates/victory-gpu/src/shader_cache.rs:294-328`), the variant
key is what feeds the content-addressed cache (`:330-368`), and the test
`nv06_linked_pixel_mask_cache_identity` asserts all seven keys distinct (`:681-729`). The pipeline
library name hashes the **linked** bytecodes and the state (`pipeline/host.rs:765-779`), so a
linked and an unlinked PSO can never share a library entry either.

**D3 "the post-link recheck uses the pre-link container" - REFUTED.** `link_mesh` re-parses the
**linked** container: `mesh_requires_link(&linked.dxil)` at `emit/mesh_link.rs:66`. The same check
re-runs after the link and returns `ShaderError::Unsupported` ("live mesh outputs exceed the 32
KiB limit") if the linked form is still too large; the host would then log
`mesh signature link failed` (`pipeline/host.rs:762-764`) - a line that appears in **no** saved run.

**D4 "the depth-only variant keeps the 34,816-byte signature" - REFUTED.** By D1 the outputs are
pruned before the emitter writes OSG1/PSG1/PSV0 (`lower.rs:2461` runs `apply` before
`Shader::finish`, `emit/shader.rs:1010-1036`), and the recheck formula (`mesh_link.rs:22-50`) is the
same as the emitter's budget formula (`container.rs:118-133`, `lower.rs:5361-5381`) reading the
emitted PSV0 maxima (`container.rs:205-212`). A linked depth-only form is ~2 KiB of signature.

**The real gaps the audit did find (all SOURCE-CONFIRMED unless stated):**

- **G1 - the depth-only link form has no PSO-level test.** `emit::host::mesh_pipeline(_with)`
  takes a pixel shader and builds a PS subobject (`crates/victory-shader/src/emit/host.rs:548-559`,
  `:563-654`); every "host" check passes `stub_ps` (`apps/victory/src/translate.rs:908-913`). No
  test creates a mesh PSO **without** a pixel shader from the linked depth-only form, which is the
  one GPU-visible combination the tree can emit but nobody has exercised offline.
- **G2 - a link failure is a silent, permanent refusal of the PSO.** `pipeline/host.rs:748-773`
  returns `None` from `HostPipeline::new` on any `linked_shader` error (after one WARN); the
  pipeline maker then stores a settled `None` (`make.rs:400-424` -> `settle`,
  `make.rs:443-453`), i.e. the pipeline is refused for the whole run, draws are dropped, and the
  only trace is a WARN with the shader list.
- **G3 - engagement is logged, creation is not.** `pipeline.rs:295-302` logs that a *template*
  needs linking; nothing logs that a *linked PSO* was created, from which variant, or loaded from
  the pipeline library, and the PSO's debug name is the same `[mesh ..., pixel ...]` string for the
  linked and unlinked forms (`pipeline/host.rs:792-793`). That is why the design-179 attribution had
  to reason from timing alone (and got it wrong).
- **G4 - the linked variants are translated inside PSO creation, on a cold cache, under the memory
  guard.** `pipeline/host.rs:748-773` calls `linked_shader` (disk-cache miss on a new translator
  fingerprint) inside `HostPipeline::new`, and `make.rs:400-424/465-477` may put the whole build
  off for memory; the linked pair's PSO never got made in `meshlink-2`. The same pair's *unlinked*
  PSO has failed with `E_OUTOFMEMORY` on this driver in older runs
  (`run-ab-off-1.err.log:12611`: `host pipeline failed ... key="72da0ba1efaec1e0+52f3df4aa5649b6a"
  hr=0x8007000e`). A cold, expensive mesh compile during world load is a plausible amplifier of the
  known memory-pressure removal class, but this is **INFERRED**, not established.

## 4. Ranked defect candidates for the removal

| rank | candidate | label | status |
|---|---|---|---|
| 1 | The layer's already-open **world-load device-removal class** (relay fence timeout 4.1 s after the last submit; ~90 s into the run; card 6008/6861 MB; commit 15,122 MB; no pipeline call running; the exact PSO set used by clean runs). The link default is coincidental to it. | INFERRED | Most consistent with the evidence; same shape as the removals recorded in `docs/engineering-worklist.md` (rounds 87-110) and open in `docs/research/descriptor-heap-audit.md`. |
| 2 | A **cold linked-mesh PSO compile at world load** under memory pressure (G4): only behavioural difference from the clean switch-off run; never completed in `meshlink-2`, so it cannot have produced a bad *draw*, but it is new memory-hungry work in the exact window. | INFERRED | Plausible amplifier, not a shader defect; testable by the DRED capture (G3 fix makes it visible). |
| 3 | The **depth-only linked form** (zero generic outputs + no pixel shader): a GPU-visible shader state created by the link path that no test has ever sent to a PSO. It was *not* created in `meshlink-2` (§1.2), so it is not this incident's cause. | UNKNOWN / latent (G1) | Needs the PSO-level test in §6; if it ever fails, the fix is §6.1. |
| 4 | A link failure silently refusing a PSO for the run (G2): would drop the pair's draws for the rest of the run; no warning appeared, so it did not fire in `meshlink-2`. | SOURCE-CONFIRMED defect, not this incident | Fix with the deferral/logging in §6.1. |

Explicitly dispositioned: the four hypotheses in the task are D1-D4 in §3 - all refuted.

## 5. What this means for the design-179 decision

The revert itself remains the safe shipping choice (the arm has never proved a benefit on a title
run, and the pair's linked PSO was never even created in `meshlink-2`). But its stated justification
- "the link path removed the device" - is not supported by the saved artefacts: no linked shader
was ever executed. The record should say the mesh-link arm is *untested at runtime*, not *failed at
runtime*, until the capture in §7 either reproduces with a linked PSO present or leaves the removal
unattributed to it.

## 6. Minimal fix

Two small, emission-neutral changes (no DXIL bytes change, so no cache-key churn) plus tests. They
make the arm testable and remove the two silences the incident exposed.

**6.1 `crates/victory-gpu/src/pipeline/host.rs`, mesh branch (~748-806)**
1. *Guard:* when `mesh_requires_link` is true but the PSO has **no pixel stage**
   (`stages.get(1).is_none()`), do not take the pixel-less link for this PSO: keep the unlinked
   `code(0)` bytecode and `tracing::info!` once ("mesh link skipped: depth-only pipeline"). Rationale:
   no saved title run ever asks for the form (542 pair lines, 0 single-stage for the only over-limit
   mesh), it is the only GPU-visible state the tree can emit with no test behind it (§3 G1), and the
   unlinked over-limit form is what shipping builds already create and draw; if a future title does
   ask for it, the unlinked PSO's creation failure (if any) drops the draw as today instead of
   introducing an untested shader. Keep the pixel-paired link unchanged.
2. *Deferral:* replace the two `.ok()?` returns (`linked_ps` at `:750-760`, `linked_ms` at
   `:762-764`) with a path that returns `None` *without settling the PSO as refused* when the
   failure is not a capability refusal - i.e. call `crate::memguard::defer_compile()` (or the
   existing `refused::deferred_oom` path) on an `ShaderError` from the link, and keep the WARN. If
   the linked form is truly over budget (`ShaderError::Unsupported`), settle it as today but log it
   with the pair hashes and word it as a link refusal (`refused::failed("mesh link", ...)`).
3. *Naming/observability:* in the link branch, give the linked form a distinct name in three
   places: (a) `HostPipeline.name` (returned at `pipeline/host.rs:800`) and the PSO debug name
   (`:792-793`) as `format!("{shaders:?} linked")` - `HostPipeline.name` is what
   `list.bind_pipeline` records (`draw.rs:2738` -> `host.rs:12130-12141`), so the DRED
   "its pipelines {...}" sets and the SETMARKER texts of a stopped list then say `linked`; (b) call
   `super::library::label(format!("{shaders:?} linked"))` again inside the link branch - the ring line
   "pipeline library: made/loaded [..]" reads that thread-local label (`pipeline/host.rs:476`,
   `pipeline/library.rs:293,365-374,883-901`), so §7 item 3 can name the PSO; (c) `tracing::info!` the
   created linked variant with fields `mesh`, `pixel` (or "none"), `ms_len`, `ps_len`, `mesh_bytes`
   (the linked PSV0 budget) and `cached` once `linked_shader` gains a "was this a disk hit" return
   (a `bool` out-parameter or a `debug!` line inside `shader_cache::cached`).

**6.2 Deterministic synthetic tests** (no title, no saved corpus; CI-safe unless stated)

1. `crates/victory-shader/src/emit/` (extend the `native.rs` test fixtures `fssm`/`xbch`/`part`,
   `native.rs:1016-1074`, and `emit/mod.rs`'s `triangle_mesh_to` program, `emit/mod.rs:3072-3144`):
   build a console mesh container from that triangle program with `MeshIo { threads: 128,
   max_vertices: 128, max_primitives: 128, .. }` (the lane count must equal the declared maxima:
   the shortcut at `lower.rs:5361-5375` otherwise clamps them down to the lanes and the container fits)
   plus a PSV0 part as real containers have (the emitter reads its thread count for the mesh
   group stride), and an OSG1 of 22 elements totalling 68 components (SV_Position among them - the
   title's genuine shape); assert
   `emit::translate(...)` succeeds, `emit::mesh_requires_link(unlinked.dxil) == true`, and the
   budget is **34,816** (pin the literal: `container::mesh_output_bytes` == 34,816 >
   `MESH_OUTPUT_LIMIT`).
2. Same fixture, depth-only link: `let linked = emit::link_mesh(&container, None).unwrap();`
   assert `mesh_requires_link(&linked.dxil) == false`; parse its `OSG1`/`PSG1` and assert **no**
   `kind == 0` element remains and SV_Position is present; parse its PSV0 and assert the maxima are
   unchanged (128/128); with `validator::Validator::load(Validator::default_path())` present
   (Windows, like `native.rs:1167-1182`), validate `linked.dxil` and assert it passes. This is the
   regression test for D1/D4.
3. Same fixture, pair link: build a synthetic pixel container whose ISG1 declares TEXCOORD0.xyz
   with read mask 0b101 and TEXCOORD1.xy with 0b11 (and SV_Target), translate it, `link_pixel` it,
   then `link_mesh(&container, Some(&pixel.dxil))`; assert the linked mesh declares exactly those
   two rows (TEXCOORD0 kept 3 cols, TEXCOORD1 2 cols) plus SV_Position, `mesh_requires_link == false`,
   and both linked containers validate. Then a second pixel that reads all 68 components: the mesh
   link must return `Err(Unsupported{ what: "live mesh outputs exceed the 32 KiB limit" })` - the
   D3 pin.
4. Device-gated (skips without a mesh-tier device, the style of
   `emit/mod.rs:3176-3250`): add `emit::host::Host::mesh_pipeline_no_ps(&root, ms, targets)` (a
   `mesh_pipeline_with` with an omitted PS subobject) and create a **no-pixel-shader** PSO from
   `linked.dxil` of test 2 on hardware and WARP; `Host::draw` it on a depth target and assert the
   triangle covers it and no device loss; also create the paired linked PSO from test 3 and draw it.
   This closes G1 and is the test that would fail if the depth-only linked form were ever invalid on
   a real adapter.

## 7. Exact DRED capture for the next run

**Binary.** Diagnostics build of the design-180 tree (`c0e0ff2`); including the §6.1 naming/log
changes is preferable because they make the readout unambiguous, but the unmodified design-180 code
answers item 3 below too (in a link-on run the pair PSO can only be the linked form). Build:
`cargo build --locked --profile diag -p victory --features diagnostics` -> `target\diag\victory.exe`
(AGENTS.md "Development Commands"). Save/hash it as the round's `victory-diag-meshlink.exe` and
point the run harness at it by replacing `C:\work\victory\target\release\victory.exe` for the
run block (the harness `C:\work\victory-test\run-arm.ps1` hardcodes that path), restoring the
shipping exe after; record the sha256 in the auto-enter log.

**Environment (through `run-arm.ps1 -ExtraSet`, which appends `--set` to `victory play`):**
`VICTORY_D3D12_DRED=1` (breadcrumbs + markers; diagnostics builds only, `host.rs:3358-3362`),
`VICTORY_MESH_LINK=1` (the experimental arm; the gate is still env-only,
`emit/mesh_link.rs:17-19`), and keep the harness's usual `VICTORY_MEMORY_REPORT=1`. Do not set
`VICTORY_D3D12_DEBUG` (the debug layer is unavailable on this host, per the worklist) and do not
set `VICTORY_SHADER_CAPS`. The shader cache/pipeline library are the shared
`VICTORY_HOME=C:\work\victory-home2`; note in the log whether the linked pair PSO comes from the
library (`loaded` vs `made`) - with the §6.1 name fix the linked one says "... linked".

**Run shape.** Same stage as `meshlink-2`/`linkoff-1`:
`run-arm.ps1 -Name meshlink-dred-1 -ExtraSet @('VICTORY_MESH_LINK=1','VICTORY_D3D12_DRED=1') -GameplaySeconds 150 -MaxSeconds 600`.
`GameplaySeconds 150` (not the default 75) so the run reaches frame >= 1100, where 72da0ba1efaec1e0 is
first bound (frame ~1012) and its PSO would be created; stop the run when the log shows the pair's
`host mesh pipeline ... linked` line **and** at least one frame after it (a screenshot and a
frame line), or on the removal. Run **two** link-on runs and **two** link-off runs in the same
block (`VICTORY_MESH_LINK=0`) - the removal is not known to be deterministic, and the link-off arm
is the only valid control this time. Acceptance for the arm before any default flip: both link-on
runs show the paired linked PSO created, no failure lines, screenshot equal to the
`shot-linkoff-1.png` baseline, and no removal.

**What to read when a device is removed (all printed by `host.rs::removal_data`, `:10606-10843`,
and the removal context, `:14455-14456` in the saved log):**
1. `crash tracing on (device-removed data) breadcrumbs=true markers=true` - at start; if absent, DRED
   was not armed and the run is not evidence.
2. `at the removal: process committed ... MB, the card's own ... MB in use of a budget of ... MB` -
   the pressure state at the loss (link-on vs link-off).
3. `when the host device went: ... pipeline library: no call running ... the last 96 things done` -
   the ring **above** the breadcrumb line: find `pipeline library: made [mesh 72da0ba1efaec1e0,
   pixel 52f3df4aa5649b6a] ... linked` (the PSO that can only come from the linked bytecode in a
   link-on run) and its age in ms before the removal. This is the first discriminator: **no such
   line = the link path never reached the GPU again; attribute elsewhere immediately.**
4. `device-removed data; breadcrumbs (done/count, list) [...]` - 602-entry array in past reports;
   the entry for `victory host list N`.
5. `a list stopped at command K of M (op O) of "victory host list N"` + `; our list N at 0x...`
   + `oldest flight #F` (or `flight #F (not the oldest, #G)`) - the stopped list and whether it is
   the oldest uncompleted flight (the one a loss is blamed on). `op` names: 46 =
   `D3D12_AUTO_BREADCRUMB_OP_BEGIN_COMMAND_LIST`, 42 = DISPATCHMESH, 5 = EXECUTEINDIRECT (the title's
   mesh draws are indirect executions), 6 = DISPATCH (saved decodes: `docs/engineering-worklist.md`
   round 88, `docs/pc-native-memory-handoff.md:2177`).
6. `its commands 0..=M around the stop (the Windows headers' names; ...)` with the SETMARKER texts
   (`host.rs::commands_around_stop`): the marker on the stopped/next command names the pipeline in
   use, its group counts and the root arguments. **Read the marker of the stopped command and of the
   two after it**: if it is `mesh 72da0ba1efaec1e0, pixel 52f3df4aa5649b6a linked` the linked PSO was
   the command the card hung in; if it is any other pipeline (compute, another mesh pair, indirect
   records of the RT passes) the removal is unrelated to the link.
7. `the list's indirect execution i` clauses (`host.rs::indirects_around`): the indirect record
   (kind, args address, instance/group counts) for the stopped list - mesh draws in this title are
   indirect dispatches; read whether the record is a mesh dispatch and whether its pipeline is the
   pair above.
8. Page-fault section if present: `; page fault at 0x...`, `; inside ...`, `; inside freed ...`,
   the `near` lines and `book::at_loss`. A page fault names a resource class (title-memory copy,
   host heap, descriptor heap) - a fault is a different failure mode from the hang this incident
   shows, so this line decides which class the removal belongs to.
9. The removal report also prints the lists' budget words and the clamp ring's records
   (`indirect::clamp_ring`), which name the failing list's indirect record; use these to tie the
   stopped list's number to the title's args if a marker was not recorded.

## 8. Decision rules and falsifiers

- **No linked PSO creation line before a removal** -> the link path is exonerated for that run
  (as for `meshlink-2`); count the run in the world-load removal class and do not touch the default
  on its account.
- **Linked PSO created, stopped list's marker/indirect record names the pair** -> the link path is
  implicated; the fallback is the unlinked over-limit PSO (the driver created it in 273 saved runs),
  and the next bisect is mesh-only link (pixel paired but pixel unlinked) vs both linked. Keep the
  default off meanwhile.
- **Linked PSO created and drawn, run clean twice** -> the arm passes; re-defaulting can be proposed
  with the two runs' evidence, keeping the depth-only guard from §6.1.
- What would falsify candidate #1 (world-load class) in this configuration: a removal whose stopped
  list/marker names the linked pair while a clean link-off control at the same stage has a
  comparable pressure profile; what would falsify candidate #3 being a hazard: §6.2 test 4 passing
  on hardware and WARP.

## 9. Exact lines consulted (current tree `c0e0ff2`)

- `crates/victory-shader/src/emit/mesh_link.rs:17-19,22-50,53-73,77-89,91-117,119-145`
- `crates/victory-shader/src/emit/bitcode.rs:238-271` (`link_signature_ops`)
- `crates/victory-shader/src/emit/lower.rs:2461,5353-5381`; `emit/shader.rs:867-871,1009-1037`
- `crates/victory-shader/src/emit/container.rs:118-133,205-212,275-300`; `emit/mod.rs:1717-1840`
- `crates/victory-gpu/src/pipeline.rs:254-314`; `pipeline/host.rs:470-511,738-806`
- `crates/victory-gpu/src/shader_cache.rs:273-368,681-729`
- `crates/victory-gpu/src/pipeline/make.rs:400-424,443-453,465-477,1780-1788`
- `crates/victory-gpu/src/host.rs:10598-10843`; `crates/victory-shader/src/emit/host.rs:548-654`
- `apps/victory/src/translate.rs:389-418,862-924`
- Runs: `run-meshlink-2.err.log:3142,3148,11849-11854,14363,14453-14456,14550,14553`;
  `run-meshlink-1.err.log:7432`; `run-linkoff-1.err.log:13086,13332,13353`;
  `run-psv0-1.err.log:11369`; `run-ab-off-1.err.log:12611`.