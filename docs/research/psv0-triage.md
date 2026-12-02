# PSV0 triage: the official validator rejects the emitted semantic-name table (G5b)

Status: G5b of `docs/research/gdkx-start-plan.md` (lines 320-365), executed read-only
on 2026-12-02 against owner fork `feat/pc-native-memory`, HEAD `f5ae535` (the G5a
baseline addendum landed during this task; the release binary is unchanged:
`target\release\victory.exe`, 108,025,157 B, sha256 `C7F9B9EF...631A8E`). This file is
the only write: no build, no title run, no binary or corpus copy, no write on `E:\` or
under `C:\work\victory-test`. Labels as in the plan: DOCUMENT-SUPPORTED /
SOURCE-CONFIRMED / EXPERIMENTALLY-VERIFIED / INFERRED / UNKNOWN. Failing shader names
are identities (allowed by `docs/asset-policy.md`); no container bytes, no
`-dumpbin` text, no header text and no GDK binary content is reproduced here.

## 0. Verdict

**(a) wrong PSV0 content.** The layer writes the `PSV0` semantic-name string table
with repeated arbitrary semantic names *deduplicated*; the official 1.8.2405 validator
regenerates `PSV0` from the module and compares it, and the official writer appends
**one entry per arbitrary element** (duplicates included, offsets strictly sequential,
table padded to a dword). Every one of the 27 sample rejections has at least one
repeated arbitrary name; no rejection without one. Inserting the per-element table (and
re-pointing the element name offsets) into the saved containers makes the official
validator accept **27/27** of them and changes **nothing** in the 53 that already
passed (byte-identical containers). Corpus-wide, **694 of the 695** rejected saved
containers are this defect; the 695th fails a different, independently rejected rule
(mesh output size, section 7). The defect is not rare: 695 of the 2,010 saved emitted
containers (34.6%) fail the official validator today, while G5a's translation baseline
has no failing programs (`docs/pc-native-memory.md:5321`).

Not (b): the PSV0 *version* is correct and accepted. The layer writes
`dx.valver = (1,6)` and `PSV0` runtime info of 48 B (`PSVRuntimeInfo2`), and the same
1.8 validator accepts 1,315 of the 2,010 saved containers (653 compute + 662 graphics)
with that same pairing — the version/module pairing is not the defect.

Minimal fix (section 6): in `crates/victory-shader/src/emit/container.rs::psv`, append
each arbitrary element's name in element order (inputs, outputs, patch/prim) instead of
searching the table for a match; keep the semantic-index-table dedup as it is. Two
tests in section 8 pin it; the same-stage run in section 9 proves it.

## 1. Reproduction (EXPERIMENTALLY-VERIFIED)

`translate --validate --list` over the 80 saved title containers (first 20 by name per
stage in `C:\work\victory-test\shaders-r2`, exactly the audit's selection), with
`VICTORY_DXIL=C:\work\gdkx-tools\scarlett\dxil.dll` (read-only, offline; writes no
cache):

```
containers   80 (0 duplicates skipped)
programs     80 translated of 80 (84544 IR instructions)
DXIL         40 emitted of 40 vertex and pixel programs; 26 validated, 0 pipelines
             20 emitted of 20 compute programs; 20 validated, 0 pipelines
             20 emitted of 20 mesh programs; 7 validated, 0 pipelines
       27  validator: error: Container part 'Pipeline State Validation' does not match expected for module.
