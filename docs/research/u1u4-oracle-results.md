# Official-toolchain oracle for U1/U4 (G3 follow-up)

Status: follow-up to G3 (`docs/research/container-flag-calibration.md`) closing its U1
(FSSM flags bits 2+26) and U4 (XDAT kind `0x12` 16-byte value) unknowns as far as the local
2026.10 GDK Scarlett shader toolchain allows, read-only, on `feat/pc-native-memory` at
HEAD `a2309f7` (other agents' working-tree changes were present and were not touched). This
file is the only repository write of the round: no code change, no build, no title run, no
commit, no oracle write to `C:\work\victory-test` or `E:`. Every compiler invocation,
generated container, dump and script stays outside the tree under
`C:\work\gdkx-tools\oracle-u1u4\`. Evidence labels: DOCUMENT-SUPPORTED (a cited E: section),
SOURCE-CONFIRMED (repository source at HEAD), EXPERIMENTALLY-VERIFIED (a run/read re-derivable
from the saved inputs or the recorded commands), INFERRED (correlation without an independent
naming oracle), UNKNOWN (with the exact run that would close it in section 6).

NDA boundary: this note contains only independently derived values, counts, offsets, field
meanings and equality relations with the method stated. No container bytes or byte listing, no
ISA, no `-dumpbin` text, no header text/comment, no PDB-derived name and no NDA document text
is reproduced. Container hash names are used as build identities for reproducible oracle
targets only; the HLSL sources are ours and stay outside the repository. The one 16-byte title
value quoted (section 3.4) is a compiler-generated pipeline identity used as a cross-generation
check, not content.

## 0. Result in one paragraph

**U1:** flag bit 2 is the per-program ABI boolean `uses_fetch_shader` and flag bit 26 is the
fetch-shader register-setup marker. Over all 192 title vertex containers the official dump
splits exactly with the record: 41/41 with bits 2+26 set report `uses_fetch_shader = 1` and
`fetch_shader_address_reg = fetch_shader_return_reg = 4`; 151/151 with the bits clear report all
three zero. Twelve freshly compiled VS variants reproduce the split in both directions,
including a no-input VS, a SV_VertexID/SV_InstanceID-only VS, a VS whose declared inputs are
unused (native input count 0), 1/3/8-input VS and empty-root-signature VS. Bits 2 and 26 are
never separated in either compiler generation: every fetched program observed (41 title + 8
fresh, user-SGPR counts 8-80) uses the fixed register pair, so bit 26 cannot be attributed to
one specific ABI field (address register, return register, or a dedicated "registers in use"
bit); the exact closing run is named in section 6. The three empty-layout VS exceptions are
resolved: their field 8 equals the dump's `top_root_signature_dword_used = 8` with
`root_signature_layout_count = 0`, i.e. it is the compiler-assigned ABI user-SGPR count, not a
table derivation (this also closes G3's U2). A by-product: flag bit 0 tracks
`uses_global_table` on the merged-stage containers (GS/HS/DS, 3/3 dump-verified).
**U4:** the 16-byte kind-`0x12` value is a deterministic pipeline identity of the precompiled
native program. It depends on (a) the canonical root-signature semantics (root parameters /
register mapping and static samplers) and (b) a compute-vs-graphics pipeline class; it does not
depend on the shader, the stage within the graphics class, debug/optimization/HLSL/SM/16-bit
options, the compiler-option `xbop` blob, or the `RTS0` part's presence. It is emitted only
when native precompilation produces the FSSM tail (`-noprecompile` emits neither `0x0d` nor
`0x12`). Decisive new relation: two containers with a **byte-identical** `RTS0` root-signature
part can carry **different** `0x12` values when one is CS and the other is a graphics stage
(both in the saved 2026.10 corpus and in a fresh controlled pair), which refutes "the value is a
hash of the RTS0 bytes" and shows the class input. Cross-generation check: a fresh 2026.10 VS
with the empty root signature produces the same 16-byte value as all three 2020-era title
empty-root-signature VS. A title-wide re-derivation reproduces G3 exactly (802 values over 2010
containers; 309 cross-kind groups PS+MS 199, PS+VS 110; 0 groups mixing CS with graphics; one
group with two PRIV payloads). The exact hash input/algorithm remains UNKNOWN; no match was
found for MD5/MD4/SHA-1/SHA-256/SHA-512/RIPEMD-160 over the plausible root-signature byte forms,
and the container API exposes no accessor for the value.

## 1. Method

### 1.1 Toolchain and inputs (read-only)

- Official console shader compiler used exactly as in the G2/G3 calibration rounds:
  `C:\work\gdkx-tools\scarlett\dxc.exe` (575,944 B; the dump self-identifies the compiler as
  `dxcxbox 2610.2608.12522.14643`). Compile template: `dxc.exe -T <profile> -E <entry>
  -rootsig-define RS -Fo <out> <src.hlsl>` (plus the option under test); the root signature is
  required or console precompilation refuses. Dump template: `dxc.exe -dumpbin <container>`.
  The dump's ABI block is the independent naming oracle used here: it prints the per-stage
  booleans `uses_global_table`, `uses_streamout_table`, `uses_fetch_shader`, the two fetch
  register fields, the GDS/LDS booleans, `enable_wave32`, `top_root_signature_dword_used`,
  `es_or_ls_part_size_bytes`, plus the shader hash.
- Read-only title corpus `C:\work\victory-test\shaders-r2` (2010 `.cdxil` containers): all
  192 `.vertex.cdxil` were dumped for the U1 census; the 2010 containers were re-parsed for the
  U4 group census. The saved round-65 corpus `C:\work\gdkx-tools\out2` (8 containers) and its
  9 HLSL sources were re-derived.
- 63 freshly compiled containers under `...\oracle-u1u4\out\` with the sources under
  `...\src\`; every compiled container was dumped with `-dumpbin` (dumps under `...\dumps\`,
  the 192 title VS dumps under `...\dumps-vs192\`).
- Out-of-tree analysis scripts `...\scripts\container.mjs` (in-memory DXBC/DXIL/XDAT/XBCH/FSSM
  walk, same field offsets the layer uses) and `...\scripts\summarize.mjs` (adds the dump
  ABI-block extraction). Derived tables saved as `...\json/*.json` (compiled matrix, 192-VS
  census, 2010 title group scan). Nothing under the repository depends on any of this.

### 1.2 Experiment design

U1: compile one VS per input-shape class with one common root signature (`RootFlags(0),
CBV(b0)`, the round-65 `u2_vs` signature) and with the empty root signature
(`RootFlags(0)`), so the native input count is the only variable; parse every container for the
FSSM record flags / native VS input count, and read the dump's ABI block. Then compare the whole
192-container title VS population against its dumps (not a sample), plus the three empty-layout
exceptions. U4: compile controlled pairs that change exactly one input at a time (root signature
with the same shader body; same root signature with a different shader/stage/options; different
root signature with the same body), parse the `0x12` blob and the `RTS0` bytes, and require
equality/inequality relations only. The title-side check re-derives the group structure from all
2010 containers and tests the "compute vs graphics" split the fresh pairs expose.

## 2. U1: flags bits 2 and 26

### 2.1 Fresh VS variants (all with `RootFlags(0), CBV(b0)` unless stated)

`in` = native VS stage-data input-element count (the layer's `vs_io` count), `flags` = FSSM
record `+0x14`; `fetch`/`regs`/`top` are the official dump's `uses_fetch_shader`,
`fetch_shader_address_reg/return_reg` and `top_root_signature_dword_used`.

| variant | source property | in | flags | bits 2+26 | fetch | regs | top |
|---|---|---|---|---|---|---|---|
| `u1_vs_none` | only `SV_VertexID` | 0 | `0x000a0000` | clear | 0 | 0/0 | 10 |
| `u1_vs_sysonly` | `SV_VertexID`+`SV_InstanceID` | 0 | `0x000a0000` | clear | 0 | 0/0 | 10 |
| `u1_vs_dead` | 2 inputs declared, none used | 0 | `0x000a0000` | clear | 0 | 0/0 | 10 |
| `u1_vs_mixed` | 2 declared, 1 used | 1 | `0x040a0004` | set | 1 | 4/4 | 10 |
| `u1_vs_one` | 1 used | 1 | `0x040a0004` | set | 1 | 4/4 | 10 |
| `u1_vs_multi` | 3 used | 3 | `0x040a0004` | set | 1 | 4/4 | 10 |
| `u1_vs_many` | 8 used | 8 | `0x040a0004` | set | 1 | 4/4 | 10 |
| `u1_vs_rsempty` | empty RS, no inputs | 0 | `0x00080000` | clear | 0 | 0/0 | 8 |
| `u1_vs_rsempty_in` | empty RS, 1 used | 1 | `0x04080004` | set | 1 | 4/4 | 8 |
| `u1_vs_one_rsbig` | big RS, 1 used | 1 | `0x04120004` | set | 1 | 4/4 | 18 |
| `u1_vs_one_rsbig2` | bigger RS, 1 used | 1 | `0x04180004` | set | 1 | 4/4 | 24 |
| `u1_vs_rsbig3` | 32 root constants, 1 used | 1 | `0x04500004` | set | 1 | 4/4 | 80 |

Two derivations from the same table: (a) the pair 2+26 flips exactly with
`uses_fetch_shader`, and (b) the user-SGPR field of the word is 10 bits wide, bits 16-25: the
80-user-SGPR variant encodes `80 = 0x50` into bits 16-25 (`0x0050_0000`) while bit 26 stays a
separate bit. G3 observed only values 8-20, so its "bits 16-20" reading covered the title corpus
but the field is bits 16-25; no layer code reads it and the only bit the layer reads is 5.

### 2.2 Title VS population (192/192 containers, official dumps)

| group | containers | native input count | flags words | fetch | regs | bits 2+26 |
|---|---|---|---|---|---|---|
| fetched | 41 | 1-4 (1:21, 2:5, 3:14, 4:1) | 7 distinct, `0x04080004`..`0x040f0004` | 1 (41/41) | 4/4 (41/41) | set (41/41) |
| not fetched | 151 | 0 (151/151) | 9 distinct, `0x00080000`..`0x00140000` | 0 (151/151) | 0/0 (151/151) | clear (151/151) |

Both directions are exact: bits set <=> native input count > 0 <=> `uses_fetch_shader=1`
<=> fetch registers 4/4. Additional 192/192 checks: the two bits are always equal; bit 0 is
never set on these records; record field bits 16-25 equals the dump's
`top_root_signature_dword_used`; record `+0x38` equals the dump's
`root_signature_layout_count`; `enable_wave32` clear. Class: EXPERIMENTALLY-VERIFIED (title
census + dump oracle), extending G3's INFERRED correlation from 41 samples to the population.

### 2.3 The three empty-layout VS exceptions

| container (identity) | flags | in | fetch | regs | dump top | dump layout count | record field 8 / +0x38 |
|---|---|---|---|---|---|---|---|
| `58c9487ae46facf1` | `0x00080000` | 0 | 0 | 0/0 | 8 | 0 | 8 / 0 |
| `afad629131a4d329` | `0x04080004` | 3 | 1 | 4/4 | 8 | 0 | 8 / 0 |
| `be8f89e067461577` | `0x04080004` | 1 | 1 | 4/4 | 8 | 0 | 8 / 0 |

The official ABI block reports `top_root_signature_dword_used = 8` for all three while the
root-layout count is 0, exactly the record values G3 section 3.6 called inconsistent with the
empty tables. The flags field is therefore the compiler-assigned user-SGPR count (here the
8-system-SGPR base of the ABI), not a table-derived maximum. G3's U2 is closed; no layer impact
(the field is unread). Cross-generation reproduction: the fresh empty-root-signature VS with and
without one fetched input produce `0x00080000` and `0x04080004` respectively, i.e. the same
two words as the 2020-era exceptions, and both report top 8 with 0 layout entries.

### 2.4 Bit attribution and the bit 26 limitation

- **Bit 2 = `uses_fetch_shader`** (EXPERIMENTALLY-VERIFIED, both directions):
  title 41/151 split and the 12 fresh VS variants above (8 fetched, 4 not); independent of input count once nonzero
  (1/3/8 inputs identical) and of user-SGPR count (8-80).
- **Bit 26 = fetch-shader register-setup marker** (EXPERIMENTALLY-VERIFIED co-variance; exact
  ABI field UNKNOWN). It is set exactly when the dump reports
  `fetch_shader_address_reg = fetch_shader_return_reg = 4` and clear when both are 0 (41/41 +
  8/8). It is a standalone bit at position 26, not part of a wider value field: bits 16-25
  are the user-SGPR count (proved by the 80-SGPR variant), so no 6-bit register field can sit
  at 24-29. The remaining ambiguity is whether the word carries the address register, the
  return register, or a dedicated "fetch registers in use" boolean. It cannot be separated with
  this toolchain because **no observed program ever sets `uses_fetch_shader=1` with a fetch
  register value other than 4/4**: 41 title fetched VS (all 4/4), 8 fresh fetch variants with
  user-SGPR counts 8-80 (all 4/4), and no tested 2026.10 option
  (`-Zi`, `-Od`, `-Gis`, `-HV 2016`, `-enable-16bit-types`, `-Qstrip_reflect`, SM 6.7,
  `-force-rootsig-ver`) changes the pair. The 2020-era compiler is equally fixed (41/41).
- By-product: **bit 0 tracks `uses_global_table`** (INFERRED from 3/3: the fresh GS, HS and DS
  containers all set record bit 0 and their dumps all report `uses_global_table = 1` with every
  other ABI boolean 0; plain VS/PS/CS/MS never set bit 0). This is consistent with the low bits
  following the dump's ABI-boolean order (bit 0 global table, bit 1 streamout, bit 2 fetch,
  bit 5 wave32), but bit 1 and the GDS/LDS booleans were not produced by this toolchain.
- Exact closing run for bit 26 (section 6): a program whose ABI prints
  `uses_fetch_shader = 1` with unequal or zero fetch register fields. It did not exist in the
  2010-container title sample and cannot be produced by the 2026.10 compiler with any option
  tested; it would need a different compiler build/allocation or a real title container from a
  build that relocates the fetch pair.

## 3. U4: the kind `0x12` 16-byte value

### 3.1 Baseline: the saved round-65 corpus (8 containers, re-derived here)

| container | stage kind | `RTS0` size / SHA-1 prefix | `0x12` value (hex) | note |
|---|---|---|---|---|
| `u2_vs`, `u2_vs16`, `u2_vs_dbg` | VS (kind 1) | 48 / `c8f633c284` | `a454d62b427001656fd4973425cd2aeb` | same RS, three shaders/-Zi |
| `u2_ps` | PS (kind 0) | 112 / `9cfbb274c6` | `7f541ff554003e566fc330c67df3fa41` | PS+Sampler descriptors |
| `u2_ms` | MS (kind 13) | 68 / `c8c944d851` | `3c7814d742e402070d3ea1ed8cbd456f` | same `RTS0` as CS below |
| `u2_cs_wave64` | CS (kind 5) | 68 / `c8c944d851` | `ff620030909133a1e08be0c5cc7adaf4` | **different value, identical RTS0** |
| `u2_cs_wave`, `u2_cs_wave32` | CS (kind 5) | 92 / `2da931d73c` | `11c346bd97c0fccff08933eeeb37a3d0` | same RS, different shader/attribute |
| (fresh) `u4_vs_cbv` | VS | 48 / `c8f633c2` | `a454d62b`.. (same as `u2_vs`) | same RS/class => same value |

The `u2_ms`/`u2_cs_wave64` row is the decisive falsification of "hash of the RTS0 bytes":
byte-identical root-signature parts, different 16-byte values. The `RTS0` part is a
serialization, and the value is not computed from it (section 3.2 shows it also ignores the
serialization version and the root flags).

### 3.2 Controlled fresh pairs (63 containers; class G = graphics, C = compute)

Same canonical root signature, different shader and/or stage, all => **same value**:

| root signature | value | members |
|---|---|---|
| `RootFlags(0), CBV(b0)` | `a454d62b427001656fd4973425cd2aeb` | VS no-input/system-only/declared-unused/1/3/8-input (`u1_vs_*`), VS 1 and 2 inputs (`u4_vs_cbv`, `u4_vs_cbv_h`), PS 2 shaders (`u4_ps_cbv`, `u4_ps_cbv_h`), MS, GS, HS, DS, VS with entry renamed, VS with literal `[RootSignature("...")]` instead of the define |
| `RootFlags(0), CBV(b0), SRV(t0)` | `c2e8e3ef5070b210af2d0e295aee31a7` | VS, PS, MS with three different bodies |
| `RootFlags(0), DescriptorTable(UAV(u0))` | `3c7814d742e402070d3ea1ed8cbd456f` | VS and PS fresh, plus `u2_ms` (2026 corpus) |

Same canonical root signature, compute instead of graphics => **different value** (all pairs
have byte-identical `RTS0`):

| root signature | graphics value | compute value |
|---|---|---|
| `RootFlags(0), CBV(b0)` | `a454d62b`.. (VS/PS/MS/GS/HS/DS, 33 containers) | `cbab5b8ef63ddf53c0053263a0ad9e09` (CS 2 shaders, threads 8 and 64) |
| `RootFlags(0), CBV(b0), SRV(t0)` | `c2e8e3ef`.. (VS/PS/MS) | `36f1d0ebac8b06d756bf2eea004284df` (CS) |
| `RootFlags(0), DescriptorTable(UAV(u0))` | `3c7814d7`.. (`u2_ms`, fresh VS/PS) | `ff620030909133a1e08be0c5cc7adaf4` (`u2_cs_wave64`) |

Different root signature with the same shader body => **different value**: VS `CBV(b0)`
`a454d62b` vs `CBV(b0), SRV(t0)` `c2e8e3ef` vs `RootConstants(4,b0)` `a663ea45` vs
`RootConstants(16,b0)` `b0736689` vs the four-parameter `0fae5a3f` and the 32-constant
`15f5e2b9`; same for PS and CS bodies.

Semantic vs serialization/text form (all EXPERIMENTALLY-VERIFIED):

| input changed | `RTS0` | value | conclusion |
|---|---|---|---|
| `RootFlags(ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT)` added to the base RS | changed (`0809de00`..) | `a454d62b`.. unchanged | root flags are not in the identity |
| `-force-rootsig-ver rootsig_1_0` (1.0 serialization, shorter `RTS0` `d398c583`..) | changed | unchanged | serialization version is not in the identity |
| RS written `CBV(b0), RootFlags(0)` (reordered) | unchanged (`c8f633c2`..) | unchanged | compiler canonicalizes; text form is not in the identity |
| RS written `RootFlags( 0 ), CBV( b0 )` (spaces) | unchanged | unchanged | same |
| `StaticSampler(s0)` added to the base RS | changed (`abecd928`..) | `7d33cc24c238f1ac0ff728fc5a77e965` | static samplers are in the identity |
| space/parameter changes (`SRV(t0)`, `RootConstants`, `CBV(b1)`, `UAV(u0)`) | changed | changed | root parameter layout is in the identity |

Compile options and generation (all value unchanged for the base RS):

| changed | value | note |
|---|---|---|
| `-Zi` debug | `a454d62b`.. | also G3's `u2_vs_dbg` |
| `-Od`, `-Gis`, `-HV 2016`, `-enable-16bit-types`, `-Qstrip_reflect`, `-Zsb` | unchanged | the `xbop` options blob differs for `-Od`/`-Gis` yet the value does not |
| target `vs_6_7` (DXIL 0x107, program version 0x10067) vs `vs_6_6` | unchanged | shader model is not in the identity |
| entry point renamed (`-E other`) | unchanged | entry name is not in the identity |
| `-Qstrip_rootsignature` (the `RTS0` part is removed from the container) | unchanged, `0x12` still present | the value is an already-emitted blob, not read back from `RTS0` |
| empty root signature `RootFlags(0)` | `7876d454c59e3317766df4061f034d91` | **equals the 2020-era title empty-RS VS value** (section 3.4) |

`-noprecompile`: the container keeps XDAT kinds `0x07`, `0x0a`, `0x10` only (no `0x0d`
FSSM tail, no `0x12`) and the dump prints no precompiled shader; the value is produced by the
native/pipeline precompilation step, not by the DXIL/DXBC assembler. `-Qstrip_rootsignature`
also shows the value is not recomputed from the container at load time.
Class: EXPERIMENTALLY-VERIFIED for every relation above.

### 3.3 What it is not, and why the algorithm stays UNKNOWN

- Not the shader hash: the `0x10` blob equals the last 16 bytes of the `20`-byte `HASH`
  part and varies with the shader/debug/optimization (e.g. base VS `73f13fe8`.., `-Od`
  `6cce1c67`.., `u2_vs_dbg` `b9ff780c`..) while `0x12` is constant for the same RS/class.
- Not the `RTS0` bytes, not the `-force-rootsig-ver` serialization, not the root flags, not
  the source text form (section 3.2), not the `xbop` options blob, not the options/debug/
  shader-model, not the shader/stage within the graphics class.
- Exact digest/algorithm: UNKNOWN. No match was found for MD5, MD4, SHA-1, SHA-256, SHA-512 or
  RIPEMD-160 (first 16 / last 16 / byte-reversed / GUID-ordered forms) over: the `RTS0` bytes
  of all tested signatures (1.1 and canonical 1.0 serializations), those bytes with the
  version/flags/size fields removed or zeroed, the parameter-only bodies, and those forms with
  small class markers (0/1/2 as u8/u32, "GCN"/"GRAPHICS" strings) appended/prepended, over nine
  graphics samples and four compute samples. Title `PRIV` payloads (the 2020-era container's
  private pipeline bytes) also do not digest to the value (300 sampled containers x five byte
  forms x six digests, plus G2's full test in `fssm-field-calibration.md` section 7 U1). The
  value is therefore computed by the compiler from an internal canonical pipeline descriptor
  that the fresh containers do not carry (no `PRIV` part) and that the title containers carry
  only in private form. Class: INFERRED for the "pipeline identity / canonical root signature +
  compute-vs-graphics class" reading; UNKNOWN for the input encoding and hash function.

### 3.4 Title-side re-derivation (2010 containers, read-only)

- 802 distinct `0x12` values over 2010 containers (kinds: PS 785, VS 192, CS 653, MS 380),
  exactly G3's count. Group sizes run from 1 (416 values) to 183 and 128 (the two largest,
  consistent with the most common title root signatures).
- 309 values are shared across program kinds: PS+MS 199 and PS+VS 110; **0 groups mix CS with
  a graphics kind** - the same compute/graphics split the fresh pairs show.
- 801 of 802 groups have a uniform `PRIV` payload (SHA-1); the one exception is a 3-container
  PS+VS group (`60d5e5e98e51a035a7403e023c1f611d`) with two `PRIV` payloads, i.e. the value
  ignores a stage-marker-sized difference in the private bytes, again consistent with
  "class-level identity, not per-stage".
- Cross-generation check: the fresh 2026.10 empty-root-signature VS (no input and one fetched
  input, two different shaders) and all three 2020-era title empty-root-signature VS produce
  `7876d454c59e3317766df4061f034d91`; the flag words of the 2020 exceptions are reproduced by
  the fresh compile (`0x00080000` / `0x04080004`). The identity computation is therefore
  stable across the two compiler generations, which supports the "canonical root signature"
  reading: the 2020 title containers have an empty root signature, and the fresh compiler
  reproduces the same value for the same (empty) canonical signature.

### 3.5 The console container API

The local 2026.10 toolchain documents/exposes the console container API (E: main doc 4.C6 at
lines 454-455; `dxcapi_xs.h` in the extracted GDK): `IDxcXboxContainer`
(`Load`, `GetNumShaders`, `GetShader`) and `IDxcXboxHwShader` (`GetStageName`, `GetCode`,
`GetShaderStats`, `GetDebugInfo`). `dxc.exe -dumpbin` is the CLI face of that load path (it
prints the "Xbox Precompiled Shaders" section used here). The interface has **no accessor for a
pipeline hash / `0x12` blob / container identity**, so the API route cannot name the value. It
was not driven from an interop host: that would require building a host application, which the
round's read-only scope excludes, and the interface list above already shows it would not
expose the value. This matches E: 4.C6's description of the API as giving the shader code and
stats only.

## 4. Corrections / refinements to the G3 record

1. G3 section 5's "synthetic containers whose root-signature part is byte-identical share the
   value" holds only **within one pipeline class**: `u2_ms` and `u2_cs_wave64` share a
   byte-identical `RTS0` and differ in `0x12`, and the same for fresh
   `u4_vs_rs2`/`u4_cs_rs2`. The value is not a function of the `RTS0` bytes.
2. G3 section 3.1's VS mask "bits 16-20" is the title-corpus range; the user-SGPR field is bits
   16-25 (10 bits), shown by the 80-user-SGPR fresh variant. No layer behaviour depends on it.
3. G3 section 3.6's "empty-table VS field 8 inconsistent with the tables" is resolved: the
   official dump reports the same 8 as `top_root_signature_dword_used`, so the field is the
   compiler-assigned ABI count, not a table derivation (G3 U2 closed).
4. G3 section 3.4's INFERRED bits 2+26 correlation becomes EXPERIMENTALLY-VERIFIED with the ABI
   field names for bit 2 and the register pair for bit 26 (which remains the unresolved half).
5. G3 section 5's "pipeline/root-signature identity" reading is confirmed and sharpened to
   "canonical root signature semantics + compute/graphics class".

## 5. Evidence class summary

| claim | class |
|---|---|
| bit 2 = `uses_fetch_shader` (title 41/151 exact both ways; fresh 8/8 fetched, 4/4 not) | EXPERIMENTALLY-VERIFIED |
| bit 26 = fetch-shader register-setup marker (co-varies with regs 4/4 vs 0/0, 49/49) | EXPERIMENTALLY-VERIFIED |
| bit 26's exact ABI counterpart field (address reg / return reg / boolean) | UNKNOWN (no separating program; section 6) |
| empty-layout exceptions: field 8 = dump `top_root_signature_dword_used = 8`, layout count 0 | EXPERIMENTALLY-VERIFIED (closes G3 U2) |
| bit 0 = `uses_global_table` (GS/HS/DS, 3/3) | INFERRED |
| `0x12` depends on canonical root-signature semantics incl. static samplers | EXPERIMENTALLY-VERIFIED |
| `0x12` depends on a compute-vs-graphics class | EXPERIMENTALLY-VERIFIED (byte-identical RTS0 pairs) |
| `0x12` independent of shader/stage-in-class/options/SM/debug/xbop/RTS0 presence | EXPERIMENTALLY-VERIFIED |
| `0x12` deterministic across compiler generations for the empty root signature | EXPERIMENTALLY-VERIFIED |
| `0x12` = pipeline identity (not shader hash) of "canonical root signature + class" | INFERRED |
| `0x12` exact hash input/algorithm | UNKNOWN (section 6) |

## 6. Remaining unknowns and the exact run that closes each

- **U1-bit26.** Exact ABI counterpart of flag bit 26. Closing run: any program whose dump prints
  `uses_fetch_shader = 1` with `fetch_shader_address_reg != fetch_shader_return_reg` (or one of
  them 0). Search space checked and empty: 41/41 fetched title VS (2020 compiler), 8/8 fresh fetched VS
  (2026 compiler, user-SGPR 8-80), no option tested relocates the pair. It needs a different
  compiler build/allocation or a title container from such a build; it cannot be settled with
  the local 2026.10 toolchain.
- **U4-algorithm.** Exact hash function/input. Closing routes, in order of cost: (a) a
  title-side logging run that records the title's root-signature/private pipeline bytes at
  creation and tests candidate canonical encodings against the container's `0x12` (needs a
  small in-layer instrumentation change, i.e. a code task, not a read-only calibration);
  (b) a GDK build that emits a `PRIV` part alongside `0x12` (the 2020-era build did; the
  2026.10 one does not) so the private pipeline bytes and the identity can be compared on the
  same container; (c) an interop host to `IDxcXboxContainer` if a future GDK adds an identity
  accessor (the present interface has none). Until then the dependency matrix above is the
  complete behavioural answer.

## 7. Reproduction and artefacts (all outside the repository)

- `C:\work\gdkx-tools\oracle-u1u4\src\` - the 36 HLSL sources (U1 shapes, U4 pairs).
- `...\out\` - 63 compiled containers; `...\logs\` - every compile/dump log;
  `...\dumps\` - every compiled-container dump plus the 9 title sample dumps;
  `...\dumps-vs192\` - the 192 title VS dumps.
- `...\scripts\container.mjs`, `...\scripts\summarize.mjs` - the in-memory container walk and
  the dump ABI extractor; `...\json\compiled-matrix.json`, `...\json\vs192-census.json`,
  `...\json\title-all-2010.json`, `...\json\title-summary.json` - the derived tables.
- Commands: compile `scarlett\dxc.exe -T <profile> -E <entry> -rootsig-define RS [opt] -Fo
  out.bin src.hlsl`; dump `scarlett\dxc.exe -dumpbin <container>`. The saved round-65 corpus
  and its sources were re-read from `C:\work\gdkx-tools\out2` and `corpus2`; the title corpus
  from `C:\work\victory-test\shaders-r2` read-only.
- Nothing here is needed by CI or the layer; the only in-repo artefact is this record.

## 8. What may and may not be claimed

May be claimed: flag bit 2 is `uses_fetch_shader` and bit 26 is its register-setup companion
(49 fetched programs, both compiler generations); the 2026.10 compiler reproduces the title VS
input-flag split in both directions; the empty-layout exceptions' field 8 is the
compiler-assigned ABI user-SGPR count; the `0x12` value is a deterministic pipeline identity
that depends on the canonical root signature and the compute/graphics class and on nothing else
tested; it is absent without native precompilation and stable across the 2020/2026 compiler
generations for the same (empty) root signature; the saved-corpus and fresh
byte-identical-`RTS0` pairs prove it is not the `RTS0` hash.

May not be claimed: the exact ABI field behind bit 26; the exact hash algorithm/input of
`0x12`; that `0x12` is a documented Xbox/pipeline hash (no document or API names it); that any
title container's root signature is known beyond the empty-signature case; that the fresh
compiler reproduces a shipped title container generally (it does not, round 66); any behaviour
change of the layer (the layer reads neither the flags beyond bit 5 nor the `0x12` blob).
