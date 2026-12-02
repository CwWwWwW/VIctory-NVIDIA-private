# GDKX residual decisions: D2 heap type 4, the mesh 32 KiB rule, and the PSV0 dependency shortcut

Status: read-only analysis on owner fork **feat/pc-native-memory**, at revision
**e5079dd** (design 175/176, handoff round 169), 2026-12-02. The analysis ran while the
lead committed ad10477 (design 177, the G4a XG oracle record - it changes no file this
note analyses; the state cited here is e5079dd). This file is the only write: no code change, no
build (cargo not run), no title run, no commit, no write on E:\, C:\work\victory-test or
the corpus. Evidence labels as in the other research notes: DOCUMENT-SUPPORTED (a cited
E: document section, or the local official header read by its stated method),
SOURCE-CONFIRMED (repository source at HEAD), EXPERIMENTALLY-VERIFIED (a saved artefact or
a run of the existing release binary on saved, read-only inputs), INFERRED, UNKNOWN.
NDA/GPL-3.0 boundary: only independently derived numbers, names, offsets and short
diagnostic quotes are recorded; no header text/comment, no NDA document text, no container
bytes, no ISA, no -dumpbin output, no GDK binary content.

Scope: the three residual decisions left by **docs/research/d3d12x-abi-calibration.md** (D2),
**docs/research/psv0-triage.md** (mesh 32 KiB rule and PSV0 dependency shortcut) and the
records of **docs/pc-native-memory.md** sections 172-176. E: documents were read for the
sections they actually contain; full-text searches of all four E: documents for
32768 / 32 KB / 32KB / output-size wording return nothing, so for items (2) and (3) the E:
documents only establish validator parity as the development-side check - they do not
state the rules themselves.

## 0. Verdicts

| # | Decision | Finding | Recommendation |
|---|---|---|---|
| 1 | D2 Xbox sampler-unbounded heap type 4 | Console ABI: 5 heap types, index 4, 16-byte descriptors. Layer rejects it (increment 0, create_heap E_INVALIDARG). Title use UNKNOWN: no saved-log evidence and the only line that could show it is debug-only. Minimal fix is four small edits plus tests; the host sampler-heap path already exists. | SUPPORT the console ABI (four-site fix) in one round together with the diagnostics measurement run; the run both settles use and is the regression gate. |
| 2 | 72da0ba1efaec1e0.mesh 32 KiB validator rule | NOT over-declaration: 68 components and 128/128 maxima are the title's own declarations (native OSG1 and native PSV0/FSSM). The title genuinely exceeds the documented 32 KiB mesh output budget; the host driver accepted and ran the pipeline in saved runs, but the official validator rejects it. An in-tree narrow mechanism (mesh link) was verified offline to validate and to create the host pipeline. | NARROW via the existing mesh link, gated on one same-stage title run before it becomes the default; fall back to ACCEPT (documented one-container exception) if that run regresses; reject drop/refuse. |
| 3 | PSV0 "every output depends on every input" shortcut | The validator expects PSV0 to be the byte-exact serialization of the module's own dx.viewIdState - it does not, and cannot, check that the dependencies are semantically exact. Both sides are generated from the same shortcut today; 120 saved VS/PS containers are byte-exactly the all-ones expansion. | KEEP the conservative shortcut (safe over-approximation); refactor to one shared view-id-state value so the two encodings cannot drift, and pin both with byte-level tests. Do not write a precise dependence pass now. |

## 1. Method and read-only experiments

Sources read: the three research notes named above; docs/pc-native-memory.md 169-176;
crates/victory-gpu/src/descriptor.rs (increment, Heap, create_heap, copies, tests);
crates/victory-shader/src/emit/lower.rs (mesh_prologue), emit/container.rs
(MESH_OUTPUT_LIMIT, mesh_output_bytes, psv), emit/shader.rs (Mesh, dx.viewIdState, mesh
metadata), emit/mod.rs (signature parts, mesh stride), emit/mesh_link.rs,
crates/victory-gpu/src/pipeline.rs and pipeline/host.rs, apps/victory/src/translate.rs,
crates/victory-core/src/logging.rs; crates/victory-gpu/src/shader_cache.rs (switch list).