```

Layout of the 27: VS 5/20, PS 9/20, MS 13/20, CS 0/20 — the same identities and
message as `translation-gap-audit.md:103-117` (the 27 hashes there; a compute shader
has no signature elements at all). Full message text from the validator: the quoted
part line followed by `Validation failed.`

Direct `IDxcValidator` probe (same DLL, same 80 saved `.dxil` files, in memory only;
harness: Python `ctypes` against `DxcCreateInstance(CLSID_DxcValidator)`, the layer's
own blob layout from `emit/validator.rs:166-222` modelled): **53 OK / 27 rejected**,
same 27 identities. The CLI validates fresh emissions; the saved `.dxil` for the same
80 give the same classification, so the saved artefacts are the emitted containers of
record. The run is deterministic and was repeated.

## 2. What the official side expects (facts)

- DLL: `C:\work\gdkx-tools\scarlett\dxil.dll`, 1,612,232 B, version resource
  `101.8.2405.17 (release/github-release-1.8.2405, b391f38b4)` — the public
  `github-release-1.8.2405` build (the audit recorded the same file,
  `translation-gap-audit.md:94-98`). EXPERIMENTALLY-VERIFIED (read-only).
- PSV runtime-info version follows the module's validator version; `1.6` pairs with
  `PSVRuntimeInfo2` (48 B). SOURCE-CONFIRMED for the layer's own values:
  `emit/shader.rs:942-946` writes `dx.version = dx.valver = (1,6)`,
  `emit/container.rs:182-200` writes the 48-byte info. The 1,315 accepted containers
  show the validator accepts that pairing. EXPERIMENTALLY-VERIFIED.
- The saved official `-dumpbin` dump of a translated container
  (`shaders-audit\d3e44e75.pc.asm.txt`, compute, accepted) confirms the module facts
  and the layer's PSV0 fields: `!dx.valver` (1,6), SM 6.6, runtime info v2
  (NumThreads 64,1,1; min/max wave 0/0xFFFFFFFF; UsesViewID false; signature counts
  0/0/0), and resource records CBV space 0 reg 0 kind 13 / raw SRV space 1 reg 255
  kind 11 — exactly the layer's `PSV0` (its name table is 4 B: the leading NUL only).
  A compute container has no semantic-name table, which is why the whole CS class
  passes.
- The game's own console containers (saved `.cdxil`; in the sampled ones the
  `PSV0` runtime info is 52 B = `PSVRuntimeInfo3`, i.e. the title's modules declare a
  validator version in the 1.8.x line) show the table layout the official writer uses:
  one appended name per arbitrary element, duplicate names included, offsets strictly
  sequential. In one vertex shader the element name offsets are 1, 8, 15, 23, 32, 41,
  50, ... (two `NORMAL` at 1 and 8, seven `TEXCOORD` at 32/41/50/59/68/77/86); a scene
  pixel shader shows the same for `COLOR`/`TEXCOORD`. Read-only structural fact; bytes
  not reproduced. EXPERIMENTALLY-VERIFIED.
- Corroborating public source: the 1.8.2405 release predates the DXC change that
  replaced PSV byte-comparison by a PSV content verifier (public DXC PR #6859,
  2024-08: https://github.com/microsoft/DirectXShaderCompiler/pull/6859), so that
  release regenerates the part and compares it; a semantic comparison would accept a
  deduplicated table because the strings are equal. INFERRED (from the release
  identity plus this observed behaviour: matching the writer's bytes is what the
  validator asks for, and the pre-fix part is semantically identical).

## 3. The layer's writer and the defect

`crates/victory-shader/src/emit/container.rs::psv` (SOURCE-CONFIRMED):

- lines 182-222: 48-byte `PSVRuntimeInfo2` (stage at +24, element counts at +28..30,
  vectors at +31..33, threads at +36..48) — matches the official layout.
- lines 223-232: resources in the module's order (CBV, sampler, SRV, UAV; the module
  metadata order is set at `emit/shader.rs:812-818,820-822`), 24-byte records.
- lines 233-267: the string table. It starts with the empty-name NUL, then for every
  element appends its name **only if not already present** (`find`, lines 240-246 and
  305-307); system values use offset 0. The semantic index table (lines 250-256,
  266-267) deduplicates index runs correctly.
- lines 268-301: element records (16 B: name offset, index, rows, start row,
  cols/start col/allocated, kind, component type, interp mode, stream/dynamic mask)
  and the input-to-output dependency tables.

The official writer instead appends one string per arbitrary element: the same
`TEXCOORD` appears again for the next element. The layer's dedup makes the table
shorter and all later name offsets smaller; because the validator regenerates the
whole PSV0 part and byte-compares it, any container with one repeated name is
rejected.

Correlation over the 80-sample (EXPERIMENTALLY-VERIFIED, 1:1):

| stage | sample | rejected | rejected with a repeated arbitrary name | accepted with one |
|---|---|---|---|---|
| CS | 20 | 0 | 0 | 0 |
| VS | 20 | 5 | 5 (`NORMAL`, `COLOR`, `TEXCOORD`) | 0 |
| PS | 20 | 9 | 9 (`COLOR`, `TEXCOORD`) | 0 |
| MS | 20 | 13 | 13 (`TEXCOORD`, `COLOR`) | 0 |

All 27 PSV0 deltas (PSV0 part bytes before -> after appending per element; every
difference is one or more repeated names):

```
0260409b... Vs 520->580 NORMAL,TEXCOORD   0299da0c... Vs 244->256 COLOR,TEXCOORD
05cd62db... Vs 368->440 TEXCOORD          06411d5a... Vs 228->236 TEXCOORD
17076288... Vs 352->404 TEXCOORD          00d00b00... Ps 672->744 TEXCOORD
010f09d6... Ps 228->236 TEXCOORD          012a82c0... Ps 848->980 COLOR,TEXCOORD
013b7132... Ps 164->172 COLOR             02c6cf86... Ps 236->252 COLOR,TEXCOORD
04c03f1f... Ps 500->528 TEXCOORD          055dd1a8... Ps 644->704 COLOR,TEXCOORD
05d9b480... Ps 772->876 COLOR,TEXCOORD    05dffa35... Ps 584->640 TEXCOORD
005fe88e... Ms 432->540 TEXCOORD          016f74d6... Ms 312->364 TEXCOORD
0384efa1... Ms 188->196 TEXCOORD          043dbac8... Ms 332->376 COLOR,TEXCOORD
04b9be37... Ms 352->404 COLOR,TEXCOORD    0750cb2d... Ms 352->404 COLOR,TEXCOORD
090efc0c... Ms 352->404 TEXCOORD          093c6454... Ms 552->708 TEXCOORD
0979c518... Ms 392->480 TEXCOORD          09c742c5... Ms 188->196 TEXCOORD
0a2ea81c... Ms 464->576 COLOR,TEXCOORD    0b150579... Ms 344->404 COLOR,TEXCOORD
0bd4d80a... Ms 416->508 TEXCOORD
```

The "after" sizes are exactly the size the official writer computes for the module
(runtime info + resources + one name per arbitrary element, padded + index table +
elements + view-id/dependency tables), which is why the regenerated part can match.

## 4. The patch experiment (EXPERIMENTALLY-VERIFIED, decisive)

Method: in memory only (no files written), for each saved emitted container
(`.dxil`): parse the DXBC parts, rebuild `PSV0` with the layer's writer layout but the
per-element string table (append name per arbitrary element in input -> output ->
patch/prim element order, pad to 4; re-point each element's name offset; everything
else byte-copied), rebuild the container with the layer's own hash
(`container::hash`, `emit/container.rs:335-368`; the probe reimplemented it and
reproduced the saved header digests on the sampled containers), then run the official
validator through the same `IDxcValidator` path.

Results:

- 80-sample: 53/80 accepted before, **80/80 after**.
- All 53 that passed before are **byte-identical** after (the change is a no-op for
  containers with no repeated name).
- For the 27 that failed, only the `PSV0` part differs; every other part is
  byte-identical.
- Full saved corpus (2,010 `.dxil`, including the 40 pixel-mask variants): 1,315
  accepted / 695 rejected before; **2,009 accepted / 1 after**. All 1,315 non-repeated
  containers are byte-identical after the patch.
- Message classification of the 695 before: 694 `Pipeline State Validation`, 1 a
  different error (section 7). Per stage before: CS 653/653, VS 126/192, PS 397/785,
  MS 139/380 accepted.

This also excludes other candidate fields: the same 1,315 accepted containers already
pin runtime info, resource records, signature elements, semantic indices, view-id
masks, dependency tables and the interleaving order; the only bytes the failing ones
needed changed were the name table and the offsets that point into it.

## 5. Why this is not a PSV version/generation mismatch

The 1.8.2405 validator is newer than the layer's validator-1.6 target, but it still
accepts `PSV0` v2 for a module declaring `dx.valver = (1,6)`, and 1,315 saved
containers prove that pairing. The layer's runtime info (48 B), resource stride (24 B)
and element stride (16 B) are all correct for that version. The rejected parts are not
rejected for their version; they are byte-different from the generated part of the
*same* version. INFERRED corroboration: the validator in the 1.8.2405 release
regenerates and compares the part (public DXC PR #6859, 2024-08, postdates the
release), so matching the official serialization is required — and section 4 shows it
is sufficient.

## 6. Minimal correct fix

In `crates/victory-shader/src/emit/container.rs::psv` (`psv`, lines 233-267, and the
now-unused `find` helper, lines 305-307):

1. Replace the "search the table, reuse the offset if found" branch with an append for
   every arbitrary element:

   ```rust
   let name = if e.kind == 0 && !e.name.is_empty() {
       let at = strings.len();
       strings.extend(e.name.bytes());
       strings.push(0);
       at as u32
   } else {
       0 // system values use the empty name at offset 0
   };
   ```

   i.e. keep the existing input -> output -> prim element order and the leading
   `vec![0u8]`; keep the `next_multiple_of(4)` padding and the semantic-index-table
   dedup (lines 250-256) unchanged. This is exactly the layout the console containers'
   writer uses (section 2).
2. Delete `find` (it has no other caller; `dead_code` would fail
   `cargo clippy -- -D warnings`).
3. Update the comment at line 233 to state the rule: one string per arbitrary
   element, duplicates included; the index table is what shares a name's indices.

No other file changes: the module metadata, container hash and all other parts are
unchanged, so the shader cache cannot serve stale translations in a new way (the
translator source hash `VICTORY_SHADER_SOURCE_HASH`/`VICTORY_TRANSLATOR` changes
automatically and is already in the cache key, `emit/mod.rs:458-479`,
`crates/victory-gpu/build.rs:22-75`). Compute containers are untouched (no elements ->
no strings). Emitted behavior is unchanged; only the emitted `PSV0` bytes (and
therefore each affected container's header digest) change.

## 7. Residual, not caused by and not fixed by this change

One saved mesh container, `72da0ba1efaec1e0` (`mesh`), is rejected both before and
after the PSV0 fix, on a different rule: "vertex plus primitive output size is greater
than 32768" (validator message, short quote). Facts: 22 output elements, 68 declared
components, declared maxima 128 vertices / 128 primitives, PSV0 name table also has
repeated `TEXCOORD`; the D3D12 budget 4 x 68 x align32(128) = 34,816 B > 32 KiB. This
is the layer's documented surrogate `shortcut:` at `emit/lower.rs:5373-5378` (outputs
past the cap even at the lane count are emitted with the lower maxima because drivers
take them; `VICTORY_MESH_OUTPUT_STRICT=1` refuses them). Official-validator parity for
that one container needs its own decision (drop/refuse/narrow the outputs), out of
scope for G5b; do not fold it into the PSV0 fix.

Also unchanged and still INFERRED-only: the PSV0 input-to-output dependency tables
encode the layer's "every output depends on every input" shortcut
(`emit/shader.rs:824-861`, `emit/container.rs:275-301`). The validator cannot see it as
wrong because it compares PSV0 against the module's own serialized view-id state,
which the layer generates from the same shortcut; a future true view-id-state change
must update both sides together or PSV0 parity will break.

## 8. Deterministic tests

(a) `#[cfg(test)]` in `emit/container.rs` (byte-literal; no GPU, no DLL, no game
data): `every_arbitrary_element_appends_its_semantic_name`. Build a `Psv` with two
outputs both named `TEXCOORD` (index 0 row 0 and index 1 row 1, 2 cols each, arbitrary
/ float), call `psv`, and assert:

