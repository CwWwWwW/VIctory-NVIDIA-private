# G4 audit: what the official XG / layout oracle can verify in the layer

Status: audit opened 2026-12-02 by the G4 auditor for task-25 of the GDKX workstream
(`docs/research/gdkx-start-plan.md` G4, lines 265-318). Read-only: **no oracle call was made, no code
changed, no build, no test run, no title run, no E: write, no artefact saved**. Repository inspected:
`feat/pc-native-memory` at HEAD `9ed674d`, clean tree when first read. Deliverable: this file only.

Evidence labels: DOCUMENT-SUPPORTED (cited section of an E: analysis document), SOURCE-CONFIRMED
(repository source), EXPERIMENTALLY-VERIFIED (recorded run/test artefact), INFERRED, UNKNOWN.

## 1. What "the layer" is on the compare side

The XG layout facts live in one arithmetic used by four surfaces; the oracle can be compared against
each, but they must agree with each other (a correction anywhere is a correction everywhere):

| Surface | File:symbol | What the oracle compares against |
|---|---|---|
| Title-facing XG API | `crates/victory-hle/src/modules/xg.rs` (20 exports, module list at 1370-1397; test asserts 20 at 1939) | Every served layout function's outputs: suggested mode, `LayoutOut`/`PlaneOut`/`MipOut` fields, size/alignment, copies, tiling, buffer layout, tile shape, validations |
| Layout arithmetic | `crates/victory-formats/src/texture.rs` (`Swizzle` 35-110, `Layout::new` 564-593, `linear` 595-632, `tiled` 634-815, `configure_xor` 817-835, `format` 1362-1391, `layout_swizzle` 1426-1441, `suggest_swizzle` 1462-1480, `Texture::new` 1523-1568) | size, alignment, plane count/offset/usage, mip offsets/sizes/tail, pitch, padding, element addresses, tile/detile bytes |
| Device footprint / placement | `crates/victory-gpu/src/resource.rs` `texture_layout` 164-190, `footprint` 192-236, `layout_footprint` 238-247 | The same numbers: the device sizes and aligns title resources with this formula, so a wrong layout is also a wrong placement/title-memory accounting, not only a wrong HLE answer |
| Host upload / detile | `crates/victory-gpu/src/texture.rs` (staging 2990-3128; footprints from the PC driver 3029-3044; `fill_plane` 1680-1724; XOR-mode title textures not uploaded, 3013-3016; held levels/tail 2021-2045) | Element addresses and tile/detile byte order through the official copy methods (0x40/0x48). Host staging row pitch is a PC-driver property and is *not* an XG fact |

Out of the compare side: host heap descriptor records (view descriptors), PC staging pitch,
DCC/BVH/shuffle (not modelled), and anything the layer deliberately refuses.

## 2. Oracle capability and the call contract the E: documents establish

DOCUMENT-SUPPORTED, `E:\GDK-2026.10-全解析与改造全集.md`:

- **§3.4 (lines 290-301)**: `xg_xs.dll` (GXDK/bin/Scarlett, 27 exports) loads and is callable on PC;
  the recorded recipe is `XGInitializeLibrary -> XGSetHardwareVersion(4/5) ->
  XGSuggestSwizzleMode / XGCreateTexture2DComputer`, then the computer's size/alignment methods; the
  measured example is BC7 1024² mips=11: `64KB_S_X -> 1,441,792 B / 64 KiB`, `4KB_S -> 1,400,832 B /
  4 KiB`. It lists what else can be compared (DCC, DirectStorage shuffle, BVH, §4.D) and states the
  NDA rule: the binaries and reference data stay local, the repository holds "our own expected
  values".
- **§4.A11 (line 376)**: the layer has only part of `XG_SWIZZLE_MODE` (the full enum includes
  `4KB_Z=4`, `64KB_Z=8`, `_T`/`_X`, `VAR_*`); the official computer structs
  `XG_RESOURCE_LAYOUT / XG_PLANE_LAYOUT / XG_MIPLEVEL_LAYOUT` are the authority for the layer's
  computer object and slot order; use the oracle for all-format/all-swizzle layout comparison.
- **§3.2 (line 167) and §4.A11 (line 377)**: the GDK docs carry 345 XG pages including the
  `XGSuggestSwizzleMode` rules and a `TextureAddressComputer` method table; line 134 records that
  the header has the complete XG structs (layout/plane/mip/tile-shape/BVH/DCC).