Saved artefacts (read-only): the 2,010 .cdxil/.dxil pair corpus in
C:\work\victory-test\shaders-r2\, specifically the title container
72da0ba1efaec1e0.mesh.cdxil, the saved emitted 72da0ba1efaec1e0.mesh.dxil, and the pixel
container 52f3df4aa5649b6a.pixel.cdxil (the pair the title bound at frame 961 in
run-psv0-1.err.log); the 2,072 saved run logs; C:\work\victory-test\run-arm.ps1; the
public validator at C:\work\gdkx-tools\scarlett\dxil.dll (1,612,232 B, 101.8.2405.17).

Two offline runs of the existing release binary (C:\work\victory\target\release\victory.exe,
108,025,002 B, mtime 2026-12-02; no build, no title run, translate writes no cache) were
made with VICTORY_DXIL set:

- RUN A (baseline): translate the mesh container with --validate --list --jobs 1 ->
  1 mesh program emitted, **0 validated**, validator message
  "Function: main: error: For shader 'main', vertex plus primitive output size is greater than 32768."
- RUN B (narrow): same with VICTORY_MESH_LINK=1 and
  VICTORY_PAIRS=72da0ba1efaec1e0+52f3df4aa5649b6a over the mesh and pixel containers ->
  pixel **validated**, mesh **validated**, "pair 72da0ba1efaec1e0 + 52f3df4aa5649b6a: pipeline created".

Corpus scans were done in memory with the bundled Python (no files written): parse DXBC
parts, PSV0 runtime info/elements/dependency tables, OSG1/PSG1/ISG1 signatures, and the
native container's XDAT/FSSM/PSV0. The native walk follows native.rs's documented layout
only (derived values, no bytes reproduced).

## 2. D2 - Xbox sampler-unbounded heap type (index 4)

### 2.1 Console fact (DOCUMENT-SUPPORTED, derived from the local header)

- The console descriptor-heap-type enum has **5** values; index 4 is the Xbox
  sampler-unbounded heap, and NUM_TYPES is 5 (d3d12x-abi-calibration.md section 2.1;
  header enum + size helper are the method, recorded there).
- Its descriptor storage is **16 bytes (1 x 16)**: the header's heap-type-to-size helper
  maps the sampler type and the sampler-unbounded type to the same 1-oword sampler size,
  and its copy path moves count x descriptorSizeInOwords owords. Descriptor storage =
  handle increment is INFERRED (strong) for the same reason as the other types: console
  handles are addresses into a single-type heap.
- What the console means by the type beyond its size - the count/unboundedness semantics
  and whether placement works differently - is **UNKNOWN**; the header only names the type
  and its descriptor size.

### 2.2 What the layer does today (SOURCE-CONFIRMED)

- descriptor.rs:1193-1195 increment(kind) = [32, 16, 112, 128].get(kind) - four entries,
  so kind 4 -> None.
- descriptor.rs:1200-1203 increment_size (device slot 0x78) returns 0 for kind 4.
- descriptor.rs:2542-2560 create_heap computes increment(desc.kind) * count.max(1) and
  returns E_INVALIDARG for kind 4, so a title creating the heap fails.
- The generic paths that would work unchanged once increment knows the stride:
  Heap::handle/Heap::index (:166-179), copy_simple/copy (:2377-2400, :2404-2415) and the
  mirror arithmetic (:348, :402, :645). But the heap would still be treated as a
  non-sampler, non-visible heap: Heap::samplers() (:130-134) only recognises kind 1,
  Heap::host() (:139-147) and create_heap's visible (:2577) only accept kinds 0 and 1, so
  no host sampler heap would be made and no sampler records would mirror.
- The current behaviour is pinned: descriptor.rs:2860-2881
  descriptor_increment_is_the_console_descriptor_storage asserts increment(4) == None
  and increment_size(null, 4) == 0 with a "D2" comment; T6 in the calibration record
  already names kind 4 = 16 after the fix.

### 2.3 Does any title path need it? (UNKNOWN)

- No saved run log shows a heap-kind line. The switch exists - tracing::debug!(?desc,
  placed, "descriptor heap") at descriptor.rs:2565 - but the release cap is INFO
  (logging.rs:30-35: CAP = INFO unless the diagnostics feature is on), so its absence
  from the saved logs is expected, not evidence. A search of all 2,072 saved
  C:\work\victory-test logs for "descriptor heap"/"heap kind" returns 0 hits, and 0 of
  the 2,072 logs carry any DEBUG/TRACE-level line at all (the release cap is INFO); the
  repo has no saved descriptor-heap call
  capture and no replay fixture with heap descriptors.