- length 128 (4 info-size + 48 info + 4 resource count + 4 string length + 20 strings
  + 4 index count + 8 indices + 4 element stride + 32 elements);
- the string-length field at bytes 56..60 is 20, and the string table at bytes 60..80
  is `b"\0TEXCOORD\0TEXCOORD\0\0"` (leading empty name, then **two** entries; the
  old dedup gives 12 bytes and one entry);
- the two element records' name offsets (bytes 96..100 and 112..116) are 1 and 10.

This fails on today's writer (12-byte table, both offsets 1) and pins the official
rule. Optionally also assert a system-value element gets offset 0.

(b) env-gated official-validator corpus test (never CI data; skips when unset — the
`VICTORY_REF_PS` / `BCPACK_EXTERNAL_DIR` pattern). In `emit/mod.rs`'s test module or a
`validator_tests.rs`:

```rust
#[test]
#[cfg(windows)]
fn official_validator_rejects_no_psv0_part() {
    let Some(dir) = std::env::var_os("VICTORY_CONTAINER_DIR") else { return };
    let Ok(mut v) = super::validator::Validator::load(
        super::validator::Validator::default_path().as_deref()) else { return };
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "cdxil")).collect();
    files.sort();
    let mut rejected = Vec::new();
    for file in &files {
        let bytes = std::fs::read(file).unwrap();
        let Ok(shader) = super::translate(&bytes) else { continue };
        let mut container = shader.dxil.clone();
        if let Err(text) = v.validate(&mut container)
            && text.contains("Pipeline State Validation") {
            rejected.push((file.clone(), text));
        }
    }
    assert!(rejected.is_empty(), "{} PSV0 rejections: {rejected:#?}", rejected.len());
}
```

