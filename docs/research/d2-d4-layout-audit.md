# G4 D2/D4 audit: metadata planes and bank rotation on the used `Computer::layout` path

Status: read-only audit opened 2026-12-02 for task-32 of the GDKX workstream (design 185, which
re-ranked the open G4 decisions after the XG usage census). Repository inspected:
`feat/pc-native-memory` at HEAD `325e81c`, clean tree. **No repository code changed, no build, no
cargo, no test run, no title run, no oracle call, no E: write, no commit.** Deliverable: this file
only. The oracle grid CSV (`C:\work\gdkx-tools\xg\derived\layout_grid.csv`, 2,214 rows, SHA-256
`97736f56...`, the artefact of the G4a round) and the recorded run summaries in
`C:\work\victory-test\` were read as saved artefacts; the GDK 2026.10 header was read locally,
read-only, to fix field semantics, and no header text is quoted or committed.

Evidence labels: DOCUMENT-SUPPORTED (cited E: section), SOURCE-CONFIRMED (repository file:symbol),
EXPERIMENTALLY-VERIFIED (recorded run/test artefact), INFERRED, UNKNOWN.

**Decisions in one line.** **D4 (bank rotation)** is a metadata-only fix in
`victory-hle/src/modules/xg.rs`: fill the two `MipOut` fields from the measured rule
(57,344/8,192 for the 64 KiB XOR modes, zero elsewhere). It changes **no** size, alignment, plane
count or device footprint, has no consumer anywhere else in the layer, and needs one same-stage run.
**D2 (metadata planes)** cannot be fixed as an XG-answer-only edit: the same `Texture` that answers
`layout()` sizes the device resources, so a correct fix must also change the device footprint
(the resource's data would then start at a metadata-inclusive offset, and the host allocation must
cover it). But the fix is **not landable from the record yet**: only six metadata geometries were
measured and the HTILE/CMASK size arithmetic cannot be derived from them (three HTILE sizes, no
single rounding rule fits all), the CMASK suppression rule is unmeasured, and whether the title ever
queries `layout()` for a `MipLevels == 1` depth/render-target resource is unmeasured (the design-185
census did not instrument the plane-index-consuming computer methods, and its "only layout" claim is
therefore qualified - see §4). The minimal correct next step is a *measurement*, not a layout change:
five missing census lines plus a one-shot layout-description INFO in `layout()`, then one same-stage
run; that decides supported-vs-degraded for D2 on evidence.

## 1. The used path and the surfaces that own the fields

Design 185 (pc-native-memory.md line 5403) recorded that in the 60 s early-world window the title
calls exactly `XGSuggestSwizzleMode`, `XGCreateTextureComputer` and `Computer::layout`
(EXPERIMENTALLY-VERIFIED: `xgcensus-1` sha256 `EAEDF93B...`, `xgcensus-2` sha256 `F72ABF06...`,
both world reached, 0 failure lines; the three INFO lines are in
`C:\work\victory-test\run-xgcensus-2.err.log` lines 107, 108, 224). This is the only computer
method the title is *observed* to call, so D2 and D4 are title-visible questions (design 185).

The call chain for both decisions is one object:

| Step | File:symbol | What it does |
|---|---|---|
| title calls `XGCreateTextureComputer(desc, out)` | `crates/victory-hle/src/modules/xg.rs` `XGCreateTextureComputer` 170-181, `create` 184-211 | refuses unless `layout_swizzle` + `mode_allowed` accept the desc (`texture` 213-237); builds `Computer { desc, mips, texture: Texture::new(desc) }` and configures each plane's XOR pattern for the user-chosen console |
| title calls slot 0x10 | `layout` 374-414 | zero-fills the whole 0x1B40-byte `LayoutOut` (`out.write_bytes(0, 1)` writes one struct), then writes size/alignment/mips/planes/dimension and, per plane, usage/size/slice_size/offset/alignment/element_bytes/standard_mips/tail_mips and up to 15 `MipOut`s |
| `layout()` writes those values from | `victory_formats::texture::Texture` (`Texture::new` 1528-1574, `Plane`/shortcut docs 1505-1526) | data planes only: one `Layout` per plane, depth then stencil; the shortcut at 1513-1520 states metadata planes are deliberately not made |
| D2 fields | `LayoutOut.SizeBytes` 0x00, `Plane[].Usage`/SizeBytes/BaseOffsetBytes/BaseAlignmentBytes 0x00/0x08/0x18/0x20, `Planes` 0x14, per-plane `MipLayout[]` | written by `layout()` from the `Texture` |
| D4 fields | `MipOut.BankRotationAddressBitMask` 0x50, `MipOut.BankRotationBytesPerSlice` 0x58 | written by `mip_out` (`MipOut` 253-277, `mip_out` 308-358); currently `MipOut::default()` leaves both 0 for every mip |
| device footprint | `crates/victory-gpu/src/resource.rs`: `texture_layout` 164-190, `footprint` 192-236, `layout_footprint` 238-247 | calls the *same* `texture::Texture::new`; the size/alignment become the committed resource's CPU memory (`create_committed` 4650-4688, `Memory::for_resource` 1162-1178), the placed-resource fit check (`create_placed` 5177-5223), the `GetResourceAllocationInfo` answer, the title-memory span (`placed_bytes` 4955-4962) used for watch/staging/read bounds, and the memory lines |
| host upload | `crates/victory-gpu/src/texture.rs` staging 2990-3128 | reads the data plane from the resource's memory; **XOR-mode layouts are deliberately not uploaded** (3013-3016), so the measured metadata classes below never reach this path today |

The struct shapes are source-pinned by `const _: () = assert!(size_of::<MipOut>() == 0x70)`,
`PlaneOut == 0x6c8`, `LayoutOut == 0x1b40` (xg.rs 304-306); the G4a round confirmed the same extents
against the official library (oracle record §1: `0x10` writes exactly 0x1B40 with no untouched
8-byte word, §2.13). The field order of the two D4 fields (0x50 mask, 0x58 bytes-per-slice) follows
from the measured struct extent plus the local header's field order; the layer's own struct has
carried `bank_rotation: [u64; 2]` since the GTA VI playability commit (`2849477`), so only its
values are missing.

## 2. D2 - metadata planes

### 2.1 Current answer (SOURCE-CONFIRMED)

`Texture::new` makes the data plane(s) only (shortcut comment, formats texture.rs 1513-1520); for a
`MipLevels == 1` depth/stencil format `layout()` labels the single data plane usage 7
(`depth = ALLOW_DEPTH_STENCIL && (planes.len() > 1 || mips == 1)`, xg.rs 391-401, a rule the oracle
grid confirms for DS-bound cases - c01/c02/c09/c14 answer usage 1 for a single-plane multi-mip
D32 and c03/e16 answer 7/8 for the two-plane D24S8), and for a render target usage 1. The oracle grid
case ids below are the record's; the layer numbers are hand-derived from the code above (no crate was
run).

| grid case | request (D3D12-style desc; classic bind/misc in brackets) | current layer answer |
|---|---|---|
| a10 | BC7_UNORM 1024^2, mips 11, 64KB_S_X, no bind | size 1,441,792, align 65,536, **1 plane** usage 1 size 1,441,792 @0 align 65,536; mips exactly the §2.2 table (test `tiled_mip_offsets_match_the_official_arithmetic`); tail x/y filled (D5 fixed); **bank 0/0** |
| a01 | R8G8B8A8 1920x1080, mips 11, 64KB_S_X | size 12,648,448, align 65,536, 1 plane usage 1 @0; mips the §2.2 table; bank 0/0 |
| c22/e32 | D32_FLOAT 1024^2, mips **1**, DS bind, 64KB_Z_X (classic bind 0x40) | size 4,194,304, align 65,536, **1 plane** usage 7 size 4,194,304 @0 align 65,536, mip0 {size 4,194,304, offset 0, pitch 4,096 B, align 65,536}; bank 0/0 |
| c24/e33 | D24_UNORM_S8 1024^2, mips **1**, DS bind, 64KB_Z_X | size 5,242,880, **2 planes**: depth usage 7 4,194,304 @0 align 65,536, stencil usage 8 1,048,576 @4,194,304; bank 0/0 both |
| c23 | D16_UNORM 512^2, mips **1**, DS bind, 64KB_Z_X | size 524,288, **1 plane** usage 7 @0 align 65,536, pitch 1,024 B; bank 0/0 |
| c20/e34 | R8G8B8A8 1024^2, mips **1**, RT bind, 64KB_R_X (classic bind 0x20) | size 4,194,304, align 65,536, **1 plane** usage 1 @0, pitch 4,096 B; bank 0/0 |

Suppression inputs are **not modelled at all**: the classic path converts `bind` to the layer's
ALLOW bits but drops `misc` except `MISC_TILED` (`Classic::resource` 1075-1105), and on the D3D12
path the deny bits (`0x100000`, `0x200000`, `0x300000`, `0x80000000`) live in `ResourceDesc.flags`
but are never read (`layout_swizzle`/mode_allowed only look at bits 1/2/4; `git grep` for the
compression-flag names over `crates/` returns nothing, and the layout path never tests those
numeric bits). So every suppression request today answers exactly the no-flag row above.

### 2.2 Oracle values (EXPERIMENTALLY-VERIFIED: G4a grid + record §2.3)

Metadata planes appear **only when `MipLevels == 1`**, are laid out **first at offset 0** for
depth/stencil, and **after the data** for render targets:

| grid case | official planes (usage / size / offset / alignment) | total |
|---|---|---|
| c22/e32 | 4 HTILE 65,536 @0 align 16,384; 7 data 4,194,304 @65,536 align 65,536 | 4,259,840 |
| c11 | 4 HTILE 196,608 @0; 7 data 8,847,360 @196,608 | 9,043,968 |
| c24/e33 | 4 HTILE 65,536 @0; 7 data 4,194,304 @65,536; 8 stencil 1,048,576 @4,259,840 | 5,308,416 |
| c23 | 4 HTILE 16,384 @0; 7 data 524,288 @65,536 | 589,824 |
| c20/e34 | 1 data 4,194,304 @0; **2 COLOR_MASK 8,192 @4,194,304 align 4,096** | 4,202,496 |
| c21 | HTILE suppressed by classic misc `0x100000`; 1 plane data 4,194,304 @0 | 4,194,304 |
| e36 | HTILE suppressed by D3D12 `0x80000000`; 1 plane | 4,194,304 |
| e37 | D3D12 `0x300000` does **not** suppress HTILE (same as c22) | 4,259,840 |
| c26 | classic `0x200000` does **not** suppress HTILE (same as c24) | 5,308,416 |
| e07/e35, c03 | multi-mip RT / D24S8: **no metadata plane**; recorded among the cases that differ only in the D4/D5 fields (D5 is fixed), not structurally (record §2.12) | unchanged |

The metadata planes' own mip records are single-mip placeholders: HTILE mip0 = {size 65,536,
offset 0, pitch 0, alignment 16,384}, CMASK = {8,192, pitch 0, alignment 4,096}; BytesPerElement,
StandardMipCount and MipTailMipCount are 0 (record §2.3 and the CSV's `p_bpe/p_std/p_tail=0`).
The MSAA-depth case c19 (HTILE 16,384 plus a degenerate zero-sized data plane, resource size 0) is
recorded by the G4a round as UNKNOWN meaning and must not be modelled.

The **general size rule is UNKNOWN**. Three single-sample HTILE points exist (65,536 for D32 1024^2;
16,384 for D16 512^2; 196,608 for D32 1920x1080) and no simple rounding of the 8x8-tile byte count
reproduces all three: 1024^2 = 65,536 = 1 x 64 KiB, 512^2 = 16,384 exactly, but 1920x1080's
240 x 135 tiles x 4 B = 129,600 (or 138,240 with the padded 1152 rows) only reaches 196,608 by a
rule that would also inflate the 512^2 point. CMASK has a single measured geometry (8,192 for
RGBA8 1024^2). The suppression matrix is measured only for depth (four rows above); CMASK
suppression, arrays, 3D, MSAA, 4K and non-64 KiB modes are unmeasured. Deriving the rule needs a
small follow-up grid (§2.5 Stage 2).

### 2.3 What the device footprint does with them (SOURCE-CONFIRMED)

`resource::footprint` is the same `Texture::new` result rounded up to the resource alignment; for
the measured metadata classes the footprint today is 4,194,304 / 5,242,880 / 524,288 / 4,194,304
(D32 / D24S8 / D16 / RGBA8 RT at 1024^2 or 512^2, mips 1) with alignment 65,536 throughout. With a
shared-arithmetic fix the console sizes are all exact multiples of 65,536 in these cases (c22
4,259,840 = 65 x 64 KiB; c24 5,308,416 = 81 x 64 KiB; c23 589,824 = 9 x 64 KiB; c20's 4,202,496
rounds up to 4,259,840), so **each such resource's footprint grows by exactly 65,536 bytes**, and the
depth resource's data plane starts 65,536 bytes into its own allocation. That is a real CPU commit
increase (the committed path allocates `footprint.size`), a real `placed_bytes`/watch-range change,
and a real `create_placed` fit-check change; the layout's `BaseAlignmentBytes` does not change in any
measured case (metadata alignments 16,384/4,096 are below the data plane's 65,536). The host upload
path is untouched for exactly these classes because their accepted modes are XOR (staging skips), but
`victory-gpu` has ~20 sites that assume `planes[0]` is the data plane (resource.rs 1459/1462,
1492/1495, 1912, 2746, 4282, 4942; texture.rs 2674, 2692, 3005, 3217, 3503; gpudetile.rs 499, 657;
texback.rs 453, 885; ahead.rs 408); a metadata-first plane list must be audited against every one.

### 2.4 Title consumption (labels)

- `Computer::layout` is called by the title: EXPERIMENTALLY-VERIFIED (design 185 runs).
- The title reads `MipOut` offsets `0x00, 0x08, 0x10, 0x1c` (SizeBytes, OffsetBytes,
  Slice2DSizeBytes, PitchBytes): SOURCE-CONFIRMED as a repository claim - xg.rs 253-255 says
  "offsets 0x00, 0x08, 0x10 and 0x1c are read by the title; the rest follow the library's older
  public shape", added by commit `2849477` (the playability commit) and quoted in E: repo-surface
  §2.15 line 311. The reads themselves are INFERRED from that claim.
- Title reads of `LayoutOut.Planes`, `PlaneOut.Usage`/`BaseOffsetBytes`/plane count: **UNKNOWN**.
  There is no recorded read set at the plane level; design 185's consequence line says the title
  "receives the plane list and the layout fields and may place resources from them" (INFERRED;
  pc-native-memory.md line 5411).
- Title use of the layout to size/place resources (the D2 impact class): INFERRED (record §3, D2
  impact: "titles pool memory from these answers").
- Whether the title queries `layout()` for a `MipLevels == 1` depth/RT resource at all: **UNKNOWN** -
  this is the single measurement that decides D2's title impact, and design 185 did not make it
  (its INFO line names only the function; see §4 for the census's instrumentation gap).
- Title reads of the D4 fields: **INFERRED unread** - 0x50/0x58 are outside the known-read set; the
  fields exist in the 0x1B40-byte struct the title receives, so a future build could read them.

### 2.5 Minimal fix: the device footprint must change too (shared arithmetic), and it is blocked

**An XG-answer-only patch is rejected.** The HLE computer's slots 0x18/0x20 (size/alignment,
xg.rs 765-777), 0x28/0x30 (mip/element offsets, 779-795, 634-668), the copies 0x40/0x48 (458-528) and
the device footprint all read the same `victory_formats::texture::Texture`; a `layout()`-only
writer that fabricated an official plane list would report a depth data plane at +65,536 while the
computer's own copies and the host allocation still assume +0. The data extent would also exceed the
host allocation (the metadata-inclusive console end offset 4,259,840 > footprint 4,194,304), so the
footprint cannot stay data-only once the data plane moves: the two must change together. The design
invariant in the G4 audit §1 ("the four surfaces must agree with each other; a correction anywhere is
a correction everywhere") is the same statement.

**The correct fix, when it lands, is therefore:**
1. `victory-formats/src/texture.rs`: model the measured metadata plane(s) behind an explicit
   usage/bind input on `TextureDesc` (the current desc has no bind flags, which is why the plain
   E-table rows and `depth_stencil_is_two_planes` stay unchanged); data planes keep their official
   base offsets (metadata first for depth, after data for RT); `Texture.size` includes them; the
   measured classes only (mips == 1; depth/stencil with DS bind; RT bind; the accepted 64 KiB XOR
   modes the title actually gets from `suggest_swizzle`), with the four suppression rows wired
   (classic misc 0x100000 must be plumbed through `Classic::resource`; D3D12 bits are already in
   `ResourceDesc.flags`).
2. `victory-hle/src/modules/xg.rs` layout writer: emit metadata planes in official order with
   usage 4/2 and the measured PlaneOut records (0x6c8 each; bpe/std/tail 0), data planes after; map
   official plane indices in 0x28/0x30/copies to the layer's plane records (metadata
   planes are not copyable; a copy naming one should be a documented refusal, not silent memory).
3. `victory-gpu`: no new formula (it inherits 1); audit the `planes[0]` sites in §2.3, the staging
   guard (refuse a texture whose first plane is metadata), and re-check `title_texture`/
   `base_level` (both already exclude multi-plane resources, so they stay correct).
4. Tests and the oracle-gated parity test extended to the D2 rows (local only, skipped without
   `XG_ORACLE_DIR`).

**What blocks landing now** (evidence, not difficulty):
- The HTILE/CMASK size arithmetic is not derivable from the record (three HTILE points, one CMASK
  point; no single rule reproduces them), and the plan's binding rule is "decide per case, do not
  invent" (gdkx-start-plan.md 317-318).
- CMASK suppression, arrays/3D/MSAA/4K and non-64 KiB modes are unmeasured.
- Title consumption of the plane list/order is unmeasured, and design 185's "only layout" claim is
  not valid for the plane-index methods (§4).

**Recommended sequence (minimal, no title-visible behaviour change first):**
- Stage 1, next task (HLE only, one same-stage run): add the five missing `used()` lines
  (element_offset 0x30, texel_coordinate 0x38, copy_into 0x40, copy_from 0x48, tiling 0x50) and a
  one-shot INFO in `layout()` for the class it was asked about - one line per unique
  (dimension, format, mips, samples, layout field, flags, bind) with `MipLevels == 1` and a
  depth or render-target binding, capped (e.g. first 32 classes). Acceptance: one same-stage run
  shows 0 or N class lines (0 closes D2 as title-invisible degradation; N > 0 prioritises the fix),
  plus the standard acceptance in §6.
- Stage 2, only if Stage 1 shows hits: one small out-of-tree oracle grid extension to derive the
  rules (HTILE for D16/D32/D24S8 at 512^2, 1024^2, 1280x720, 1920x1080, 3840x2160 mips 1, plus one
  array and one MSAA row; CMASK for RGBA8/RGBA16F at 512^2/1024^2/1920x1080/3840x2160; suppression
  rows for classic 0x80000/0x100000/0x200000 and D3D12 0x100000/0x200000/0x300000/0x80000000; one
  layout row under `XGSetHardwareVersion(5)` for D4), then the formats-level fix above with the
  vectors in §5 and the device-footprint acceptance in §6.
- Stage 3, if the fix lands and the run is clean: close D2 in pc-native-memory and correct the
  `texture.rs` shortcut comment to point at the now-modelled rule.

## 3. D4 - bank-rotation fields

### 3.1 Current answer (SOURCE-CONFIRMED)

`mip_out` builds `MipOut` with `..MipOut::default()` (xg.rs 314-327), so
`bank_rotation = [0, 0]` for every mip of every layout - standard and tail, both planes of a
depth/stencil texture included. No other writer exists: the only `bank_rotation` occurrence in
`crates/` is the struct field itself (grep), so no layer consumer reads the values today.

### 3.2 Oracle values and the derived rule (EXPERIMENTALLY-VERIFIED + MATCH-INFERRED)

Every `MipOut` of every measured case: `BankRotationAddressBitMask` = **57,344**,
`BankRotationBytesPerSlice` = **8,192** for the four 64 KiB XOR modes
(64KB_Z_X 24, 64KB_S_X 25, 64KB_D_X 26, 64KB_R_X 27 - record §2.12's a01 row and the grid CSV's
`m_bankmask`/`m_bankbytes` columns: 565 mip rows, all 57,344/8,192), and **0/0** for every other
measured class: LINEAR 0, 256B_S/D 1/2, 4KB_S/D 5/6, 64KB_S/D 9/10, 64KB_S_T/D_T 17/18,
4KB_S_X/D_X 21/22 (485 mip rows), and the metadata planes of §2.2 (0/0). All mips of a case share
the value, tail mips included; the measured hardware version of every layout row is 4.

Derivation (independently reproduced from the two constants and the block size, not copied from the
library): a 64 KiB block mode rotates within its 64 KiB alignment in eight 8 KiB units, so
step = 65,536 / 8 = 8,192 and the mask of the allowed offsets is 7 x step = **57,344 = 0xE000**
(bits 13-15); the library's companion helper (exported but not served by the layer) composes
`base + ((step x rotation index) & mask)` and requires the base to be aligned to the mip field
`AlignmentBytes`, which is why only the 64 KiB modes advertise it. 4 KiB XOR modes were measured 0
and non-XOR modes cannot use the pipe/bank bits, so the rule's class boundary is measured, not
assumed. What is **UNKNOWN**: the v5 (32 pipes/8 packers, Series X) value - no layout row was
collected under `XGSetHardwareVersion(5)`; the layer side currently derives XOR addressing from the
user-chosen console (D12 still open), so a Series X configuration is an unmeasured class.

### 3.3 Title consumption (labels)

- The title receives the whole 0x1B40-byte struct (EXPERIMENTALLY-VERIFIED that `layout()` is
  called; SOURCE-CONFIRMED that the layer zero-fills every byte before writing).
- The two fields sit at `MipOut` 0x50/0x58, outside the repository's recorded read set
  (0x00/0x08/0x10/0x1c) -> INFERRED unread by the current title.
- The helper is not reachable: the module doc says the title imports only
  `XGCreateTextureComputer` and `XGSuggestSwizzleMode` (xg.rs 6-9, a repository claim), and the
  layer does not export `XGComputeBankRotationAddress` (module export list 1439-1460); so the
  fields can only be consumed by the title reading the struct.
- A title that did read a non-zero mask could start bank-rotating base addresses itself. The
  layer's XOR addressing assumes a block-aligned texture start (`configure_xor` doc, texture.rs
  817-820), and the whole title-memory model assumes the resource's CPU address is its base. That is
  the one INFERRED risk of filling the fields; it is caught by the screenshot/world acceptance in
  §6, and a revert is the fallback.

### 3.4 Minimal fix: XG answer only, no device-footprint change

One edit in `mip_out` (after the swizzle field is set):

    out.bank_rotation = match l.desc.swizzle.0 {
        24..=27 => [57_344, 8_192],   // 64 KiB XOR modes: 7 x (64 KiB / 8)
        _ => [0, 0],
    };

- It changes no `size`, no `alignment`, no plane count and no plane offset, so `LayoutOut`'s
  placement numbers and every device footprint answer are identical; the only difference is the two
  8-byte words per mip. `victory-formats`, `victory-gpu` and the host paths need no change
  (no consumer exists).
- Gate the measured constant on the console whose table it was measured with, or record the v5
  row first: the conservative form answers 57,344/8,192 only for
  `PipeConfig::Pipes8Packers4` (`console::current()`, the same input `create` uses for
  `configure_xor`, xg.rs 232-234) and leaves the 32/8 configuration at 0/0 as a documented
  UNKNOWN until the one-row v5 probe lands. Do not guess the v5 value. Context: every grid
  layout row was measured under `XGSetHardwareVersion(4)`; design 182 records the title never
  calls `XGSetHardwareVersion` (`xgver-1`: 0 calls), and the two census runs were launched with
  `--console series-s` (the run wrapper log), whose XOR table is the v4 8-pipes/4-packers one - so
  the measured constant covers the title's observed configuration, and Series X (32/8) is the
  UNKNOWN.
- In-repo vectors and acceptance: §5 and §6. Rollback: revert the one hunk; the values were 0
  before and nothing else reads them.

## 4. Correction to design 185's census scope (affects the D2 priority decision)

Design 185 says "a census line was added to every exported XG layout/computer function and to every
computer method" and concludes that `GetResourceLayout` "is the only computer method called". The
code does not do that: `used()` is defined at xg.rs 95-102 and called at 17 sites (108, 174,
375, 715, 745, 766, 772, 780, 797, 1111, 1154, 1209, 1252, 1298, 1315, 1324, 1348) and is **absent** from
the five plane-index-consuming methods: `element_offset` (0x30, 634), `texel_coordinate` (0x38, 670),
`copy_into` (0x40, 458), `copy_from` (0x48, 496), `tiling` (0x50, 555). Among computer methods the
census therefore proves "layout called, and view_descriptor/swizzle_pattern/size_bytes/
alignment_bytes/mip_offset/is_tiled not called" - not "only layout". The file itself records title
call sites for the missing ones: the module doc lists copies 0x40/0x48 and tiling 0x50 (6-9) and the
`element_offset` comment records the title reading a 128x4 4KB_S texture's texels through 0x30
("title+0x5151c90", 631-633). Those claims may be stale (they predate the Dec-2 census), but the
census cannot settle it for the uninstrumented methods, and the `xgcensus` logs contain no
`copy into/out of a texture failed` or "method not implemented" warning, which is consistent with
either no calls or clean calls (successful copies are silent).

**Consequence:** the D2 decision cannot rest on "only layout is called" for the plane-index methods;
whether the title consumes `Planes`/plane indices is exactly what the five missing lines and the
layout-description INFO of §2.5 Stage 1 are for. The correction is a one-line qualification of
design 185 in the next pc-native-memory round, and the census lines themselves are a small HLE-only
edit.

## 5. Deterministic in-repo vectors

**D4 (landable now; xg.rs test module, deterministic without the oracle).**
- `bank_rotation_of_64k_xor_layouts`: for a10 (BC7 1024^2, 11 mips, 0x119) and a01 (RGBA8 1920x1080,
  11 mips, 0x119): every one of the 11 mip records has `bank_rotation == [57_344, 8_192]`, while
  `size/alignment/planes` stay 1,441,792/65,536/1 and 12,648,448/65,536/1 (the same numbers the
  existing tests pin); for the 64x64 mips-1 64KB_R_X case (a12, 0x11b) the single mip has
  57,344/8,192 and the answer stays 65,536/65,536/1 plane.
- `bank_rotation_is_zero_elsewhere`: 4KB_S (a02 1920x1080 11 mips, 0x105), 64KB_S (0x109), LINEAR
  (0x100 and row-major), 64KB_S_T (0x111), and 4KB_S_X (0x115 / mode 21) each answer [0, 0] on every
  mip; a 4 KiB-block mode's mips are all standard or tail and both are covered.
- A derivation comment gives step = 65,536/8 and mask = 7 x step, so a reader can recompute
  57,344 without any oracle table.

**D2 (to land with the shared-arithmetic fix; values are the record's, to be pinned then).**
- D32 1024^2 mips 1 DS bind 0x118: planes 2; {usage 4, 65,536 @0, align 16,384, bpe/std/tail 0},
  {usage 7, 4,194,304 @65,536, align 65,536}; total 4,259,840.
- D24S8 1024^2 mips 1 0x118: planes 3; HTILE 65,536 @0; depth 4,194,304 @65,536; stencil
  1,048,576 @4,259,840 (usage 8); total 5,308,416.
- D16 512^2 mips 1 0x118: planes 2; HTILE 16,384 @0 align 16,384; data 524,288 @65,536; total
  589,824.
- RGBA8 1024^2 mips 1 RT 0x11b: planes 2; data 4,194,304 @0; COLOR_MASK usage 2 8,192 @4,194,304
  align 4,096; total 4,202,496.
- negatives: a10/a01 and the multi-mip RT/depth rows keep one/two data planes and their sizes;
  a12-style mips-1 64KB_R_X **without** a render-target binding keeps 1 plane (the oracle's own a12
  row); the four suppression rows above keep 1 plane.
- every vector must also assert the values the fix must *not* change (the E-table sizes, the per-mip
  ladders, the stencil-plane offsets), so a regression in the shared arithmetic is caught by the
  same test.
- `external_layout_oracle` (`#[ignore]`, `XG_ORACLE_DIR`) gains the D2/D4 comparisons and its
  "not compared" summary line loses those groups; the CSV stays out of the tree and CI keeps
  skipping cleanly.