- Closing run (see 2.8) is one diagnostics-build run with
  VICTORY_LOG=victory_gpu::descriptor=debug,info; the line prints the whole HeapDesc
  (kind, count, flags, nodes) and placed, so a kind-4 creation would be visible and counted.
- The observed title behaviour is consistent with "not used, or used only in areas not yet
  captured": no E_INVALIDARG from create_heap reaches a failure log, but the layer's call
  sites do not log argument failures either, so absence of a failure line is not proof.

### 2.4 Minimal correct support (four sites, ~10 production lines)

1. increment (descriptor.rs:1193-1195): add the type-4 entry 16, e.g.
   [32, 16, 112, 128, 16] with the derivation comment; this immediately fixes the ABI
   answer (device slot 0x78), the guest descriptor copies and the placement-size
   recognition, which all use increment(kind).
2. Heap::samplers() (:130-134): treat kind 4 as a sampler heap (kind == 1 || kind == 4)
   so the record interpreter/sync_heaps paths (:708,780,806) read 16-byte sampler records
   rather than view records.
3. Heap::host() (:139-147): include kind 4 in the shader-visible kinds so a host sampler
   heap is made; HostHeap::new(self.samplers(), count) then already creates a host
   D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER heap and the mirror copies sampler records
   (descriptor/host.rs:2963-3053, :5241-5276).
4. create_heap's visible (:2577): include kind 4 in the shader-visible kinds (and, for
   consistency, in the naming of a SAMPLER_UNBOUNDED constant); the placement heuristic,
   watch tracking (:2588) and the sampler mirror then apply. heap_hooks::adopt (:2594)
   correctly stays restricted to view heaps.

Out of scope and unchanged: heap slot 0x58 GetSamplerBorderColorTableX is unanswered for
every sampler heap (descriptor.rs:2626-2637), and a type-4 title needing it would still get
the missing-slot answer. The heap object itself needs no new object/table work (the same
Heap object and FUNCTIONS table are used).

### 2.5 Cost and risk

Cost: four production edits (one constant entry, three membership conditions), a
SAMPLER_UNBOUNDED constant/comment, and ~3 tests; the host path is not new code. Risk
register:

- **R1 semantics UNKNOWN**: what the console's unbounded count means (a normal count, a
  sentinel, a large allocation). Treating it as a normal sampler heap is the only host
  model available (PC D3D12 has no sampler-unbounded type), and it is right for a
  count-strided heap; a title that used a count-0/sentinel shape to mean "unbounded" could
  today get a clean E_INVALIDARG and after the fix a small heap with out-of-range writes.
  This is why the measurement run comes before, or with, the change.
- **R2 out-of-range sampler indices**: if a title indexes past the declared count through
  an unbounded range, the host heap holds count slots; this is the same class as the
  documented view-heap "past the fitted slot" behaviour (descriptor/host.rs:3026-3038).
  Sampler heaps have no null-slot clamp, but the current translator materialises the
  samplers a shader uses from immediate sampler constants into the emitted static-sampler
  list (lower.rs:8368-8393; emit/shader.rs:1817-1832), so the draw read path is not a read
  through this heap; the exposure is the ABI calls and the mirror.
- **R3 memory**: a huge count would size the guest heap at 16 * count and, on first
  visible use, a host sampler heap at the host's sampler stride; sampler host heaps get no
  dynamic slots (descriptor/host.rs:3003-3012), so this is bounded by the title's count.
- **R4 no title evidence** (2.3): the change is unreachable for titles that do not create
  the heap, so its title risk is confined to a title that does; the measurement run is the
  acceptance.
- **R5 diagnostics vs shipping**: the measurement needs the diagnostics feature build
  (cargo build --profile diag -p victory --features diagnostics); the shipping build
  cannot print the line (2.3).

### 2.6 Options

- **A - keep rejecting (status quo).** No risk, but a console-legal call returns
  E_INVALIDARG/0; the calibration record already calls this a defect. Rejected as the final
  state, acceptable as today's state.
- **B - support now (recommended), with the measurement run in the same round.** Tiny,
  ABI-correct, unreachable unless a title uses the type; the run both counts kind-4
  creations and is the regression gate. If the run shows kind 4, the run is also the first
  validation of the R1/R2 shapes; if it shows none, the support is recorded as
  ABI-correct-but-unexercised (UNKNOWN use stays recorded).