Run locally as
`VICTORY_CONTAINER_DIR=C:\work\victory-test\shaders-r2 VICTORY_DXIL=C:\work\gdkx-tools\scarlett\dxil.dll VICTORY_HOST_MAX_WAVE=32 cargo test --release -p victory-shader official_validator_rejects_no_psv0_part -- --nocapture`.
After this fix it must report zero PSV0 rejections over the 2,010 saved containers
(today: 694; the one mesh output-size case is not a PSV0 rejection and is reported
separately by the test's log, section 7). Tighten the test to zero rejections of any
kind once section 7 is decided.

## 9. Same-stage run needed (after the lead rebuilds)

The defect is offline-visible, so the acceptance run is the same offline stage, on a
binary rebuilt with the fix (`cargo build --release --locked -p victory` is the lead's
step; this task built nothing):

```powershell
$env:VICTORY_DXIL = 'C:\work\gdkx-tools\scarlett\dxil.dll'
$files = Get-ChildItem C:\work\victory-test\shaders-r2 -Filter '*.cdxil'
$sel = foreach ($stage in 'compute','vertex','pixel','mesh') {
    $files | Where-Object { $_.BaseName.Split('.')[-1] -eq $stage } |
        Sort-Object Name | Select-Object -First 20
}
& C:\work\victory\target\release\victory.exe translate $sel.FullName --validate --list --jobs 2
```

Expected after the fix: `containers 80`, `programs 80 translated of 80`, and the three
`DXIL` lines fully validated (CS 20/20, VS+PS 40/40, MS 20/20), with **no**
`validator: error: Container part 'Pipeline State Validation' ...` tally line. On the
full saved corpus expect 2,009/2,010 accepted (the one mesh output-size case of
section 7 remains until decided) and 0 PSV0 rejections; use batches of about 300 paths
(Windows' command-line length limit — 2,010 paths fail with "The filename or extension
is too long"; passing the directory whole would also feed the emitted `.dxil` files to
`translate`).

A title run is **not** required for acceptance: the change is confined to the emitted
`PSV0` bytes (the module and every other part are unchanged), the title path only
needs the container digest, and the current title runs already work with the old
bytes. If a run is scheduled anyway, it is a regression check, not an acceptance gate.

## 10. NDA / GPL-3.0 boundary

Only identities (shader names/hashes), sizes, offsets, version strings and short
diagnostic quotes are recorded; no game or GDK binary content, container bytes,
`-dumpbin` text, header text or NDA document text is in this file or was written
anywhere. The official validator and corpus stay local and opt-in, never a CI
dependency; the new test skips without its environment variables.