- **§4.D1 (473-475)**: the recorded P0 method is a byte-wise layout comparison over a
  (format, size, mips, array, samples, swizzle) grid, recording official size/alignment/mip
  offsets/plane layout; the first official numbers are in §5.2; NDA risk noted.
- **§4.D2 (477-478)**: the suggest rules are already closed against the oracle (worklist round 59);
  the remaining rows become test vectors from independently derived rules.
- **§4.D3 (480)**: DCC/CMask has official encode/decode functions plus a `cmask-decoding` docs page;
  the layer must decide supported vs correct degradation.
- **§4.D6 (486)**: DirectStorage texture shuffle can be compared with
  `XGShuffleTextureBufferForDirectStorage`.
- **§5.2 (545-578)**: the recorded call recipe (line 547: `XGInitializeLibrary() ->
  XGSetHardwareVersion(4/5) -> XGSuggestSwizzleMode(desc, flags, &out) /
  XGCreateTexture2DComputer(desc, &comp) -> vtable[3] GetResourceSizeBytes() /
  vtable[4] GetResourceBaseAlignmentBytes()`); the official suggest table (549-562); the official
  texture size/alignment table (564-578: nine rows, twelve size/alignment pairs); line 578 says the numbers are directly usable as
  expected values locally and the repository keeps "our own expected values/rules".
- **§5.4 (line 599)**: loadability matrix, row `xg_xs.dll` = loads + callable.
- **§5.5 (line 610)**: package identity (GDK edition 261000, 10.0.26100.9661); the oracle path must be
  stated by that version, not by content.

What that fixes, per computer-object slot (this matters because the harness must call only slots it
can trust):

| Slots | Status | Basis |
|---|---|---|
| 0x00 AddRef, 0x08 Release, 0x10 layout, 0x18 size, 0x20 alignment | DOCUMENT-SUPPORTED | `E:` §5.2 recipe calls vtable[3]/[4] as the repo indexes them; the title calls 0x08/0x10 (SOURCE-CONFIRMED, `xg.rs:6-9`) |
| 0x30 element offset, 0x40 copy-in, 0x48 copy-out, 0x50 tiling | SOURCE-CONFIRMED | title call sites (`xg.rs:6-9`; element-offset comment `xg.rs:603-606`) |
| 0x28 mip offset, 0x38 texel coordinate, 0x58 view descriptor, 0x60 IsTiledResource, 0x68 swizzle pattern, total length | INFERRED / UNKNOWN | `xg.rs:237-239` ("the rest follow the library's older public shape"); module doc 6-9 ("the other slots log and fail"); the header/docs (E: §3.2 line 167, §4.A11 line 376) are the authority, not an oracle call |

Export coverage: the analysis document lists 27 exports (main §3.4 line 293); the layer serves 20
(module list `xg.rs:1370-1397`, asserted at 1939). The rest include the descriptor computer, the two
BVH computers, the DCC encode/decode functions, the DirectStorage shuffle and the bank-rotation /
swizzle-conversion helpers; G4's oracle can characterise some of them, but whether the layer serves
them stays a separate decision (Table B15-B17).