- **C - measure first, decide later.** Also viable and cheapest in risk; it delays closing
  a known ABI gap by one round and still needs the same diagnostics run. The difference
  from B is only whether the four-site edit is in the working tree for that run.

Recommendation: **B**. The four edits are the console's own contract; keep them in the
same commit as the T6 test update, and use the diagnostics run for the use signal. If the
lead prefers no product change until use is seen, C is a one-round postponement of the
same plan, not a different decision.

### 2.7 Deterministic tests (CI, GDK-free, literal values)

- Extend descriptor_increment_is_the_console_descriptor_storage (descriptor.rs:2860-2881):
  increment(4) == Some(16), increment_size(null, 4) == 16; kinds >= 5 remain None/0.
  Kinds 0-3 unchanged (32/16/112/128).
- New create_heap kind-4 test: HeapDesc { kind: 4, count: 2, flags: SHADER_VISIBLE }
  returns S_OK; the CPU/GPU start are equal and 64-byte aligned; a placed two-descriptor
  heap of 32 bytes is recognised (GetCPUDescriptorHandleForHeapStart == placement.address)
  while 48 bytes is not.
- Copy test: copy_simple(count = 2, kind = 4) moves exactly 32 bytes (two 16-byte sampler
  records); a neighbour at +32 is unchanged.
- Sampler-record test: create_sampler at start and start + 16 are found at those handles
  (record lookup by address, i.e. the 16-byte stride is the handle arithmetic).
- Optional (host GPU, skip without one, same pattern as the existing sampler tests at
  descriptor.rs:3323-3345): a shader-visible kind-4 heap gets a host sampler heap and a
  sampler written at index 1 mirrors to host slot 1.

### 2.8 Same-stage title run (one run, serial slot)

Build: diagnostics (cargo build --profile diag -p victory --features diagnostics), run
through C:\work\victory-test\run-arm.ps1 -Name d2fix-1 -ExtraSet @('VICTORY_LOG=victory_gpu::descriptor=debug,info')
with the diagnostics binary as target\release\victory.exe (the harness records exe_sha256,
world_reached, failure_lines). Acceptance: world_reached=True, failure_lines=0, no new
"no host descriptor heap" or E_INVALIDARG warnings; extract the "descriptor heap" lines
and count kind: 4 (the use signal, closing the D2 use UNKNOWN) and the total heap-kind
distribution. Compare the screenshot to the round-169 baseline shot-psv0-1.png (no visual
change expected). If kind 4 is observed, also confirm the heap's count/placement shape from
the line before accepting R1.

## 3. The mesh validator rule: 72da0ba1efaec1e0.mesh and 34,816 B

### 3.1 The validator rejection (EXPERIMENTALLY-VERIFIED, RUN A)

translate of the mesh container with --validate emits the mesh program and reports 0
validated, with the short quote
"Function: main: error: For shader 'main', vertex plus primitive output size is greater than 32768."
This is an independent rule: psv0-triage.md section 7 shows it survives the PSV0 name-table
fix, and round 169's full-corpus run leaves it as the only rejection
(pc-native-memory.md:5331,5339).

### 3.2 Is the layer over-declaring? No - both quantities are the title's (EXPERIMENTALLY-VERIFIED)

Derived in memory from the saved containers:

- The title container's own OSG1 part declares **22 output elements, 68 scalar components**
  (masks 15,15,15,1,2,4,15,15,3,7,7,7,15,15,7,7,7,7,7,15,15,7); PSG1 is absent (0
  primitive outputs). The layer copies the signature from the title's container
  (emit/mod.rs:1725-1733 reads OSG1/PSG1; it does not synthesise output elements), and the
  saved emitted container has the same 22 elements/68 components.
- The title's own native PSV0 (runtime-info version 3, 52 B) declares the same mesh state
  as the layer's emitted PSV0 (version 2, 48 B): stage 13 (mesh), max vertices **128**, max
  primitives **128**, 22 outputs, 20 output vectors - the first 48 bytes of the two
  runtime-info records are identical.
- The native FSSM mesh stage data (native.rs:956-971 layout) independently reads threads
  **128**, max vertices **128**, max primitives **128**, triangle topology.