## 6. Same-stage run acceptance

The audit itself runs nothing; both fixes are title-visible `layout()` changes and need the
memory round's same-stage comparator (plan §1.1 exception rule). The template is the xgfix-1 run of
design 180 (same class of change: the layout answer changed, world reached, 0 failure lines, in-run
commit 15,871-15,892 MB, card 6,252-6,257/6,983-7,012 MB, texture detiling 0.01-0.02 ms/frame), with
`xgcensus-2` as the current-binary baseline (world_reached=True, failure_lines=0,
exe sha256 `F72ABF06...`, summary at `C:\work\victory-test\summary-xgcensus-2.txt`).

Acceptance fields, read from the run's summary file:
1. `world_reached=True`; `failure_lines=0`; no device removal in the log (the open removal class is
   not allowed to fire); process exit as the baseline.
2. Screenshot compare against the same-stage control (`shot-*.png`): equal within the recorded
   tolerance; no new black/noise textures.
3. Memory: in-run commit and DXGI local/card numbers within the baseline band; **D2 only:** the
   delta must be consistent with +65,536 bytes per `MipLevels == 1` depth/RT resource the layer
   creates in the measured classes (the Stage-1 census lines count the layout queries and are a
   lower bound), and `placed resource does not fit` warnings must stay 0.