**Saved artefacts**: none in this environment. The E: documents name the original session's
`notes/gdk/test-xg-oracle2.py` and `notes/gdk/evidence/` (main doc lines 214-215); those paths do not
exist in this workspace (checked read-only). The oracle itself is present at
`C:\work\gdkx-extract\gxdk\Microsoft GDK\261000\GXDK\bin\Scarlett\xg_xs.dll` (547,272 B, header
`xg_xs.h` 52,886 B); the audit listed it but did not load it. `C:\work\gdkx-tools\` has no `xg\`
directory, so the task below creates the harness and CSV outside the tree; nothing is saved by this
audit.

## 3. Table A - facts with recorded official values

All layer assumptions are in the files of §1. "MATCH-INFERRED" = this audit reproduced the published
number from the layer's documented algorithm by hand; the oracle run itself is still NOT STARTED.

| # | Settable fact | E: citation | Layer's current assumption | Status | Deterministic test/vector method |
|---|---|---|---|---|---|
| A1 | Swizzle suggestion `XGSuggestSwizzleMode` | §3.4 (294); §4.D2 (477-478); §5.2 table 549-562; docs page line 279 | `suggest_swizzle` `texture.rs:1443-1480`; `xg::XGSuggestSwizzleMode` `xg.rs:73-134` | **MATCH, CLOSED** (worklist round 59, EXPERIMENTALLY-VERIFIED: 36 formats + 15 hle tests + one title run; in-repo vectors `texture.rs:1711-1732`, `xg.rs:1563-1601`) | Oracle grid: flags {0,1,2} × layout {0,1,2,3,0x100\|mode} × dimension × format × extent/mips/array/samples; compare `0x100\|mode`. Rows still UNKNOWN: flags > 2, UAV+depth combined, reserved+UAV, MSAA variants (worklist round 59 line 202) |
| A2 | Texture size | §3.4 (294); §4.D1 (473-475); §5.2 table 564-578; TL;DR line 30 | `Layout::tiled` 634-815 / `linear` 595-632; `Texture::size` `Texture::new` 1523-1568; `xg::layout` out.size `xg.rs:363` | **MATCH-INFERRED**, oracle NOT STARTED (plan G4 line 315: only the §5.2 numbers so far) | Oracle `GetResourceSizeBytes` (0x18) + `XGComputeTexture*DLayout` over the grid; diff against `Texture::size` (and against the device rounding, `resource.rs:241-247`) |
| A3 | Alignment | §5.2 align column 566-578 | `Layout.alignment` = block bytes (64 KiB/4 KiB/256 B; `texture.rs:626,809`); `Texture` = max plane (`1560-1562`); `xg.rs:364,738` | **MATCH-INFERRED** (align = the mode's block size in every recorded row) | Oracle alignment slot 0x20 per grid row; also check the device's `desc.alignment.max(...)` rule |
| A4 | Compressed (BC) format surface sizes | §5.2 BC rows 570-572, 575 | `format()` 1362-1391 (bytes/block/stencil), block=4 through `Texture::new`; BC layout tests 1887-2028 | **MATCH-INFERRED** for the recorded rows; format-support matrix NOT STARTED | Oracle grid over the layer's format table (including console formats 116-120/189-191); S_OK/E_INVALIDARG and size/align diff; support asymmetric accepts are defect candidates |

Hand derivation used for A2/A3 (recorded here so the implementation task can re-derive, not copy):
linear = 256-byte rows packed smallest-mip-first; tiled = block dims from log2(block bytes) and
log2(element bytes), mip sizes padded to blocks, mip tail = one block. Reproduced exactly, e.g.:
BC7 1024² mips=11 64KB_S_X = 1 MB + 256 KB + 64 KB + 64 KB (tail) = 1,441,792 / 65,536;
BC7 same 4KB_S = 1 MB + 256 KB + 64 KB + 16 KB + 4 KB + 4 KB (tail) = 1,400,832 / 4,096;
RGBA8 1920×1080 mips=11 64KB_S_X = 135+40+12+4+1+tail blocks = 193 × 64 KiB = 12,648,448;
RGBA8 512×512 mips=10 array=6 64KB_S_X = 22 blocks × 6 × 64 KiB = 8,650,752;
D32 1920×1080 = the RGBA8 numbers; BC1 1920×1080 64KB_S_X = 29 × 64 KiB = 1,900,544;
all 4 KiB_S rows likewise match their published numbers. Every E: §5.2 row reproduced.

## 4. Table B - facts the oracle can settle, no recorded value (all NOT STARTED)

| # | Settable fact | E: citation | Layer's current assumption | Status | Deterministic test/vector method |
|---|---|---|---|---|---|
| B1 | Plane layout: count, usage, offset, plane sizes, stencil plane, no metadata planes | §4.D1 (473, plane layout is part of the official output); §5.2 has only the D32 size row | `Texture::new` planes 1523-1568 (depth then stencil; stencil offset = depth size rounded to stencil alignment); `Plane` 1500-1506; shortcut no HTILE/CMASK/FMASK/DCC 1511-1520; `xg::layout` usage 1/7/8 `xg.rs:370-389`; test `depth_stencil_is_two_planes` `texture.rs:2455-2474` | UNKNOWN | Oracle layout for depth/stencil formats (with/without stencil, array, mips); compare plane count/offset/usage/size through raw-`LayoutOut` differential pairs or header-confirmed field offsets; the DCC metadata planes are row B16 |
| B2 | Padding / padded dimensions | §4.D1 (mip offsets); §5.2 sizes encode it (e.g. 1080 → 1152 rows) | `padded_dim` `texture.rs:154-159`; pitch/rows `718-720` (tiled), `604-605` (linear); `Mip` 161-177; `MipOut.padded` `xg.rs:301` | UNKNOWN | Oracle per-mip padded dims / rows / pitch (field offsets after header confirmation) and independent re-derivation from per-mip offsets and total size |
| B3 | Row pitch (texels / bytes) | §4.D1; §3.2/§4.A11 (struct field); §5.2 records no pitch | `Mip.pitch` (elements/blocks) 634-786; `MipOut.pitch_texels = pitch*block`, `pitch_bytes = pitch*element_bytes` `xg.rs:299-300`; host staging pitch is the PC driver's (`texture.rs:3029-3044`) and the detile compares it (`1690-1693`) | UNKNOWN | Oracle layout pitch per mip, or infer from offsets of a height-1 texture; compare tiled pitch (padded to block) and linear 256-byte row pitch. Host staging pitch is out of scope |
| B4 | Mip layout: per-mip size/offset/slice size, tail start, tail offsets and tail x/y positions | §4.D1 (mip offsets); §4.A11 (`XG_MIPLEVEL_LAYOUT`); §5.2 sizes imply the tail | `Layout::tiled` 680-786 (GetMipTailDim / GetMaxNumMipsInTail / tail position); `Mip`/`Tail` 161-184; `mip_out` `xg.rs:292-336` (in_tail, tail_position, slice_size, 256-byte tail alignment); tests `mip_tail_comes_first` 2283, `tiled_tail_only_mips` 1857, `layouts_match_addrlib` 2346-2425, `xg::layout_and_copies` 1793-1893 | UNKNOWN vs oracle (SOURCE-CONFIRMED vs addrlib only; `layouts_match_addrlib` is public-reference evidence, not official-oracle evidence) | Byte-level oracle: official copy-in (0x40) of a known linear pattern into the computer's tiled memory, then our `Layout::detile` must reproduce it; official copy-out (0x48) of our detiled bytes must round-trip. This verifies placement without trusting our `MipOut` offsets. Plus `GetMipLevelOffsetBytes` (0x28) after header confirmation |
| B5 | Compressed/linear surface byte placement (tile/detile) | §4.D1 (byte comparison) | `Layout::tile/detile` 1080-1216 with block formats; `fill_plane` `texture.rs:1680-1724`; tests 1887-2028, 2109, 2174, 2229 | Sizes MATCH-INFERRED; byte placement UNKNOWN | Same copy round-trip with BC1/BC7/BC4-6, odd extents, arrays, 3D |
| B6 | 64 KiB tile shape and subresource tiling | §3.4 (293, `XGComputeTileShape` export); §4.D1; §3.2/§4.A11 (tile-shape struct) | `XGComputeTileShape` `xg.rs:1267-1338` (derives shape from our own `Layout`); `tiling` 0x50 `xg.rs:507-601`; tests `xg.rs:1737-1753`, 1793-1893 | UNKNOWN (repo tests pin our own formula) | Oracle `XGComputeTileShape` grid (dimension/format/element bytes/samples); 0x50 outputs for 64 KiB modes; raw-output differentials |
| B7 | Buffer layout | §3.4 (293, `XGComputeBufferLayout` export); plan G4 line 304 asks to settle it | `XGComputeBufferLayout` `xg.rs:1166-1215`: size = `byte_width` rounded up to 64 KiB, alignment 64 KiB, 1 plane/mip, pitch = byte_width; test 1417-1429 pins that assumption. Stale module doc lists buffer layouts as "not served" (`xg.rs:14-17`) although the export exists (1384) | UNKNOWN | Cheapest oracle experiment: plain exported function over byte widths {0,1,63,64,65,1000,65535,65536,65537,...}; record size/alignment/pitch/mips/planes/dimension; diff against the layer |
| B8 | Full `XG_SWIZZLE_MODE` enum and what the computers accept | §4.A11 (376: `4KB_Z=4`, `64KB_Z=8`, `_T`/`_X`, `VAR_*`; layer has only part) | `Swizzle` constants `texture.rs:39-55` (16 modes only); `block_log2` returns None for the rest 57-67; `Layout::new` refuses 564-593; `layout_swizzle` accepts any `0x100\|mode` 1438 | UNKNOWN; a title using 0x104/0x108/... gets E_INVALIDARG from the computer today (harmless or not is untested; no title-call census of layout fields) | Oracle `XGCreateTexture*Computer` / `XGComputeTexture*DLayout` with swizzle 0..31 (and `0x100\|mode`) × a few formats/extents; record HRESULT + outputs; classify GFX10-valid modes. Header/docs give the enum names (E: §3.2 line 167) |
| B9 | Hardware version / XOR pipe configuration | §3.4 (294: `XGSetHardwareVersion(4/5)` in the recorded recipe); §4.A11 (`_T`/`_X` modes); docs 345 pages | `XGSetHardwareVersion` stores the value but **never uses it** (`xg.rs:787-801`); XOR patterns are selected from the user-chosen console, not the title's version: `xg.rs:213-218` → `console.rs:18-23`; device path same `resource.rs:4944-4947`; `configure_xor` `texture.rs:817-835` with `XOR_PATTERNS` 226+ for 8/4 vs 32/8 pipes | UNKNOWN; if version 4/5 names Lockhart/Anaconda, a title that sets it and a user-selected other console disagree on XOR addresses (a streaming-texture corruption class the E: §4.D2 warns about) | Oracle: create an XOR-mode computer under version 4 vs 5, call the title-confirmed element-offset slot 0x30 and copies 0x40/0x48 for a few coordinates; if outputs differ, the version selects the pipe/packer configuration and can be compared to our two `PipeConfig` tables; if identical, version semantics stay UNKNOWN and the header/docs decide |
| B10 | `LayoutOut`/`PlaneOut`/`MipOut` official sizes and field offsets | §3.2 line 167 + §4.A11 (376: official computer structs are the authority); repo-surface §2.15 line 322 asks whether 0x1b40/0x6c8/0x70 are the official sizes | Asserts `MipOut == 0x70`, `PlaneOut == 0x6c8`, `LayoutOut == 0x1b40` (`xg.rs:288-290`); `MipOut` comment says its tail fields "follow the library's older public shape" (237-239) | Sizes UNKNOWN (asserted only); field roles partly INFERRED | Guard-sentinel measurement: allocate e.g. 0x2000 (MipOut), 0x2000 (PlaneOut), 0x4000 (LayoutOut) buffers filled with 0xa5, call the official layout method (0x10), scan for the last non-sentinel byte = official write extent; combine with the read-only header's struct sizes in a G1-style calibration. Differential pairs (descriptors differing in one field) assign field roles |
| B11 | Computer object method slots/order and total length | §3.2 line 167 (docs `TextureAddressComputer` method table); §4.A11 (376); repo-surface §2.15 lines 313-316/323 | `VTABLE` 22 entries `xg.rs:1340-1368`: 14 known methods 0x00-0x68 plus 8 spares 0x70-0xa8; `beyond()` logs/E_NOTIMPL 910-917; test 1403-1415; module doc 6-9 says only Release/layout/copies/tiling are called | PARTIAL: 0x00-0x20 DOCUMENT-SUPPORTED, 0x30/0x40/0x48/0x50 SOURCE-CONFIRMED (title), 0x28/0x38/0x58/0x60/0x68 INFERRED, total length UNKNOWN | Not an oracle-call question (calling unknown slots is unsafe): the header/docs settle order and length; then the newly known slots' behaviour can be oracle-compared, and the copies (already safe) give the byte-level check |
| B12 | Reserved / tiled layout (2 and 3) computer behaviour | §5.2 (556-557 suggest row for layout 2); §4.D1; worklist round 59 line 189 ("whether the console's computer uses the display mode for layout 2 is UNKNOWN") | `layout_swizzle` maps both 2 and 3 to `SW_64KB_S` (`texture.rs:1400-1437`); `suggest_swizzle` gives 0x10a for 2 (1470); `XGCreateTextureComputer` marks layout 2 tiled (`xg.rs:163`); test asserts layout 2 size == layout 0x109 size (`xg.rs:1607-1653`) | UNKNOWN (test asserts our own assumption) | Oracle differential: official computer for layout=2 vs `0x109` vs `0x10a` on identical descs; compare size/alignment and the copy-in/detile byte order. If layout 2 equals 0x10a, our standard-mode size/pitch for reserved resources is wrong (title-visible for streamed textures) |
| B13 | D3D11-style descriptions and caller-supplied pitch | §3.4 (293: `XGCreateTexture{1,2,3}DComputer`, `XGComputeTexture*DLayout` exports) | `Texture1d/2d/3dDesc` `xg.rs:895-951` (40/52/44 B, no static asserts); `create_classic` 1063-1089 accepts only pitch 0 or the layout's own row pitch (else E_NOTIMPL); `compute_layout` 1106-1134 | UNKNOWN (struct layout and pitch contract inferred; no recorded official output for these entry points) | Oracle: run the E: §5.2 cases through the classic computer first (if our desc struct is right they must reproduce the published numbers - a self-validating fixture), then a pitch grid (0, own, own+64, arbitrary) to establish the official contract; diff HRESULT/size/align |
| B14 | Deprecated optimal-mode and validation functions | §4.D2 (477: the older optimal function was the previous guessed rule; suggest is newer); §3.4 (293 exports) | `XGComputeOptimalSwizzleMode` `xg.rs:1142-1164` uses `layout_swizzle` (not `suggest_swizzle`); `XGComputeOptimalDepthStencilSwizzleMode` 1229-1247; `XGValidateDepthStencilSwizzleMode` 1252-1255 (only `SW_64KB_Z_X`, samples 1/2/4/8); `XGValidateDescriptor` 1260-1265 (only dwords 4 or 8; fields not checked - explicit shortcut comment 1259); tests 1432-1446, 1785-1789 | UNKNOWN vs oracle; the deprecated functions' official answers were never recorded | Oracle grid per function (dimension/format/extent/samples/bind/misc/tiled); record outputs/HRESULT; do **not** assume the deprecated function equals the corrected suggest rules |
| B15 | Descriptor computers, `XGCreateTextureComputerFromDescriptor`, view descriptors | §3.4 (293 export); §4.A11 (376; descriptor computers explicitly unserved - decide per case); repo-surface §2.15 lines 315-316 | Not exported/served (module doc 14-17; export list 1370-1397); `GetTextureViewDescriptor` (slot 0x58) refused with E_INVALIDARG and zeroed dwords `xg.rs:678-698` (deliberate: host heap records differ); `XGValidateDescriptor` is served with a shortcut | NOT STARTED / deliberate refusal | Oracle `XGValidateDescriptor` grid on synthetic dwords establishes the 4-vs-8-dword contract (16/32 B) as a decision input; the host view path is a design decision (map to host heap or keep refused), not an oracle question |
| B16 | DCC / CMask metadata planes | §4.D3 (480: `XGEncodeDCC/XGDecodeDCC/XGDecodeDCCSurface` + `cmask-decoding` doc); §3.4 (295); §3.2 line 277 (docs include DCC/CMask decoding) | Deliberately not modelled: shortcut `texture.rs:1508-1520` (no HTILE/CMASK/FMASK/DCC; console render targets and depth buffers are larger than here); `Texture::new` makes only data+stencil planes | NOT STARTED (deliberate); impact: the console sizes/offsets a title may pool from are larger than our numbers; the device uses the same smaller layout consistently, and the host GPU renders these, so no title failure has been attributed to it | Oracle layout for RT/DS descriptions incl. metadata if the computer exposes it, plus DCC encode/decode vectors; docs page for the metadata layout. Record a supported/degraded decision before any code |
| B17 | DirectStorage texture shuffle | §4.D6 (486); §3.4 (293 export) | Not served (module doc 17) | NOT STARTED, P2 | Oracle `XGShuffleTextureBufferForDirectStorage` with synthetic tile buffers; compare against the dstorage request/layout expectations with the dstorage owner |

## 5. Closed vs not started (recorded status)

**Closed (do not redo)**
- `XGSuggestSwizzleMode` flags/layout/UAV rules: worklist round 59, EXPERIMENTALLY-VERIFIED
  (36 `victory-formats` texture tests + 15 `victory-hle` xg tests + one same-stage title run, no
  device removals). In-repo vectors: `texture.rs:1711-1732`,
  `suggested_swizzles_match_the_official_table`; `xg.rs:1563-1601,1607-1653`.
- The layout algorithm against a **public reference**: `layouts_match_addrlib` (`texture.rs:2346-2425`)
  pins addrlib-derived size/first-tail-mip/FNV address hash on 21 hand-written cases. This is strong
  SOURCE-CONFIRMED evidence but it is *not* official-oracle evidence; the plan's own status line
  ("size/alignment/planes NOT STARTED as a recorded round", G4 line 315) stays true.
- All of the layer's own structural tests (mip/copy/tiling/refusal) are self-consistency tests; they
  keep the formula stable but cannot close an official comparison.

**Not started**
- Official size/alignment comparison round (only the E: §5.2 numbers exist outside the tree; this
  audit hand-derived all nine rows (twelve pairs) as a match, status INFERRED).
- Every row of Table B: plane layout, padding, pitch, mip offsets/tail, compressed byte placement,
  tile shape/tiling, buffer layout, full swizzle enum, hardware version/pipe config, computer struct
  sizes/field offsets, slots beyond 0x20, reserved-layout computer behaviour, D3D11-style contract,
  deprecated optimal/validation functions, descriptor computers, DCC/CMask, shuffle.
- No title-call census exists of the layout field values / XG functions a title actually calls (this
  is what B8's impact depends on).

**Deliberately unserved (decision, not "not started" rescue)**: descriptor-based computers/validation,
DCC/CMask metadata, BVH computers, DirectStorage shuffle. Buffer layouts are served but unverified,
and the module doc still lists them as unserved (stale; see §8 item 1).

## 6. Recommended first implementation task: G4a - XG layout oracle grid, env-gated diff, recorded vectors

This is the first G4 *implementation* task (workstream order keeps G1a first per plan §6 lines
513-518; G4 follows G1/G2). It changes tests, comments and one research record only - no dispatch,
no title-visible constant, no title run - and it produces the harness every later G4 item reuses.

**Why first on the three axes**
- Correctness impact: the same formula sizes and places every title texture on the device
  (`resource.rs:164-247`) and feeds every XG answer; a wrong size/mip/pitch offsets every array
  element and every streamed texture (the class the E: §4.D2 calls the root cause of
  streaming-texture corruption).
- Evidence strength: E: §4.D1 calls this the highest cost/performance comparison; the oracle is
  present and documented callable; the first nine official rows already exist (E: §5.2) and all
  hand-derive to our formula, so the harness starts from a known-good sanity set and the remaining
  classes (offsets/pitch/planes/tail/buffer/struct sizes) are exactly the unrecorded part.
- Safety: tests/comments only, no D3D12 path, no title run, no E: write; the in-repo changes are
  disjoint from the shader/memory work.

**Scope (one reviewable commit)**
- Out of tree (never committed): `C:\work\gdkx-tools\xg\oracle\layout_grid.py` (ctypes; calls
  only the E:-documented slots 0x18/0x20 and the title-confirmed slots
  0x08/0x10/0x30/0x40/0x48/0x50; writes
  CSV under `C:\work\gdkx-tools\xg\derived\`), plus the guard-sentinel struct-size probe.
- New record: `docs/research/xg-layout-oracle.md` - grid definition; harness path; GDK version and
  DLL path (by version, not content); CSV SHA-256; per-class our-vs-official tables; numbered
  mismatches with file:symbol, expected/actual, impact, minimal proposed fix; UNKNOWN list; the
  derivation method (no oracle bytes, no NDA text).
- `crates/victory-formats/src/texture.rs` test module: add `layouts_match_the_official_rows` pinning
  the E: §5.2 rows as **independently hand-derived** expected values with the derivation in comments
  (no oracle value quoted as such); this keeps the oracle-reachable formula honest when the oracle
  is absent.
- `crates/victory-hle/src/modules/xg.rs` test module: env-gated `external_layout_oracle` (ignored by
  default) that reads `XG_ORACLE_DIR`, **skips cleanly when unset** (return, not `expect`; do not
  copy the panicking `BCPACK_EXTERNAL_DIR` form), parses the CSV, and reports mismatch classes.
- `crates/victory-hle/src/modules/xg.rs` comment fix only: correct the stale "not served" module doc
  (buffer layouts / depth-stencil validation are served) and note the `XGSetHardwareVersion` no-op.
- The record settles these four sub-items (worklist round 59/plan G4): (i) reserved layout 2 vs
  0x109 vs 0x10a differential; (ii) `XGComputeBufferLayout` grid; (iii) official
  `MipOut`/`PlaneOut`/`LayoutOut` write extents by guard sentinel; (iv) hardware version 4 vs 5
  element-offset/copy differential if the header-confirmed slots allow it safely.

**Acceptance criteria**
1. The harness reruns from the recorded path against the same extracted GDK 2026.10 oracle and
   reproduces the recorded CSV (SHA-256 recorded in the note); E: untouched and read-only.
2. `docs/research/xg-layout-oracle.md` contains, per class (suggest/size/alignment/planes/mips/
   pitch/tail/tiling/buffer/struct sizes/HW version/full enum), our-vs-official rows and a numbered
   mismatch list (or an explicit "0 mismatches" per class with the count of cases compared).
3. `cargo test -p victory-formats --lib texture` and `cargo test -p victory-hle --lib xg::` pass;
   exact counts recorded; the env-gated test passes/skips cleanly with `XG_ORACLE_DIR` unset on a
   bare runner (proved in the record), so CI has no GDK dependency.
4. The in-repo official-row vectors are hand-derived and self-contained (no CSV, no DLL, no oracle
   dump); a reader can recompute each expected number from the derivation comment.
5. No production behaviour change in this commit; every proven mismatch becomes a numbered defect
   with a minimal-fix proposal and a separate follow-up commit. A fix that changes a title-visible
   XG answer or a dispatched value needs a same-stage run under the memory round's comparator rules
   (the exception rule of plan §1.1); this first task does not.
6. `cargo xtask policy --staged` passes; nothing binary/CSV/DLL/header text/PDB-derived/NDA text is
   added; LF endings; files stay under policy size limits; the record cites E: sections, not quoted
   text.
7. The commit message states the verification method (oracle called locally, GDK 2026.10
   build 10.0.26100.9661, only derived facts committed) and that the repository values are
   independently derived; the lead commits.
8. Rollback: revert the one commit; delete the out-of-tree scripts/CSV. Nothing in the runtime path
   depends on the harness.

## 7. NDA / GPL-3.0 boundary (binding for the task)

- **Committable**: independently derived facts - scalar sizes/alignments/mip offsets/pitches/plane
  counts/tail start, enum values/acceptance matrices, method-slot orders and struct sizes - each with
  the derivation/verification method in the record and commit message; our own hand-derived expected
  values; our own synthetic vectors; the env-gated test code. Precedent: `native.rs:1-69` and the
  round-59 suggest rules (`texture.rs:1443-1480`).
- **Not committable**: `xg_xs.dll`/`xg_xs.lib`, any GDK binary, header text/comments/enum blocks
  (including `xg_xs.h`), the oracle CSV/JSON or any reference-data dump, ISA/disassembly,
  PDB-derived names, NDA documentation text, E: analysis-document text (cite sections/line numbers
  only), game/container bytes. E: main doc §3.4 line 300 and §5.2 line 578 say the reference data
  stays local and the repository holds our own expected values; `public-gdk.md` lines 16, 148 and
  156 fix XG as NDA and integration mode A (headers/docs as ABI reference, mode C not acceptable).
- **Oracle use**: local development only, never CI, never shipped; the test reads a path from
  `XG_ORACLE_DIR` and skips when unset (the plan's G4 boundary, lines 308-312). `E:` is read-only;
  no write/move/delete/extract under `E:\2026.10-GDKX-10.0.26100.9661`; no binary copies.
- **GPL-3.0**: no Microsoft binary or part enters the tree; the derived facts are facts; the harness
  is our own code outside the tree.

## 8. Discrepancies and open questions the task must carry

1. `xg.rs` module doc (11-17) lists "buffer layouts, depth-stencil mode validation" as not served,
   but both are exported and implemented (1384, 1386); stale doc, record-only fix in G4a.
2. `XGSetHardwareVersion` is stored and never used (xg.rs:787-801); XOR addressing follows the
   user-chosen console instead. UNKNOWN whether a title observes the difference (Table B9).
3. Reserved-layout computer mode (Table B12) is the one UNKNOWN the worklist already names; its
   result decides whether our streamed-texture size/pitch is title-visible.
4. Full swizzle enum (Table B8): whether any title passes the missing modes (4KB_Z/64KB_Z/VAR_*) is
   UNKNOWN and would need a title-call census or a same-stage log, not just the oracle.
5. Struct sizes (Table B10) and slots beyond 0x20 (Table B11) are header/docs facts, not oracle
   facts; do not ask the oracle to confirm what it cannot safely expose.
6. DCC/CMask (B16) and descriptor computers (B15) are decisions, not verification gaps: the plan's
   rule "decide per case, do not invent" (plan G4 status lines 317-318) still binds.

## 9. Inputs read for this audit (all read-only)

- `E:\GDK-2026.10-全解析与改造全集.md`: TL;DR lines 18-44; §3.1/§3.2 lines 267-301; §4.A11/A12
  375-383; §4.D1-D6 471-486; §5.2 545-578; §5.4/5.5 lines 594-612.
- `E:\repo-surface.md`: §2.15 lines 303-325; §5 row 10 line 728; §6 lines 746-777.
- `E:\public-gdk.md`: lines 12, 16, 68, 146-156 (NDA/XG classification and integration modes).
- Repository (HEAD `9ed674d`, clean): `crates/victory-hle/src/modules/xg.rs`; `crates/victory-formats/
  src/texture.rs`; `crates/victory-gpu/src/texture.rs`; `crates/victory-gpu/src/resource.rs`;
  `crates/victory-gpu/src/console.rs`; `crates/victory-formats/src/bcpack.rs` (external-oracle test
  pattern 3779-3824); `docs/research/gdkx-start-plan.md`; `docs/engineering-worklist.md` round 59
  (lines 170-204).
- Filesystem listings only (no oracle load): `xg_xs.dll` 547,272 B and `xg_xs.h` 52,886 B under the
  extracted GDK 2026.10 tree; `C:\work\gdkx-tools` contains no `xg\` directory.

No build, test, title run, oracle call, E: write or commit was made; the only file written is this
deliverable.