- The emitted PSV0 (container.rs:205-212) carries those same maxima, so the DXIL metadata
  (emit/shader.rs:904-919, mesh state tag 9) and the PSV0 limits are the title's
  declarations, not a layer invention.

Conclusion: the layer faithfully reproduces the title's declared signature and maxima. The
title genuinely declares a mesh output size above the limit.

### 3.3 The budget, and it is an isolated outlier (EXPERIMENTALLY-VERIFIED)

The public DirectX-Specs mesh-shader limit (external, public: "Mesh shader output size
limits") is
vert_attr_bytes * ALIGN32(n_verts) + prim_attr_bytes * ALIGN32(n_prims) <= 32,768, with
vert_attr_bytes = 4 x (number of vertex scalar attributes) (per-view attributes expanded;
the compiler and DXIL validator use one view). For this shader: 68 components x 4 B x
ALIGN32(128) = **34,816 B > 32,768 B** - the exact number the layer's mesh_output_bytes
(container.rs:118-133) computes and the message reports.

Scan of all **380** saved emitted mesh containers: every one declares maxima 128/128;
exactly **one** exceeds the cap (this one, 34,816 B); the second largest is 31,744 B
(62 components); 7 more are in (30,000, 32,768]; the minimum is 2,048 B. The title's mesh
programs sit at the cap but almost all fit; this is a single outlier, not a class.

The layer's existing mitigation is the documented shortcut at lower.rs:5361-5379: when the
declared maxima do not fit, maxima above the lane count are clamped down to the lane count
(each lane writes at most its own vertex/primitive), and if the outputs still do not fit at
the lane count they are emitted anyway (drivers take them), with
VICTORY_MESH_OUTPUT_STRICT=1 as the refuse arm. Here threads = 128 and max vertices = 128,
so the clamp cannot help: at one vertex per lane the declaration is still 34,816 B.

### 3.4 Does the host tolerate it? Observed yes on the saved runs (EXPERIMENTALLY-VERIFIED)

Saved title runs show the pipeline being created and bound: run-psv0-1.err.log (round 169
binary, clean run, world reached) has the mesh translated at frame 961 and two
first-bind lines "stage=mesh size=7412 hash=72da0ba1efaec1e0", each paired with pixel
52f3df4aa5649b6a, and many other saved runs bind the same pipeline with 0 failure lines.
The host D3D12 stack accepted the PSO, so on the tested runtime/driver the over-budget
declaration is tolerated in practice; this is an observation, not a guarantee (a stricter
runtime/driver, or view instancing with per-view attributes expanded, can reject at PSO
creation; the public spec says the per-view expansion is checked at PSO creation and the
compiler/validator check one view). The validator is the only place the rule was actually
enforced here.

What the E: documents say: nothing about this rule. A full-text search of all four E:
documents for 32768, 32 KB/32 KiB/32KB and output-size wording returns no statement; the
E: main document's translator-quality section names the official validator as the parity
check (C5/C12) and lists mesh as a stage to cover (C11), which is the basis for treating
the validator rejection as actionable, but the rule itself is public DirectX-Specs
documentation.

### 3.5 Options

- **Drop / refuse.** Drop = do not use the pipeline; refuse = VICTORY_MESH_OUTPUT_STRICT=1
  today, or make the translation fail. The layer then logs "shader does not translate; its
  pipelines' draws are dropped" (pipeline.rs:205-214) and the mesh draw (and its downstream
  effects) disappear. That is a visible regression from today's working title, with no
  offsetting benefit. Rejected.
- **Accept (status quo).** Cheap and title-safe; costs the validator-parity claim for
  exactly one saved container and leaves the latent portability risk in 3.4. It is the
  correct fallback if the narrow path fails its title run.
- **Narrow.** Two shapes exist:
  - Output-count clamping (lower.rs:5371-5372) cannot help: at the lane count the
    signature still exceeds the cap, and clamping vertices below the lane count would make
    lanes 96-127 write vertices the module no longer declares (out of bounds).
  - **Signature linking - already implemented in-tree**: emit/mesh_link.rs
    (VICTORY_MESH_LINK=1, in the shader-cache switch list at shader_cache.rs:73) detects an
    over-limit mesh (mesh_requires_link, same formula and 32 KiB constant), links it to the
    paired pixel shader's input signature (link_pixel + link_mesh), pruning output elements
    the PS does not read and trimming rows to their live prefix, then refuses only if the
    linked form still exceeds the cap. The linked pair is a different, legitimate
    translation of the same title shaders; both parts are re-emitted and can be validated.

  RUN B is the decisive evidence for narrow: with VICTORY_MESH_LINK=1 and the real pair
  72da0ba1efaec1e0 + 52f3df4aa5649b6a, the pixel and the mesh both **validated** under the
  official 1.8.2405 validator and the host **pipeline was created**; the standalone
  no-pixel-input link also validated. From the saved signatures and the link rules the
  linked output signature is about 59 components (4 x 59 x 128 = 30,208 B, under the cap;
  INFERRED from the PS read masks, corroborated by the validated linked emission).
