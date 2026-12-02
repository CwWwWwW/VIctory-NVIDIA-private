# D2 stage 2: HTILE/CMASK size rules, suppression and v5 deltas from the oracle

Status: stage-2 oracle grid executed 2026-12-02 by the D2 oracle runner (task-34 of the GDKX
workstream, plan stage from docs/research/d2-d4-layout-audit.md §2.5 Stage 2). Repository inspected:
`feat/pc-native-memory` at HEAD `16add81`, clean tree; **this file is the only repository change of
the round. No code was changed, nothing was built, no cargo/test/title run, no commit, no E:
write.** The harness, both CSVs and the analysis artefacts live outside the tree in
`C:\work\gdkx-tools\xg\d2\` and are never committed. Evidence labels: DOCUMENT-SUPPORTED (cited E:
section), SOURCE-CONFIRMED (repository file:symbol), EXPERIMENTALLY-VERIFIED (this run, recorded
artefact), INFERRED, UNKNOWN.

**Result in one line.** The three published HTILE points plus one CMASK point were enough to
*falsify* every simple rounding rule, and a 284-case/606-row grid plus 40 targeted class-boundary
cases now yields exact per-slice size rules for both metadata planes, a two-path suppression truth
table, the metadata records' field values, and the v5 (32-pipes/8-packers) deltas; 913/913
independent rule checks pass. A cross-check against the design-186 census classes (the two one-mip
classes the title actually asked for) shows neither observed class triggers a metadata plane at
1 sample, so D2's observed title impact is **zero** until the census also logs the sample count
(§2.10).

## 1. Method

**Oracle.** Local official `xg_xs.dll` of the extracted GDK 261000 build 10.0.26100.9661,
identified and used by path only (read-only, never copied), as in the G4a round
(docs/research/xg-oracle-grid-results.md §1; method anchored in E: §5.2 line 578, §3.4 line 300).
**Call recipe** (ctypes, x64 Python 3.12; fresh child process per case, one `RESULT_JSON:` line
each): `XGInitializeLibrary()` -> `XGSetHardwareVersion(4|5)` -> one creator -> slots 0x10 layout,
0x18 size, 0x20 alignment -> Release. Only the G4a-audited safe slots were called; no other
computer method was touched. A load/ABI failure would be recorded as data; all 284 grid children
produced layout records and every library answer was an intentional S_OK/E_INVALIDARG recorded below
(0 harness errors). The 10-case extra batch has one harness-side error (a 1D probe the harness does
not build; recorded in d2_extra.csv), which leaves 1D metadata UNKNOWN rather than measured.

**Grid** (out of tree): `d2_grid.py` -> `d2_grid.csv` (284 cases, 606 rows, SHA-256 9b9f3863...),
plus three targeted batches `d2_extra.py` -> `d2_extra.csv` (10 cases, 36 rows, SHA-256
ab98f4b1...), `d2_extra2.py` -> `d2_extra2.csv` (14 cases, 16 rows, SHA-256 38e73e8a...) and
`d2_extra3.py` -> `d2_extra3.csv` (16 cases, 23 rows, SHA-256 66a886cb...): class triggers, the
design-186 census tuples, the CMASK format boundary and MSAA variants. Groups: the four
published one-mip depth/RT rows and their 1920x1080 D32 neighbour; HTILE dimension sweep (1x1 to
4096^2, 31 geometries, including 1920x540, 1024x1153, 2048x640 and 1024x513); HTILE format sweep
(D16/D24S8/D32S8); HTILE mips/arrays/3D; HTILE mode/bind boundary; HTILE MSAA; CMASK dimension
sweep (25 geometries), format sweep (RGBA16F, BGRA8, R10G10B10A2, sRGB, R11G11B10F, R32F, BC7),
mips/arrays/bind/mode boundary, MSAA; classic and D3D12 suppression matrices for depth and RT; the
D3D12 path parity rows; 27 `XGSetHardwareVersion(5)` metadata-bearing cases plus v4 controls; and the extra
class-trigger rows (colour format + depth bind, depth format + RT bind, `mips = 0` full chains,
suppressed array, DCC flags). Every measured case also records the official PlaneOut/MipOut fields,
so the arithmetic below is checked against the library's own plane records, not only totals.

**Derivation/compare side.** Not a crate run (no build allowed). The input to the rules is the
official data plane's mip-0 `PaddedHeightElements` (`Hpad`, the layout's own padding, e.g. 1152 for
1920x1080 in the 64 KiB modes), and the rules themselves are our own arithmetic; a separate
verification script (`d2_verify.py`) re-computes every prediction from the CSV and compares 913
checks: 913/913 pass (`d2_verify.json`). The four published G4a rows reproduce exactly (D32 1024^2
= 4,259,840; D24S8 1024^2 = 5,308,416; D16 512^2 = 589,824; RGBA8 RT 1024^2 = 4,202,496; D32
1920x1080 = 9,043,968).

## 2. The derived arithmetic (hardware version 4, the default and the title's configuration)

Constants are bytes unless stated. `align(x, a)` is round-up; `Hpad` is the official mip-0 padded
height of the *data* plane (`Layout.mips[0].rows`, e.g. 1152 for 1920x1080, 512 for 512x512, 640 for
1024x513); `da` is the array size (1 for non-arrays).

### 2.1 HTILE size rule (EXPERIMENTALLY-VERIFIED: 101 v4 HTILE-bearing cases and 18 v5 cases, all exact)

Per array slice:

    htile_slice = align(width, 512) * align(Hpad, 512) / 16          // bytes
    htile_total = htile_slice * da

Equivalently, as 8x8 tiles: 4 bytes per 8x8 tile, with the tile grid padded to 64 tiles (512
texels) in **both** axes:

    htile_slice = 4 * align(ceil(width / 8), 64) * align(ceil(Hpad / 8), 64)

Recorded derivation: HTile is 4 B per 8x8 depth tile, but the console allocates it in 512-texel
granularity on both axes. The three G4a points alone cannot distinguish this from simpler rules
(1024^2 = 65,536 and 512^2 = 16,384 are consistent with 4 B per 8x8 tile unrounded), and
1920x1080 = 196,608 breaks all of them: unpadded tiles give 240x135x4 = 129,600; padded to the
data block rows 240x144x4 = 138,240; neither rounds to 196,608 with a 16 KiB or 64 KiB grid.
The resolved rule gives 1920x1080 -> align(1920,512) x align(1152,512) / 16 = 2048 x 1536 / 16 =
196,608. Discriminating rows measured this round: 1025x512 -> 49,152 (not 32,768, so width is
padded to 512); 1537x512 -> 65,536; 1024x513 -> 65,536 (Hpad 640 -> 1024); 1024x1153 -> 98,304
(Hpad 1280 -> 1536); 640x360 -> 32,768; 768x768 -> 65,536; 1280x720 and 1366x768 both -> 98,304
(1536 x 1024 / 16); 2560x1440 -> 245,760; 3840x2160 -> 655,360 (4096 x 2560 / 16); 4096^2 ->
1,048,576. Alignment of the HTILE plane is 16,384; array metadata is not padded per slice
(2 slices x 65,536 = 131,072; 4 x 16,384 = 65,536).

The rule is format-independent for the measured depth formats (D32, D16, D24S8, D32S8 all 1:1 at
the same geometry) and sample-count-independent (1/2/4/8 samples same size). Falsified candidates
recorded: 4 B/8x8 unrounded, area/16, data-size/constant, 64 KiB-block counts, and 16 KiB-grid
rounding.

### 2.2 HTILE placement and total (EXPERIMENTALLY-VERIFIED: every non-degenerate HTILE case exact)

HTILE is the **first** plane, at offset 0. The first data plane's offset is
`align(htile_total, data_alignment)` (65,536 for the accepted 64 KiB Z modes), and the data planes
follow exactly as they do today (depth, then stencil at the depth plane's size rounded to the
stencil alignment). Total = last plane's end. Examples (bytes):

| case | format | WxH | mips x da | samples | Hpad | HTILE | HTILE align | data off | total |
|---|---|---|---|---|---|---|---|---|---|
| h001 | D32 | 1x1 | 1 x 1 | 1 | 128 | 16,384 | 16,384 | 65,536 | 131,072 |
| h005 | D32 | 96x37 | 1 x 1 | 1 | 128 | 16,384 | 16,384 | 65,536 | 131,072 |
| h011 | D32 | 640x360 | 1 x 1 | 1 | 384 | 32,768 | 16,384 | 65,536 | 1,048,576 |
| h012 | D32 | 768x768 | 1 x 1 | 1 | 768 | 65,536 | 16,384 | 65,536 | 2,424,832 |
| h013 | D32 | 1024x1024 | 1 x 1 | 1 | 1024 | 65,536 | 16,384 | 65,536 | 4,259,840 |
| h014 | D32 | 1280x720 | 1 x 1 | 1 | 768 | 98,304 | 16,384 | 131,072 | 4,063,232 |
| h015 | D32 | 1366x768 | 1 x 1 | 1 | 768 | 98,304 | 16,384 | 131,072 | 4,456,448 |
| h016 | D32 | 1600x900 | 1 x 1 | 1 | 1024 | 131,072 | 16,384 | 131,072 | 6,946,816 |
| h017 | D32 | 1920x540 | 1 x 1 | 1 | 640 | 131,072 | 16,384 | 131,072 | 5,046,272 |
| h018 | D32 | 1920x1080 | 1 x 1 | 1 | 1152 | 196,608 | 16,384 | 196,608 | 9,043,968 |
| h020 | D32 | 2560x1440 | 1 x 1 | 1 | 1536 | 245,760 | 16,384 | 262,144 | 15,990,784 |
| h021 | D32 | 3840x2160 | 1 x 1 | 1 | 2176 | 655,360 | 16,384 | 655,360 | 34,078,720 |
| h022 | D32 | 4096x4096 | 1 x 1 | 1 | 4096 | 1,048,576 | 16,384 | 1,048,576 | 68,157,440 |
| h030 | D32 | 1024x1153 | 1 x 1 | 1 | 1280 | 98,304 | 16,384 | 131,072 | 5,373,952 |
| h040 | D16 | 512x512 | 1 x 1 | 1 | 512 | 16,384 | 16,384 | 65,536 | 589,824 |
| h041 | D16 | 1024x1024 | 1 x 1 | 1 | 1024 | 65,536 | 16,384 | 65,536 | 2,162,688 |
| h042 | D16 | 1280x720 | 1 x 1 | 1 | 768 | 98,304 | 16,384 | 131,072 | 2,097,152 |
| h043 | D16 | 1920x1080 | 1 x 1 | 1 | 1152 | 196,608 | 16,384 | 196,608 | 4,915,200 |
| h046 | D24S8 | 1024x1024 | 1 x 1 | 1 | 1024 | 65,536 | 16,384 | 65,536 | 5,308,416 |
| h048 | D24S8 | 1920x1080 | 1 x 1 | 1 | 1152 | 196,608 | 16,384 | 196,608 | 11,665,408 |
| h052 | D32 | 512x512 | 1 x 1 | 1 | 512 | 16,384 | 16,384 | 65,536 | 1,114,112 |
| h062 | D32 | 1024x1024 | 1 x 2 | 1 | 1024 | 131,072 | 16,384 | 131,072 | 8,519,680 |
| h063 | D32 | 1024x1024 | 1 x 4 | 1 | 1024 | 262,144 | 16,384 | 262,144 | 17,039,360 |
| h064 | D16 | 512x512 | 1 x 4 | 1 | 512 | 65,536 | 16,384 | 65,536 | 2,162,688 |
| w031 | D32 | 1025x512 | 1 x 1 | 1 | 512 | 49,152 | 16,384 | 65,536 | 2,424,832 |
| w034 | D32 | 1537x512 | 1 x 1 | 1 | 512 | 65,536 | 16,384 | 65,536 | 3,473,408 |

### 2.3 CMASK (COLOR_MASK) size rule (EXPERIMENTALLY-VERIFIED: 101 v4 CMASK-bearing cases and 9 v5 cases, all exact)

Per array slice:

    cmask_slice = align(width, 1024) * align(Hpad, 512) / 128         // bytes
    cmask_total = cmask_slice * da

Equivalently: 2 bytes per 16x16 colour tile, the tile grid padded to 64 tiles (1024 texels) in
width and 32 tiles (512 texels) in height. The asymmetry is measured, not assumed: 1025x512 ->
8,192 (not 6,144) proves the 1024 width padding, and 2048x1025 -> 24,576 (not 32,768) proves the
512 height padding. Alignment is 4,096. Format-independent over the tested classes (4-, 8- and
2-byte colour formats all give the same numbers); block-compressed BC7 render targets get **no**
CMASK. Samples do not change the size (1/2/4/8 identical).

**Format boundary (measured this round).** At 1 sample, colour formats wider than 8 bytes get **no**
CMASK at all: R32G32B32A32_FLOAT (format 2) and its UINT/SINT variants (3/4) at 1024^2, 1920x1080,
512^2, 1280x720, 3840x2160, 64^2 and every tested mode (64KB_R_X, 64KB_S_X, 4KB_S, 64KB_S, LINEAR)
return a single data plane (e.g. 16,777,216 / 65,536 at 1024^2); the D3D12 path agrees. Multisampled
16-byte render targets *do* get CMASK (samples 2/4/8: 8,192 at 1024^2, same rule, plus the usage-3
resolve plane): so the CMASK trigger is "1 sample: element bytes <= 8; > 1 sample: uncompressed
colour (16-byte measured)", still excluding block-compressed formats and DCC. 12-byte formats
(5-8) were refused outright by the classic creator for this class, so their boundary is UNKNOWN.

| case | format | WxH | mips x da | samples | Hpad | CMASK | CMASK align | total |
|---|---|---|---|---|---|---|---|---|
| k001 | RGBA8 | 1x1 | 1 x 1 | 1 | 128 | 4,096 | 4,096 | 69,632 |
| k010 | RGBA8 | 512x512 | 1 x 1 | 1 | 512 | 4,096 | 4,096 | 1,052,672 |
| k011 | RGBA8 | 640x360 | 1 x 1 | 1 | 384 | 4,096 | 4,096 | 987,136 |
| k012 | RGBA8 | 1024x1024 | 1 x 1 | 1 | 1024 | 8,192 | 4,096 | 4,202,496 |
| k013 | RGBA8 | 1280x720 | 1 x 1 | 1 | 768 | 16,384 | 4,096 | 3,948,544 |
| k016 | RGBA8 | 1920x1080 | 1 x 1 | 1 | 1152 | 24,576 | 4,096 | 8,871,936 |
| k018 | RGBA8 | 2560x1440 | 1 x 1 | 1 | 1536 | 36,864 | 4,096 | 15,765,504 |
| k019 | RGBA8 | 3840x2160 | 1 x 1 | 1 | 2176 | 81,920 | 4,096 | 33,505,280 |
| k020 | RGBA8 | 4096x4096 | 1 x 1 | 1 | 4096 | 131,072 | 4,096 | 67,239,936 |
| k021 | RGBA8 | 1024x513 | 1 x 1 | 1 | 640 | 8,192 | 4,096 | 2,629,632 |
| k022 | RGBA8 | 1920x1081 | 1 x 1 | 1 | 1152 | 24,576 | 4,096 | 8,871,936 |
| k030 | RGBA16F | 512x512 | 1 x 1 | 1 | 512 | 4,096 | 4,096 | 2,101,248 |
| k031 | RGBA16F | 1024x1024 | 1 x 1 | 1 | 1024 | 8,192 | 4,096 | 8,396,800 |
| k033 | RGBA16F | 1920x1080 | 1 x 1 | 1 | 1088 | 24,576 | 4,096 | 16,736,256 |
| k034 | RGBA16F | 3840x2160 | 1 x 1 | 1 | 2176 | 81,920 | 4,096 | 66,928,640 |
| k052 | RGBA8 | 1024x1024 | 1 x 2 | 1 | 1024 | 16,384 | 4,096 | 8,404,992 |
| k053 | RGBA8 | 1024x1024 | 1 x 4 | 1 | 1024 | 32,768 | 4,096 | 16,809,984 |
| k054 | RGBA8 | 512x512 | 1 x 6 | 1 | 512 | 24,576 | 4,096 | 6,316,032 |
| k070 | RGBA8 | 1024x1024 | 1 x 1 | 2 | 1024 | 8,192 | 4,096 | 9,445,376 |
| k071 | RGBA8 | 1024x1024 | 1 x 1 | 4 | 1024 | 8,192 | 4,096 | 17,833,984 |
| w002 | RGBA8 | 1025x512 | 1 x 1 | 1 | 512 | 8,192 | 4,096 | 2,367,488 |
| w010 | RGBA8 | 2049x512 | 1 x 1 | 1 | 512 | 12,288 | 4,096 | 4,468,736 |
| w022 | RGBA8 | 2048x513 | 1 x 1 | 1 | 640 | 16,384 | 4,096 | 5,259,264 |
| w025 | RGBA8 | 2048x1025 | 1 x 1 | 1 | 1152 | 24,576 | 4,096 | 9,461,760 |

Placement: for a render target the data plane is first at offset 0 and CMASK last, at
`align(end of the data planes, 4,096)` (no gap in the 64 KiB modes; 4,096-aligned for linear modes
whose data size is not a multiple of 4,096: 100x50 linear data 25,600 -> CMASK offset 28,672;
1025x513 linear data 2,232,576 -> 2,236,416). CMASK's own SliceSizeBytes is the per-slice size and
SizeBytes the array total.

### 2.4 Metadata plane record shape (EXPERIMENTALLY-VERIFIED; exact field vectors)

Metadata planes carry one placeholder mip. Measured field values (bytes; all other MipOut words 0,
including bank rotation, padded extents, elements, samples, swizzle, in-tail and tail position):

| official plane | usage | size | slice_size | offset | align | bpe | std | tail | mip0 |
|---|---|---|---|---|---|---|---|---|---|
| HTILE (depth first) | 4 | htile_total | 0 | 0 | 16,384 | 0 | 0 | 0 | size = htile_total, offset 0, pitch 0, align 16,384 |
| CMASK (RT last) | 2 | cmask_total | cmask_slice | align(data end, 4,096) | 4,096 | 0 | 0 | 0 | size = cmask_total, offset 0, pitch 0, align 4,096 |

Anchor official layouts (used as in-repo vectors, all EXPERIMENTALLY-VERIFIED):
- D32 1024^2 mips 1 DS bind 64KB_Z_X: total 4,259,840 / align 65,536 / 2 planes:
  {4, 65,536 @0 align 16,384}, {7, 4,194,304 @65,536 align 65,536}.
- D24S8 1024^2 same bind: total 5,308,416 / 3 planes: {4, 65,536 @0 align 16,384},
  {7, 4,194,304 @65,536 align 65,536}, {8, 1,048,576 @4,259,840 align 65,536}.
- D16 512^2 same bind: total 589,824 / 2 planes: {4, 16,384 @0 align 16,384},
  {7, 524,288 @65,536 align 65,536}.
- RGBA8 1024^2 mips 1 RT bind 64KB_R_X: total 4,202,496 / 2 planes: {1, 4,194,304 @0 align
  65,536}, {2, 8,192 @4,194,304 align 4,096}.
- D32 1024^2 array 2: total 8,519,680; {4, 131,072 @0 align 16,384}, data 8,388,608 @131,072.
- RGBA8 1024^2 array 2: total 8,404,992; data 8,388,608 @0, CMASK 16,384 @8,388,608.

### 2.5 When the metadata planes appear (class boundary, EXPERIMENTALLY-VERIFIED)

Present only for a **2D** texture whose **resolved** mip count is 1 (`mips = 0` means the full chain
and produces no metadata; h060/h061/k050/k051/g006/g007), and only for a **valid data plane**:

- **HTILE**: the depth/stencil bind flag is set and the data is a depth/stencil format (D32, D16,
  D24S8, D32S8 measured). Any samples (1/2/4/8/16 accepted). Arrays scale per slice.
  - Classic path: at mips = 1 the library accepts **only** the 64 KiB Z-order mode for a
    depth-bound texture; 4KB_S, 64KB_S, LINEAR, 4KB_S_X, 4KB_D_X, 64KB_S_X, 64KB_D_X and 64KB_S_T
    all return E_INVALIDARG (w060-w066, h070-h076, h079). This matches the layer's current
    `mode_allowed` (SOURCE-CONFIRMED xg.rs:245-251).
  - D3D12 path: layout 0, 2 and 0x118 all accept a depth-bound mips-1 texture and produce the
    same HTILE answer (n011, n012, n013); layout 0x119 is refused (n010).
- **CMASK**: the render-target bind flag is set, the format is not block-compressed, and no DCC
  flag is present. Any accepted swizzle works (LINEAR, 4KB and 64 KiB, XOR and non-XOR measured);
  arrays scale per slice. The sample count changes the format class: at 1 sample only formats up to
  8 bytes get CMASK (16-byte formats get none, q001-q014/r001-r016); at 2/4/8 samples 16-byte
  formats do get it (r007-r009). 12-byte formats were refused for this class (r010-r013).
- **Priority measured**: a description with both bind flags (or a depth format with only the RT
  flag) takes the CMASK path; the depth format then reports data-plane usage 1 and no HTILE
  (h078, g004, g005). A colour format with the depth flag instead returns HTILE plus a
  **degenerate zero-sized data plane and total size 0** (g001, g002, g003 and the G4a c19 class) -
  recorded as UNKNOWN, not to be modelled.
- Not present: mips > 1; no bind flag; 3D (h066); block-compressed colour RT (k040).

### 2.6 MSAA samples (EXPERIMENTALLY-VERIFIED)

- Depth formats, mips 1, DS bind: samples 2/4/8/16 accepted (h080-h084, h086, m010, m012, m013);
  HTILE size follows the same rule with Hpad unchanged; data size scales 2x/4x/8x for 2/4/8.
  Sample count 16 is accepted but the data plane stays 1x (m010) - an anomaly, recorded, not
  modelled.
- Colour formats, mips 1, RT bind: samples 2/4/8/16 accepted (k070-k073, k076, m011, m014,
  r007-r009); CMASK size unchanged by samples. MSAA render targets add a **resolve plane (usage 3)**
  between the data plane and CMASK (measured sizes 1,048,576 bytes at 1024^2 for 2/4 samples,
  4,194,304 for 8; no rule derived - out of D2 scope, flagged as a risk). The 16-byte formats only
  expose CMASK in this multisampled form (1024^2: data 67,108,864 / resolve 1,048,576 / CMASK 8,192
  for 4x; data 33,554,432 / resolve 1,048,576 / CMASK 8,192 for 2x; data 134,217,728 / resolve
  4,194,304 / CMASK 8,192 for 8x).
- mips chain > 1 at samples 2/4 is refused or collapsed by the library (k074, k075); the layer's
  existing MSAA rules are untouched by this record.

### 2.7 Suppression truth table (EXPERIMENTALLY-VERIFIED, all S_OK layouts)

Depth-bound depth texture, 64 KiB Z mode, mips 1 (HTILE present = Y):

| path | flags (numeric) | meaning used here | HTILE |
|---|---|---|---|
| classic misc | 0 | none | Y |
| classic misc | 0x80000 | colour-compression deny | Y (no effect on depth) |
| classic misc | 0x100000 | depth-compression deny | **N** |
| classic misc | 0x200000 | stencil-compression deny | Y |
| classic misc | 0x300000 | both deny bits | **N** |
| classic misc | 0x400000 | allow DCC | Y |
| D3D12 flags | 0x2 | allow depth-stencil | Y |
| D3D12 flags | 0x80002 | force texture compatibility | Y |
| D3D12 flags | 0x100002 | deny depth compression data | Y |
| D3D12 flags | 0x200002 | deny stencil compression data | Y |
| D3D12 flags | 0x300002 | both deny bits | Y |
| D3D12 flags | 0x80000002 | deny depth/stencil HTILE | **N** |
| D3D12 flags | 0x80300002 | both | **N** |
| D3D12 flags | 0x400002 | allow DCC | Y |

Render-target colour, 64 KiB R mode, mips 1 (CMASK present = Y):

| path | flags | CMASK |
|---|---|---|
| classic misc | 0 | Y |
| classic misc | 0x80000 | **N** |
| classic misc | 0x100000 / 0x200000 / 0x300000 | Y (no effect on colour) |
| classic misc | 0x400000 | **N** (replaced by a DCC plane, usage 9, 16,384 B at 1024^2 RGBA8) |
| D3D12 flags | 0x1 | Y |
| D3D12 flags | 0x80001 | Y |
| D3D12 flags | 0x100001 | **N** |
| D3D12 flags | 0x200001 | **N** |
| D3D12 flags | 0x300001 | **N** |
| D3D12 flags | 0x80000001 | Y |
| D3D12 flags | 0x400001 | **N** (DCC plane, usage 9, 16,384 B) |

Classic and D3D12 paths do **not** interpret the deny bits the same way; both tables are measured,
and the four rows the audit listed are confirmed (classic 0x100000 and D3D12 0x80000000 suppress
HTILE; classic 0x200000 and D3D12 0x300000 do not). Suppression applies before array scaling and
does not change any data-plane arithmetic (array-2 suppressed case g008 = data only).

### 2.8 XGSetHardwareVersion(5) deltas (EXPERIMENTALLY-VERIFIED: 27 v5 metadata-bearing cases + v4 controls)

Under version 5 the metadata arithmetic and the bank-rotation constants change; the data layouts
are byte-identical to version 4 (sizes, per-mip offsets):

| descriptor | v4 (default) | v5 (32 pipes / 8 packers) | delta |
|---|---|---|---|
| D32 1024^2 DS 1 mip | HTILE 65,536 align 16,384; total 4,259,840 | HTILE 65,536 align 65,536; total 4,259,840 | align only |
| D16 512^2 DS 1 mip | HTILE 16,384 align 16,384; total 589,824 | HTILE 65,536 align 65,536; total 589,824 | HTILE +49,152, no total change |
| D24S8 1024^2 DS 1 mip | HTILE 65,536; total 5,308,416 | HTILE 65,536; total 5,308,416 | align only |
| D32 1920x1080 DS 1 mip | HTILE 196,608; total 9,043,968 | HTILE 262,144; total 9,109,504 | +65,536 both |
| D16 1920x1080 DS 1 mip | HTILE 196,608; total 4,915,200 | HTILE 262,144; total 4,980,736 | +65,536 both |
| D24S8 1920x1080 DS 1 mip | HTILE 196,608; total 11,665,408 | HTILE 262,144; total 11,730,944 | +65,536 both |
| RGBA8 1024^2 RT 1 mip | CMASK 8,192 align 4,096; total 4,202,496 | CMASK 8,192 align 8,192; total 4,202,496 | align only |
| RGBA8 1920x1080 RT 1 mip | CMASK 24,576; total 8,871,936 | CMASK 32,768; total 8,880,128 | CMASK +8,192 |
| D32 1024^2 array 2 | HTILE 131,072; total 8,519,680 | HTILE 131,072; total 8,519,680 | align only |
| RGBA8 1024^2 array 2 | CMASK 16,384; total 8,404,992 | CMASK 16,384; total 8,404,992 | align only |
| 64 KiB XOR modes (24-27) bank words | 57,344 / 8,192 | **32,768 / 32,768** | changed |
| 4KB_S, 4KB_S_X, 64KB_S (non-XOR), LINEAR bank words | 0 / 0 | 0 / 0 | unchanged |

**Derived v5 rules** (all 27 v5 metadata cases exact): per-slice HTILE = align(width,1024) *
align(Hpad,1024) / 16; per-slice CMASK = align(width,1024) * align(Hpad,1024) / 128; HTILE plane
alignment 65,536, CMASK plane alignment 8,192; the bank words are [32,768, 32,768] for modes 24-27
only. v5 placement/order rules are the same as v4 (HTILE first at 0; CMASK last at the data end);
arrays scale per slice. Interpretation (INFERRED): the 32/8 pipe configuration doubles the
metadata cell granularity (512 -> 1024 texels) and halves the bank-rotation unit count (8 -> 2
units of 32 KiB within the 64 KiB block), but no cause is claimed.

**Which version to model.** The title never calls `XGSetHardwareVersion` (design 182 census xgver-1:
0 calls, SOURCE-CONFIRMED design record) and the run wrapper configured the 8-pipes/4-packers
console, so the layer's default (v4) is the configuration the title observes. The v5 rows are
recorded so the answer is available if a title or run ever sets it; do not silently mix them.

### 2.9 Out-of-D2-scope observations (recorded so the class map is complete)

- DCC: with the allow-DCC flag (classic 0x400000 or D3D12 0x400000) a colour metadata plane of
  usage 9 appears instead of CMASK, size 16,384 B at 1024^2 RGBA8 (after the data). No DCC rule is
  derived here; the D2 vector must not claim it.
- MSAA render targets add usage-3 resolve planes (see §2.6).
- The metadata classes' host-upload path is unaffected: their accepted modes are XOR, and the
  layer's staging upload deliberately skips XOR layouts (SOURCE-CONFIRMED victory-gpu texture.rs
  2990-3128).

### 2.10 Cross-check against the design-186 census classes (title impact; EXPERIMENTALLY-VERIFIED)

Design 186 (docs/pc-native-memory.md §186 lines 5413-5417, SOURCE-CONFIRMED) records the extended
stage-1 census: the title uses `Computer::copy_into`, `tiling`, `element_offset` and `copy_from`
as well as `layout`, and it asked for **two unique one-mip depth/render-target layout classes**,
logged as (format=42, dimension=4, bind=4) and (format=2, dimension=3, bind=1). Those tuples are:

- format 42 (R32_UINT), dimension 4 (3-D), bind 4 (ALLOW_UNORDERED_ACCESS): a 3-D UAV class.
  Measured for this class (q010/q011): the library returns **one data plane, no metadata** (3-D is
  outside the metadata class, consistent with h066).
- format 2 (R32G32B32A32_FLOAT, 16-byte), dimension 3 (2-D), bind 1 (ALLOW_RENDER_TARGET): the
  measured 1-sample answer is **one data plane, no CMASK** at every tested size and mode
  (q001-q014, r001-r016), because 16-byte colour formats are outside the 1-sample CMASK class
  (§2.3). If the title's class were multisampled the oracle would add CMASK + the usage-3 resolve
  plane (r007-r009) - but the census line did not record the sample count.

Consequence: for the two classes the census actually observed, **the official library adds no
metadata plane at 1 sample**, so the D2 fix would not change the title's answers for them. The
"title-visible" reading of design 186 therefore needs one refinement: the *method* is used and the
*path* is title-visible, but the *observed class instances* are outside the measured metadata
class. The one remaining discriminator is the sample count of the format=2 class (and the exact
extents); recommended next measurement is a one-line extension of the stage-1 INFO to log
`samples`, `width` and `height` per class (HLE-only edit) plus one same-stage run, then the D2
landing decision has complete evidence. At 1 sample the D2 fix is title-neutral for the observed
classes; it remains correctness work for other metadata-bearing classes.

## 3. In-repo vectors the lead should add

All values are independently derivable from the rules in §2; the oracle confirmed the arithmetic
locally. Suggested names follow the current test module style.

**victory-formats (crates/victory-formats/src/texture.rs, tests module):**
1. `metadata_planes_match_the_official_rows`: the four anchors of §2.4 with the complete
   Texture/plane/MipOut field values (size, alignment, plane count, per-plane usage/size/offset/
   alignment/bytes-per-element/standard/tail mip counts, per-mip size/offset/pitch/alignment/
   padded extents/samples/swizzle/zero bank words):
   - D32 1024^2 DS 1 mip 64KB_Z_X: 4,259,840 / 65,536 / 2 planes.
   - D24S8 1024^2 DS 1 mip: 5,308,416 / 3 planes.
   - D16 512^2 DS 1 mip: 589,824 / 2 planes.
   - RGBA8 1024^2 RT 1 mip 64KB_R_X: 4,202,496 / 2 planes.
2. `metadata_size_rule_matches_the_official_neighbours`: the rule values for D32 at 640x360
   (32,768), 768x768 (65,536), 1280x720 (98,304), 1366x768 (98,304), 1600x900 (131,072),
   1920x540 (131,072), 1920x1080 (196,608), 2560x1440 (245,760), 3840x2160 (655,360), 4096^2
   (1,048,576), 1024x513 (65,536), 1024x1153 (98,304), 1025x512 (49,152), 1537x512 (65,536);
   D16 at 1024^2 (65,536) and 1920x1080 (196,608); D24S8 at 1920x1080 (196,608); RGBA8 RT at
   640x360 (4,096), 1024^2 (8,192), 1280x720 (16,384), 1920x1080 (24,576), 2560x1440 (36,864),
   3840x2160 (81,920), 4096^2 (131,072), 1025x512 (8,192), 2049x512 (12,288); RGBA16F 1920x1080
   (24,576). Include the total sizes and data offsets of the §2.2/§2.3 rows as the vector payload,
   with the derivation comment (tile size, padding to 512/1024, divisor).
3. `metadata_arrays_scale_per_slice`: D32 1024^2 array 2 -> 131,072 / total 8,519,680; array 4 ->
   262,144; D16 512^2 array 4 -> 65,536; RGBA8 1024^2 array 2 RT -> 16,384 / total 8,404,992;
   array 6 at 512^2 -> 24,576.
4. `metadata_is_absent_outside_its_class`: mips 2 and 11 (1 plane, today's sizes), no bind, 3D,
   BC7 colour RT (1 plane), 16-byte colour RT at 1 sample (q001: format 2, 1024^2 RT mips 1 ->
   1 plane / 16,777,216 / 65,536; q010: 3-D R32_UINT UAV mips 1 -> 1 plane / 8,388,608), and every
   suppression row of §2.7 (data-only sizes). Keep the existing E-table, per-mip-ladder and
   stencil-offset assertions in the same test so a regression in the shared data arithmetic is
   caught.
5. `metadata_format_boundary`: 16-byte colour RT at 2/4/8 samples gets planes 3 with
   {1, data}, {3, resolve}, {2, CMASK 8,192 at 1024^2} (r007-r009; resolve rule not modelled, so
   assert only the metadata part and the plane order); 16-byte at 1 sample is the single data
   plane (q001-q014).
6. `metadata_hardware_version_five_rows` (only if the formats crate takes a version input;
   otherwise keep as HLE-level gated test): the §2.8 v5 sizes/alignments.

**victory-gpu (crates/victory-gpu/src/resource.rs tests): device-footprint vectors.** For the four
anchors the console layout's size/alignment give footprints 4,259,840 / 5,308,416 / 589,824 /
4,259,840 (the RGBA8 RT size 4,202,496 rounds up to 4,259,840 against alignment 65,536). Each is
exactly today's footprint + 65,536 for these classes; the suppressed depth row keeps 4,194,304.
Assert the +65,536 delta and that create_placed fit arithmetic still uses the same size/alignment
pair.

**victory-hle (crates/victory-hle/src/modules/xg.rs tests):**
7. Extend the computer-layout test with the exact official LayoutOut for the four anchors:
   planes = 2/3/2/2, usage order [4,7]/[4,7,8]/[4,7]/[1,2], metadata plane records of §2.4,
   size/alignment as above, and metadata MipOut = all zero words except size and alignment.
8. D4 v5 extension: the existing `bank_rotation_of_64k_xor_layouts` gains the version-5 expectation
   [32,768, 32,768] (modes 24-27) and keeps [57,344, 8,192] under version 4; 4KB_X/LINEAR/non-XOR
   stay [0, 0] under both.
9. Oracle-gated: extend `external_layout_oracle` (`XG_ORACLE_DIR`, ignored by default) to compare
   the d2_grid.csv D2 rows (case/api/hw/format/extent/mips/array/samples/size/align/planes/
   p_usage/p_size/p_offset/p_align/p_bpe/p_std/p_tail plus mip records) and drop the D2 groups
   from its "not compared" summary. The CSV stays out of the tree; CI without the variable skips
   as today.

## 4. Implementation changes (target HEAD 16add81)

**4.1 victory-formats/src/texture.rs** (SOURCE-CONFIRMED: TextureDesc 1490, Texture 1522,
Texture::new 1529, shortcut comment 1513-1520):
- Add the description inputs metadata depends on: bind: u32 and misc: u32 on TextureDesc (or a
  small policy enum). This input cannot be derived from format/swizzle, and the two current
  callers (HLE xg.rs texture() 213 and GPU resource.rs texture_layout() 168) both have the flags
  at hand.
- Keep planes as the **data planes only** and add metadata: Vec<MetadataPlane>
  ({ usage: u32, size: u64, offset: u64, alignment: u64, slice_size: u64 }). This deliberately
  preserves the 20 `planes[0]` assumptions listed in d2-d4-layout-audit §2.3; merging metadata into
  planes would require auditing every one of them first.
- In Texture::new after the data planes exist, with the **resolved** mip count (== 1) and 2D only:
  - depth/stencil format (is_depth_format is already SOURCE-CONFIRMED xg.rs:1314) and the depth
    bind flag and not depth-deny: HTILE at 0, size = rule(§2.1), align 16,384; move the first data
    plane offset to align(htile_total, data alignment).
  - else colour, RT bind flag, not block-compressed, not colour-deny, not DCC: CMASK last, size =
    rule(§2.3), align 4,096, offset = align(data end, 4,096); size = offset + total.
  - alignment stays 65,536 in every measured class; size becomes the metadata-inclusive console
    total (this is the value the device footprint must adopt).
- Derivation comment: state the tile forms (4 B/8x8 padded to 64 tiles per axis; 2 B/16x16 padded
  to 64 x 32 tiles), the measured constants, and that v5 doubles the cell to 1024 texels and
  changes the alignments; keep formats answering v4 (the title's configuration) unless the crate
  gains a version input.

**4.2 victory-hle/src/modules/xg.rs:**
- texture() (213): pass the flags/misc into TextureDesc. Classic calls set the classic bind/misc
  today by translating into ResourceDesc.flags; the compression-deny bits are currently dropped on
  that path (d2-d4-layout-audit §2.1, SOURCE-CONFIRMED), so plumb the classic no-depth/no-colour
  bits through to the shared predicate. The D3D12 bits (0x100000, 0x200000, 0x300000, 0x80000000)
  already arrive in desc.flags; apply the two measured truth tables of §2.7 (they differ by path).
- layout() (384): write out.size from the whole-resource value, out.planes as data + metadata,
  metadata planes in official order (HTILE first for depth, CMASK after the data for RT) with the
  §2.4 PlaneOut values and an all-zero MipOut except size/alignment. Keep the existing Stage-1
  census INFO (390-413) as the gate.
- Plane-index methods: 0x28/0x30/0x40/0x48/0x50 currently index texture.planes. Map official plane
  index -> data-plane index by subtracting the metadata prefix (HTILE first) or comparing from the
  end (CMASK last); for a metadata plane answer the measured MipOut-based sizes for 0x28 and return
  a documented refusal for the copy methods (metadata is not copyable through these slots) rather
  than silently touching data. This mapping is required even if the metadata model is later decided
  to be degraded.
- D4 (330-339): replace the "the 32/8 row is unmeasured" comment/behaviour with the measured v5
  value: modes 24-27 answer [57,344, 8,192] when HARDWARE_VERSION == 4 and [32,768, 32,768] when
  == 5; 0 otherwise (all other versions keep 0 as today).

**4.3 victory-gpu/src/resource.rs:**
- texture_layout() (168): pass the flags/misc into TextureDesc so device footprint and HLE answer
  share one arithmetic. layout_footprint() (241) then automatically returns the metadata-inclusive
  size rounded to the alignment; no formula change there.
- The host upload path already skips XOR layouts (texture.rs 2990-3128); add a debug assertion
  that metadata is non-empty only for XOR-mode mips-1 resources, so that skip reasoning stays valid
  if the model is extended.
- Do not inspect planes[0] for metadata; the separate list keeps every existing site correct.

**4.4 Sequence and acceptance.** This is a title-visible layout() change and a footprint change, so
it needs the same-stage run and acceptance fields of d2-d4-layout-audit §6; the Stage-1 census lines
(already in HEAD) are the evidence for whether the title asks for the affected classes at all.
Recommended order: (a) land the formats arithmetic + HLE writer behind the existing tests and the
local oracle-gated test, (b) run the same-stage comparator. Expect **no D2-attributable memory
delta for the observed census classes** (16-byte RT at 1 sample and the 3-D UAV class are outside
the metadata class, §2.10); the +65,536 B band applies only if the run exposes metadata-bearing
classes (e.g. the format=2 RT class if it is multisampled), and "placed resource does not fit"
must stay 0 either way, (c) then decide supported vs documented-degraded for the MSAA-resolve/DCC
gaps. Rollback is one revert of the two hunks; no data-path consumer changes.

## 5. Risks and remaining UNKNOWNs

1. **Title consumption / title impact.** The rules are correct console truth, but the two
   one-mip classes the design-186 census observed are outside the metadata class at 1 sample
   (§2.10): the fix is title-neutral for them and their layout answers do not change. The census
   line did not record samples/extents; if the format=2 RT class is multisampled the oracle adds
   CMASK + a resolve plane and the class *would* change. Extend the stage-1 INFO with
   samples/width/height and re-run before calling D2 title-complete.
2. **Plane-list reordering.** The recommended separate metadata list avoids the 20 `planes[0]`
   sites; merging metadata into planes requires auditing all of them plus the staging guard.
3. **Plane-index mapping** in 0x28/0x30/0x40/0x48/0x50 is part of the fix: a wrong official-index
   map would make a title address metadata memory as data, a silent corruption class.
4. **Footprint growth**: +65,536 B per mips-1 depth/RT resource in the measured classes, in
   committed memory, the placed fit check and the title-memory span; a title that pools exact
   console sizes could newly fit/overlap differently. Needs the run's memory band.
5. **v5 configuration** is measured but not what the title uses (0 XGSetHardwareVersion calls,
   series-s run). Modelling v4 only is deliberate; the v5 rows are recorded, gated and should not
   leak into the default path.
6. **MSAA render targets** add an unmodelled usage-3 resolve plane before CMASK; the D2 vectors
   cover single-sample RT and MSAA size-rule rows only. If the title queries MSAA RT layouts, the
   plane list would still differ.
7. **DCC** (usage 9) is observed but not modelled; do not claim it in the D2 fix.
8. **Out-of-class oracle behaviours** (colour + depth bind degenerate layout; depth + RT bind
   CMASK) are recorded as UNKNOWN; the fix must not reproduce them.
9. **Formats 118-120** (16-bit depth with stencil in the layer's format table) are depth formats
   but were not oracle-measured; do not extend the metadata predicate to them without a measurement.
10. **Coverage limits of the rule**: dimensions swept 1x1 to 4096^2 (plus 1024x1153, 2048x640,
    1024x513), formats D32/D16/D24S8/D32S8 and ten colour formats (2/4/8/16-byte), samples
    1/2/4/8/(16), arrays 1/2/4/6. 1D metadata is UNKNOWN (harness gap); 3D metadata is measured
    absent. 12-byte colour formats were refused by the classic creator for this class. 16-byte
    colour formats are CMASK-free at 1 sample but CMASK-bearing when multisampled (measured), so
    the class predicate needs both the format width and the sample count.
11. **mips = 0** means "full chain": the metadata predicate must test the resolved chain length,
    not the description field.
12. **Sample-count dependence of the colour class**: the same 16-byte format must answer no
    metadata at 1 sample and CMASK (plus an unmodelled resolve plane) at 2/4/8; a predicate that
    ignores the sample count will diverge for exactly the title class the census observed.

This closes the audit's UNKNOWN list §7 items 1 and 2 (HTILE/CMASK arithmetic, CMASK suppression)
and item 5 (v5 BankRotation and metadata answer); items 3, 4, 6 and the D2 title consumption
question remain outside an oracle-only round.

## 6. Reproduction (out of tree; nothing committed)

Harness/scripts: C:\work\gdkx-tools\xg\d2\d2_grid.py (284-case grid, fresh child per case, CSV
output), d2_extra.py / d2_extra2.py / d2_extra3.py (40 targeted class, title-class and
format-boundary cases), d2_analyze.py (summary tables), d2_verify.py (913/913 rule checks),
d2_tables.py (record tables). Reuses the G4a ABI bindings
C:\work\gdkx-tools\xg\oracle\oracle_abi.py.
Artefacts: d2_grid.csv (284 cases / 606 rows, SHA-256
9b9f386316f30ae588e69676487cc6d6e8479082e47752132cfa9dccb277836c), d2_extra.csv (10 cases / 36
rows, SHA-256 ab98f4b19c2a3761036650225d9fe159fcd456fa011eddc821504ffc9e4cb2b4), d2_extra2.csv
(14 cases / 16 rows, SHA-256 38e73e8ace5468f81d978a1cf32bd35b5af45cbc54e550f4e1070b5c2ad0b707),
d2_extra3.csv (16 cases / 23 rows, SHA-256 66a886cbeb472f780b45e53c3223d7ef5f82e696ef19b602880b1d69011621b7),
run.log, d2_analysis.json, d2_verify.json (all under C:\work\gdkx-tools\xg\d2\; never copied into
the tree).
The DLL was loaded read-only from its extracted location; E: was not written.

## 7. NDA / GPL-3.0 boundary for this record

Committable: the independently derived facts in this file - numeric layout answers (sizes,
alignments, offsets, plane usages, suppression outcomes, hardware-version deltas), the arithmetic
rules and their derivation, the flag values already published by the G4a/D2 audit records, and
file:symbol references. Not committable and not included: GDK header text/comments/enums/flag
names, any GDK binary, oracle CSV/JSON, disassembly/ISA/dumpbin output, NDA or E: document text
(sections are cited, not quoted), title/container bytes. The CSV/harness stay local, are never in
CI, and no runtime path depends on them; E: was read-only and unwritten.
