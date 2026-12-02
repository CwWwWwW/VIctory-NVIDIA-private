# G4a: XG layout oracle grid - results record

Status: oracle round executed 2026-12-02 by the G4a runner (task-26 of the GDKX workstream,
plan G4 lines 265-318, audit `docs/research/xg-layout-oracle-audit.md`). Branch
`feat/pc-native-memory` at HEAD `e5079dd`. **No repository code was changed, nothing was
committed, no build, no cargo, no title run, no E: write.** The harness and the oracle CSV live
outside the tree (`C:\work\gdkx-tools\xg\`) and are never committed; this file contains only
independently derived facts, sizes and the method that produced them - no DLL bytes, no header
text, no E: document text, no disassembly.

Evidence labels: DOCUMENT-SUPPORTED (cited E: section), SOURCE-CONFIRMED (repo file:symbol),
EXPERIMENTALLY-VERIFIED (this run, recorded artefact), INFERRED, UNKNOWN.

## 1. Method

**Oracle.** Local official `xg_xs.dll` of the extracted GDK edition 261000 build
10.0.26100.9661 (E: §5.5 line 610), at
`C:\work\gdkx-extract\gaming-tools\Microsoft GDK\bin\Scarlett\xg_xs.dll` (547,272 B, x64),
identified by **version, not content**; read-only, never copied. `E:` was not written.

**Call recipe** (ctypes, x64 Python; each case in a fresh child process so a load/ABI failure or
a crash is recorded as data): `XGInitializeLibrary()` -> `XGSetHardwareVersion(4 | 5)` -> one
creator per case (`XGCreateTexture{1,2,3}DComputer`, `XGCreateTextureComputer`,
`XGComputeTexture{1,2,3}DLayout`, `XGComputeBufferLayout`, `XGSuggestSwizzleMode`,
`XGComputeOptimalSwizzleMode`, `XGComputeTileShape`, `XGValidateDepthStencilSwizzleMode`) -> the
computer's documented/title-confirmed slots: 0x08 Release, 0x10 layout, 0x18 size, 0x20
alignment, 0x30 element offset, 0x40 copy-in, 0x48 copy-out, 0x50 tiling. `XGInitializeLibrary()`
returned S_OK once and S_FALSE when repeated (DOCUMENT-SUPPORTED §3.4 line 294). No computer
query failed; every refusal recorded below is an HRESULT from the library, not a harness
failure.

**Slot-safety split (per audit §2).** Slots 0x18/0x20 are DOCUMENT-SUPPORTED (E: §5.2 recipe);
0x08/0x10/0x30/0x40/0x48/0x50 are SOURCE-CONFIRMED title call sites (`xg.rs:6-9,603-606`).
0x28 was added only after the read-only header confirmed the class method order (audit B11);
0x38 was probed only to characterise it. No other slot was called.

**ABI facts fixed this run (independently derived; committable).** In/out struct sizes used:
`XG_TEXTURE1D_DESC` 0x28, `XG_TEXTURE2D_DESC` 0x34, `XG_TEXTURE3D_DESC` 0x2C,
`XG_RESOURCE_DESC` 0x38, `XG_BUFFER_DESC` 0x18, sample desc 8; official output structs
`XG_MIPLEVEL_LAYOUT` 0x70, `XG_PLANE_LAYOUT` 0x6C8, `XG_RESOURCE_LAYOUT` 0x1B40; the computer
class has 14 virtual methods at 0x00-0x68 (vtable byte length 0x70) in the order AddRef,
Release, GetResourceLayout, GetResourceSizeBytes, GetResourceBaseAlignmentBytes,
GetMipLevelOffsetBytes, GetTexelElementOffsetBytes, GetTexelCoordinate, CopyIntoSubresource,
CopyFromSubresource, GetResourceTiling, GetTextureViewDescriptor, IsTiledResource,
GetSwizzlePatternInfo. **Guard-sentinel measurement** (buffer of 0xA5, larger than the struct,
0x10 called, last changed byte located): write extent exactly **0x1B40 = 6,976**, with **no**
untouched 8-byte word inside that extent - so the output struct is exactly 0x1B40 and every
field (including the ones the layer does not model) is written. This closes audit B10's
struct-size question in the affirmative.

**Compare side (the layer).** Our own Python re-derivation of the documented layer arithmetic
(`victory-formats/src/texture.rs` `Layout::new`/`linear`/`tiled` 564-815, `Texture::new`
1516-1568, and `victory-hle/src/modules/xg.rs` `mip_out`/`layout` 292-391), plus its XOR address
arithmetic re-derived from the repository's own XOR pattern tables (source parsed to an
out-of-tree JSON) and its acceptance rule (`mode_allowed`, xg.rs 229-235). The re-derivation was
validated first against **all 12 E: §5.2 size/alignment pairs** (12/12 reproduced) before any
comparison. This is a re-derivation, not a crate run (no build was permitted).

**Harness files** (out of tree): `C:\work\gdkx-tools\xg\oracle\oracle_abi.py` (ABI/ctypes),
`derive_layout.py` (layer re-derivation incl. XOR patterns), `layout_grid.py` (grid + compare),
`parse_xor.py` (repo pattern tables -> JSON). **Artefacts**: CSV
`C:\work\gdkx-tools\xg\derived\layout_grid.csv` (2,214 rows), SHA-256
`97736f560d385e81da4693af3201b35ac6dfe4b258d73d7fb1a7f916f519d69e`; machine summary
`derived\compare_summary.json`; run log `derived\run.log`. Rerun:
`python C:\work\gdkx-tools\xg\oracle\layout_grid.py` (~4 min, all children exit cleanly);
re-compare without re-running the oracle: `layout_grid.py --compare-only`.

**Grid** (258 cases, 2,214 rows): E: §5.2 rows (12); 2D mode/format/mip/array/MSAA variants (39);
depth/stencil inc. metadata-probe rows (26); 1D/3D (13) and buffer (14); D3D12-style layout-field
differentials inc. reserved/tiled, DCC/deny flags (37); suggest (18); tile shape (17); deprecated
optimal (10); validate-depth-stencil (10); safe-slot probe cases (10); copy-in/out byte cases (10);
full swizzle enum 0..31 (32); hardware-version differentials (5); struct probe (1); tiling (4).
## 2. Oracle results as derived constants

### 2.1 E: §5.2 fixture reproduced (self-validation)

Measured with `XGCreateTexture2DComputer` + slots 0x18/0x20 (size / alignment in bytes); all
rows also returned 1 plane and the same value through `XGComputeTexture2DLayout`:

| case | format | extent | mips | swizzle (input) | size | align |
|---|---|---|---|---|---|---|
| a01 | R8G8B8A8_UNORM 28 | 1920x1080 | 11 | 0x19 64KB_S_X | 12,648,448 | 65,536 |
| a02 | 28 | 1920x1080 | 11 | 0x05 4KB_S | 11,235,328 | 4,096 |
| a03 | BC7_UNORM 98 | 1920x1080 | 11 | 0x19 | 3,801,088 | 65,536 |
| a04 | 98 | 1920x1080 | 11 | 0x05 | 2,879,488 | 4,096 |
| a05 | BC1_UNORM 71 | 1920x1080 | 11 | 0x19 | 1,900,544 | 65,536 |
| a06 | 71 | 1920x1080 | 11 | 0x05 | 1,458,176 | 4,096 |
| a07 | D32_FLOAT 40 | 1920x1080 | 11 | 0x19 | 12,648,448 | 65,536 |
| a08 | 40 | 1920x1080 | 11 | 0x05 | 11,235,328 | 4,096 |
| a09 | 28 | 512x512 array 6 | 10 | 0x19 | 8,650,752 | 65,536 |
| a10 | 98 | 1024x1024 | 11 | 0x19 | 1,441,792 | 65,536 |
| a11 | 98 | 1024x1024 | 11 | 0x05 | 1,400,832 | 4,096 |
| a12 | 28 | 64x64 | 1 | 0x1B 64KB_R_X | 65,536 | 65,536 |

All 12 pairs equal the E: §5.2 values **and** the layer re-derivation: 12/12. This is the
EXPERIMENTALLY-VERIFIED fixture the audit asked for (`docs/research/xg-layout-oracle-audit.md`
lines 98-106); the oracle run changes their status from hand-derived (INFERRED) to recorded.

### 2.2 Per-mip constants (size / offset / row pitch)

Derived by the layer algorithm and confirmed 1:1 by the oracle (`MipLevel.SizeBytes/OffsetBytes/
PitchBytes/AlignmentBytes/IsMipTail/MipTailOffsetElements*`):

- **BC7 1024x1024, 11 mips, 64KB_S_X** (a10): total 1,441,792 / 65,536; standard mips 3, tail 8;
  mip0 = {size 1,048,576, offset 393,216, pitch 4,096 B, align 65,536}; mip1 = {262,144, 131,072,
  2,048, 65,536}; mip2 = {65,536, 65,536, 1,024, 65,536}; mips 3..10 are in the tail block, offsets
  32,768 / 16,384 / 8,192 / 4,096 / 2,048 / 1,536 / 1,280 / 1,024, sizes 32,768 / 8,192 / 2,048 /
  512 / 256 / 256 / 256 / 256, pitch 512 / 256 / 128 / 64 / 64 / 64 / 64 / 64 B, alignment 256.
- **R8G8B8A8_UNORM 1920x1080, 11 mips, 64KB_S_X** (a01): first tail mip 5; standard mips
  0..4 = sizes 8,847,360 / 2,621,440 / 786,432 / 262,144 / 65,536, offsets 3,801,088 / 1,179,648 /
  393,216 / 131,072 / 65,536, row pitches 7,680 / 4,096 / 2,048 / 1,024 / 512 B, padded rows
  1,152 / 640 / 384 / 256 / 128; tail mips 5..10 same offset ladder as the BC7 case scaled
  (32,768 / 16,384 / 8,192 / 4,096 / 2,048 / 1,536).
- **Linear layouts match too**: ROW_MAJOR 2D 1920x1080 m11 (D3D12 layout 1, case e21) and
  layout-field 0x100 LINEAR 1024x1024 m11 (e19) reproduced the layer's smallest-mip-first linear
  arithmetic exactly (size/alignment/mip offsets/pitch), and the layer's `MipOut.offset`
  ladder is what the oracle reports. No mismatch class was found in linear layout.

### 2.3 Plane layout and metadata planes (audit B1/B16)

Data-plane layout (count, usage 1 default / 7 depth / 8 stencil, plane sizes, base offsets,
alignment, bytes/element, standard/tail mip counts) matched the layer everywhere **once the
metadata planes are accounted for** - including: D24S8 -> depth then stencil at the depth size
rounded up to the stencil alignment; D32 single plane; arrays; 3D; linear and tiled.

**New, measured: metadata planes appear when MipLevels == 1** (the layer's deliberate shortcut
omits them, `texture.rs:1508-1520`). Planes are laid out in this order: metadata first at
offset 0, then the data planes.

| case | request | official planes (usage / size / offset / alignment) | total size |
|---|---|---|---|
| c22 | D32 1024^2 mips=1, DS bind, 64KB_Z_X | 4 HTILE 65,536 @0 align 16,384; 7 data 4,194,304 @65,536 align 65,536 | 4,259,840 |
| c11 | D32 1920x1080 mips=1 | 4 HTILE 196,608 @0; 7 data 8,847,360 @196,608 | 9,043,968 |
| c24 | D24S8 1024^2 mips=1 | 4 HTILE 65,536 @0; 7 data 4,194,304 @65,536; 8 stencil 1,048,576 @4,259,840 | 5,308,416 |
| c23 | D16 512^2 mips=1 | 4 HTILE 16,384 @0; 7 data 524,288 @65,536 | 589,824 |
| c20 / e34 | RGBA8 1024^2 mips=1 RT, 64KB_R_X | 1 data 4,194,304 @0; **2 COLOR_MASK 8,192 @4,194,304 align 4,096** | 4,202,496 |
| c21 | D32 1024^2 mips=1 + D3D11 misc NO_DEPTH_COMPRESSION 0x100000 | 1 plane (HTILE suppressed); 7 data 4,194,304 | 4,194,304 |
| e37 | D32 1024^2 mips=1 + D3D12 DENY_COMPRESSION_DATA 0x300000 | HTILE still present (same as c22) | 4,259,840 |
| e36 | D32 1024^2 mips=1 + D3D12 DENY_DEPTH_STENCIL_HTILE 0x80000000 | 1 plane (HTILE suppressed) | 4,194,304 |
| c26 | D24S8 mips=1 + NO_STENCIL_COMPRESSION 0x200000 | HTILE still present (same as c24) | 5,308,416 |

For all multi-mip depth/stencil/RT cases in the grid (mips >= 2) the oracle reported **no**
metadata plane (e.g. c03 D24S8 1920x1080 mips=11: exactly the 2 data planes; e07/e35 RT mips=11:
1 plane). MSAA depth (c19, D32 64^2 4x mips=1) returned a HTILE plane 16,384 and a degenerate
zero-sized data plane with total size 0 - its meaning is UNKNOWN; not modelled.

### 2.4 Buffer layout (audit B7)

`XGComputeBufferLayout` measured rule: ByteWidth = 0 -> E_INVALIDARG (0x80070057); otherwise
SizeBytes = **ByteWidth exactly** (not rounded), BaseAlignmentBytes = **4** for a plain buffer
and **65,536** when the description carries MISC_TILED (0x08000000), MipLevels = 1,
**Planes = 0**, Dimension = 1 (buffer). Bind/CPU-access/structure-stride flags did not change
the numbers. Samples: (1 -> 1/4), (63 -> 63/4), (64 -> 64/4), (65 -> 65/4), (1000 -> 1000/4),
(65535 -> 65535/4), (65536 -> 65536/4), (65537 -> 65537/4); (1000 + tiled -> 1000/65,536);
(65537 + tiled -> 65537/65,536).

### 2.5 Tiling (audit B6)

Reserved/tiled RGBA8 1024x1024 mips=11 (layout field 2, explicit 0x109, and classic
MISC_TILED): `GetResourceTiling` = S_OK, num_tiles_for_resource = 86 (== size / 65,536),
packed-mip desc {standard 4, packed 7, tiles for packed 1, start tile 0}, standard tile shape
128x128x1, subresource 0 tiling {8x8x1 tiles, start tile index 22}. Non-tiled 3D 64^3:
E_NOTIMPL (0x80004001). The layer's own tiling formula was not compared (out of this task's
compare side); these numbers are the official constants for a later tiling comparison.

### 2.6 Copy-in/out byte placement (audit B5)

10 cases, all with S_OK copy-in and copy-out: BC7 1024^2 64KB_S_X mip 0 and tail mip 10, BC1
1920x1080 64KB_S_X mip 5, R8G8B8A8 1920x1080 64KB_S_X / 4KB_S / 64KB_Z_X / 64KB_S (non-XOR) /
LINEAR / 64KB_R_X, 128x128 64KB_Z_X. **Round-trip data region exact: 9/9 executed cases** (the
LINEAR/BC7 case is refused at create - see D10). For every case, 79 sampled elements were
compared between the official tiled bytes and the layer re-derivation's element address: **79
checked, 0 mismatched** - tile/detile byte placement and tail placement are correct for these
XOR and non-XOR modes, compressed and uncompressed, standard and tail mips. This is the
strongest EXPERIMENTALLY-VERIFIED result of the round.

### 2.7 Slots 0x28/0x30/0x38

- **0x28 `GetMipLevelOffsetBytes(plane, mip)`**: equals the layout's plane BaseOffsetBytes +
  MipLayout[mip].OffsetBytes - 99/99 sampled (plane 0 and stencil plane, standard and tail mips,
  several formats). Layer's `layout()` output is consistent with that composition.
- **0x30 `GetTexelElementOffsetBytes(plane, mip, x, y, z, sample)`**: for **plane 0** the layer
  re-derivation's element addresses match 772/772 sampled (XOR modes with hardware version 4
  mapping to the layer's 8-pipes/4-packers table, non-XOR modes, 3D thick, arrays, BC formats,
  odd extents). For the **stencil plane (plane 1)** the official value is **plane-relative**
  (measured: D24S8 1920x1080, plane 1 base offset 12,648,448, mip 0 offset 1,245,184 -> 0x30
  returns 1,245,184, while 0x28 returns 13,893,632); the layer adds the plane base in
  `element_offset` (`xg.rs:626`) -> 100/100 sampled stencil-plane comparisons differ. Defect
  candidate D3.
- **0x38 `GetTexelCoordinate`**: works for linear single-mip layouts; for every tiled layout it
  returned E_INVALIDARG (0x80070057) for all 772 sampled element offsets; on a linear 11-mip
  layout it returned coordinates inconsistent with 0x30's offsets. Its contract is **UNKNOWN**
  here; the layer serves a source-confirmed inverse (`texel_coordinate`, xg.rs:640-676) and no
  title is known to call it (`xg.rs:6-9`), so this is carried as an open question, not a defect.

### 2.8 Hardware version and XOR pipe configuration (audit B9) - settled

`XGSetHardwareVersion(4)` and `XGSetHardwareVersion(5)` (header enum: 4 = Scarlett Lockhart,
5 = Scarlett Anaconda - a derived fact) produce **different** 0x30 element offsets for XOR modes.
Measured with the layer's two source-confirmed XOR tables:
- version 4 == layer **8 pipes / 4 packers** table, version 5 == layer **32 pipes / 8 packers**
  table, on all in-bounds coordinates of 5 vectors (RGBA8 1024^2 64KB_S_X, 64KB_R_X, 4KB_S_X,
  64KB_S_T; BC7 1024^2 64KB_S_X): 0 mismatches.
- Example (RGBA8 1024^2 mips=1 64KB_S_X, coordinates (0,0) (1,0) (0,1) (4,0) (0,4) (8,8) (16,0)
  (0,16) (32,32) (64,64)): version 4 -> 0, 4, 16, 128, 64, 768, 3072, 1024, 13056, 49152;
  version 5 -> 0, 4, 16, 128, 64, 768, 2048, 1024, 8192, 52224.
- **The version is read per call, not captured when the computer is created**: one computer
  object queried before and after a version switch returns the two different lists.
This closes the audit's open question: the version selects the pipe/packer configuration of XOR
addressing. The layer stores the version and never uses it (`xg.rs:787-801`), and derives XOR
from the user-selected console instead. Defect candidate D12.
### 2.9 Full swizzle enum (audit B8)

For R8G8B8A8_UNORM 1024x1024 mips=1 through `XGCreateTexture2DComputer` (`XG_SWIZZLE_MODE`
numeric):
- **accepted**: 0 LINEAR (align 256), 1 256B_S / 2 256B_D (align 256), 5 4KB_S / 6 4KB_D (4,096),
  9 64KB_S / 10 64KB_D (65,536), 17 64KB_S_T / 18 64KB_D_T (65,536), 21 4KB_S_X / 22 4KB_D_X
  (4,096), 24 64KB_Z_X / 25 64KB_S_X / 26 64KB_D_X / 27 64KB_R_X (65,536); all returned
  size 4,194,304.
- **accepted but not modelled by the layer**: **28 (VAR_Z_X) and 31 (VAR_R_X)**, size 4,194,304,
  **alignment 131,072** (128 KiB). Layer `Swizzle::block_log2` (texture.rs:57-67) returns None
  for them -> the computer answers E_INVALIDARG where the official library lays them out. D11.
- **refused** by the oracle for this description: 3 (64KB_Z), 4 (4KB_Z), 7 (4KB_R), 8 (64KB_Z),
  11..16 (_R and _T variants), 19, 20 (256B/4KB _T variants), 23 (4KB_R_X), 29 (VAR_S_X),
  30 (VAR_D_X). The layer's refusal set (block_log2 None plus `mode_allowed`) differs only for
  28/31; 23 is refused by both (the layer serves no pattern for it).

### 2.10 Suggest / deprecated optimal / depth-stencil validation

- **XGSuggestSwizzleMode**: 14/18 match the layer's rule (round-59 closed set included). Measured
  differences (all S_OK): layout field 3 (64KB_STANDARD) -> **0x105 (4KB_S)** for performance and
  memory-footprint flags, layer says 0x109; layout field 2 (reserved) + depth/stencil flags ->
  **0x118 (64KB_Z_X)**, layer says None/refuses. Cases f12, f16, f17, f18.
- **XGComputeOptimalSwizzleMode** (deprecated; oracle answers now recorded, audit B14): 6/10
  match. UAV bind -> **27 (64KB_R_X)** (layer 5); tiled misc flag -> **10 (64KB_D)** (layer 9);
  tiled depth -> **24 (64KB_Z_X)** (layer 0xFFFFFFFF/no mode); dimension 0 (not a texture) ->
  **0 (LINEAR)** (layer 0xFFFFFFFF). Cases h06, h07, h08, h10.
- **XGValidateDepthStencilSwizzleMode**: 9/10 match. Difference: R8G8B8A8 + 64KB_Z_X + 1 sample ->
  **S_OK** (official does not require a depth format for this pair here); layer returns
  E_INVALIDARG (xg.rs:1252-1255 checks the format list). Other sampled formats/modes agree. D9.

### 2.11 Acceptance (HRESULT) differences, both directions

Official **accepts** where the layer refuses (layer returns E_INVALIDARG): b23 RGBA8 64x64
mips=6 samples=4 64KB_R_X (oracle returns a 1-mip, 65,536/65,536 layout - it collapses the mip
chain for MSAA); c02 D32 depth bind + 64KB_S_X; c09 D32 depth bind + 4KB_S (official accepts
non-Z modes for depth-flagged textures and returns the same arithmetic the layer would compute
if it allowed them); e08 D3D12 layout 2 (reserved) + depth flag -> official returns a 64KB_Z_X
(24) layout of 5,636,096/65,536 where the layer refuses.
Official **refuses** where the layer accepts: e02 D3D12 layout 3 (64KB_STANDARD) -> E_INVALIDARG
(layer maps 3 -> 64KB_S and accepts); e11 3D + layout 2 -> E_INVALIDARG; e24 reserved + 4x MSAA
-> E_INVALIDARG; e26/e27 reserved layout + ALLOW_DCC flag -> E_INVALIDARG; k09 BC7 + LINEAR ->
E_INVALIDARG (layer's linear path accepts block formats); d04 1D 4096 + 4KB_S -> E_INVALIDARG
(layer accepts tiled 1D). Cases c02/c09/e08/b23 are title-visible refusals; the reverse cases
are title-visible invalid layouts. D10.

### 2.12 Layout-field mismatches over the 120 layer-accepted layout cases

20 cases match every modelled field; 81 differ **only** in the bank-rotation fields and/or 2D
tail-position fields (D4/D5); 19 differ structurally (metadata planes D2, reserved-mode swizzle
field D6, usage labels for depth formats without the DS bind flag D13, plus the buffer class
counted separately: 13/13 buffer cases differ in size/alignment/plane count D1). Totals by field:
bank mask/bytes 533+533 occurrences, tail x/y 298+281, size 24, plane count 25, usage 38,
swizzle-mode field 65, the rest are the metadata-plane cascade.

- **Bank rotation** (D4): official `BankRotationAddressBitMask` = 57,344 and
  `BankRotationBytesPerSlice` = 8,192 for every mip of R8G8B8A8 1920x1080 64KB_S_X; the layer's
  `MipOut` leaves both 0 (`xg.rs:256,292-336`). The library also exposes
  `XGComputeBankRotationAddress` (not served by the layer); no title-call census exists.
- **2D tail positions** (D5): for a 2D tail mip the official layout fills
  `MipTailOffsetElementsX/Y` (e.g. a01 mip5 X=64, mip6 Y=64, mip10 X=8 Y=16; a10 mip3 X=32,
  mip4 Y=32, ...), while the layer's `mip_out` only writes a tail position for thick 3D
  (`xg.rs:326-328`), leaving 0 for 2D tails; the tail byte offsets themselves match.

### 2.13 Struct sizes / write extents (audit B10) - no defect

Guard sentinel: 0x10 writes exactly **0x1B40** bytes with no untouched 8-byte word; this confirms
the repo's asserts MipOut 0x70 / PlaneOut 0x6C8 / LayoutOut 0x1B40 (`xg.rs:288-290`) and the
field offsets used above. The only structural mismatch found in this area is the missing bank
rotation data (D4) and tail position fill (D5), not the shape.

## 3. Defect candidates (numbered; no code changed this round)

Each is oracle-vs-layer; severity is title impact. Fix proposal is for a follow-up G4 task and
needs the plan's comparator rule only where it changes a title-visible answer.

- **D1 (P2) `XGComputeBufferLayout` answers device placement, not the official library** -
  `xg.rs:1181-1215`. Official: size = ByteWidth, align 4 (65,536 only with MISC_TILED), 1 mip,
  **0 planes**, no plane/mip data. Layer: size = ByteWidth rounded up to 65,536, align 65,536,
  1 plane with pitch/elements filled. Impact: a title that sizes an upload/readback buffer from
  this export over-allocates (harmless) but sees a different alignment and a non-empty plane
  record (could assert); no title call is known yet (UNKNOWN). Fix: return ByteWidth / (4 or
  65,536) / mips 1 / planes 0, no plane data; keep the device footprint
  (`victory-gpu/src/resource.rs`) separate, it is not this API.
- **D2 (P1/P2, deliberate shortcut - decision needed) metadata planes missing** -
  `texture.rs:1508-1520` (`shortcut:` no HTILE/CMASK/DCC). Quantified: for MipLevels==1 the
  official layout adds HTILE (usage 4) first for depth/stencil formats and CMASK (usage 2) after
  the data for render targets, with the constants in §2.3; the layer's size/plane count/offsets
  are then short by that plane (e.g. D24S8 1024^2 mips=1: official 5,308,416 / 3 planes, layer
  5,242,880 / 2 planes; RGBA8 RT 1024^2 mips=1: 4,202,496 / 2 planes vs 4,194,304 / 1 plane).
  The classic NO_DEPTH_COMPRESSION (0x100000) and D3D12 DENY_DEPTH_STENCIL_HTILE (0x80000000)
  suppressions do remove it, so the layer can at least mirror the suppression decision. Impact:
  titles pool memory from these answers; host GPU does not consume the metadata, so no host
  corruption is expected, but the HLE answer is not console truth and plane offsets differ.
  Fix: decide supported vs degraded per plan G4 rule, then add the metadata plane with these
  constants (or document the degradation in the layer and the plan).
- **D3 (P1) slot 0x30 element offset is resource-relative in the layer, plane-relative in the
  oracle for non-zero planes** - `xg.rs:607-632` returns `p.offset + at`; the official value for
  the stencil plane omits the plane base (0x28 includes it, 0x30 does not; measured 100/100).
  Impact: a title addressing stencil through 0x30 double-counts the plane base with the layer's
  answer; no title call is in the module doc's call-site list, but the header wording says
  resource base, so this needs a decision rather than an automatic change. Fix: return the
  layout's plane-relative element offset (keep 0x28 as is) and update the comment; add the
  measured vectors.
- **D4 (P2) bank-rotation fields never filled** - `xg.rs:256` fields exist but stay 0; oracle
  fills mask 57,344 / bytes-per-slice 8,192 (R8G8B8A8 1920x1080 64KB_S_X, all mips; other 64 KiB
  modes similar). `XGComputeBankRotationAddress` is also unserved. Impact: UNKNOWN (no title-call
  census). Fix needs the bank-rotation rule (not derived this round); track as UNKNOWN sub-item,
  do not invent.
- **D5 (P2) 2D tail mip positions not filled** - `xg.rs:292-336` writes tail position only for
  thick 3D. Oracle fills `MipTailOffsetElementsX/Y` for 2D tails (values above). Impact: a title
  reading the position fields (only meaningful when OffsetBytes == 0 per the header, which is why
  the layer skipped them) sees 0; sizes/offsets are correct. Fix: fill them from the same tail
  arithmetic for 2D too; low risk.
- **D6 (P1) reserved/tiled layout field 2 and layout 3** - `layout_swizzle`, texture.rs:1426-1441
  maps 2 and 3 to `SW_64KB_S` (9). Measured: `XGCreateTextureComputer` lays layout 2 out with
  reported `SwizzleMode` **10 (64KB_D)** for normal/RT/UAV and **24 (64KB_Z_X)** for depth flags
  (sizes/offsets equal the layer's for the non-depth cases); layout 3 is **refused** by the
  computer (E_INVALIDARG) while the layer accepts it. Impact: layout 2 size/pitch are right, but
  the SwizzleMode field the title reads from the layout is wrong, and reserved depth (e08) is
  refused by the layer but laid out by the oracle; layout 3 acceptance is the reverse. Fix: map
  layout 2 by resource type (64KB_D / 64KB_Z_X), accept reserved depth, and refuse layout 3 in
  the computer (or verify a title needs it); add vectors.
- **D7 (P2) suggest rule gaps** - `suggest_swizzle`, texture.rs:1462-1480: layout 3 -> oracle
  0x105 (4KB_S) vs layer 0x109; layout 2 + depth flags -> oracle 0x118 (64KB_Z_X) vs layer None.
  Fix: extend the closed rule with these two measured rows (independent-rule wording needed).
- **D8 (P2) deprecated optimal rule gaps** - `XGComputeOptimalSwizzleMode`, xg.rs:1142-1164 uses
  `layout_swizzle`: UAV -> 27, tiled -> 10, tiled depth -> 24, non-texture dimension -> 0
  (LINEAR). Do not assume the deprecated function equals the suggest rules (audit B14) - these
  are separate official answers.
- **D9 (P3) depth-stencil validation too strict on format** - `xg.rs:1252-1255` requires the
  depth format list; oracle returned S_OK for R8G8B8A8 + 64KB_Z_X + 1x (other sampled pairs
  agreed). Fix: match the measured contract (needs a small follow-up grid to pin whether the
  format is ignored entirely).
- **D10 (P1/P2, acceptance set) computer acceptance diverges** - accept list: b23, c02, c09,
  e08; refuse list: e02, e11, e24, e26/e27, k09, d04 (details §2.11). Each is a title-visible
  HRESULT difference. Fix: decide per case (plan rule 'decide per case, do not invent'); at
  minimum stop refusing depth-flagged textures in non-Z modes and reserved depth, and stop
  accepting layout 3 / tiled 1D / linear block formats where the oracle refuses. (e26/e27
  involve the ALLOW_DCC flag and may be a flag-combination rule, not a layout rule.)
- **D11 (P2) missing VAR swizzle modes** - modes 28 (VAR_Z_X) and 31 (VAR_R_X) are accepted by
  the oracle for a plain RGBA8 2D texture at 128 KiB alignment; `Swizzle::block_log2` has no
  entry. Impact: UNKNOWN (no title census; the audit's B8 concern). Fix: add the modes and their
  block arithmetic only if a title census or same-stage log shows use - do not invent.
- **D12 (P1) hardware version does not select pipe configuration** - `XGSetHardwareVersion`,
  xg.rs:787-801 stores the value and never uses it; `console::current()` decides XOR addressing.
  Measured: version 4 == 8 pipes/4 packers, version 5 == 32/8 (0 mismatches over 5 vectors), and
  the oracle reads the version per call. Impact: a title that sets version 4 on a user running
  Series X (or vice versa) gets addresses for the wrong pipe configuration from 0x30/copies; the
  E: §4.D2 warns this class causes streaming-texture corruption. Fix: make the version (last
  `XGSetHardwareVersion`) select the pipe configuration for XOR addressing, matching the console
  only when the title never set a version; needs a same-stage check for title-visible values per
  plan §1.1.
- **D13 (P2) usage labels for depth formats without the DS bind flag** - c08/c25: D24S8 without
  ALLOW_DEPTH_STENCIL bind -> oracle usage 5 (luma) for the depth plane and 6 (chroma) for the
  stencil plane (2 data planes, no HTILE); the layer's `layout()` would report 1/8 from its flag
  rule. Impact: a title reading plane usage then deciding which plane to copy would take a wrong
  path; low likelihood. Fix: extend the usage rule to the format/flag combination measured.

Accepted cleanly (no defect): size/alignment for all E: cases and for 20 further cases; mip
offsets/sizes/pitches/padding/tail placement for tiled and linear layouts; plane count/offset for
data planes (multi-mip); copies; 0x28; XOR addressing per console; struct sizes.
## 4. In-repo vectors and env-gated oracle test plan (proposal only; not written this round)

**In-repo vectors** (all independently derivable from the formula; the oracle was used only to
confirm the arithmetic locally):
1. `layouts_match_the_official_rows` (`victory-formats/src/texture.rs`): the 12 E: §5.2
   size/alignment pairs in §2.1, with the hand derivation in comments (required by audit §6;
   this round reproduced 12/12, so the values and the derivation are final).
2. `tiled_mip_offsets_match_the_official_arithmetic`: the per-mip tables in §2.2 for BC7 1024^2
   and RGBA8 1920x1080 64KB_S_X (first standard mip, tail offsets, pitches, alignment); derived
   from `Layout::tiled`'s tail rules - the derivation comment shows the block dims, tail
   threshold and offset ladder.
3. `linear_layout_mip_order`: the linear mip ladder for a 1920x1080 ROW_MAJOR and a 0x100 LINEAR
   1024x1024 case (smallest-mip-first), from `Layout::linear`.
4. After D1/D6/D7/D8/D10 are decided, add the fixed-rule vectors: buffer (size/align/planes),
   reserved-mode per-flag swizzle, suggest rows f12/f16/f17/f18, optimal rows h06-h08/h10,
   acceptance matrix rows.
5. XOR version vectors (env-gated only until D12 is fixed): the two address lists in §2.8 plus
   their coordinates; the expected tables are the repository's own XOR patterns, so the vector is
   'version 4 uses console 0, version 5 uses console 1' - source-confirmed tables plus the
   measured mapping.

**Env-gated oracle test** (`victory-hle/src/modules/xg.rs` test module; ignored by default):
- Reads `XG_ORACLE_DIR`; **returns/skips cleanly when unset** (do not copy the panicking
  `BCPACK_EXTERNAL_DIR` form). Parses `layout_grid.csv` (columns as emitted by `layout_grid.py`:
  case/api/hw/dim/fmt/w/h/da/mips/samples/layout_req/flags/hr/size/align/plane/p_*/mip/m_*/...).
- Compares only classes that are decided correct today: all a* E: rows, the payload of §2.2/§2.6,
  and `hr` acceptance for the decided matrix; reports (does not fail) the known defect classes
  D1-D13 keyed by case id so the delta is visible when a fix lands.
- CI has no GDK dependency: no DLL path, no header, no reference data in the tree; the CSV is
  produced by the out-of-tree harness and the test skips on a bare runner (prove by running with
  `XG_ORACLE_DIR` unset: expected skip, zero failures).
- `cargo test -p victory-hle --lib xg::` and `cargo test -p victory-formats --lib texture` must
  stay green; the oracle test is `#[ignore]` and the CSV never enters git.

## 5. Next actions

1. **G4b (one reviewable commit, tests/comments only)** - implement the decided, cheap fixes:
   D1 buffer layout, D7 suggest rows, D8 optimal rows, D5 tail positions, D3 0x30
   plane-relative; add the vectors of §4; add the env-gated test and prove the clean skip. D6
   acceptance/mode mapping, D9 validation and D10 all need a per-case decision first.
2. **Decide D2 metadata planes** (plan's 'decide per case, do not invent'): either model
   HTILE/CMASK for MipLevels==1 with the §2.3 constants plus the suppression flags, or record
   the deliberate degradation in the layer and in the plan; no code before that decision.
3. **D12 hardware-version pipe selection** is a title-visible value change: needs the plan §1.1
   same-stage comparator rule and a title-call census of `XGSetHardwareVersion` first (the E:
   §4.D2 corruption class is exactly this).
4. **D4 bank rotation / D11 VAR modes**: UNKNOWN sub-items; do not invent. The bank-rotation
   algorithm is not derivable from the fields measured here; the VAR block arithmetic is not in
   the current formula. A later oracle grid can probe both if a title-call census shows use.
5. **Extend the harness for the confirmed comparison classes**: compare tiling (0x50) and 0x38
   against the layer once their contracts are decided; add DCC/CMask API probes (audit B16) and
   the descriptor computers (B15) only per plan decision.
6. **Keep the CSV out of tree**, record its SHA-256 per run (this round:
   `97736f560d385e81da4693af3201b35ac6dfe4b258d73d7fb1a7f916f519d69e`), and re-run the harness after
   every layout change so this defect table's status moves in the record.

## 6. NDA / GPL-3.0 boundary for this record

Committed here: independently derived scalar facts (sizes, alignments, offsets, pitches, plane
counts/usages, HRESULT acceptance sets, swizzle-mode acceptance sets, struct sizes, method-slot
order, hardware-version mapping), all with the method above; no DLL bytes, no header
text/comments, no PDB/disassembly output, no E: document text (sections/line numbers only), no
container/game bytes, no oracle CSV or dump. The harness/CSV/DLL remain local, are never in CI,
and nothing in the runtime path depends on them. The repository values proposed in §4 are stated
as our own formula-derived expectations; the oracle was used only to confirm the arithmetic
locally, exactly as E: §3.4 line 300 and §5.2 line 578 direct.