- Trade-offs: narrow restores official-validator parity and keeps rendering, but it changes
  the emitted signatures for oversize mesh pipelines and its runtime path (link at pipeline
  creation, cached linked variants) has **no saved title-run evidence** yet - the feature is
  env-gated off by default and no saved auto-enter/run log sets VICTORY_MESH_LINK. Accept is
  free but does not close the parity gap.

### 3.6 Recommendation

**NARROW, staged.** Adopt the in-tree mesh link for over-limit mesh shaders:

1. One same-stage run with VICTORY_MESH_LINK=1 (no code change needed to test the
   mechanism) through run-arm.ps1, acceptance in 3.8.
2. If clean, make it the default for over-limit mesh shaders (replace the env-only
   mesh_link_enabled() gate with a default-on gate; the shader cache key already lists
   VICTORY_MESH_LINK, and a rebuild changes the translator source hash, so no stale cache),
   and record the decision in the design notes.
3. Fallback: if the title run shows a regression (link warning, missing geometry, visual
   change, or failures), keep today's ACCEPT and record the one-container exception
   explicitly in the validator-parity test, as planned in psv0-triage.md.

Drop/refuse are rejected as above.

### 3.7 Deterministic tests

- CI unit test for the formula (emit/container.rs tests, literal hand-written SigElements):
  22 elements summing to 68 components at maxima 128/128 give mesh_output_bytes == 34,816
  and > MESH_OUTPUT_LIMIT; 62 components give 31,744 (fits); 68 components at 96 vertices
  give 26,112 (ALIGN32 boundary: 96 fits, 97 clamps to 128 and does not). This pins the
  budget/ALIGN32 rules without title data.
- Env-gated linked-pair test (skips without the local corpus/validator; never CI data):
  translate the saved mesh and pixel containers, link_pixel the pixel and link_mesh the
  mesh with it, run the official validator on both emitted containers and assert both
  validate and mesh_requires_link(linked.dxil) == false; also assert the unlinked mesh
  fails with the recorded message (the RUN A/RUN B pair, as a test).
- Corpus validator run after the decision: with the link path active, translate/validate
  the full saved corpus (translate --validate, batches of ~300 paths - the command-line
  length limit recorded in psv0-triage.md) and expect **0** rejections; without the link
  path, expect exactly this one rejection and make it a labelled expected exception (hash
  literal + message substring), so any second rejection fails the test.
- If the default is flipped, a unit assertion that mesh_requires_link is false for every
  emitted mesh whose bytes are within the budget and true for the over-limit template.

### 3.8 Same-stage run

run-arm.ps1 -Name meshlink-1 -ExtraSet @('VICTORY_MESH_LINK=1') (one stage, serial slot).
Acceptance: world_reached=True, failure_lines=0, the log contains "host mesh pipeline" for
the 72da0ba1efaec1e0 pairs, **no** "mesh signature link failed"/"pixel signature link
failed"/"shader does not translate" warnings for that hash, and the screenshot is visually
equal to the round-169 baseline (shot-psv0-1.png). If the pair lines are absent, the run
did not exercise the link (the title did not bind that pipeline in the segment) and the run
must be repeated on the same save/stage that bound it.

## 4. PSV0 "every output depends on every input" dependency shortcut

### 4.1 What the official validator expects (EXPERIMENTALLY-VERIFIED + public source)

- The 1.8.2405 validator **regenerates the whole PSV0 part from the module and compares it
  byte-for-byte**: the PSV0 name-table patch experiment (psv0-triage.md section 4) made
  80/80 sample containers and 2,009/2,010 full-corpus containers accepted while the module
  and every other part stayed unchanged, and round 169's full-corpus run is 0 PSV0
  rejections. The validator therefore accepts exactly the serialization the official writer
  would produce **from the module's own dx.viewIdState metadata**; it does not recompute the
  dataflow (if it did, the conservative all-ones state could not be accepted on 1,315
  pre-fix containers).
