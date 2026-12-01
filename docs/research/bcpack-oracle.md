# BCPack against the official codec: the oracle-parity failures were the test oracle's parse

Status: round 64 (2026-12-01), branch `feat/pc-native-memory`, area: instruction/format understanding
and translation (the BCPack decode path on the title's DirectStorage texture stream). This note records
a decision and its evidence; the round log entry is in `docs/engineering-worklist.md` ("round 64")
and the session summary in `docs/pc-native-memory-handoff.md` ("Round 93").

## 1. Question

The three `bcpack::tests::oracle_parity_*` tests failed at the start of the round: the optimized
decoder (`bcpack::decode`) and the in-repo reference implementation (`ref_oracle::decode`) disagreed
on real inputs. Worklist rounds 61-63 reduced the divergence to one BC7 record (ctrl table index 0,
mode 7, 2 subsets, 2-bit indices) where the outputs first differed at block byte 12 (index bits), and
asked which side was wrong: the shipped decoder or the test oracle. The earlier working assumption
was "the tests define the oracle, so the shipped decoder is wrong"; this round's evidence overturns
that assumption.

## 2. The official oracle

The 2026.10 GDKX package on `E:\` (read-only source material, never modified) ships the official
BCPack codec: `GXDK/bin/Scarlett/BCPack.dll` with exports `BCPackCompress`,
`BCPackCompressEx`, `BCPackDecompress` (the GDK analysis document lists it as a reference codec;
`BCPack.h` is at `GXDK/toolKit/include/Scarlett/BCPack.h`). It is NDA material: the DLL stays
outside the repository and no bytes derived from it are committed; only the method and the
independently derived results are recorded here (same rule as the analysis document's section 5/9).

Tooling (all outside the repository, under `C:\work\victory-test\bcpack-oracle\`):
a Python ctypes harness (`probe*.py`), a PE export/import dump (`pe.py`), and `objdump` (winlibs)
for the export prologue. Nothing on `E:\` was written.

Calling rules established this round:

- `BCPackCompress(bcIndex, &packedSize, output, outputSize, input, inputSize)` accepts `bcIndex`
  1..7 only and returns `E_INVALIDARG` (0x80070057) for null pointers (SOURCE-CONFIRMED: disassembly
  of the export at RVA 0x52a90, checks at 0x52a9a-0x52abb).
- The export passes its encoder a capacity of `min(outputSize, inputSize - 1)` (SOURCE-CONFIRMED:
  0x52ac7-0x52adc), and returns `E_FAIL` (0x80004005) with `*packedSize = ~0` when the stream does
  not fit (0x52aec-0x52af8). Consequence (EXPERIMENTALLY-VERIFIED): high-entropy blocks (random
  bytes, random BC7 modes) fail compression; slowly varying blocks succeed. The header's remark
  "pessimistic size (usually same as input buffer size)" is exact: a stream that is not smaller than
  the input is an error, not a larger buffer request.
- `BCPackDecompress(bcIndex, output, outputSize, packed, packedSize)` must be given
  `outputSize == blocks * block_size` for that format. A larger `outputSize` made it try to decode
  blocks the stream does not carry and it did not return (EXPERIMENTALLY-VERIFIED hang); with the
  exact size it returns `S_OK` and reproduces the input blocks bit-exactly.

## 3. Method and corpus

1. Generate valid BCn block streams that are compressible: BC1/BC3/BC4/BC5 block bytes with slow
   variation, BC6H blocks with mode codes 1..14 in the low bits, BC7 blocks with the least significant
   set bit at the mode position (all 8 modes, plus a mixed stream cycling modes).
2. `BCPackCompress` -> stream, `BCPackDecompress` -> blocks; require the roundtrip to be bit-exact
   (it was for all 37 vectors).
3. Feed the official stream to `victory-formats::bcpack::decode` (`Tables::builtin()`) and to
   `ref_oracle::decode`, and compare each against the original blocks.

The corpus (`C:\work\victory-test\bcpack-oracle\official_*.{packed,raw}`, 37 vectors, 51,131
packed bytes / 189,504 raw bytes): BC1 x3, BC3 x3, BC4 x3, BC5 x3 (64/256/300 blocks), BC6H modes
1..14 x256 blocks plus a mixed 2048-block stream (15), BC7 modes 0..7 x256 blocks, a mixed
2048-block stream and the first mode-6 256-block stream (10).

Reproduce the comparison (toolchain as the handoff records; the external directory is not in the
repository):

```
$env:RUSTUP_TOOLCHAIN='1.98.1-x86_64-pc-windows-gnu'
$env:PATH='C:\dshtools\winlibs\mingw64\bin;' + $env:PATH
$env:BCPACK_EXTERNAL_DIR='C:\work\victory-test\bcpack-oracle'
cargo test -p victory-formats --lib external_packed_streams -- --ignored --nocapture
```

## 4. Result before the fix

- The optimized decoder matched the official blocks on **all 37 vectors** (every format, every BC6H
  mode, every BC7 mode, strip boundaries at 300 blocks).
- Of the two vectors available before the fix (BC1 and BC7, 256 blocks each), the reference oracle
  matched the official BC1 blocks and differed on BC7: first difference at block 0 byte 8 (index
  bits). The fix is confined to the BC7 dictionary parse, which is the only place the two table
  parsers differed, so no other format was affected (SOURCE-CONFIRMED: the diff is inside
  `ref_oracle`'s BC7 entry parse only).

Therefore the shipped decoder was right and the in-repo reference oracle was wrong. The fix changed
test-only code; the title path did not change.

## 5. Root cause

`ref_oracle::RefTables::parse` (inside `#[cfg(test)] mod ref_oracle`, so test-only) read each BC7
dictionary entry as "skip one u16, then 31 i16", i.e. it discarded the *widths word* that the table
file stores after the two width bytes. Microsoft's decoder (and the optimized `Tables::parse`) reads
32 u16 words: the widths word is pixel 0's index, the stored indices land one pixel late, and the
last spills into set 1, which no dictionary entry uses because set 1 has 0 index bits. This quirk was
already documented in the optimized parser and locked by `bc7_dictionary_indices_line_up`
("checked against BCPack.dll"), but the reference oracle still had the older reading. So the three
failing tests were false failures caused by the test harness, not by the decoder.

The measured one-block case (worklist rounds 61-62) is the reproduction: after the fix its optimized
and reference outputs are both `80,ff,e4,19,53,85,40,c3,b3,18,b7,45,f7,d6,8c,fa` (previously the
reference produced `...f3,56,d1,fc`).

## 6. Change

- `ref_oracle::RefTables::parse`: the BC7 dictionary reads the 32 words exactly like Microsoft's
  decoder and the optimized parser (comment records the quirk).
- `external_packed_streams`: new ignored, env-gated diagnostic that decodes the official corpus and
  prints, per vector, whether the optimized decoder and the reference match the official blocks.
- `find_bc7_divergence` (round 61-62 diagnostic) kept and marked superseded; it is the reproduction
  record and now prints `first None`.
- No production code changed.

## 7. Verification (EXPERIMENTALLY-VERIFIED)

- `cargo test -p victory-formats --lib`: **84 passed / 0 failed / 9 ignored** (before: 81 passed /
  3 failed / 7 ignored).
- `cargo test -p victory-formats --lib bcpack::`: 15 passed / 0 failed / 5 ignored, including the
  three previously failing `oracle_parity_*` tests and `bc7_dictionary_indices_line_up`.
- `external_packed_streams` over the 37-vector official corpus: optimized == official and
  reference == official on every vector (`our==official: None, oracle==official: None`).
- The three source-label boundaries: the official codec's behaviour is DOCUMENT-SUPPORTED (GDK
  analysis, official codec listed as reference) and EXPERIMENTALLY-VERIFIED (roundtrip + per-vector
  comparison); the dictionary layout is SOURCE-CONFIRMED (`bcpack.rs` parse + the existing
  `bc7_dictionary_indices_line_up` test); the fixture-generation rules are INFERRED from BCn format
  tables and validated by the official roundtrip.

## 8. Open questions / next

- The test-only stream encoder (`ref_oracle::lanes` + `fragment`, used by `stream()` to make
  fixtures out of random records) is not validated against the official codec: this round's early
  probe fed repo-encoded streams to `BCPackDecompress` and got different index bytes on a 1-block
  BC1 stream (and a hang on a 2-block stream when the output size was wrong), so the fixture encoder
  is probably not bit-compatible. UNKNOWN which side; it is test-only and does not affect the title.
  The official-compressor corpus now available is the right tool to settle it if the parity tests
  should use official fixtures rather than self-made ones.
- `BCPackCompressEx` has no declaration in `BCPack.h`; its signature and purpose are UNKNOWN.
- The corpus is regenerable from the DLL and the scripts recorded above; per `docs/asset-policy.md`
  it is not committed (no reference data in the tree, and the BCn blocks here are synthetic).
- Next in this area (unchanged priority): the GDKX corpus factory for the shader path (XBCH v3 /
  FSSM 0x101 containers from the official dxc) and the remaining header calibrations
  (`d3d12_xs.h`/`d3d12shader_xs.h` vs victory-gpu tables).