4. Layout-answer reads: the run's `XG function used` lines must be the same set
   (`XGSuggestSwizzleMode`, `XGCreateTextureComputer`, `Computer::layout`) - a new line means the
   census's premise changed and the result is re-read; `D2 Stage 1` adds exactly the new
   description lines and nothing else.
5. Suites: `cargo test -p victory-formats --lib`, `cargo test -p victory-hle --lib -- --test-threads=1`
   (the known xmem load flakes need the serial run), `cargo test -p victory-gpu --lib` green at the
   fix's HEAD; `cargo clippy --workspace --all-targets --locked -- -D warnings`.
6. Rollback: one revert (D4) or one revert plus the footprint follow-up (D2); the run is repeated on
   the reverted binary only if acceptance failed.

## 7. UNKNOWN list carried forward

1. D2 general HTILE/CMASK size arithmetic (three + one measured points; no derived rule).
2. D2 CMASK suppression; metadata presence for arrays/3D/MSAA/4K and non-64 KiB modes.
3. Whether the title queries `layout()` for `MipLevels == 1` depth/RT resources; which
   `LayoutOut`/`PlaneOut` fields it reads (the MipOut read set is the only recorded one).
4. Whether the title calls 0x30/0x38/0x40/0x48/0x50 (uninstrumented; the module doc and the
   element-offset comment say it did at some build).