- The public DXC source confirms the two encodings and their relationship:
  PSVComputeMaskDwordsFromVectors(Vectors) = (Vectors+7)>>3 and
  PSVComputeInputOutputTableDwords(InputVectors, OutputVectors) =
  MaskDwords(OutputVectors) * InputVectors * 4 (4 components per input vector), with
  PSVDependencyTable::GetMaskForInput(component) = Table + MaskDwords(OutputVectors) *
  component; the view-id state itself is produced by DXC's ComputeViewIdStateBuilder
  (def-use/control-dependence/reaching-alloca walk, with the dynamically-indexed-element
  fallback) and then serialized into the module metadata by the ComputeViewIdState pass.
  The view-id state scalar index is component-indexed
  (GetLinearIndex = (StartRow + row) * 4 + StartCol + col), which is the same index space
  the layer's scalars() uses.
- Consequence: what the validator expects is **consistency between PSV0 and the module's
  serialized view-id state**, not semantic truth of the dependencies. This is also why the
  shortcut is legal today and why changing only one side breaks parity.

### 4.2 What the layer writes (SOURCE-CONFIRMED + EXPERIMENTALLY-VERIFIED)

- Module metadata: emit/shader.rs:824-861 writes dx.viewIdState as
  [num input scalars, num output scalars, (mesh: primitive scalars)] followed by all-ones
  output masks for every input scalar (the code comment itself says "shortcut: every output
  is declared to depend on every input; the exact sets need a dependence pass. Drivers read
  this state."), plus three zero stream entries for geometry; conservative SV_ViewID output
  masks are not emitted (view-instancing use is absent).
- PSV0: emit/container.rs:275-301 writes the input-to-output dependency table
  independently, with the same all-ones rule: for input component i < ni (ni = the
  component-index count of the input signature) every output component block up to no is
  all-ones, rows past ni are zero; the table size is
  ceil(SigOutputVectors x 4 / 32) x SigInputVectors x 4 dwords - the official layout.
- Scan of 120 saved emitted VS/PS containers: the PSV0 dependency tables are exactly that
  all-ones expansion (0 mismatches); example 022926508d7aa8ba.vertex.dxil: 2 input
  vectors, 2 output vectors, ni = 5, no = 5, table = 8 dwords = [0x1f; x5, 0, 0, 0].
  The saved corpus therefore demonstrates the shortcut is what is actually emitted, not
  only what the source says.

### 4.3 What changing both sides entails

Both sides must change **together and from one source**, otherwise the validator's
regeneration check fails (or, worse, a byte-compatible but semantically under-declared
state reaches a driver):

1. A dataflow pass in the translator's pipeline: for every output store (and every
   primitive/patch output where relevant) walk back through the emitted IR to the input
   loads, through arithmetic, phis, selects and memory; handle divergent control dependence
   and dynamically indexed signature components; on any uncertainty fall back to "this
   input contributes to every output" (the conservative direction). This is a port of the
   DXC-class ComputeViewIdStateBuilder analysis to the translator's IR - a multi-site
   feature with new tests, not a small edit.
2. A single shared value, e.g. a ViewIdState structure (input/output scalar counts and
   per-input-scalar output masks), produced once after lowering. emit/shader.rs must
   serialize it into dx.viewIdState; emit/container.rs must serialize the same value into
   PSV0's component-indexed table (the two encodings differ: the metadata uses one mask set
   of ceil(no/32) dwords per scalar, PSV uses ceil(SigOutputVectors/8) dwords per component
   slot with the component index row x 4 + col), and the UsesViewID output masks would have
   to be added if SV_ViewID support is ever added.
3. Tests: unit vectors for the analysis (pass-through exact; one input feeding one output;
   a phi/select case; a dynamic-index fallback; system values excluded), byte-literal
   assertions on **both** serializations for the same state, the env-gated official
   validator corpus test, and a title A/B run - since a driver reads the state, an
   under-declaration can change interpolation/linking and be visible only on a title run.
4. Cost/risk: the conservative all-ones state is the safe over-approximation; a precise
   pass can only lose a driver optimization it does not have today, and any hole in the
   analysis makes the state wrong in the unsafe direction. Validator parity itself is not
   improved (it checks bytes, not truth), so this is not a parity item.