5. D4 under the v5 (32 pipes/8 packers) configuration - one oracle layout row would settle it.
6. The MSAA-depth metadata layout (c19's degenerate zero-sized data plane) - recorded UNKNOWN by
   G4a, not modelled, not to be invented.

## 8. Inputs read for this audit (all read-only)

- `docs/pc-native-memory.md`: design 176 (5333), 177 (5341-5349), 180 (5366-5375), 182 (5381-5383),
  184-185 (5393-5411).
- `docs/research/xg-oracle-grid-results.md`: §1 (method, CSV SHA-256), §2.1-§2.13 (fixtures, planes,
  bank rotation, mismatch counts), §3 (D2/D4/D5 texts), §4.
- `docs/research/xg-layout-oracle-audit.md`: §1 (four compare surfaces), §2 (slot status), §7 (NDA
  boundary).
- `docs/research/gdkx-start-plan.md`: G4 (265-318), boundary (471-500).
- Repository at `325e81c`: `crates/victory-hle/src/modules/xg.rs`,
  `crates/victory-formats/src/texture.rs`, `crates/victory-gpu/src/resource.rs`,
  `crates/victory-gpu/src/texture.rs`, `crates/victory-gpu/src/console.rs`,
  `crates/victory-gpu/src/{gpudetile,texback}.rs`, `crates/victory-gpu/src/texture/ahead.rs`.
- Saved artefacts (read-only): the G4a oracle CSV `C:\work\gdkx-tools\xg\derived\layout_grid.csv`
  (2,214 rows; `m_bankmask`/`m_bankbytes` columns queried by class), `C:\work\victory-test\
  run-xgcensus-1/2.err.log` and `summary-xgcensus-2.txt`, `summary-xgfix-1.txt`.
- The local extracted GDK 2026.10 (build 10.0.26100.9661) header `xg_xs.h`, read-only, only to fix
  the field semantics of the two D4 fields and the companion helper; no header text, comment, enum
  block or file is quoted here or committed.

## 9. NDA / GPL-3.0 boundary for this record

Committable: the independently derived facts in this file - the concrete geometry-to-answer rows
already published by the G4a record, the bank-rotation constants 57,344/8,192 with the
step = block/8 derivation, the class boundary, the file:symbol references and the measurement plan.
Not committable and not included: GDK header text/comments/enums, the oracle CSV/JSON, any GDK
binary, disassembly/ISA/dumpbin output, NDA or E: document text (sections are cited, not quoted),
title/container bytes. The CSV and the harness stay out of the tree; the oracle-gated test keeps
reading it only through `XG_ORACLE_DIR`. E: was not written, and no oracle call was made in this
round.