### 4.4 Options

- **Keep the shortcut as-is.** Safe, validator-legal, no work; the duplication in the two
  writers is the only residual risk (a future edit to one side silently breaks parity until
  a validator run).
- **Keep + single source of truth (recommended).** Introduce the shared state value while
  still filling it with the all-ones rule, feed both writers from it, and add the
  byte-literal tests. Emitted bytes must be unchanged (pin that); no title run is needed.
- **Precise dependence pass.** Only for a measured driver-side win; high complexity and
  correctness risk; requires the full item-4.3 work and a title run. Not recommended now.

### 4.5 Deterministic tests

- Byte-literal psv() test with one input (one row, one column) and one output: assert the
  emitted dependency-table bytes are exactly [mask(no), 0, 0, 0] for the one input
  component and zero for the three padding components (extends the existing
  repeated_arbitrary_semantic_names_are_appended_once_per_element fixture family,
  container.rs:646-689).
- A test that derives both serializations from one synthetic ViewIdState and asserts the
  metadata encoding and the PSV dependency-table encoding are the expected conversions of
  each other (this is the test that fails if someone edits one side only).
- The existing env-gated official-validator corpus test (once added) keeps this pinned:
  0 PSV0 messages over the saved corpus.

### 4.6 Same-stage run

None for the recommended refactor: emitted containers must stay byte-identical (assert it
in the test suite), so there is no runtime behaviour change. A precise dependence pass
would require the full same-stage run plus the corpus validator run, because the driver
reads the state.

## 5. Cross-cutting risks and what would change these recommendations

- **D2**: if the diagnostics run shows a kind-4 heap with a non-normal count/placement
  shape, the support should be narrowed to the observed shape (or postponed) rather than
  treating unboundedness as a normal sampler heap; any new diagnostics log format must keep
  VICTORY_LOG/cache-switch discipline (VICTORY_MESH_OUTPUT_STRICT and VICTORY_MESH_LINK are
  already in shader_cache.rs's switch list; a new switch would need the same).
- **Mesh**: if the VICTORY_MESH_LINK=1 title run regresses, the decision reverts to ACCEPT
  with the labelled validator exception; the portability risk in 3.4 stays recorded (not a
  title defect today). If the runtime ever enforces the one-view limit at PSO creation on
  another host, the narrow path becomes mandatory rather than optional.
- **PSV0**: if a future title reads SV_ViewID or a driver-side optimization shows a
  measured gain from exact dependencies, revisit item 4.3; until then the conservative
  state is the correct one.

## 6. Read-only commands used (repeatable)

    # RUN A: baseline validator rejection
    $env:VICTORY_DXIL='C:\work\gdkx-tools\scarlett\dxil.dll'; $env:VICTORY_HOST_MAX_WAVE='32'
    & C:\work\victory\target\release\victory.exe translate C:\work\victory-test\shaders-r2\72da0ba1efaec1e0.mesh.cdxil --validate --list --jobs 1

    # RUN B: linked pair (narrow) validation
    $env:VICTORY_MESH_LINK='1'; $env:VICTORY_PAIRS='72da0ba1efaec1e0+52f3df4aa5649b6a'
    & C:\work\victory\target\release\victory.exe translate C:\work\victory-test\shaders-r2\72da0ba1efaec1e0.mesh.cdxil C:\work\victory-test\shaders-r2\52f3df4aa5649b6a.pixel.cdxil --validate --list --jobs 1

Corpus scans (read-only, in-memory): DXBC part table -> PSV0 runtime info/elements/
dependency tables, OSG1/PSG1/ISG1 signature masks, native DXIL part -> XDAT -> XBCH/FSSM ->
mesh record/stage data; and the same PSV0 walk over the saved emitted VS/PS containers. No
file was written by these runs or scans.

## 7. NDA / GPL-3.0 boundary compliance

This file records only independently derived numbers, names, offsets, hashes, sizes and
short diagnostic quotes, each with its method. No header text or comment, no NDA document
text, no PDB-derived name, no GDK binary content, no container bytes, no ISA and no
-dumpbin output are reproduced. The title's containers, the official validator and the
saved runs stay local and read-only; no CI dependency is introduced by any recommended
test (the corpus/validator tests skip without their environment variables).
